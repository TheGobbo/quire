import { createBrowserShelf } from '@/client/draftStore';
import { createNativeShelf } from '@/client/shelf';
import { QuireError } from '@/client/types';
import { readMemoryProfile } from './helpers';
import type { RuntimeHelpers } from './runtimeHelpers';
import type {
  SliceSet,
  StoreGet,
  StoreInternals,
  StudioActions,
  StudioDeps,
  StudioRuntime,
} from './types';

export type ConnectionSliceActions = Pick<
  StudioActions,
  | 'connectClient'
  | 'retryConnect'
  | 'getTraces'
  | 'shutdownLocalServer'
>;

/** Engine connection: boot, retry, crash and session-loss recovery, traces, and server shutdown. */
export function createConnectionSlice(
  set: SliceSet,
  get: StoreGet,
  rt: StudioRuntime,
  deps: StudioDeps,
  h: RuntimeHelpers,
  internals: StoreInternals,
): ConnectionSliceActions {
  /**
   * Re-reads the asset listing after the engine was lost, so a font the host just quarantined
   * shows its notice at once. One refresh at a time: if the refresh itself crashes the engine,
   * the reset it triggers does not start another.
   */
  let assetRefreshAfterResetPending = false;
  const refreshAssetsAfterReset = () => {
    const client = get().client;
    if (!client || assetRefreshAfterResetPending || rt.disposed) return;
    assetRefreshAfterResetPending = true;
    void client
      .listLocalAssets()
      .then((assets) => {
        if (!rt.disposed && get().client === client) set({ localAssets: assets });
      })
      .catch(() => {
        // Best effort: the listing refreshes again on the next asset action.
      })
      .finally(() => {
        assetRefreshAfterResetPending = false;
      });
  };

  const handleFatalWorkerReset = (rawError: string, code?: string) => {
    const crashedDocId = deps.browserDraftStore.getActiveDocId() ?? get().activeShelfDocId;
    internals.resetWorkspaceState('error');
    const fatalCode = code === 'wasm_panic' || code === 'wasm_oom' ? code : undefined;
    h.reportProblem(new QuireError(rawError, fatalCode), 'WASM engine');
    // Reloading the library respawns the engine, which settles the fonts in flight: a panic
    // quarantines them, and a second out-of-memory abort with the same fonts does too.
    if (fatalCode) refreshAssetsAfterReset();
    const isOom =
      code === 'wasm_oom' ||
      (code === undefined &&
        !/WASM panic:/i.test(rawError) &&
        /WASM out of memory|out of memory|memory access out of bounds|WebAssembly\.Memory|allocation failed/i.test(
          rawError,
        ));

    void h.refreshShelfState({ afterOom: isOom, preferredOomDocId: crashedDocId });
  };

  const handleSessionLost = (rawError: string) => {
    const hadProject = get().structure !== null;
    const crashedDocId = deps.browserDraftStore.getActiveDocId() ?? get().activeShelfDocId;
    if (hadProject) {
      internals.resetWorkspaceState('error');
    }
    h.reportProblem(new QuireError(rawError, 'session_expired'), 'Local Native server');
    refreshAssetsAfterReset();
    if (hadProject && get().client?.info.capabilities.draftRecovery) {
      void h.refreshNativeRecoveryDraft(undefined, crashedDocId);
    }
  };

  let shutdownRequest: Promise<boolean> | null = null;

  return {
    connectClient: async (isCancelled?: () => boolean) => {
      try {
        const client = await deps.createClient(
          (progress) => {
            if (!isCancelled?.() && !rt.disposed) {
              set({ bootProgress: progress });
            }
          },
          (mode) => {
            if (!isCancelled?.() && !rt.disposed) {
              set({ detectedRuntimeMode: mode });
            }
          },
        );
        if (isCancelled?.() || rt.disposed) {
          await client.dispose();
          return;
        }
        rt.assetFailureUnsub?.();
        rt.assetFailureUnsub = client.onAssetStorageFailure?.((reason) => {
          h.pushToast('warn', deps.i18n.t(reason === 'quarantine'
            ? 'errors.fontQuarantineStorage' : 'toast.assetStorageFailed'));
        }) ?? null;
        rt.fatalUnsub?.();
        rt.fatalUnsub = client.onFatalReset?.(handleFatalWorkerReset) ?? null;
        rt.sessionLostUnsub?.();
        rt.sessionLostUnsub = client.onSessionLost?.(handleSessionLost) ?? null;
        rt.libraryUnsub?.();
        rt.libraryUnsub = client.onLibraryChange?.(internals.handleLibraryChange) ?? null;
        // Settings is available during startup. Restore through the same ordered writes as
        // later choices, starting from what the new session has actually accepted.
        const { memoryProfile, maxCompilePagesOverride } = get();
        const defaultProfile = readMemoryProfile(null);
        set({
          initError: null,
          client,
          memoryProfile: defaultProfile,
          maxCompilePagesOverride: null,
          detectedRuntimeMode: client.info.mode,
          runtime: client.info,
        });
        deps.theme.attachNativeThemeCss(client.info.capabilities.customThemeCss);
        rt.shelf = client.info.capabilities.bookshelf
          ? createNativeShelf(client)
          : createBrowserShelf(client, deps.browserDraftStore);

        const postInitTasks: Array<Promise<unknown>> = [
          client
            .listLocalAssets()
            .then((assets) => {
              if (!isCancelled?.() && !rt.disposed) set({ localAssets: assets });
            })
            .catch(() => {
              // Ignore if no fonts loaded yet.
            }),
          h.refreshShelfState({ isCancelled }),
        ];
        if (memoryProfile !== defaultProfile && client.setMemoryProfile) {
          postInitTasks.push(get().setMemoryProfile(memoryProfile));
        }
        if (maxCompilePagesOverride !== null && client.setMaxCompilePagesOverride) {
          postInitTasks.push(get().setMaxCompilePagesOverride(maxCompilePagesOverride));
        }
        if (client.info.capabilities.bookshelf && client.info.capabilities.draftRecovery) {
          postInitTasks.push(h.refreshNativeRecoveryDraft(isCancelled));
        }
        await Promise.all(postInitTasks);
        if (!isCancelled?.() && !rt.disposed) set({ ready: true, bootProgress: null });
      } catch (err) {
        if (isCancelled?.() || rt.disposed) return;
        const storedError =
          err instanceof Error
            ? err
            : typeof err === 'string' && err
              ? err
              : new Error(String(err ?? ''));
        set({ bootProgress: null, initError: storedError });
      }
    },

    retryConnect: () => {
      set({ initError: null, ready: false });
      void get().connectClient();
    },

    // Reading traces must not go through runAction: that would clear `lastError`, which the
    // Craft Inspector shows next to the traces for debugging.
    getTraces: async (clear = false) => {
      const client = get().client;
      if (!client) return null;
      try {
        return await client.getTraces(clear);
      } catch {
        return null;
      }
    },

    shutdownLocalServer: () => {
      if (shutdownRequest) return shutdownRequest;
      const { projectGen, serverStopped } = get();
      if (serverStopped) return Promise.resolve(false);
      shutdownRequest = h.runAction(async (client) => {
        if (!client.info.capabilities.canShutdown || !client.shutdownServer) return false;
        await client.shutdownServer();
        if (rt.disposed || get().client !== client || get().projectGen !== projectGen || get().openingProject) {
          return false;
        }
        // Retire pending work and the unload guard without deleting the native recovery draft.
        internals.resetWorkspaceState('idle');
        set({ serverStopped: true });
        return true;
      }).then((stopped) => stopped === true).finally(() => { shutdownRequest = null; });
      return shutdownRequest;
    },
  };
}
