import type {
  ImpositionPatch,
  TypographyPatch,
  VolumeSettingsView,
} from '@/client/types';
import {
  applyOptimisticImposition,
  applyOptimisticTypography,
  cacheCompiledVolume,
  impositionStateDiffers,
  isCaliperOnlyPatch,
  maxUndoDepthOf,
  mergeImpositionPatch,
  mergeTypographyPatch,
  structureSlicePatch,
  typographyNeedsStructureInspect,
  typographyStateDiffers,
} from './helpers';
import type { RuntimeHelpers } from './runtimeHelpers';
import type {
  PendingTypography,
  SliceSet,
  StoreGet,
  StoreInternals,
  StudioActions,
  StudioDeps,
  StudioRuntime,
} from './types';

/**
 * True when `patch` sets a custom `accent_color` that is neither a clear (`null`/blank) nor a
 * canonical 6-digit hex color. Such patches stay out of coalesced batches so a core rejection
 * never rolls back a queued sibling typography patch alongside it.
 */
function hasUnverifiedAccentColor(patch: TypographyPatch): boolean {
  if (patch.accent_color === undefined || patch.accent_color === null) return false;
  const trimmed = patch.accent_color.trim();
  if (trimmed === '') return false;
  return !/^#[0-9a-fA-F]{6}$/.test(trimmed);
}

function canCoalesceTypographyPatch(base: TypographyPatch, incoming: TypographyPatch): boolean {
  return !hasUnverifiedAccentColor(base) && !hasUnverifiedAccentColor(incoming);
}

export type LayoutSliceActions = Pick<
  StudioActions,
  'updateTypography' | 'stageImposition' | 'updateImposition' | 'nudgeTrailingPages'
>;

