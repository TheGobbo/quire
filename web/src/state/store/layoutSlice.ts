import type {
  ImpositionPatch,
  TypographyPatch,
  VolumeSettingsView,
} from '@/client/types';
import {
  applyOptimisticImposition,
  applyOptimisticTypography,
  ENGINE_MAX_UNDO_DEPTH,
  impositionStateDiffers,
  isCaliperOnlyPatch,
  mergeImpositionPatch,
  mergeTypographyPatch,
  structureSlicePatch,
  typographyNeedsStructureInspect,
  typographyStateDiffers,
} from './helpers';
import type { RuntimeHelpers } from './runtimeHelpers';
import type {
  PendingImposition,
  PendingTypography,
  StoreGet,
  StoreInternals,
  StoreSet,
  StudioActions,
  StudioDeps,
  StudioRuntime,
} from './types';

export type LayoutSliceActions = Pick<
  StudioActions,
  'updateTypography' | 'updateImposition' | 'nudgeTrailingPages'
>;

export function createLayoutSlice(
  set: StoreSet,
  get: StoreGet,
  rt: StudioRuntime,
  deps: StudioDeps,
  h: RuntimeHelpers,
  internals: StoreInternals,
): {
  actions: LayoutSliceActions;
  rollbackVolumeSettings: StoreInternals['rollbackVolumeSettings'];
} {
  const rollbackVolumeSettings = async (
    volId: number,
    snapshot: VolumeSettingsView | null,
    gen: number,
  ) => {
    const client = get().client;
    let truth: VolumeSettingsView | null = null;
    if (client) {
      try {
        truth = await client.getVolumeSettings(volId);
      } catch {
        truth = null;
      }
    }
    if (get().projectGen !== gen || get().activeVolumeId !== volId) return;
    const base = truth ?? snapshot;
    if (!base) return;
    set({ volumeSettings: h.withQueuedOptimistic(volId, base) });
  };

  const actions: LayoutSliceActions = {
    updateTypography: async (patch: TypographyPatch, autoPreview = true) => {
      const targetVolId = get().activeVolumeId;
      const shownBefore = get().volumeSettings;
      const queued = rt.typoPendingByVol.get(targetVolId);
      rt.typoPendingByVol.set(targetVolId, {
        patch: queued ? mergeTypographyPatch(queued.patch, patch) : patch,
        autoPreview: (queued?.autoPreview ?? false) || autoPreview,
        snapshot: queued
          ? queued.snapshot
          : shownBefore?.volume_id === targetVolId
            ? shownBefore
            : null,
      });

      // 1. Immediate optimistic UI update so rapid toggles & steppers never lag or snap back.
      if (shownBefore && shownBefore.volume_id === targetVolId) {
        set({ volumeSettings: applyOptimisticTypography(shownBefore, patch) });
      }

      // 2. Single-flight engine queue: whoever is already flushing picks this patch up.
      if (rt.typoInFlight) {
        return new Promise<void>((resolve) => {
          rt.typoWaiters.push(resolve);
        });
      }

      rt.typoInFlight = true;
      const startGen = get().projectGen;
      const confirmed = new Map<number, VolumeSettingsView>();
      try {
        while (rt.typoPendingByVol.size > 0) {
          if (get().projectGen !== startGen) {
            rt.typoPendingByVol.clear();
            break;
          }
          const [volId, entry] = rt.typoPendingByVol.entries().next().value as [
            number,
            PendingTypography,
          ];
          rt.typoPendingByVol.delete(volId);

          const ok = await h.runAction(async (client) => {
            const updated = await client.setTypography(volId, entry.patch);
            if (get().projectGen !== startGen) return true;
            const prior = confirmed.get(volId) ?? entry.snapshot;
            confirmed.set(volId, updated);

            if (get().activeVolumeId === volId) {
              set({ volumeSettings: h.withQueuedOptimistic(volId, updated) });
            }
            // The engine pushes no undo step for a no-op patch, so neither do we.
            if (prior && !typographyStateDiffers(prior, updated)) return true;

            const curStruct = get().structure;
            const needsInspect =
              !prior ||
              typographyNeedsStructureInspect(entry.patch) ||
              (curStruct?.undo_depth ?? 0) === 0;
            if (needsInspect) {
              const report = await client.inspectStructure(0, get().treeLimit);
              if (get().projectGen !== startGen) return true;
              set(structureSlicePatch(report));
              h.scheduleDraftSnapshot(report.title, report.asset_bytes);
            } else if (curStruct) {
              set({
                structure: {
                  ...curStruct,
                  undo_depth: Math.min(ENGINE_MAX_UNDO_DEPTH, curStruct.undo_depth + 1),
                  redo_depth: 0,
                },
              });
              h.scheduleDraftSnapshot(curStruct.title, curStruct.asset_bytes);
            }
            h.markUnsaved();

            // Compiled output and the preview on screen belong to the active volume only.
            if (get().activeVolumeId !== volId) return true;
            set({
              compileState: 'idle',
              diagnostics: null,
              compiledPdfBytes: null,
              imposedOutput: null,
            });

            const state = get();
            if (state.bookOptionsOpen || state.pageDesignTarget !== null) {
              // Keep the background canvas calm while editing inside Book Options / Page Design; flush once on close.
              rt.pendingPreviewRefresh = true;
            } else if (entry.autoPreview && !rt.typoPendingByVol.has(volId)) {
              internals.scheduleQuickPreview(volId, state.selectedNodeId, 140);
            }
            return true;
          });
          if (ok === null) {
            await rollbackVolumeSettings(volId, entry.snapshot, startGen);
          }
        }
      } finally {
        rt.typoInFlight = false;
        const waiters = rt.typoWaiters.splice(0);
        for (const w of waiters) w();
      }
    },

    updateImposition: async (patch: ImpositionPatch) => {
      const targetVolId = get().activeVolumeId;
      const shownBefore = get().volumeSettings;
      const queued = rt.impPendingByVol.get(targetVolId);
      rt.impPendingByVol.set(targetVolId, {
        patch: queued ? mergeImpositionPatch(queued.patch, patch) : patch,
        snapshot: queued
          ? queued.snapshot
          : shownBefore?.volume_id === targetVolId
            ? shownBefore
            : null,
      });

      // 1. Immediate optimistic UI state so switches & steppers feel instant.
      if (shownBefore && shownBefore.volume_id === targetVolId) {
        set({ volumeSettings: applyOptimisticImposition(shownBefore, patch) });
      }

      // 2. Single-flight engine queue.
      if (rt.impInFlight) {
        return new Promise<void>((resolve) => {
          rt.impWaiters.push(resolve);
        });
      }

      rt.impInFlight = true;
      const startGen = get().projectGen;
      const confirmed = new Map<number, VolumeSettingsView>();
      try {
        while (rt.impPendingByVol.size > 0) {
          if (get().projectGen !== startGen) {
            rt.impPendingByVol.clear();
            break;
          }
          const [volId, entry] = rt.impPendingByVol.entries().next().value as [
            number,
            PendingImposition,
          ];
          rt.impPendingByVol.delete(volId);
          const nextPatch = entry.patch;

          const ok = await h.runAction(async (client) => {
            const updated = await client.setImposition(volId, nextPatch);
            if (get().projectGen !== startGen) return true;
            const prior = confirmed.get(volId) ?? entry.snapshot;
            confirmed.set(volId, updated);

            if (get().activeVolumeId === volId) {
              set({ volumeSettings: h.withQueuedOptimistic(volId, updated) });
            }
            if (prior && !impositionStateDiffers(prior, updated)) return true;

            const report = await client.inspectStructure(0, get().treeLimit);
            if (get().projectGen !== startGen) return true;
            set(structureSlicePatch(report));
            h.markUnsaved();
            h.scheduleDraftSnapshot(report.title, report.asset_bytes);

            if (get().activeVolumeId !== volId) return true;
            const state = get();
            const modalDeferred = state.imposeOptionsOpen || state.signaturesDialogOpen;

            if (nextPatch.page_direction !== undefined && state.capabilities.can_preview_chapter) {
              if (modalDeferred) {
                rt.pendingPreviewRefresh = true;
                await internals.invalidateCompiled(false, volId, state.selectedNodeId);
              } else {
                await internals.invalidateCompiled(true, volId, state.selectedNodeId);
              }
              return true;
            }

            // Keep diagnostics signature_plan synced so the Signatures Map, preview and Status Bar
            // update live without a background re-impose. The engine replans the compiled book
            // from its real page count; the word-count estimate is never a stand-in for it.
            // Its warnings come along so page-range / custom-signature warnings never go stale.
            const compiledPlan = updated.compiled_signature_plan;
            if (compiledPlan) {
              const compiledSpine = updated.compiled_spine_mm;
              const compiledWarnings = updated.compiled_warnings;
              const compiledStructuredWarnings = updated.compiled_structured_warnings;
              set((s) => ({
                diagnostics: s.diagnostics
                  ? {
                      ...s.diagnostics,
                      signature_plan: compiledPlan,
                      estimated_spine_mm: compiledSpine ?? s.diagnostics.estimated_spine_mm,
                      warnings: compiledWarnings ?? s.diagnostics.warnings,
                      structured_warnings:
                        compiledStructuredWarnings ?? s.diagnostics.structured_warnings,
                    }
                  : s.diagnostics,
              }));
            }

            // Paper caliper only moves the spine estimate; the imposed sheets stay valid.
            if (isCaliperOnlyPatch(nextPatch)) return true;

            // Re-impose only sheets that exist; before the first explicit impose the Sheets view
            // keeps showing its "Impose onto printer sheets" card.
            if (get().imposedOutput === null) {
              set({ imposedOutput: null });
              return true;
            }

            if (modalDeferred) {
              // Keep the background sheet calm while tweaking options in Impose Options or Signatures Map; re-impose once on close.
              rt.pendingReimpose = true;
              return true;
            }

            if (!rt.impPendingByVol.has(volId)) {
              internals.scheduleAutoImpose(volId, updated.paper_caliper_mm, 160);
            }
            return true;
          });
          if (ok === null) {
            await rollbackVolumeSettings(volId, entry.snapshot, startGen);
          }
        }
      } finally {
        rt.impInFlight = false;
        const waiters = rt.impWaiters.splice(0);
        for (const w of waiters) w();
      }
    },

    nudgeTrailingPages: async (opts: {
      maxLeadingDeltaPt: number;
      maxTrackingEm: number;
      dryRun: boolean;
    }) => {
      await h.waitForPendingPatches();
      const gen = get().projectGen;
      const volId = get().activeVolumeId;
      return h.runAction(
        async (client) => {
          const report = await client.nudgeTrailingPages({ volumeId: volId, ...opts });
          if (gen !== get().projectGen) return report;
          if (opts.dryRun) {
            set({
              dryRunSummary: `nudge dry-run: pages ${report.before_pages} -> ${report.after_pages}, short ends ${report.before_short_trailing} -> ${report.after_short_trailing}`,
            });
          } else {
            set({ dryRunSummary: null });
            const compiled = await client.compileBook(volId);
            const settings = await client.getVolumeSettings(volId);
            const struct = await client.inspectStructure(0, get().treeLimit);
            if (gen !== get().projectGen) return report;
            set(structureSlicePatch(struct));
            h.markUnsaved();
            h.scheduleDraftSnapshot(struct.title, struct.asset_bytes);
            if (get().activeVolumeId === volId) {
              set({
                diagnostics: compiled.diagnostics,
                compiledPdfBytes: compiled.pdfBytes,
                imposedOutput: null,
                compileState: 'ready',
                volumeSettings: settings,
              });
            }
            h.pushToast(
              'ok',
              deps.i18n.t('toast.nudgeResult', {
                before: report.before_short_trailing,
                after: report.after_short_trailing,
              }),
            );
          }
          return report;
        },
        opts.dryRun ? deps.i18n.t('busy.nudgePreview') : deps.i18n.t('busy.nudge'),
        'structural',
      );
    },
  };

  return { actions, rollbackVolumeSettings };
}
