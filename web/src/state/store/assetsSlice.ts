import { summarizeRegisteredFamilies } from '@/client/fontSummary';
import { formatByteLimit, humanizeError } from '@/client/humanizeError';
import { type FontRegisterResult, type QuireClient, QuireError } from '@/client/types';
import { currentReport, MAX_PROBLEMS, structureSlicePatch } from './helpers';
import { readLocalFile, type RuntimeHelpers } from './runtimeHelpers';
import type {
  RegisterFontOutcome,
  FontUploadItem,
  SliceSet,
  StoreGet,
  StoreInternals,
  StudioActions,
  StudioDeps,
  StudioRuntime,
  StudioState,
} from './types';
import { outcomeUnknown, retryRead, unconfirmedWrite } from './writeRecovery';

export type AssetsSliceActions = Pick<
  StudioActions,
  | 'refreshAssets'
  | 'normalizeFontFilename'
  | 'registerUserFont'
  | 'registerUserFontsBatch'
  | 'registerCraftAsset'
  | 'registerCraftAssetsBatch'
  | 'removeLocalAssets'
  | 'reenableQuarantinedFont'
  | 'removeQuarantinedFont'
>;

/** Embedded bytes can change without adding an undo step. */
function markAssetChange(get: StoreGet, rt: StudioRuntime, h: RuntimeHelpers): void {
  const { structure, projectGen } = get();
  if (!structure?.capabilities.can_typeset) return;
  rt.savedUndoDepth = null;
  h.markUnsaved();
  if (h.browserAutosaves()) {
    h.scheduleDraftSnapshot(structure.title, structure.asset_bytes);
  } else {
    // Live asset_bytes changed on the engine before refreshAfterAssetChange inspects structure.
    // Suppress Local Native recovery until that inspection publishes the updated footprint.
    h.markStructureUnknown(projectGen);
  }
}