export function createLayoutSlice(
  set: SliceSet,
  get: StoreGet,
  rt: StudioRuntime,
  deps: StudioDeps,
  h: RuntimeHelpers,
  internals: StoreInternals,
): {
  actions: LayoutSliceActions;
  flushImposition: StoreInternals['flushImposition'];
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

  // Geometry previews take the complete spec. Keep continuous edits in the ordinary per-volume
  // queue until leaving Options or a command needs committed settings, without a promise per step.
  const enqueueImposition = (patch: ImpositionPatch, resolveResult?: (ok: boolean) => void) => {
    const callGen = get().projectGen;
    const targetVolId = get().activeVolumeId;
    const shownBefore = get().volumeSettings;
    const queue = rt.impPendingByVol.get(targetVolId) ?? [];
    const last = queue.at(-1);
    // A separately validated change (e.g. a sheet too small for its margin) must never
    // roll back the valid marks or offsets the user adjusted before it.
    const delivery = resolveResult ? 'immediate' : 'staged';
    if (last && last.gen === callGen && last.delivery === delivery) {
      last.patch = mergeImpositionPatch(last.patch, patch);
      if (resolveResult) last.resolvers.push(resolveResult);
    } else {
      queue.push({
        gen: callGen,
        delivery,
        patch,
        snapshot: shownBefore?.volume_id === targetVolId ? shownBefore : null,
        resolvers: resolveResult ? [resolveResult] : [],
      });
    }
    rt.impPendingByVol.set(targetVolId, queue);

    if (shownBefore && shownBefore.volume_id === targetVolId) {
      set({ volumeSettings: applyOptimisticImposition(shownBefore, patch) });
    }
  };

  const flushImposition = async () => {
    if (!rt.impPendingByVol.size) return;
    for (const queue of rt.impPendingByVol.values()) {
      for (const entry of queue) {
        if (entry.delivery === 'staged') entry.delivery = 'released';
      }
    }
    if (rt.impInFlight) return;
    rt.impInFlight = true;
    set({ impositionPending: true });
    let lastConfirmedGen = get().projectGen;
    const confirmed = new Map<number, VolumeSettingsView>();
    try {
      for (;;) {
        const next = Array.from(rt.impPendingByVol).find(([, queue]) => queue[0].delivery !== 'staged');
        if (!next) break;
        const [volId, queue] = next;
        const entry = queue.shift()!;
        if (!queue.length) rt.impPendingByVol.delete(volId);

        const entryGen = entry.gen;
        if (get().projectGen !== entryGen) {
          // Discard stale entries without clearing pending patches queued for the new generation.
          for (const resolve of entry.resolvers) resolve(false);
          continue;
        }
        rt.impInFlightGen = entryGen;
        if (entryGen !== lastConfirmedGen) {
          confirmed.clear();
          lastConfirmedGen = entryGen;
        }
        const nextPatch = entry.patch;

        let succeeded = false;
        try {
          const ok = await h.runAction(async (client) => {
            const updated = await client.setImposition(volId, nextPatch);
            if (get().projectGen !== entryGen) return false;
            const prior = confirmed.get(volId) ?? entry.snapshot;
            confirmed.set(volId, updated);

            if (get().activeVolumeId === volId) {
              set({ volumeSettings: h.withQueuedOptimistic(volId, updated) });
            }
            if (prior && !impositionStateDiffers(prior, updated)) return true;

            // The settings write already succeeded. A failed report refresh must not make
            // the edit appear refused or leave an unsaved book marked clean.
            try {
              const report = await client.inspectStructure(0, get().treeLimit);
              if (get().projectGen !== entryGen) return false;
              set(structureSlicePatch(report));
            } catch (error) {
              if (get().projectGen !== entryGen) return false;
              h.reportProblem(error, null);
            }
            h.markUnsaved();
            const structure = get().structure;
            if (structure) h.scheduleDraftSnapshot(structure.title, structure.asset_bytes);

            rt.compiledByVol.delete(volId);
            if (get().activeVolumeId !== volId) return true;
            const state = get();
            const modalDeferred =
              state.activeModal?.kind === 'imposeOptions' ||
              state.activeModal?.kind === 'signatures';

            if (
              nextPatch.page_direction !== undefined &&
              state.capabilities.can_preview_chapter
            ) {
              if (modalDeferred) {
                rt.pendingPreviewRefresh = true;
                await internals.invalidateCompiled(false, volId, state.selectedNodeId);
              } else {
                await internals.invalidateCompiled(true, volId, state.selectedNodeId);
              }
              return get().projectGen === entryGen;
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

            // In manual creep mode, paper caliper only moves the spine estimate and the imposed
            // sheets stay valid; in auto creep mode, caliper drives the imposed creep directly.
            if (isCaliperOnlyPatch(nextPatch) && updated.imposition.creep_mode !== 'auto') {
              return true;
            }

            // Re-impose only sheets that exist; before the first explicit impose the Sheets view
            // keeps showing its "Impose onto printer sheets" card.
            if (get().imposedOutput === null) return true;

            set({ reimposeOwed: true });
            return true;
          });
          if (ok === null) {
            await rollbackVolumeSettings(volId, confirmed.get(volId) ?? entry.snapshot, entryGen);
          }
          succeeded = ok === true;
        } finally {
          for (const resolve of entry.resolvers) resolve(succeeded);
        }
      }
    } finally {
      // Even a refused or no-op final patch can follow an edit that changed the sheets.
      // Schedule once from the last confirmed settings, after every reply and rollback.
      const state = get();
      if (
        !rt.disposed && state.projectGen === rt.impInFlightGen && state.imposedOutput &&
        state.reimposeOwed && state.volumeSettings
      ) {
        const modal = state.activeModal?.kind;
        if (modal === 'imposeOptions' || modal === 'signatures') {
          rt.pendingReimpose = true;
        } else {
          rt.pendingReimpose = false;
          internals.scheduleAutoImpose(state.activeVolumeId, state.volumeSettings.paper_caliper_mm, 160);
        }
      }
      rt.impInFlight = false;
      rt.impInFlightGen = null;
      set({ impositionPending: false });
      const waiters = rt.impWaiters.splice(0);
      for (const w of waiters) w();
    }
  };

  const actions: LayoutSliceActions = {
    updateTypography: async (
      patch: TypographyPatch,
      autoPreview = true,
      opts?: { recompileIfCompiled?: boolean; volumeId?: number },
    ): Promise<boolean> => {
      const callGen = get().projectGen;
      const targetVolId = opts?.volumeId ?? get().activeVolumeId;
      const shownBefore = get().volumeSettings;
      const wantsRecompile = Boolean(
        opts?.recompileIfCompiled &&
          targetVolId === get().activeVolumeId &&
          (get().diagnostics !== null || get().compileState === 'compiling'),
      );
      let resolveResult!: (ok: boolean) => void;
      const resultPromise = new Promise<boolean>((resolve) => {
        resolveResult = resolve;
      });
      const hasQueuedTypoForGen = (volId: number, gen: number): boolean =>
        Boolean(rt.typoPendingByVol.get(volId)?.some((item) => item.gen === gen));

      const rawQueue = rt.typoPendingByVol.get(targetVolId) ?? [];
      const queue: PendingTypography[] = [];
      for (const item of rawQueue) {
        if (item.gen !== callGen) {
          for (const resolve of item.resolvers) resolve(false);
        } else {
          queue.push(item);
        }
      }
      const tail = queue[queue.length - 1];
      if (tail && canCoalesceTypographyPatch(tail.patch, patch)) {
        queue[queue.length - 1] = {
          gen: callGen,
          patch: mergeTypographyPatch(tail.patch, patch),
          autoPreview: tail.autoPreview || autoPreview,
          recompile: (tail.recompile ?? false) || wantsRecompile,
          snapshot: tail.snapshot,
          resolvers: [...tail.resolvers, resolveResult],
        };
      } else {
        queue.push({
          gen: callGen,
          patch,
          autoPreview,
          recompile: wantsRecompile,
          snapshot: shownBefore?.volume_id === targetVolId ? shownBefore : null,
          resolvers: [resolveResult],
        });
      }
      rt.typoPendingByVol.set(targetVolId, queue);

      // 1. Immediate optimistic UI update so rapid toggles & steppers never lag or snap back.
      if (shownBefore && shownBefore.volume_id === targetVolId) {
        set({
          volumeSettings: applyOptimisticTypography(shownBefore, patch),
          ...(wantsRecompile ? { compileState: 'compiling' as const } : {}),
        });
      } else if (wantsRecompile) {
        set({ compileState: 'compiling' });
      }

      // 2. Single-flight engine queue: whoever is already flushing picks this patch up.
      if (rt.typoInFlight) {
        return resultPromise;
      }

      rt.typoInFlight = true;
      set({ typographyPending: true });
      let lastConfirmedGen = callGen;
      const confirmed = new Map<number, VolumeSettingsView>();
      try {
        while (rt.typoPendingByVol.size > 0) {
          const [volId, volQueue] = rt.typoPendingByVol.entries().next().value as [
            number,
            PendingTypography[],
          ];
          const entry = volQueue.shift()!;
          if (volQueue.length === 0) {
            rt.typoPendingByVol.delete(volId);
          }

          const entryGen = entry.gen;
          if (get().projectGen !== entryGen) {
            // Discard stale entries without clearing pending patches queued for the new generation.
            for (const resolve of entry.resolvers) resolve(false);
            continue;
          }
          rt.typoInFlightGen = entryGen;
          if (entryGen !== lastConfirmedGen) {
            confirmed.clear();
            lastConfirmedGen = entryGen;
          }

          let typographyCommitted = false;
          let succeeded = false;
          try {
            const ok = await h.runAction(async (client) => {
              const updated = await client.setTypography(volId, entry.patch);
              if (get().projectGen !== entryGen) return false;
              const prior = confirmed.get(volId) ?? entry.snapshot;
              confirmed.set(volId, updated);

              if (get().activeVolumeId === volId) {
                set({ volumeSettings: h.withQueuedOptimistic(volId, updated) });
              }
              // The engine pushes no undo step for a no-op patch, so neither do we.
              if (prior && !typographyStateDiffers(prior, updated)) {
                if (
                  entry.recompile &&
                  get().activeVolumeId === volId &&
                  !hasQueuedTypoForGen(volId, entryGen)
                ) {
                  set({ compileState: get().diagnostics ? 'ready' : 'idle' });
                }
                return true;
              }
              typographyCommitted = true;

              const curStruct = get().structure;
              const needsInspect =
                !prior ||
                typographyNeedsStructureInspect(entry.patch) ||
                (curStruct?.undo_depth ?? 0) === 0;
              if (needsInspect) {
                const report = await client.inspectStructure(0, get().treeLimit);
                if (get().projectGen !== entryGen) return false;
                set(structureSlicePatch(report));
                h.scheduleDraftSnapshot(report.title, report.asset_bytes);
              } else if (curStruct) {
                set({
                  structure: {
                    ...curStruct,
                    undo_depth: Math.min(maxUndoDepthOf(curStruct), curStruct.undo_depth + 1),
                    redo_depth: 0,
                    // A typography step changes no literary text.
                    undo_scope: { affects_text: false },
                    redo_scope: null,
                  },
                });
                h.scheduleDraftSnapshot(curStruct.title, curStruct.asset_bytes);
              }
              h.markUnsaved();
              rt.compiledByVol.delete(volId);

              // Compiled output and the preview on screen belong to the active volume only.
              if (get().activeVolumeId !== volId) return true;
              if (entry.recompile) {
                // More patches queued for this volume will recompile once after they flush.
                if (hasQueuedTypoForGen(volId, entryGen)) {
                  set({ compileState: 'compiling' });
                  return true;
                }
                set({ compileState: 'compiling' });
                const out = await client.compileBook(volId);
                if (get().projectGen !== entryGen) return false;
                if (get().activeVolumeId !== volId) return true;
                const nextPage = Math.max(
                  1,
                  Math.min(get().activeSpreadPage, Math.max(1, out.diagnostics.total_pages)),
                );
                const compiledSettings = await client.getVolumeSettings(volId);
                if (get().projectGen !== entryGen) return false;
                if (get().activeVolumeId !== volId) return true;
                cacheCompiledVolume(
                  rt.compiledByVol,
                  volId,
                  {
                    diagnostics: out.diagnostics,
                    compiledPdfBytes: out.pdfBytes,
                    activeSpreadPage: nextPage,
                  },
                  get().memoryProfile,
                  get().isPdfProject,
                );
                set({
                  diagnostics: out.diagnostics,
                  compiledPdfBytes: out.pdfBytes,
                  imposedOutput: null,
                  reimposeOwed: false,
                  compileState: 'ready',
                  activeSpreadPage: nextPage,
                  volumeSettings: h.withQueuedOptimistic(volId, compiledSettings),
                });
                return true;
              }
              set({
                compileState: 'idle',
                diagnostics: null,
                compiledPdfBytes: null,
                imposedOutput: null,
                reimposeOwed: false,
              });

              const state = get();
              const modal = state.activeModal?.kind;
              if (modal === 'bookOptions' || modal === 'pageDesign' || modal === 'assets') {
                // Keep the background canvas calm while editing inside Book Options, Page Design, or Assets; flush once on close.
                rt.pendingPreviewRefresh = true;
              } else if (entry.autoPreview && !hasQueuedTypoForGen(volId, entryGen)) {
                internals.scheduleQuickPreview(volId, state.selectedNodeId, 140);
              }
              return true;
            });
            if (ok === null) {
              await rollbackVolumeSettings(
                volId,
                confirmed.get(volId) ?? entry.snapshot,
                entryGen,
              );
              if (
                entry.recompile &&
                get().projectGen === entryGen &&
                get().activeVolumeId === volId
              ) {
                if (typographyCommitted) {
                  rt.compiledByVol.delete(volId);
                  set({
                    diagnostics: null,
                    compiledPdfBytes: null,
                    imposedOutput: null,
                    reimposeOwed: false,
                    compileState: 'error',
                  });
                } else {
                  set({ compileState: get().diagnostics ? 'ready' : 'error' });
                }
              }
            }
            succeeded = ok === true;
          } finally {
            for (const resolve of entry.resolvers) resolve(succeeded);
          }
        }
      } finally {
        rt.typoInFlight = false;
        rt.typoInFlightGen = null;
        set({ typographyPending: false });
        const waiters = rt.typoWaiters.splice(0);
        for (const w of waiters) w();
      }
      return resultPromise;
    },

    stageImposition: (patch) => enqueueImposition(patch),

    updateImposition: (patch) => {
      const result = new Promise<boolean>((resolve) => enqueueImposition(patch, resolve));
      flushImposition();
      return result;
    },

    nudgeTrailingPages: async (opts: {
      maxLeadingDeltaPt: number;
      maxTrackingEm: number;
      dryRun: boolean;
      expectedStateVersion?: number;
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
              const nextPage = Math.max(
                1,
                Math.min(get().activeSpreadPage, Math.max(1, compiled.diagnostics.total_pages)),
              );
              cacheCompiledVolume(
                rt.compiledByVol,
                volId,
                {
                  diagnostics: compiled.diagnostics,
                  compiledPdfBytes: compiled.pdfBytes,
                  activeSpreadPage: nextPage,
                },
                get().memoryProfile,
                get().isPdfProject,
              );
              set({
                diagnostics: compiled.diagnostics,
                compiledPdfBytes: compiled.pdfBytes,
                imposedOutput: null,
                reimposeOwed: false,
                compileState: 'ready',
                activeSpreadPage: nextPage,
                volumeSettings: settings,
              });
            } else {
              rt.compiledByVol.delete(volId);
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

  return { actions, rollbackVolumeSettings, flushImposition };
}
