import { fitMarginsPatch, humanizeError, toStructuredList } from '@/client/humanizeError';
import { BeforeCommandError, QuireError } from '@/client/types';
import { isPrintedBindingWarning, shortPagesFixed } from '@/features/panels/inspectorWarnings';
import { fitPageNotice } from '@/features/printSummary';
import { changedEndings } from '@/features/tutorial/steps';
import type {
  ImpositionPatch,
  QuireClient,
  TypographyPatch,
  VolumeSettingsView,
} from '@/client/types';
import {
  applyOptimisticImposition,
  applyOptimisticTypography,
  cacheCompiledVolume,
  currentReport,
  defersImposeWork,
  defersTypographyPreview,
  impositionStateDiffers,
  isCaliperOnlyPatch,
  maxUndoDepthOf,
  mergeImpositionPatch,
  mergeTypographyPatch,
  structureSlicePatch,
  typographyNeedsStructureInspect,
  typographyStateDiffers,
} from './helpers';
import type { RenderedSheets } from './renderedSheets';
import type { RuntimeHelpers } from './runtimeHelpers';
import { settleTypography, splitRefusedTypography } from './typographyQueue';
import { outcomeUnknown, unconfirmedWrite } from './writeRecovery';
import type {
  PendingTypography,
  SliceSet,
  StoreGet,
  StoreInternals,
  StudioActions,
  StudioDeps,
  StudioRuntime,
  TypographyResolver,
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

/** In manual creep the sheet pixels stay valid under the new settings. Preserve findings from PDF
 * conversion while replacing the thickness-dependent measurements with the replanned book's. */
function refreshBindingWarnings(output: RenderedSheets, settings: VolumeSettingsView): RenderedSheets {
  const current = settings.compiled_structured_warnings ?? settings.structured_warnings ?? [];
  const structured = [
    ...toStructuredList(output.structured_warnings, output.warnings).filter((w) => !isPrintedBindingWarning(w)),
    ...current.filter(isPrintedBindingWarning),
  ];
  return {
    ...output,
    state_version: settings.state_version,
    structured_warnings: structured,
    warnings: structured.map((w) => w.message),
  };
}

/** The title page lines, the layout and the contents settings decide the printed pages, whichever
 * write moved them. */
function pagesMoved(before: VolumeSettingsView, after: VolumeSettingsView): boolean {
  const pages = ({ title, subtitle, author_line, layout, toc }: VolumeSettingsView) =>
    JSON.stringify([title, subtitle, author_line, layout, toc]);
  return pages(before) !== pages(after);
}

function canCoalesceTypographyPatch(base: TypographyPatch, incoming: TypographyPatch): boolean {
  return !hasUnverifiedAccentColor(base) && !hasUnverifiedAccentColor(incoming);
}

export type LayoutSliceActions = Pick<
  StudioActions,
  'updateTypography' | 'stageImposition' | 'updateImposition' | 'resetSettings' | 'nudgeTrailingPages'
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
  requireLayoutRead: StoreInternals['requireLayoutRead'];
  ensureLayoutSettings: StoreInternals['ensureLayoutSettings'];
} {
  const publishSettings = (volId: number, next: VolumeSettingsView) => {
    if (get().activeVolumeId === volId) set({ volumeSettings: h.withQueuedOptimistic(volId, next) });
  };

  const rollbackVolumeSettings = async (
    volId: number,
    snapshot: VolumeSettingsView | null,
    gen: number,
  ) => {
    if (rt.disposed || get().projectGen !== gen) return;
    const settings = await get().client?.getVolumeSettings(volId).catch(() => null) ?? snapshot;
    if (settings && !rt.disposed && get().projectGen === gen) publishSettings(volId, settings);
  };

  // A refused report must not roll back an accepted write or leave a saved book marked clean.
  const inspectAfterWrite = async (client: QuireClient, gen: number) => {
    try {
      const readEpoch = h.beginStructureRead();
      const report = await client.inspectStructure(0, get().treeLimit);
      if (get().projectGen !== gen) return false;
      const latest = currentReport(get().structure, report);
      if (latest) {
        const published = deps.browserDraftStore.withShelfTitle(latest);
        set(structureSlicePatch(published));
        h.noteStructureFresh(gen, published, { readEpoch, rescheduleIfDirty: true });
      }
      return true;
    } catch (error) {
      if (get().projectGen === gen) {
        h.markStructureUnknown(gen);
        h.reportProblem(error, null);
      }
      return false;
    }
  };

  // A committed layout change retires both copies before any follow-up read.
  // Reselecting the book can supersede the recompile or restore a cached volume.
  const retireLayoutOutput = (volId: number, compileState: 'idle' | 'compiling' | 'error') => {
    h.invalidateOutput(volId);
    if (get().activeVolumeId === volId) {
      set({
        diagnostics: null,
        compiledPdfBytes: null,
        imposedOutput: null,
        reimposeOwed: false,
        compileState,
      });
    }
  };

  const markLayoutUnsaved = () => {
    h.markUnsaved();
    const book = get().structure;
    if (book) h.scheduleDraftSnapshot(book.title, book.asset_bytes);
  };

  // A retry may read the applied settings, but must never replay a mutation.
  // If even that read fails, the next print operation must first retrieve the
  // actual pass and sheet size, including for pre-typeset PDF books.
  let unresolved: { gen: number; volId: number } | null = null;
  const requireLayoutRead = () => {
    unresolved = { gen: get().projectGen, volId: get().activeVolumeId };
  };
  const ensureLayoutSettings = async () => {
    // A book switch can restore cached pages before its print settings arrive.
    if (get().structure && !get().volumeSettings) requireLayoutRead();
    const target = unresolved;
    if (!target || !h.isStillActive(target.gen, target.volId)) return true;
    const settings = await h.runAction(async (client) => {
      const live = await client.getVolumeSettings(target.volId);
      if (target === unresolved && h.isStillActive(target.gen, target.volId)) {
        await inspectAfterWrite(client, target.gen);
      }
      return live;
    });
    if (!settings || rt.disposed || target !== unresolved || h.hasPendingPatches() ||
        !h.isStillActive(target.gen, target.volId)) return false;
    publishSettings(target.volId, settings);
    unresolved = null;
    return true;
  };

  const writeSettings = async (
    client: QuireClient,
    volId: number,
    gen: number,
    write: () => Promise<VolumeSettingsView>,
    guard?: PendingTypography['guard'],
  ) => {
    try {
      return { settings: await write(), acknowledged: true };
    } catch (error) {
      const stale = guard && error instanceof QuireError && error.code === 'stale_preview';
      if (!stale && !outcomeUnknown(error)) throw error;
      if (stale) await h.reconcileUnconfirmedWrite(client, gen, guard.expectedStateVersion);
      if (get().projectGen !== gen || rt.disposed) return null;
      h.reportProblem(stale ? error : unconfirmedWrite(error), null, guard?.onInterrupted?.());
      const settings = await client.getVolumeSettings(volId).catch(() => null);
      if (get().projectGen !== gen || rt.disposed) return null;
      if (settings) return { settings, acknowledged: false };

      if (get().activeVolumeId === volId) requireLayoutRead();
      retireLayoutOutput(volId, 'error');
      const inspected = await inspectAfterWrite(client, gen);
      if (get().projectGen !== gen || rt.disposed) return null;
      if (!inspected) rt.savedUndoDepth = null;
      markLayoutUnsaved();
      return null;
    }
  };

  // Typography and imposition advance history without rewriting literary text.
  const advanceLayoutHistory = (version: number) => {
    const current = get().structure;
    if (!current || current.state_version > version) return;
    set({
      structure: {
        ...current,
        undo_depth: Math.min(maxUndoDepthOf(current), current.undo_depth + 1),
        undo_scope: { affects_text: false },
        redo_depth: 0,
        redo_scope: null,
      },
      structureFromHistory: false,
    });
  };

  // Geometry previews take the complete spec. Keep continuous edits in the ordinary per-volume
  // queue until leaving Options or a command needs committed settings, without a promise per step.
  const enqueueImposition = (
    patch: ImpositionPatch,
    resolveResult?: (ok: boolean) => void,
    onInvalid?: (message: string) => void,
  ) => {
    if (get().openingProject) {
      resolveResult?.(false);
      return;
    }
    h.invalidateWriteRequests();
    const callGen = get().projectGen;
    const targetVolId = get().activeVolumeId;
    const shownBefore = get().volumeSettings;
    const queue = rt.impPendingByVol.get(targetVolId) ?? [];
    const last = queue.at(-1);
    // A separately validated change (e.g. a sheet too small for its margin) must never
    // roll back the valid marks or offsets the user adjusted before it.
    const delivery = resolveResult ? 'immediate' : 'staged';
    if (last && last.gen === callGen && last.delivery === delivery && !last.onInvalid && !onInvalid) {
      last.patch = mergeImpositionPatch(last.patch, patch);
      if (resolveResult) last.resolvers.push(resolveResult);
    } else {
      queue.push({
        gen: callGen,
        delivery,
        onInvalid,
        patch,
        snapshot: shownBefore?.volume_id === targetVolId ? shownBefore : null,
        resolvers: resolveResult ? [resolveResult] : [],
      });
    }
    rt.impPendingByVol.set(targetVolId, queue);

    // Observers can run before Options closes and releases a staged edit.
    set({
      impositionPending: true,
      volumeSettings: !onInvalid && shownBefore?.volume_id === targetVolId
        ? applyOptimisticImposition(shownBefore, patch)
        : shownBefore,
    });
  };

  // Keep diagnostics signature_plan synced so the Signatures dialog, preview and Status Bar
  // update live without a background re-impose. The engine replans the compiled book from its
  // real page count; the word-count estimate is never a stand-in for it. Its warnings come
  // along so page-range / custom-signature warnings never go stale.
  const syncCompiledPlan = (updated: VolumeSettingsView) => {
    const compiledPlan = updated.compiled_signature_plan;
    if (!compiledPlan) return;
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
            structured_warnings: compiledStructuredWarnings ?? s.diagnostics.structured_warnings,
          }
        : s.diagnostics,
    }));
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
        let acknowledged = false;
        try {
          const ok = await h.runAction(async (client) => {
            let updated: VolumeSettingsView;
            try {
              const result = await writeSettings(client, volId, entryGen, () =>
                client.setImposition(volId, nextPatch));
              if (!result) return false;
              acknowledged = result.acknowledged;
              updated = result.settings;
            } catch (err) {
              if (!entry.onInvalid || !(err instanceof QuireError) || err.code !== 'invalid_input') throw err;
              if (h.isStillActive(entryGen, volId)) entry.onInvalid(humanizeError(err, deps.i18n.t).message);
              return false;
            }
            if (get().projectGen !== entryGen) return false;
            const prior = confirmed.get(volId) ?? entry.snapshot;
            confirmed.set(volId, updated);

            publishSettings(volId, updated);
            // A Fit page follows the paper and fold, so the core may have retypeset the book.
            const layoutMoved = !prior || pagesMoved(prior, updated);
            if (prior && !impositionStateDiffers(prior, updated)) {
              // A patch that changed nothing can still be the first reply to show pages that a
              // reset in flight has moved. Without a new version, only a queued edit differs.
              if (layoutMoved && prior.state_version !== updated.state_version &&
                  get().capabilities.can_preview_chapter) {
                retireLayoutOutput(volId, 'idle');
              }
              return true;
            }
            // In manual creep a new thickness moves no ink. The core counts every commit, so a gap
            // after the settings this write started from is a change the sheets do not show.
            const caliperOnly =
              acknowledged && prior?.state_version === updated.state_version - 1 &&
              isCaliperOnlyPatch(nextPatch) && updated.imposition.creep_mode !== 'auto';
            if (!caliperOnly && rt.lastImposedMeta?.volumeId === volId && !rt.lastImposedMeta.stale) {
              rt.lastImposedMeta = { ...rt.lastImposedMeta, stale: true };
            }
            // Page & Paper shows the new page itself.
            const notice = prior && get().activeModal?.kind !== 'pagePaper' && get().activeVolumeId === volId
              ? fitPageNotice(numberLabels(), prior, updated)
              : null;
            if (notice) h.pushToast('neutral', notice);

            const inspected = await inspectAfterWrite(client, entryGen);
            if (get().projectGen !== entryGen) return false;
            if (!inspected) advanceLayoutHistory(updated.state_version);
            markLayoutUnsaved();

            rt.compiledByVol.delete(volId);
            if (get().activeVolumeId !== volId) return true;
            h.retireInspectorPages();
            const state = get();
            const modalDeferred = defersImposeWork(state.activeModal?.kind);

            if (
              (nextPatch.page_direction !== undefined || layoutMoved) &&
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

            syncCompiledPlan(updated);

            // The same ink still serves the new thickness, but only if it was current before this
            // write: another one that is still settling can have superseded it.
            const sheets = state.imposedOutput;
            if (caliperOnly && sheets && !state.reimposeOwed && sheets.state_version === prior.state_version &&
                JSON.stringify(sheets.imposition) === JSON.stringify(updated.imposition)) {
              set({ imposedOutput: refreshBindingWarnings(sheets, updated) });
              return true;
            }

            // A replacement for interrupted first sheets can be in flight before
            // anything has reached the canvas. Retire it just like visible sheets.
            if (!state.imposedOutput && !state.reimposeOwed) return true;
            rt.imposeSeq += 1;
            set({ reimposeOwed: true });
            return true;
          });
          if (ok === null) {
            await rollbackVolumeSettings(volId, confirmed.get(volId) ?? entry.snapshot, entryGen);
          }
          succeeded = ok === true && acknowledged;
        } finally {
          if (!succeeded && entryGen === get().projectGen) h.invalidateWriteRequests();
          for (const resolve of entry.resolvers) resolve(succeeded);
        }
      }
    } finally {
      // Even a refused or no-op final patch can follow an edit that changed the sheets.
      // Schedule once from the last confirmed settings, after every reply and rollback.
      const state = get();
      if (
        !rt.disposed && state.projectGen === rt.impInFlightGen &&
        state.reimposeOwed && state.volumeSettings
      ) {
        if (defersImposeWork(state.activeModal?.kind)) {
          rt.pendingReimpose = true;
        } else {
          rt.pendingReimpose = false;
          internals.scheduleAutoImpose(state.activeVolumeId);
        }
      }
      rt.impInFlight = false;
      rt.impInFlightGen = null;
      set({ impositionPending: rt.impPendingByVol.size > 0 });
      const waiters = rt.impWaiters.splice(0);
      for (const w of waiters) w();
    }
  };

  const numberLabels = () => ({
    t: deps.i18n.t,
    formatNumber: deps.i18n.formatNumber ?? ((value: number, max = 3) => String(Number(value.toFixed(max)))),
  });

  const actions: LayoutSliceActions = {
    updateTypography: async (
      patch: TypographyPatch,
      autoPreview = true,
      opts?: Parameters<StudioActions['updateTypography']>[2],
    ): Promise<boolean> => {
      if (get().openingProject) return false;
      h.invalidateWriteRequests();
      const callGen = get().projectGen;
      const targetVolId = opts?.volumeId ?? get().activeVolumeId;
      const shownBefore = get().volumeSettings;
      const wantsRecompile = Boolean(
        opts?.recompileIfCompiled &&
          targetVolId === get().activeVolumeId &&
          (get().diagnostics !== null || get().compileState === 'compiling'),
      );
      let resolveResult!: TypographyResolver;
      const resultPromise = new Promise<boolean>((resolve) => {
        resolveResult = (ok, message, field) => {
          resolve(ok);
          return !!message && opts?.onInvalid?.(message, field) === true;
        };
      });
      const hasQueuedTypoForGen = (volId: number, gen: number): boolean =>
        Boolean(rt.typoPendingByVol.get(volId)?.some((item) => item.gen === gen));

      // Preserve the dialog's refresh request even if it closes before the write lands.
      const preview = defersTypographyPreview(get().activeModal?.kind)
        ? 'onClose'
        : autoPreview ? 'live' : 'off';
      const rawQueue = rt.typoPendingByVol.get(targetVolId) ?? [];
      const queue: PendingTypography[] = [];
      for (const item of rawQueue) {
        if (item.gen !== callGen) {
          settleTypography(item, false);
        } else {
          queue.push(item);
        }
      }
      const tail = queue[queue.length - 1];
      const intent = { patch, resolvers: [resolveResult] };
      // A conditional edit must not accept or roll back unrelated queued changes.
      if (tail && !tail.guard && !opts?.guard && canCoalesceTypographyPatch(tail.patch, patch)) {
        tail.patch = mergeTypographyPatch(tail.patch, patch);
        if (preview !== 'off') tail.preview = preview;
        tail.recompile ||= wantsRecompile;
        tail.intents.push(intent);
      } else {
        queue.push({
          gen: callGen,
          guard: opts?.guard,
          patch,
          preview,
          recompile: wantsRecompile,
          snapshot: shownBefore?.volume_id === targetVolId ? shownBefore : null,
          intents: [intent],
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
      // On a large manuscript the whole-book scan can occupy the worker for seconds.
      // Render the visible chapter first. A newer edit arriving during the render takes
      // over the scan, even if the last write turns out to be a no-op or is refused.
      const spreadRefreshes = new Set<number>();
      const refreshSpreadAndReport = async (volId: number, gen: number) => {
        const state = get();
        const stillLast = () =>
          !rt.disposed && get().projectGen === gen && !hasQueuedTypoForGen(volId, gen);
        if (!state.client || !stillLast()) return;
        if (state.activeVolumeId === volId && !rt.pendingPreviewRefresh) {
          if (defersTypographyPreview(state.activeModal?.kind)) {
            rt.pendingPreviewRefresh = true;
          } else {
            await internals.refreshQuickPreview(volId, state.selectedNodeId);
            await internals.previewSettled();
          }
        }
        if (!stillLast()) return;
        spreadRefreshes.delete(volId);
        await inspectAfterWrite(state.client, gen);
        // An eviction can move the saved step while the UI is using optimistic undo depths.
        if (get().projectGen === gen && get().structure?.undo_depth !== rt.lastUndoDepth) {
          rt.savedUndoDepth = null;
          rt.lastUndoDepth = get().structure?.undo_depth ?? null;
        }
      };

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
            settleTypography(entry, false);
            continue;
          }
          rt.typoInFlightGen = entryGen;
          if (entryGen !== lastConfirmedGen) {
            confirmed.clear();
            spreadRefreshes.clear();
            lastConfirmedGen = entryGen;
          }

          let partitioned = false;
          let refusal: { error: QuireError; client: QuireClient } | undefined;
          let typographyCommitted = false;
          let acknowledged = false;
          let succeeded = false;
          try {
            const ok = await h.runAction(async (client) => {
              const result = await writeSettings(client, volId, entryGen, async () => {
                if (!entry.guard) return client.setTypography(volId, entry.patch);
                const { expectedStateVersion } = entry.guard;
                const settings = await client.setTypography(volId, entry.patch, { expectedStateVersion });
                if (settings.volume_id !== volId || !Number.isSafeInteger(settings.state_version)) {
                  throw new QuireError('Incomplete typography reply', 'invalid_response');
                }
                return settings;
              }, entry.guard).catch((error: unknown) => {
                // An invalid input rejects the whole candidate before mutation. A missing
                // acknowledgment can mean the engine already saved it and must not be replayed.
                if (!(error instanceof QuireError) || error instanceof BeforeCommandError ||
                    error.code !== 'invalid_input' || rt.disposed || get().projectGen !== entryGen ||
                    get().client !== client || get().openingProject) throw error;
                const parts = splitRefusedTypography(entry);
                if (!parts.length) {
                  refusal = { error, client };
                  return null;
                }
                rt.typoPendingByVol.set(volId, [...parts, ...(rt.typoPendingByVol.get(volId) ?? [])]);
                partitioned = true;
                return null;
              });
              if (!result || get().projectGen !== entryGen) return false;
              const updated = result.settings;
              acknowledged = result.acknowledged;
              if (acknowledged) entry.guard?.onApplied(updated.state_version);
              const prior = confirmed.get(volId) ?? entry.snapshot;
              confirmed.set(volId, updated);

              publishSettings(volId, updated);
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
              retireLayoutOutput(
                volId,
                entry.recompile && !hasQueuedTypoForGen(volId, entryGen) ? 'compiling' : 'idle',
              );

              const state = get();
              const affectsPagination = typographyNeedsStructureInspect(entry.patch);
              const curStruct = state.structure;
              const needsInspect =
                !acknowledged || !prior || affectsPagination || spreadRefreshes.has(volId) ||
                (curStruct?.undo_depth ?? 0) === 0;
              if (entry.recompile || state.activeVolumeId !== volId) {
                spreadRefreshes.delete(volId);
              } else if (
                state.activeModal === null && state.canvasView === 'spread' &&
                entry.preview === 'live' && affectsPagination
              ) {
                spreadRefreshes.add(volId);
              }
              const deferredInspect = needsInspect && spreadRefreshes.has(volId);
              if (deferredInspect) h.markStructureUnknown(entryGen);
              const inspected =
                needsInspect && !spreadRefreshes.has(volId) && await inspectAfterWrite(client, entryGen);
              if (get().projectGen !== entryGen) return false;
              if (!inspected) advanceLayoutHistory(updated.state_version);
              markLayoutUnsaved();

              // Compiled output and the preview on screen belong to the active volume only.
              if (get().activeVolumeId !== volId) return true;
              if (entry.recompile) {
                // More patches queued for this volume will recompile once after they flush.
                if (hasQueuedTypoForGen(volId, entryGen)) return true;
                set({ compileState: 'compiling' });
                const current = h.captureOutput();
                const out = await client.compileBook(volId);
                if (get().projectGen !== entryGen) return false;
                if (!current()) return true;
                const nextPage = Math.max(
                  1,
                  Math.min(get().activeSpreadPage, Math.max(1, out.diagnostics.total_pages)),
                );
                const compiledSettings = await client.getVolumeSettings(volId);
                if (get().projectGen !== entryGen) return false;
                if (!current()) return true;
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
                if (rt.lastImposedMeta?.volumeId === volId) rt.lastImposedMeta = null;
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
              if (entry.preview === 'onClose' || defersTypographyPreview(get().activeModal?.kind)) {
                rt.pendingPreviewRefresh = true;
              } else if (
                entry.preview === 'live' && !spreadRefreshes.has(volId) &&
                !hasQueuedTypoForGen(volId, entryGen)
              ) {
                internals.scheduleQuickPreview(volId, get().selectedNodeId, 140);
              }
              return true;
            });
            if (ok === null || refusal) {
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
                  retireLayoutOutput(volId, 'error');
                } else {
                  set({ compileState: get().diagnostics ? 'ready' : 'error' });
                }
              }
            }
            if (spreadRefreshes.has(volId)) await refreshSpreadAndReport(volId, entryGen);
            succeeded = ok === true && acknowledged && get().projectGen === entryGen;
          } finally {
            if (!partitioned) {
              if (!succeeded && entryGen === get().projectGen) h.invalidateWriteRequests();
              // The next queued write clears global error state before this caller resumes.
              if (refusal && !rt.disposed && get().projectGen === entryGen &&
                  get().client === refusal.client && !get().openingProject) {
                const fit = fitMarginsPatch(refusal.error.detail);
                // The toast outlives the book and volume it was raised for, so the fix runs
                // once and only while both are still the active ones.
                let fixUsed = false;
                h.reportFieldRefusal(
                  refusal.error,
                  (message, field) => settleTypography(entry, false, message, field),
                  fit ? {
                    label: deps.i18n.t('errors.roomMarginsFix'),
                    onClick: () => {
                      if (fixUsed || !h.isStillActive(entryGen, volId)) return;
                      fixUsed = true;
                      void get().updateTypography({ ...entry.patch, ...fit });
                    },
                  } : undefined,
                );
              } else {
                settleTypography(entry, succeeded);
              }
            }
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

    updateImposition: (patch, onInvalid) => {
      const result = new Promise<boolean>((resolve) => enqueueImposition(patch, resolve, onInvalid));
      flushImposition();
      return result;
    },

    resetSettings: async (fields) => {
      const { projectGen: gen, activeVolumeId: volId } = get();
      // A reset runs after every edit already sent or staged, so none of them lands on top of it.
      await h.waitForPendingPatches();
      const current = get().volumeSettings;
      if (!h.isStillActive(gen, volId) || !current) return false;
      // Only settings core reports away from their default go out, whole coupled groups at a
      // time, so a PDF book never sends the typography it cannot have.
      const changed = {
        typography: (fields.typography ?? []).filter((key) => current.non_default.typography.includes(key)),
        imposition: (fields.imposition ?? []).filter((key) => current.non_default.imposition.includes(key)),
      };
      if (changed.typography.length === 0 && changed.imposition.length === 0) return true;
      const ok = await h.runAction(async (client) => {
        const before = get().volumeSettings;
        const updated = await h.writeBook(client, () => client.resetSettings(volId, changed));
        if (gen !== get().projectGen) return false;
        publishSettings(volId, updated);
        // Settings already at their default leave the book and its history as they were.
        if (before?.volume_id === volId && before.state_version === updated.state_version) return true;
        const pageMoved = before?.volume_id !== volId || pagesMoved(before, updated);
        const typeset = get().capabilities.can_preview_chapter;
        rt.compiledByVol.delete(volId);
        if (pageMoved && typeset) {
          retireLayoutOutput(volId, 'idle');
        } else if (rt.lastImposedMeta?.volumeId === volId && !rt.lastImposedMeta.stale) {
          rt.lastImposedMeta = { ...rt.lastImposedMeta, stale: true };
        }
        const inspected = await inspectAfterWrite(client, gen);
        if (gen !== get().projectGen) return false;
        if (!inspected) advanceLayoutHistory(updated.state_version);
        markLayoutUnsaved();
        if (get().activeVolumeId !== volId) return true;
        const modal = get().activeModal?.kind;
        if (pageMoved && typeset) {
          if (defersTypographyPreview(modal)) {
            rt.pendingPreviewRefresh = true;
          } else {
            internals.scheduleQuickPreview(volId, get().selectedNodeId, 0);
          }
          return true;
        }
        // Only the sheets changed: the canvas re-imposes, as after an imposition edit.
        h.retireInspectorPages();
        syncCompiledPlan(updated);
        if (!get().imposedOutput && !get().reimposeOwed) return true;
        rt.imposeSeq += 1;
        set({ reimposeOwed: true });
        if (defersImposeWork(modal)) {
          rt.pendingReimpose = true;
        } else {
          internals.scheduleAutoImpose(volId);
        }
        return true;
      });
      return ok === true;
    },

    nudgeTrailingPages: async (opts: {
      maxLeadingDeltaPt: number;
      maxTrackingEm: number;
      dryRun: boolean;
      expectedStateVersion?: number;
    }, onApplied) => {
      const { projectGen: gen, activeVolumeId: volId, tutorialStep } = get();
      const lesson = !opts.dryRun && onApplied ? get() : null;
      const checked = h.captureOutput();
      await h.waitForPendingPatches();
      if (!checked()) return null;
      return h.runAction(
        async (client) => {
          const run = () => client.nudgeTrailingPages({ volumeId: volId, ...opts });
          const report = opts.dryRun ? await run() : await h.writeBook(client, run);
          if (!report || gen !== get().projectGen || (opts.dryRun && !checked())) return null;
          if (opts.dryRun) {
            set({
              dryRunSummary: `nudge dry-run: pages ${report.before_pages} -> ${report.after_pages}, short ends ${report.before_short_trailing} -> ${report.after_short_trailing}`,
            });
          } else {
            set({ dryRunSummary: null });
            // The core commits only the overrides that resolve a short page.
            if (!report.actions.some((action) => action.resolved)) return report;
            if (lesson) onApplied?.(lesson);
            retireLayoutOutput(volId, 'compiling');
            const inspected = await inspectAfterWrite(client, gen);
            if (gen !== get().projectGen) return null;
            if (!inspected) advanceLayoutHistory(report.state_version);
            markLayoutUnsaved();
            const current = h.captureOutput();
            let compiled;
            let settings;
            try {
              compiled = await client.compileBook(volId);
              if (!current()) return null;
              settings = await client.getVolumeSettings(volId);
            } catch (error) {
              if (!current()) return null;
              retireLayoutOutput(volId, 'error');
              throw error;
            }
            if (!current()) return null;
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
              if (rt.lastImposedMeta?.volumeId === volId) rt.lastImposedMeta = null;
              set({
                diagnostics: compiled.diagnostics,
                compiledPdfBytes: compiled.pdfBytes,
                imposedOutput: null,
                reimposeOwed: false,
                compileState: 'ready',
                activeSpreadPage: nextPage,
                volumeSettings: h.withQueuedOptimistic(volId, settings),
              });
            } else {
              rt.compiledByVol.delete(volId);
            }
            // A duplicate notice would cover the chapter overrides revealed by the guide.
            const after = get();
            if (
              lesson && after.activeVolumeId === volId &&
              after.tutorialStep === tutorialStep && after.tutorialRunId === lesson.tutorialRunId
            ) {
              const comparison = changedEndings(lesson, after);
              if (
                comparison?.before === report.before_short_trailing &&
                comparison.after === report.after_short_trailing
              ) return report;
            }
            h.pushToast(
              'ok',
              deps.i18n.t('toast.nudgeResult', { result: shortPagesFixed(report, deps.i18n) }),
            );
          }
          return report;
        },
        opts.dryRun ? deps.i18n.t('busy.nudgePreview') : deps.i18n.t('busy.nudge'),
        'structural',
      );
    },
  };

  return { actions, requireLayoutRead, ensureLayoutSettings, flushImposition };
}