// Reserve space for a long filename and its explanation without retaining arbitrarily large engine traces.
const MAX_UPLOAD_DETAIL_CHARS = 512;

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
  const refreshLibrary = async (client: QuireClient, gen: number) => {
    const seq = ++listingSeq;
    const latest = () => current(gen) && seq === listingSeq;
    const assets = await retryRead(() => client.listLocalAssets(), latest);
    if (latest()) set({ localAssets: assets });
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
    const notice = error instanceof QuireError && (error.code === 'invalid_input' || error.code === 'file_read_failed')
      ? {
          message: t('warn.withSourceFile', { file: file.name, message: humanizeError(error, t).message }),
          summary: { label: t('toast.uploadFailed'), subject: file.name },
        }
      : undefined;
    h.reportProblem(error, null, notice);
  };

  const batchReport = () => {
    const { t } = deps.i18n;
    const details: string[] = [];
    let failed = 0;
    let writeError: { error: QuireError; file: string } | undefined;
    // A stale or unconfirmed write consumes the reviewed destination.
    const reject = (file: File, error: unknown): boolean => {
      const err = outcomeUnknown(error) ? unconfirmedWrite(error) : error;
      if (err instanceof QuireError && (
        err.code === 'write_unconfirmed' || err.code === 'recovery_required' ||
        err.code === 'asset_library_changed' || err.code === 'local_asset_library_changed' ||
        err.code === 'font_library_changed'
      )) {
        if (!writeError || err.code === 'recovery_required' ||
            (err.code === 'write_unconfirmed' && writeError.error.code !== 'recovery_required')) {
          writeError = { error: err, file: file.name };
        }
        return true;
      }
      failed++;
      if (details.length >= MAX_PROBLEMS) return false;
      const reason = humanizeError(err, t);
      const line = t('warn.withSourceFile', {
        file: file.name,
        message: reason.localized ? [reason.message, reason.raw].join('\n') : reason.raw,
      });
      details.push(line.length <= MAX_UPLOAD_DETAIL_CHARS ? line
        : line.slice(0, MAX_UPLOAD_DETAIL_CHARS).replace(/[\uD800-\uDBFF]$/, '') + '…');
      return false;
    };
    const finish = (saved: number, summary: () => string) => {
      if (failed > details.length) details.push(t('replaceSource.moreOmitted', { count: failed - details.length }));
      if (writeError) {
        const { error, file } = writeError;
        const message = t('warn.withSourceFile', { file, message: humanizeError(error, t).message });
        const raw = [error.message, ...details].join('\n');
        h.reportProblem(new QuireError(raw, error.code, error.detail), null, message);
      } else if (failed > 0) {
        const message = saved > 0 ? t('toast.assetsBatchPartial', { saved, failed })
          : t('toast.assetsBatchFailed', { count: failed });
        h.reportProblem(details.join('\n'), null, message, saved > 0 ? 'warn' : 'danger');
      } else if (saved > 0) {
        h.pushToast('ok', summary());
      }
    };
    return { reject, finish, get hasWriteError() { return writeError !== undefined; } };
  };

  const fontSummary = (
    previous: Set<string>, families: string[], names: string[], fallback: string, replaced: number,
  ) => replaced > 0 && replaced < names.length
    ? deps.i18n.t('toast.fontsMixed', { added: names.length - replaced, replaced })
    : names.length <= 1
    ? deps.i18n.t(replaced ? 'toast.fontReplaced' : 'toast.fontAdded', { name: names[0] ?? fallback })
    : deps.i18n.tp(replaced ? 'toast.fontsReplaced' : 'toast.fontsAdded', names.length, {
        count: names.length,
        families: summarizeRegisteredFamilies(previous, families, names, fallback),
      });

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
    pageIds?: readonly string[],
    refreshStructure = false,
  ) => {
    if (!current(gen)) return;
    const fonts = change === 'fonts' || change === 'peer';
    // Retire a replaced image's measurements before the new preview bytes can arrive.
    const replacing = change === 'upload' || (change === 'peer' && pageIds !== undefined);
    if (replacing || pageIds?.length) set(({ assetVersion, volumeSettings }) => {
      const next = { assetVersion: assetVersion + Number(replacing) };
      if (!volumeSettings || !pageIds?.length) return next;
      const changed = new Set(pageIds);
      const viewports = { ...volumeSettings.unprinted_page_svg_viewports };
      for (const id of changed) delete viewports[id];
      return {
        ...next,
        volumeSettings: {
          ...volumeSettings,
          artwork_diagnostics: volumeSettings.artwork_diagnostics?.filter((d) => !changed.has(d.asset_id)),
          unprinted_page_svg_viewports: viewports,
        },
      };
    });
    if (fonts) {
      if (get().capabilities.can_typeset) await internals.invalidateCompiled(false);
    } else {
      h.invalidateOutput();
    }

    // Even a failed read of the library or settings must leave the spread due for refresh.
    let preview = change !== 'remove';
    const wantsStructure = fonts || refreshStructure;
    let structureRefreshed = false;
    try {
      // Retire removed rows before refreshing thumbnails. Otherwise a mounted
      // row requests its deleted file while the listing is still in flight.
      await refreshLibrary(client, gen);
      if (!current(gen)) return;
      if (change === 'remove' || (change === 'peer' && !replacing)) set((s) => ({ assetVersion: s.assetVersion + 1 }));
      if (!get().structure) return;
      if (wantsStructure) {
        let readEpoch = h.beginStructureRead();
        const updated = await retryRead(
          () => {
            readEpoch = h.beginStructureRead();
            return client.inspectStructure(0, get().treeLimit);
          },
          () => current(gen),
        );
        if (!current(gen)) return;
        const report = currentReport(get().structure, updated);
        if (report) {
          const published = deps.browserDraftStore.withShelfTitle(report);
          set(structureSlicePatch(published));
          h.noteStructureFresh(gen, published, { readEpoch, rescheduleIfDirty: true });
          structureRefreshed = true;
        }
      }
      if (get().isPdfProject) return;
      const volumeId = get().activeVolumeId;
      const active = () => current(gen) && get().activeVolumeId === volumeId;
      const { diagnostics: previous, assetVersion } = get();
      const updated = await retryRead(() => client.getVolumeSettings(volumeId), active);
      if (!active() || (get().volumeSettings?.state_version ?? 0) > updated.state_version) return;
      if (previous !== get().diagnostics || assetVersion !== get().assetVersion) return;
      if (updated.compiled_signature_plan == null && previous != null) {
        void internals.invalidateCompiled(false);
        preview = true;
      }
      set({ volumeSettings: h.withQueuedOptimistic(volumeId, updated) });
    } catch (error) {
      if (wantsStructure && !structureRefreshed) h.markStructureUnknown(gen);
      if (pageIds?.length && current(gen)) internals.requireLayoutRead();
      throw error;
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
  ): Promise<'changed' | 'unchanged' | null> => {
    const bytes = await readLocalFile(file);
    if (gen !== get().projectGen || rt.disposed) return null;
    const result = await writeAsset(client, gen, () =>
      client.registerCraftAsset(category, assetId, file.name, bytes, overwrite, libraryRevision),
    );
    if (gen !== get().projectGen || rt.disposed) return null;
    const { structure } = get();
    // Older hosts cannot distinguish a library overwrite from an embedded artwork change.
    // Save conservatively there.
    const changed = Boolean((result.project_changed ?? overwrite) && structure?.capabilities.can_typeset);
    if (changed) {
      markAssetChange(get, rt, h);
      await internals.invalidateCompiled(false);
    }
    return changed ? 'changed' : 'unchanged';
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
      const pages = bookChanged ? get().localAssets?.pages ?? [] : undefined;
      void refreshAfterAssetChange(client, projectGen, 'peer', pages).catch((error) => {
        if (current(projectGen)) {
          internals.requireLayoutRead();
          h.reportProblem(error, null);
        }
      });
    },

    refreshAssets: async () => {
      await h.runAction((client) => refreshLibrary(client, get().projectGen));
    },

    normalizeFontFilename: async (file) => {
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
      const prevFonts = new Set(get().localAssets?.fonts ?? []);
      return runLibraryWrite('fonts', opts, async (client, libraryRevision): Promise<RegisterFontOutcome | null> => {
        const gen = get().projectGen;
        let result: FontRegisterResult;
        try {
          const bytes = await readLocalFile(file);
          if (!current(gen)) return null;
          result = await writeFont(client, gen, () =>
            client.registerUserFont(file.name, bytes, overwrite, libraryRevision),
          );
        } catch (err) {
          if (!current(gen)) return null;
          if (!overwrite && err instanceof QuireError && err.code === 'asset_exists') {
            return { status: 'conflict', message: err.message };
          }
          if (opts?.silent) return { status: 'rejected', error: err };
          reportUploadProblem(err, file);
          return null;
        }
        await refreshAfterAssetChange(client, gen, 'fonts');
        if (!current(gen)) return null;
        if (!opts?.silent) {
          const names = result.filenames;
          const replaced = result.replacedCount ?? names.filter((name) => prevFonts.has(name)).length;
          h.pushToast('ok', fontSummary(prevFamilies, result.families, names, file.name, replaced));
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

    registerUserFontsBatch: async (items, opts) => {
      const gen = get().projectGen;
      const previous = new Set(get().localAssets?.loaded_font_families ?? []);
      const names: string[] = [];
      const conflicts: FontUploadItem[] = [];
      const reserved = new Set<string>();
      const report = batchReport();
      let replaced = 0;
      let families: string[] = [];
      for (const item of items) {
        if (opts?.current && !opts.current()) break;
        const { file, key, existing } = item;
        // Either the reviewed file or its upload name can have another spelling.
        if (existing === null || (key && reserved.has(key)) || (existing && reserved.has(existing))) {
          report.reject(file, deps.i18n.t('assets.duplicateFont'));
          continue;
        }
        const outcome = await get().registerUserFont(file, !!existing, { ...opts, silent: true });
        if (!current(gen) || !outcome) return null;
        if (outcome.status === 'conflict') conflicts.push(item);
        else if (outcome.status === 'rejected') {
          // Only a definite rejection leaves this name available. A lost
          // reply can hide a committed write under the old approval.
          if (!report.reject(file, outcome.error)) continue;
        } else {
          replaced += outcome.result.replacedCount ?? Number(!!existing);
          names.push(...outcome.result.filenames);
          families = outcome.result.families;
        }
        if (key) reserved.add(key);
        if (existing) reserved.add(existing);
      }
      report.finish(names.length, () => fontSummary(previous, families, names, names.slice(0, 2).join(', '), replaced));
      return conflicts;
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
        let outcome: 'changed' | 'unchanged' | null;
        try {
          outcome = await uploadCraftAsset(client, gen, category, assetId, file, overwrite, revision);
          if (!outcome) return false;
        } catch (err) {
          if (!current(gen)) return false;
          if (!overwrite && err instanceof QuireError && err.code === 'asset_exists' && opts?.onConflict) {
            opts.onConflict();
            return false;
          }
          reportUploadProblem(err, file);
          return false;
        }
        await refreshAfterAssetChange(
          client,
          gen,
          'upload',
          category === 'pages' ? [assetId] : undefined,
          outcome === 'changed',
        );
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

    registerCraftAssetsBatch: async (category, items, overwrite = true, opts) => {
      const uploaded: string[] = [];
      const report = batchReport();
      const conflicts: string[] = [];
      const gen = get().projectGen;
      await runLibraryWrite(category, opts, async (client, revision) => {
        let projectChanged = false;
        for (const item of items) {
          if (opts?.current && !opts.current()) break;
          const replace = typeof overwrite === 'boolean' ? overwrite : overwrite.has(item.assetId);
          try {
            const outcome = await uploadCraftAsset(client, gen, category, item.assetId, item.file, replace, revision);
            if (!outcome) return;
            if (outcome === 'changed') projectChanged = true;
            uploaded.push(item.assetId);
          } catch (err) {
            if (!current(gen)) return;
            if (
              !replace &&
              err instanceof QuireError &&
              err.code === 'asset_exists' &&
              opts?.onConflicts
            ) {
              conflicts.push(item.assetId);
            } else {
              report.reject(item.file, err);
            }
          }
        }
        if (uploaded.length > 0) {
          await refreshAfterAssetChange(
            client,
            gen,
            'upload',
            category === 'pages' ? uploaded : undefined,
            projectChanged,
          );
        } else if (!report.hasWriteError) await refreshLibrary(client, gen);
        if (!current(gen)) return;
        report.finish(uploaded.length, () => deps.i18n.t(
          (typeof overwrite === 'boolean' ? overwrite : overwrite.size) ? 'toast.assetsBatchUpdated' : 'toast.assetsBatchRegistered',
          { count: uploaded.length, category: deps.i18n.t(`assets.category.${category}`) },
        ));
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
        const removedPages: string[] = [];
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
              else if (category === 'pages') removedPages.push(id);
            } catch (error) {
              removedAll = false;
              firstErr ??= error;
            }
          }
        }
        if (!current(gen)) return false;
        try {
          await refreshAfterAssetChange(client, gen, category === 'fonts' ? 'fonts' : 'remove', removedPages);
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
