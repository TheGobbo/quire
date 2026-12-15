import { summarizeRegisteredFamilies } from '@/client/fontSummary';
import { formatByteLimit, humanizeError } from '@/client/humanizeError';
import { type FontRegisterResult, type QuireClient, QuireError } from '@/client/types';
import { currentReport, structureSlicePatch } from './helpers';
import type { RuntimeHelpers } from './runtimeHelpers';
import type {
  RegisterFontOutcome,
  SliceSet,
  StoreGet,
  StoreInternals,
  StudioActions,
  StudioDeps,
  StudioRuntime,
  StudioState,
} from './types';
import { outcomeUnknown, retryRead } from './writeRecovery';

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

/** Embedded bytes can change without adding an undo step. */
function markAssetChange(get: StoreGet, rt: StudioRuntime, h: RuntimeHelpers): void {
  const { structure } = get();
  if (!structure?.capabilities.can_typeset) return;
  rt.savedUndoDepth = null;
  h.markUnsaved();
  h.scheduleDraftSnapshot(structure.title, structure.asset_bytes);
}

/** Local asset library: fonts, craft assets, and quarantined fonts, with the refreshes they cause. */
export function createAssetsSlice(
  set: SliceSet,
  get: StoreGet,
  rt: StudioRuntime,
  deps: StudioDeps,
  h: RuntimeHelpers,
  internals: StoreInternals,
): AssetsSliceActions & Pick<StoreInternals, 'handleLibraryChange'> {
  const current = (gen: number) => !rt.disposed && get().projectGen === gen;
  let listingSeq = 0;
  const refreshLibrary = async (client: QuireClient, gen: number, refreshArtwork = false) => {
    const seq = ++listingSeq;
    const latest = () => current(gen) && seq === listingSeq;
    const assets = await retryRead(() => client.listLocalAssets(), latest);
    if (latest()) set((s) => ({
      localAssets: assets,
      assetVersion: s.assetVersion + Number(refreshArtwork),
    }));
  };

  // A library operation can also replace embedded bytes or change the fonts used in print.
  // Only an editable book needs revision recovery. The library exists even on Welcome.
  const writeAsset = async <T>(client: QuireClient, gen: number, write: () => Promise<T>) => {
    try {
      return get().capabilities.can_typeset ? await h.writeBook(client, write) : await write();
    } catch (error) {
      const code = error instanceof QuireError ? error.code : undefined;
      if (current(gen) && (outcomeUnknown(error) || code === 'write_unconfirmed' || code === 'recovery_required')) {
        await refreshLibrary(client, gen).catch(() => undefined);
      }
      throw error;
    }
  };

  const writeFont = async <T extends { project_changed?: boolean }>(
    client: QuireClient,
    gen: number,
    write: () => Promise<T>,
  ) => {
    const result = await writeAsset(client, gen, write);
    if (current(gen) && result.project_changed) markAssetChange(get, rt, h);
    return result;
  };

  const reportUploadProblem = (error: unknown, file: File) => {
    const { t } = deps.i18n;
    const message = error instanceof QuireError && error.code === 'invalid_input'
      ? t('warn.withSourceFile', { file: file.name, message: humanizeError(error, t).message })
      : undefined;
    h.reportProblem(error, null, message);
  };

  const reportRemovalProblem = (error: unknown, id: string) => {
    const code = error instanceof QuireError ? error.code : undefined;
    const message = code === 'stale_preview' ? deps.i18n.t('toast.historyChanged')
      : code === 'io_error' ? deps.i18n.t('toast.assetRemoveFailed', { id }) : undefined;
    h.reportProblem(error, null, message);
  };

  const refreshAfterAssetChange = async (
    client: QuireClient,
    gen: number,
    change: 'fonts' | 'upload' | 'remove' | 'peer',
  ) => {
    if (!current(gen)) return;
    const fonts = change === 'fonts' || change === 'peer';
    if (fonts) {
      if (get().capabilities.can_typeset) await internals.invalidateCompiled(false);
    } else {
      h.invalidateOutput();
      if (change === 'upload') set((s) => ({ assetVersion: s.assetVersion + 1 }));
    }

    // Even a failed read of the library or settings must leave the spread due for refresh.
    let preview = change !== 'remove';
    try {
      // Retire removed rows before refreshing thumbnails. Otherwise a mounted
      // row requests its deleted file while the listing is still in flight.
      await refreshLibrary(client, gen, change === 'remove' || change === 'peer');
      if (!current(gen) || !get().structure) return;
      if (fonts) {
        const updated = await retryRead(
          () => client.inspectStructure(0, get().treeLimit), () => current(gen),
        );
        if (!current(gen)) return;
        const report = currentReport(get().structure, updated);
        if (report) set(structureSlicePatch(deps.browserDraftStore.withShelfTitle(report)));
      }
      if (get().isPdfProject) return;
      const volumeId = get().activeVolumeId;
      const active = () => current(gen) && get().activeVolumeId === volumeId;
      const previous = get().diagnostics;
      const updated = await retryRead(() => client.getVolumeSettings(volumeId), active);
      if (!active() || (get().volumeSettings?.state_version ?? 0) > updated.state_version) return;
      if (previous !== get().diagnostics) return;
      if (updated.compiled_signature_plan == null && previous != null) {
        void internals.invalidateCompiled(false);
        preview = true;
      }
      set({ volumeSettings: h.withQueuedOptimistic(volumeId, updated) });
    } finally {
      const st = get();
      if (preview && current(gen) && st.capabilities.can_typeset) {
        const modal = st.activeModal?.kind;
        if (modal === 'assets' || modal === 'bookOptions' || modal === 'pageDesign') {
          rt.pendingPreviewRefresh = true;
        } else {
          void internals.refreshQuickPreview(st.activeVolumeId, st.selectedNodeId);
        }
      }
    }
  };

  // The initial listing can fail or finish after the dialog opens. A missing snapshot
  // must never turn an overwrite into an unconditional write, even on a later retry.
  const runLibraryWrite = <T>(
    category: keyof StudioState['pendingAssetWrites'],
    opts: { libraryRevision?: string } | undefined,
    write: (client: QuireClient, revision?: string) => Promise<T>,
  ) => h.runAction(async (client) => {
    const revision = opts && 'libraryRevision' in opts
      ? opts.libraryRevision
      : get().localAssets?.library_revision;
    if (client.info.mode === 'local_native' && !revision) {
      throw new QuireError('The local asset library has not been reviewed', 'local_asset_library_changed');
    }
    // The old rows survive an overwrite until its listing arrives, even if the dialog reopens.
    const count = (delta: number) => set(({ pendingAssetWrites }) => ({
      pendingAssetWrites: { ...pendingAssetWrites, [category]: pendingAssetWrites[category] + delta },
    }));
    count(1);
    try {
      return await write(client, revision);
    } finally {
      count(-1);
    }
  });

  const uploadCraftAsset = async (
    client: QuireClient,
    gen: number,
    category: 'initials' | 'ornaments' | 'pages',
    assetId: string,
    file: File,
    overwrite: boolean,
    libraryRevision?: string,
  ) => {
    const bytes = new Uint8Array(await file.arrayBuffer());
    if (gen !== get().projectGen || rt.disposed) return false;
    const result = await writeAsset(client, gen, () =>
      client.registerCraftAsset(category, assetId, file.name, bytes, overwrite, libraryRevision),
    );
    if (gen !== get().projectGen || rt.disposed) return false;
    const { structure } = get();
    // Older hosts cannot distinguish a library overwrite from an embedded artwork change.
    // Save conservatively there.
    if ((result.project_changed ?? overwrite) && structure?.capabilities.can_typeset) {
      markAssetChange(get, rt, h);
      await internals.invalidateCompiled(false);
    }
    return true;
  };

  return {
    handleLibraryChange: (bookChanged) => {
      const { client, projectGen, capabilities, openingProject } = get();
      if (!client || rt.disposed || openingProject) return;
      if (bookChanged && capabilities.can_typeset) {
        markAssetChange(get, rt, h);
        h.pushToast('warn', deps.i18n.t('toast.sharedAssetChanged'));
      }
      // Either a font or a piece of artwork changed. Retire both caches before
      // the response which revealed the update can finish an export.
      void refreshAfterAssetChange(client, projectGen, 'peer').catch((error) => {
        if (current(projectGen)) {
          internals.requireLayoutRead();
          h.reportProblem(error, null);
        }
      });
    },

    refreshAssets: async () => {
      await h.runAction((client) => refreshLibrary(client, get().projectGen));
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
      opts?: { silent?: boolean; libraryRevision?: string },
    ): Promise<RegisterFontOutcome | null> => {
      const prevFamilies = new Set(get().localAssets?.loaded_font_families ?? []);
      const prevFonts = new Set((get().localAssets?.fonts ?? []).map((f) => f.toLowerCase()));
      return runLibraryWrite('fonts', opts, async (client, libraryRevision): Promise<RegisterFontOutcome | null> => {
        const gen = get().projectGen;
        const bytes = new Uint8Array(await file.arrayBuffer());
        if (!current(gen)) return null;
        let result: FontRegisterResult;
        try {
          result = await writeFont(client, gen, () =>
            client.registerUserFont(file.name, bytes, overwrite, libraryRevision),
          );
        } catch (err) {
          if (!overwrite && err instanceof QuireError && err.code === 'asset_exists') {
            return { status: 'conflict', message: err.message };
          }
          reportUploadProblem(err, file);
          return null;
        }
        await refreshAfterAssetChange(client, gen, 'fonts');
        if (!current(gen)) return null;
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
      opts?: { onConflict?: () => void; libraryRevision?: string },
    ): Promise<boolean> => {
      const gen = get().projectGen;
      const ok = await runLibraryWrite(category, opts, async (client, revision) => {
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
          if (!(await uploadCraftAsset(client, gen, category, assetId, file, overwrite, revision))) return false;
        } catch (err) {
          if (!overwrite && err instanceof QuireError && err.code === 'asset_exists' && opts?.onConflict) {
            opts.onConflict();
            return false;
          }
          reportUploadProblem(err, file);
          return false;
        }
        await refreshAfterAssetChange(client, gen, 'upload');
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
      opts?: { onConflicts?: (conflictIds: string[]) => void; libraryRevision?: string },
    ): Promise<string[]> => {
      const uploaded: string[] = [];
      const failed: string[] = [];
      let writeError: QuireError | undefined;
      const conflicts: string[] = [];
      const gen = get().projectGen;
      await runLibraryWrite(category, opts, async (client, revision) => {
        for (const item of items) {
          try {
            const ok = await uploadCraftAsset(client, gen, category, item.assetId, item.file, overwrite, revision);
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
            } else if (
              err instanceof QuireError &&
              (err.code === 'write_unconfirmed' || err.code === 'asset_library_changed' ||
                err.code === 'local_asset_library_changed')
            ) {
              writeError ??= err;
              if (err.code !== 'write_unconfirmed') failed.push(item.file.name);
            } else {
              failed.push(item.file.name);
            }
          }
        }
        if (uploaded.length > 0) await refreshAfterAssetChange(client, gen, 'upload');
        else if (!writeError) await refreshLibrary(client, gen);
        if (uploaded.length > 0) {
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
        } else if (failed.length > 0 && !writeError) {
          h.pushToast(
            'danger',
            deps.i18n.t('toast.assetsBatchFailed', {
              count: failed.length,
              names: failed.slice(0, 3).join(', '),
            }),
          );
        }
        if (writeError) h.reportProblem(writeError, null);
        if (conflicts.length > 0) {
          opts?.onConflicts?.(conflicts);
        }
      });
      return uploaded;
    },

    removeLocalAssets: async (category, assetIds, name, opts): Promise<boolean> => {
      const gen = get().projectGen;
      const ok = await runLibraryWrite(category, opts, async (client, revision) => {
        if (!current(gen) || !assetIds.length) return false;
        let removedAll = true;
        let firstErr: unknown = null;
        if (category === 'fonts') {
          if (!client.removeFonts) return false;
          // A family is one reviewed deletion. Never fall back to per-face writes.
          try {
            const result = await writeFont(client, gen, () =>
              client.removeFonts!(assetIds, revision, opts?.guard?.expectedStateVersion),
            );
            removedAll = result.changed;
            if (removedAll && current(gen)) opts?.guard?.onApplied(result.state_version);
          } catch (error) {
            firstErr = error;
            removedAll = false;
          }
        } else {
          if (!client.removeLocalAsset) return false;
          for (const id of assetIds) {
            if (!current(gen)) return false;
            try {
              if (!(await client.removeLocalAsset(category, id, revision)).changed) removedAll = false;
            } catch (error) {
              removedAll = false;
              firstErr ??= error;
            }
          }
        }
        if (!current(gen)) return false;
        try {
          await refreshAfterAssetChange(client, gen, category === 'fonts' ? 'fonts' : 'remove');
        } catch (error) {
          // A failed follow-up read cannot undo a confirmed removal. Never ask
          // the dialog to repeat the delete when only the unlink remains.
          if (!current(gen)) return false;
          if (firstErr === null) h.reportProblem(error, null);
          else reportRemovalProblem(firstErr, name);
          return removedAll;
        }
        if (!current(gen)) return false;
        if (firstErr !== null) {
          reportRemovalProblem(firstErr, name);
        } else if (!removedAll || !opts?.deferSuccess) {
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
      const ok = await runLibraryWrite('fonts', undefined, async (client, revision) => {
        const { changed: reenabled } = await writeFont(client, gen, () =>
          client.reenableQuarantinedFont(idOrDigest, revision),
        );
        await refreshAfterAssetChange(client, gen, 'fonts');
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

    removeQuarantinedFont: async (
      idOrDigest: string, displayName: string, libraryRevision = get().localAssets?.library_revision,
    ): Promise<boolean> => {
      const gen = get().projectGen;
      const ok = await runLibraryWrite('fonts', { libraryRevision }, async (client, revision) => {
        if (!client.removeLocalAsset) return false;
        const result = await writeFont(client, gen, () =>
          client.removeLocalAsset!('fonts', idOrDigest, revision),
        ).catch((error) => {
          if (current(gen)) reportRemovalProblem(error, displayName);
          return null;
        });
        if (!result || !current(gen)) return false;
        const { changed: removed } = result;
        await refreshAfterAssetChange(client, gen, 'fonts');
        if (!current(gen)) return false;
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
