import { summarizeRegisteredFamilies } from '@/client/fontSummary';
import { formatByteLimit } from '@/client/humanizeError';
import { type FontRegisterResult, type QuireClient, QuireError } from '@/client/types';
import { structureSlicePatch } from './helpers';
import type { RuntimeHelpers } from './runtimeHelpers';
import type {
  RegisterFontOutcome,
  SliceSet,
  StoreGet,
  StoreInternals,
  StudioActions,
  StudioDeps,
  StudioRuntime,
} from './types';

export type AssetsSliceActions = Pick<
  StudioActions,
  | 'refreshAssets'
  | 'normalizeFontFilename'
  | 'registerUserFont'
  | 'registerCraftAsset'
  | 'registerCraftAssetsBatch'
  | 'removeLocalAssets'
  | 'reenableQuarantinedFont'
  | 'removeQuarantinedFont'
>;

/** Local asset library: fonts, craft assets, and quarantined fonts, with the refreshes they cause. */
export function createAssetsSlice(
  set: SliceSet,
  get: StoreGet,
  rt: StudioRuntime,
  deps: StudioDeps,
  h: RuntimeHelpers,
  internals: StoreInternals,
): AssetsSliceActions {
  /**
   * Re-reads the active volume's settings after a craft asset is added, replaced or removed.
   * An asset in use as layout artwork changes `artwork_diagnostics`, and the core drops the
   * compiled book when it changes, which `compiled_signature_plan == null` reports.
   */
  const refreshVolumeAfterAssetChange = async (
    client: QuireClient,
    gen: number,
    opts?: { refreshPreview?: boolean },
  ) => {
    const s = get();
    if (!s.structure || s.isPdfProject || gen !== s.projectGen) return;
    const volumeId = s.activeVolumeId;
    const updated = await client.getVolumeSettings(volumeId);
    if (gen !== get().projectGen || get().activeVolumeId !== volumeId) return;
    const invalidatedCompiled = updated.compiled_signature_plan == null && get().diagnostics != null;
    if (invalidatedCompiled) {
      set({
        volumeSettings: updated,
        diagnostics: null,
        compiledPdfBytes: null,
        imposedOutput: null,
        reimposeOwed: false,
        compileState: 'idle',
      });
    } else {
      set({ volumeSettings: updated });
    }
    if (invalidatedCompiled || opts?.refreshPreview) {
      const st = get();
      const modal = st.activeModal?.kind;
      if (modal === 'assets' || modal === 'bookOptions' || modal === 'pageDesign') {
        rt.pendingPreviewRefresh = true;
      } else {
        void internals.refreshQuickPreview(volumeId, st.selectedNodeId);
      }
    }
  };

  const uploadCraftAsset = async (
    client: QuireClient,
    gen: number,
    category: 'initials' | 'ornaments' | 'pages',
    assetId: string,
    file: File,
    overwrite: boolean,
  ) => {
    const bytes = new Uint8Array(await file.arrayBuffer());
    if (gen !== get().projectGen || rt.disposed) return false;
    const result = await client.registerCraftAsset(category, assetId, file.name, bytes, overwrite);
    if (gen !== get().projectGen || rt.disposed) return false;
    const { structure } = get();
    // Older hosts cannot distinguish a library overwrite from an embedded artwork change.
    // Save conservatively there. Embedded bytes change without adding an undo step.
    if ((result.project_changed ?? overwrite) && structure?.capabilities.can_typeset) {
      rt.savedUndoDepth = null;
      h.markUnsaved();
      h.scheduleDraftSnapshot(structure.title, structure.asset_bytes);
      await internals.invalidateCompiled(false);
    }
    return true;
  };

  // The engine invalidates typeset pages when its font registry changes.
  // Discard those pages before a failed library refresh can leave them exportable.
  const refreshAfterFontChange = async (client: QuireClient, gen: number) => {
    if (gen === get().projectGen && get().capabilities.can_typeset) {
      await internals.invalidateCompiled(false);
    }
    set({ localAssets: await client.listLocalAssets() });
    if (get().structure && gen === get().projectGen) {
      const updated = await client.inspectStructure(0, get().treeLimit);
      if (gen === get().projectGen) {
        set(structureSlicePatch(deps.browserDraftStore.withShelfTitle(updated)));
      }
    }
    await refreshVolumeAfterAssetChange(client, gen, { refreshPreview: true });
  };

  return {
    refreshAssets: async () => {
      await h.runAction(async (client) => {
        set({ localAssets: await client.listLocalAssets() });
      });
    },

    normalizeFontFilename: async (file: File): Promise<string | null> => {
      const client = get().client;
      if (!client?.normalizeFontFilename) return null;
      try {
        const header = new Uint8Array(await file.slice(0, 12).arrayBuffer());
        return await client.normalizeFontFilename(file.name, header);
      } catch {
        return null;
      }
    },

    registerUserFont: async (
      file: File,
      overwrite = true,
      opts?: { silent?: boolean },
    ): Promise<RegisterFontOutcome | null> => {
      const prevFamilies = new Set(get().localAssets?.loaded_font_families ?? []);
      const prevFonts = new Set((get().localAssets?.fonts ?? []).map((f) => f.toLowerCase()));
      return h.runAction(async (client): Promise<RegisterFontOutcome> => {
        const gen = get().projectGen;
        const bytes = new Uint8Array(await file.arrayBuffer());
        let result: FontRegisterResult;
        try {
          result = await client.registerUserFont(file.name, bytes, overwrite);
        } catch (err) {
          if (!overwrite && err instanceof QuireError && err.code === 'asset_exists') {
            return { status: 'conflict', message: err.message };
          }
          throw err;
        }
        await refreshAfterFontChange(client, gen);
        const replaced =
          result.filenames.length > 0
            ? result.filenames.some((name) => prevFonts.has(name.toLowerCase()))
            : prevFonts.has(file.name.toLowerCase());
        if (!opts?.silent) {
          if (result.filenames.length <= 1) {
            h.pushToast(
              'ok',
              deps.i18n.t(replaced ? 'toast.fontReplaced' : 'toast.fontAdded', {
                name: result.filenames[0] ?? file.name,
              }),
            );
          } else {
            const families = summarizeRegisteredFamilies(
              prevFamilies,
              result.families,
              result.filenames,
              file.name,
            );
            h.pushToast(
              'ok',
              deps.i18n.tp(
                replaced ? 'toast.fontsReplaced' : 'toast.fontsAdded',
                result.filenames.length,
                { count: result.filenames.length, families },
              ),
            );
          }
        }
        const skippedCorrupt = result.skippedCorruptCount ?? 0;
        if (skippedCorrupt > 0) {
          const names = (result.skippedCorruptNames ?? []).slice(0, 2).join(', ') || file.name;
          h.pushToast(
            'warn',
            deps.i18n.tp('toast.fontZipSkippedCorrupt', skippedCorrupt, {
              count: skippedCorrupt,
              names,
            }),
          );
        }
        return { status: 'ok', result };
      });
    },

    registerCraftAsset: async (
      category: 'initials' | 'ornaments' | 'pages',
      assetId: string,
      file: File,
      overwrite = true,
      opts?: { onConflict?: () => void },
    ): Promise<boolean> => {
      const gen = get().projectGen;
      const ok = await h.runAction(async (client) => {
        const existed = Boolean(get().localAssets?.[category]?.includes(assetId));
        const maxAssetBytes = get().structure?.bounds?.image?.max_asset_bytes;
        if (typeof maxAssetBytes === 'number' && file.size > maxAssetBytes) {
          h.pushToast(
            'danger',
            deps.i18n.t('errors.imageTooLarge', {
              size: formatByteLimit(maxAssetBytes, deps.i18n.t),
            }),
          );
          return false;
        }
        try {
          if (!(await uploadCraftAsset(client, gen, category, assetId, file, overwrite))) return false;
        } catch (err) {
          if (!overwrite && err instanceof QuireError && err.code === 'asset_exists' && opts?.onConflict) {
            opts.onConflict();
            return false;
          }
          throw err;
        }
        const assets = await client.listLocalAssets();
        h.invalidateOutput();
        set((s) => ({ localAssets: assets, assetVersion: s.assetVersion + 1 }));
        await refreshVolumeAfterAssetChange(client, gen, { refreshPreview: true });
        h.pushToast(
          'ok',
          deps.i18n.t(existed ? 'toast.assetReplaced' : 'toast.assetRegistered', {
            category: deps.i18n.t(`assets.category.${category}`),
            id: assetId,
          }),
        );
        return true;
      });
      return ok === true;
    },

    registerCraftAssetsBatch: async (
      category: 'initials' | 'ornaments' | 'pages',
      items: Array<{ assetId: string; file: File }>,
      overwrite = true,
      opts?: { onConflicts?: (conflictIds: string[]) => void },
    ): Promise<string[]> => {
      const uploaded: string[] = [];
      const failed: string[] = [];
      const conflicts: string[] = [];
      const gen = get().projectGen;
      await h.runAction(async (client) => {
        for (const item of items) {
          try {
            const ok = await uploadCraftAsset(client, gen, category, item.assetId, item.file, overwrite);
            if (!ok) return;
            uploaded.push(item.assetId);
          } catch (err) {
            if (
              !overwrite &&
              err instanceof QuireError &&
              err.code === 'asset_exists' &&
              opts?.onConflicts
            ) {
              conflicts.push(item.assetId);
            } else {
              failed.push(item.file.name);
            }
          }
        }
        const assets = await client.listLocalAssets();
        if (uploaded.length > 0) h.invalidateOutput();
        set((s) => ({
          localAssets: assets,
          assetVersion: uploaded.length > 0 ? s.assetVersion + 1 : s.assetVersion,
        }));
        if (uploaded.length > 0) {
          await refreshVolumeAfterAssetChange(client, gen, { refreshPreview: true });
          const summary = deps.i18n.t(
            overwrite ? 'toast.assetsBatchUpdated' : 'toast.assetsBatchRegistered',
            { count: uploaded.length, category: deps.i18n.t(`assets.category.${category}`) },
          );
          h.pushToast(
            'ok',
            failed.length > 0
              ? deps.i18n.t('toast.assetsBatchPartial', { summary, failed: failed.length })
              : summary,
          );
        } else if (failed.length > 0) {
          h.pushToast(
            'danger',
            deps.i18n.t('toast.assetsBatchFailed', {
              count: failed.length,
              names: failed.slice(0, 3).join(', '),
            }),
          );
        }
        if (conflicts.length > 0) {
          opts?.onConflicts?.(conflicts);
        }
      });
      return uploaded;
    },

    removeLocalAssets: async (
      category: 'fonts' | 'initials' | 'ornaments' | 'pages',
      assetIds: readonly string[],
      name: string,
    ): Promise<boolean> => {
      const gen = get().projectGen;
      const ok = await h.runAction(async (client) => {
        if (!client.removeLocalAsset) return false;
        let removedAll = true;
        let firstErr: unknown = null;
        for (const assetId of assetIds) {
          // A throw counts as a failed removal: the refresh below must still run, or the list
          // keeps the files an earlier iteration already deleted.
          try {
            const removed = await client.removeLocalAsset(category, assetId);
            if (!removed) removedAll = false;
          } catch (err) {
            removedAll = false;
            if (firstErr === null) firstErr = err;
          }
        }
        if (category === 'fonts') {
          await refreshAfterFontChange(client, gen);
        } else {
          const assets = await client.listLocalAssets();
          h.invalidateOutput();
          set((s) => ({ localAssets: assets, assetVersion: s.assetVersion + 1 }));
          await refreshVolumeAfterAssetChange(client, gen);
        }
        if (firstErr !== null) {
          h.reportProblem(firstErr, null);
        } else {
          h.pushToast(
            removedAll ? 'neutral' : 'warn',
            deps.i18n.t(removedAll ? 'toast.assetRemoved' : 'toast.assetRemoveFailed', { id: name }),
          );
        }
        return removedAll;
      });
      return ok === true;
    },

    reenableQuarantinedFont: async (idOrDigest: string, displayName: string): Promise<boolean> => {
      const gen = get().projectGen;
      const ok = await h.runAction(async (client) => {
        const reenabled = await client.reenableQuarantinedFont(idOrDigest);
        await refreshAfterFontChange(client, gen);
        h.pushToast(
          reenabled ? 'ok' : 'warn',
          deps.i18n.t(reenabled ? 'toast.fontReenabled' : 'toast.fontReenableFailed', {
            name: displayName,
          }),
        );
        return reenabled;
      });
      return ok === true;
    },

    removeQuarantinedFont: async (idOrDigest: string, displayName: string): Promise<boolean> => {
      const gen = get().projectGen;
      const ok = await h.runAction(async (client) => {
        if (!client.removeLocalAsset) return false;
        const removed = await client.removeLocalAsset('fonts', idOrDigest);
        await refreshAfterFontChange(client, gen);
        h.pushToast(
          removed ? 'neutral' : 'warn',
          deps.i18n.t(removed ? 'toast.assetRemoved' : 'toast.assetRemoveFailed', {
            id: displayName,
          }),
        );
        return removed;
      });
      return ok === true;
    },
  };
}
