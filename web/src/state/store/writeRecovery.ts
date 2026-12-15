import { BeforeCommandError, QuireError, type QuireClient } from '@/client/types';
import type { SliceSet, StoreGet, StoreInternals, StudioRuntime } from './types';

/** A request can reach the engine even when its reply is lost or truncated. */
export function outcomeUnknown(error: unknown): boolean {
  if (error instanceof BeforeCommandError) return false;
  if (error instanceof QuireError) {
    return error.code === 'network_error' || error.code === 'request_timeout' || error.code === 'internal';
  }
  const raw = error instanceof Error ? error.message : String(error);
  return error instanceof SyntaxError || error instanceof TypeError ||
    /^(?:Failed to fetch|NetworkError|Load failed)\b|^Failed to reach Local Native server|^HTTP 5\d\d\b/i.test(raw);
}

// Retain the transport failure in Details. A generic retry prompt after an
// uncertain edit could cause a second append, deletion or undo.
export function unconfirmedWrite(error: unknown): QuireError {
  return new QuireError(error instanceof Error ? error.message : String(error), 'write_unconfirmed');
}

// A read is safe to repeat while its owner is current. Repeating an edit could
// append the same book twice or undo a second change.
export async function retryRead<T>(read: () => Promise<T>, current: () => boolean): Promise<T> {
  try {
    return await read();
  } catch (error) {
    if (!outcomeUnknown(error) || !current()) throw error;
    return read();
  }
}

export function createWriteRecovery(
  set: SliceSet,
  get: StoreGet,
  rt: StudioRuntime,
  internals: StoreInternals,
  reportProblem: (error: unknown, context: string | null) => void,
) {
  const current = (gen: number) => !rt.disposed && get().projectGen === gen;

  // Another writer can advance the version too. Never acknowledge a draft or
  // remap paragraph indices just because the book changed.
  const reconcileUnconfirmedWrite = async (
    client: QuireClient, gen: number, expectedVersion: number | undefined, nodeId?: number,
    options?: { requireConfirmedChange?: boolean },
  ) => {
    if (!current(gen)) return;
    const live = await client.inspectStructure(0, 0).catch(() => null);
    if (!current(gen)) return;
    // A failed preview cannot have changed the book. Only a newer version proves another edit.
    if (options?.requireConfirmedChange && (!live || live.state_version <= (get().structure?.state_version ?? 0))) return;
    if (expectedVersion !== undefined && live?.state_version === expectedVersion &&
        get().structure?.state_version === expectedVersion) return;
    set((state) => ({
      assetVersion: state.assetVersion + (nodeId === undefined ? 1 : 0),
      textSelection: nodeId === undefined || state.textSelection?.nodeId === nodeId ? null : state.textSelection,
      focusedBlock: nodeId === undefined || state.focusedBlock?.nodeId === nodeId ? null : state.focusedBlock,
      dryRunSummary: null,
    }));
    try {
      const refreshed = await internals.refreshStructureAndSettings(
        undefined, get().treeLimit, nodeId === undefined
          ? { fromHistory: true, historyEvicted: true }
          : { changedChapters: [nodeId] },
      );
      if (current(gen) && refreshed && get().capabilities.can_preview_chapter) {
        const { activeVolumeId, selectedNodeId, activeModal } = get();
        if (activeModal?.kind === 'images') rt.pendingPreviewRefresh = true;
        else await internals.refreshQuickPreview(activeVolumeId, selectedNodeId);
      }
    } catch (readError) {
      if (current(gen)) reportProblem(readError, null);
    }
  };

  /** Mutations of the open book only. Replacing the project requires proving its identity. */
  const writeBook = async <T>(client: QuireClient, write: () => Promise<T>): Promise<T> => {
    const { projectGen, structure } = get();
    try {
      return await write();
    } catch (error) {
      const uncertain = outcomeUnknown(error);
      if (uncertain || (error instanceof QuireError && error.code === 'stale_preview')) {
        await reconcileUnconfirmedWrite(client, projectGen, structure?.state_version);
      }
      throw uncertain ? unconfirmedWrite(error) : error;
    }
  };

  return { writeBook, reconcileUnconfirmedWrite };
}
