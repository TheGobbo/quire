import {
  countReportWarnings,
  formatStructuredWarning,
  isInformationalWarning,
} from '@/client/humanizeError';
import type {
  ExportManuscriptInput,
  ExportPresetArgs,
  ManuscriptExportReport,
  PresetApplied,
  PresetExported,
} from '@/client/types';
import { slugFile } from './helpers';
import type { RuntimeHelpers } from './runtimeHelpers';
import type {
  SliceSet,
  StoreGet,
  StoreInternals,
  StudioActions,
  StudioDeps,
  StudioRuntime,
} from './types';

export type ExportSliceActions = Pick<
  StudioActions,
  | 'exportArchive'
  | 'exportManuscript'
  | 'exportPreset'
  | 'applyPreset'
>;

/** Downloads cut from the open book (archive, manuscript, preset) and applying a preset to it. */
export function createExportSlice(
  set: SliceSet,
  get: StoreGet,
  rt: StudioRuntime,
  deps: StudioDeps,
  h: RuntimeHelpers,
  internals: StoreInternals,
): ExportSliceActions {
  return {
    exportArchive: async () => {
      const gen = get().projectGen;
      const pending = h.pendingBookWrites();
      if (pending) await pending;
      // Save what the user sees: queued settings patches reach the engine before the archive is cut.
      await h.waitForPendingPatches();
      if (get().projectGen !== gen) return false;
      const revAtStart = rt.editRevision;
      const depthAtStart = get().structure?.undo_depth ?? 0;
      const downloaded = await h.runAction(
        async (client) => {
          const exported = await client.exportProjectArchiveWithReport();
          if (get().projectGen !== gen || rt.disposed) return false;
          const fname = slugFile(get().structure?.title ?? 'project', 'project.quire');
          deps.triggerDownload(exported.bytes, fname, 'application/octet-stream');
          // A .quire download does not replace the browser's working copy.
          if (!h.browserAutosaves()) {
            rt.savedShelfId = null;
            h.markSaved(revAtStart, depthAtStart);
          }
          const notes = exported.structured_warnings
            .filter((w) => !isInformationalWarning(w))
            .map((w) => formatStructuredWarning(w, deps.i18n));
          if (notes.length > 0) {
            h.pushToast(
              'warn',
              deps.i18n.t('toast.exportedArchiveWithWarning', {
                filename: fname,
                note: notes.join(' '),
              }),
            );
          } else {
            h.pushToast('ok', deps.i18n.t('toast.exportedArchive', { filename: fname }));
          }
          return true;
        },
        deps.i18n.t('busy.exportArchive'),
        'structural',
      );
      return downloaded === true;
    },

    exportManuscript: async (args: ExportManuscriptInput): Promise<ManuscriptExportReport | null> => {
      const genAtStart = get().projectGen;
      await h.waitForPendingPatches();
      if (get().projectGen !== genAtStart) return null;
      let exportedReport: ManuscriptExportReport | null = null;
      await h.runAction(
        async (client) => {
          const exported = await client.exportManuscript(args);
          if (get().projectGen !== genAtStart) return;
          const state = get();
          const targetVolId = args.volume_id ?? state.activeVolumeId ?? 1;
          const vol = state.structure?.volumes.find((v) => v.volume_id === targetVolId);
          const isVolScoped = args.scope === 'volume' || args.format === 'typst_bundle';
          const baseTitle = isVolScoped
            ? vol?.subtitle?.trim()
              ? `${vol.title}-${vol.subtitle}`
              : (vol?.title ?? state.structure?.title ?? 'book')
            : (state.structure?.title ?? 'book');
          const suffix =
            args.format === 'typst_bundle'
              ? 'typst.zip'
              : args.format === 'markdown' && exported.filename_ext === 'zip'
                ? 'markdown.zip'
                : `manuscript.${exported.filename_ext}`;
          const fname = exported.filename ?? slugFile(baseTitle, suffix);
          deps.triggerDownload(exported.bytes, fname, exported.mime_type);
          const { bytes, filename: _filename, ...rest } = exported;
          void _filename;
          const report: ManuscriptExportReport = { ...rest, bytes: bytes.byteLength };
          exportedReport = report;
          const noteCount = countReportWarnings(report);
          if (noteCount > 0) {
            h.pushToast(
              'warn',
              deps.i18n.tp('toast.exportedManuscriptWithNotes', noteCount, {
                filename: fname,
                count: deps.i18n.formatNumber?.(noteCount, 0) ?? String(noteCount),
              }),
            );
          } else {
            h.pushToast('ok', deps.i18n.t('toast.exportedManuscript', { filename: fname }));
          }
        },
        deps.i18n.t('busy.exportManuscript'),
        'structural',
      );
      return exportedReport;
    },

    exportPreset: async (args?: Partial<ExportPresetArgs>): Promise<PresetExported | null> => {
      const genAtStart = get().projectGen;
      await h.waitForPendingPatches();
      if (get().projectGen !== genAtStart || !get().structure) return null;
      let exported: PresetExported | null = null;
      await h.runAction(
        async (client) => {
          const res = await client.exportPreset(args);
          if (get().projectGen !== genAtStart) return;
          const bytes = new TextEncoder().encode(res.preset_json);
          const fname = slugFile(
            res.name || get().structure?.title || 'craft-preset',
            'quire-preset.json',
          ).replace(/-quire-preset\.json$/, '.quire-preset.json');
          deps.triggerDownload(bytes, fname, 'application/json');
          exported = res;
          h.pushToast('ok', deps.i18n.t('toast.exportedPreset', { filename: fname }));
        },
        deps.i18n.t('busy.exportPreset'),
        'structural',
      );
      return exported;
    },

    applyPreset: async (
      presetJson: string,
      opts?: { volumeId?: number | null; applyDirection?: boolean },
    ): Promise<PresetApplied | null> => {
      const genAtStart = get().projectGen;
      await h.waitForPendingPatches();
      if (get().projectGen !== genAtStart || !get().structure) return null;
      let applied: PresetApplied | null = null;
      await h.whileBooksChange(() =>
        h.runAction(
          async (client) => {
            const res = await client.applyPreset(presetJson, opts);
            if (get().projectGen !== genAtStart) return;
            if (res.volumes_updated.length > 0) {
              const refreshed = await internals.refreshStructureAndSettings(
                opts?.volumeId ?? undefined,
              );
              if (!refreshed || get().projectGen !== genAtStart) return;
              h.scheduleDraftSnapshot(refreshed.report.title, refreshed.report.asset_bytes);
              if (get().capabilities.can_typeset) {
                await internals.invalidateCompiled(true);
              } else {
                rt.compiledByVol.clear();
                const out = await client.compileBook(refreshed.volumeId);
                if (
                  get().projectGen !== genAtStart ||
                  get().activeVolumeId !== refreshed.volumeId
                ) {
                  return;
                }
                set({
                  diagnostics: out.diagnostics,
                  compiledPdfBytes: out.pdfBytes,
                  imposedOutput: null,
                  reimposeOwed: false,
                  compileState: 'ready',
                });
              }
            }
            applied = res;
            const noteCount = countReportWarnings(res);
            if (noteCount > 0) {
              h.pushToast(
                'warn',
                deps.i18n.tp('toast.appliedPresetWithNotes', noteCount, {
                  name: res.preset_name,
                  count: deps.i18n.formatNumber?.(noteCount, 0) ?? String(noteCount),
                }),
              );
            } else {
              h.pushToast('ok', deps.i18n.t('toast.appliedPreset', { name: res.preset_name }));
            }
          },
          deps.i18n.t('busy.applyPreset'),
          'structural',
        ),
      );
      return applied;
    },
  };
}
