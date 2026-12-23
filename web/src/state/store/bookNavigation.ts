import type { QuireClient } from '@/client/types';
import { compileLandingPage, selectionPageInput, targetPageForSelection } from '@/features/canvas/readingSync';
import { chapterLocation } from '@/state/structureTree';
import { cacheCompiledVolume, MEMORY_PROFILE_VIEW, STUDIO_READ_CHAPTER_OPTS } from './helpers';
import { renderedSheets, showSheets } from './renderedSheets';
import type { RuntimeHelpers } from './runtimeHelpers';
import type { SelectionController, SelectionPick } from './selection';
import type { SliceSet, StoreGet, StoreInternals, StudioDeps, StudioRuntime } from './types';

/** Open one physical book, whether picked by its cover or by one of its chapters. */
export function createBookNavigation(
  set: SliceSet,
  get: StoreGet,
  rt: StudioRuntime,
  deps: StudioDeps,
  h: RuntimeHelpers,
  internals: StoreInternals,
  selection: SelectionController,
) {
  // The ribbon is usable while the first sheets download. An edit can retire that
  // reply before any sheets exist for the normal auto-imposition path to refresh.
  const loadInitialSheets = async (
    client: QuireClient,
    pick: SelectionPick,
    prepare: (current: () => boolean) => Promise<void>,
  ) => {
    if (!selection.isVolumePickCurrent(pick)) return get().projectGen === pick.gen;
    const seq = ++rt.imposeSeq;
    const unchanged = h.captureOutput();
    let settingsVersion: number | undefined;
    const current = () =>
      seq === rt.imposeSeq &&
      unchanged() &&
      (settingsVersion === undefined ||
        (get().volumeSettings?.volume_id === pick.volumeId &&
          get().volumeSettings?.state_version === settingsVersion));
    set({ compileState: 'imposing' });
    try {
      await prepare(current);
      if (!current()) return get().projectGen === pick.gen;
      const settings = get().volumeSettings;
      if (settings) {
        settingsVersion = settings.state_version;
        if (!current()) return get().projectGen === pick.gen;
      }
      const imposed = settings ? renderedSheets(settings, await client.imposePdf(pick.volumeId)) : null;
      if (!current()) return get().projectGen === pick.gen;
      const curState = get();
      const leafId = curState.selectedNodeId !== null
        ? chapterLocation(curState.structure, curState.selectedNodeId).leafId
        : curState.activeChapter?.node_id ?? null;
      const readingBlock = leafId !== null ? (rt.textReadingBlockByNode.get(leafId) ?? 0) : 0;
      let sheetResolved = false;
      set((s) => ({
        compiledPdfBytes: s.memoryProfile === 'low_memory' ? null : s.compiledPdfBytes,
        ...showSheets(s, imposed, {
          readingBlock,
          navAuthority: rt.navAuthority,
          bookOpeningUntouched: rt.bookOpeningUntouched,
          onResolved: (res) => {
            sheetResolved = res.sheetResolved;
          },
        }),
        compileState: 'ready',
      }));
      if (imposed?.plan) {
        rt.lastImposedMeta = {
          volumeId: pick.volumeId,
          plan: imposed.plan,
          imposition: imposed.imposition,
          outputPdfPages: imposed.outputPdfPages,
          stale: false,
        };
      }
      if (rt.navAuthority?.volumeId === pick.volumeId && sheetResolved) {
        rt.navAuthority.synced.imposed = true;
        rt.navAuthority.synced.spread = true;
      }
      return true;
    } catch (err) {
      if (!current()) return get().projectGen === pick.gen;
      set({ compileState: 'error' });
      h.reportProblem(err, null);
      return false;
    } finally {
      const s = get();
      if (!rt.disposed && seq === rt.imposeSeq && h.isStillActive(pick.gen, pick.volumeId) &&
          s.compileState === 'imposing' && !current()) {
        // Do not wait for the opening task from inside itself. Only retry sheets for
        // an already compiled book, and leave a newer request in charge of its state.
        const settings = s.volumeSettings;
        if (settings && s.diagnostics && s.canvasView === 'imposed') {
          set({ reimposeOwed: true });
          internals.scheduleAutoImpose(pick.volumeId, 0);
        } else {
          set({ compileState: s.diagnostics ? 'ready' : 'idle' });
        }
      }
    }
  };

  let loadingVolume: SelectionPick | null = null;
  const selectVolume = async (
    volumeId: number,
    targetNode?: number,
  ): Promise<SelectionPick | null> => {
    const settled = h.booksSettled();
    if (settled) {
      // The work in flight may renumber the books: remember the picked book by its chapters and
      // open the book that holds them once the work is done, unless the user has picked since.
      const waiting = selection.beginWaitingBookPick();
      const bookRef = selection.captureBookRef(volumeId);
      set({ pendingVolumeId: volumeId });
      await settled;
      if (!selection.isUserPickCurrent(waiting)) return null;
      const targetVolId = targetNode === undefined
        ? selection.resolveBookRef(bookRef)
        : chapterLocation(get().structure, targetNode).volumeId;
      set({ pendingVolumeId: null });
      if (targetVolId === null) return null;
      return selectVolume(targetVolId, targetNode);
    }
    const cur = get();
    const targetVol = cur.structure?.volumes.find((v) => v.volume_id === volumeId);
    if (!targetVol) return null;
    const firstNode = targetVol.first_node ?? null;
    const sameBook = volumeId === cur.activeVolumeId;
    if (sameBook && targetNode !== undefined) {
      return selection.pick({ nodeId: targetNode, extra: { pendingTextScrollBlock: null } });
    }
    // A repeated click keeps the switch that owns the settings, cache check and first sheets.
    if (sameBook && loadingVolume && selection.isPickCurrent(loadingVolume)) {
      rt.navAuthority = null;
      rt.bookOpeningUntouched = true;
      set({ activeSpreadPage: 1, previewSpreadPage: 1, activeSheetIndex: 0 });
      return null;
    }
    // Returning to the start of a loaded book only supersedes the chapter pick.
    if (sameBook && cur.volumeSettings && (cur.compiledPdfBytes || cur.imposedOutput)) {
      rt.navAuthority = null;
      rt.bookOpeningUntouched = true;
      const pick = selection.pick({
        volumeId,
        ...(firstNode !== null ? { nodeId: firstNode } : {}),
        bumpVolume: false,
        bumpNode: firstNode !== null,
        extra: () => ({
          pendingVolumeId: null,
          activeSpreadPage: 1,
          previewSpreadPage: 1,
          activeSheetIndex: 0,
          inspectorPeek: null,
          inspectorScrollTop: 0,
        }),
      });
      if (firstNode !== null) {
        await h.runAction(async (client) => {
          const ch = await client.readChapter(firstNode, 0, 80, STUDIO_READ_CHAPTER_OPTS);
          selection.showForPick(pick, { chapter: ch });
        });
      }
      return pick;
    }

    // Only a book that already shows sheets follows the switch onto sheets; otherwise the impose
    // card stays until the user imposes (PDF projects are always imposed).
    const hadSheets = cur.imposedOutput !== null || cur.isPdfProject;
    if (
      cur.diagnostics &&
      cur.compileState === 'ready' &&
      !rt.typoInFlight &&
      !rt.impInFlight &&
      !sameBook
    ) {
      cacheCompiledVolume(
        rt.compiledByVol,
        cur.activeVolumeId,
        {
          diagnostics: cur.diagnostics,
          compiledPdfBytes: cur.compiledPdfBytes,
          activeSpreadPage: cur.activeSpreadPage,
        },
        cur.memoryProfile,
        cur.isPdfProject,
      );
    }
    const cachedTarget =
      !cur.isPdfProject && cur.memoryProfile !== 'low_memory'
        ? rt.compiledByVol.get(volumeId)
        : undefined;
    const pickedPage = cachedTarget && targetNode !== undefined
      ? targetPageForSelection(selectionPageInput(cur, {
          nodeId: targetNode, diagnostics: cachedTarget.diagnostics,
        }))?.page
      : undefined;
    let started: SelectionPick | null = null;
    const opened = await h.runAction(
      async (client) => {
        if (rt.imposeTimer !== null) {
          globalThis.clearTimeout(rt.imposeTimer);
          rt.imposeTimer = null;
        }
        rt.imposeSeq += 1;
        if (targetNode === undefined || !sameBook) {
          rt.navAuthority = null;
        }
        if (!sameBook) {
          rt.lastImposedMeta = null;
        }
        rt.bookOpeningUntouched = targetNode === undefined;
        // Publish the destination and its book together. A direct chapter pick
        // owns its own text and preview reads once the book is ready.
        const pick = selection.pick({
          volumeId,
          nodeId: targetNode ?? firstNode,
          ...(!sameBook && { chapter: null, preview: null }),
          bumpVolume: true,
          bumpNode: targetNode !== undefined || firstNode !== null,
          extra: () => ({
            pendingVolumeId: null,
            pendingTextScrollBlock: null,
            ...(!sameBook && { volumeSettings: null, images: [], inspectorOverrideDrafts: {} }),
            inspectorPeek: null,
            inspectorScrollTop: 0,
            diagnostics: cachedTarget?.diagnostics ?? null,
            compiledPdfBytes: cachedTarget?.compiledPdfBytes ?? null,
            imposedOutput: null,
            reimposeOwed: false,
            compileState: cachedTarget ? 'ready' : 'idle',
            activeSpreadPage: pickedPage ?? cachedTarget?.activeSpreadPage ?? 1,
            activeSheetIndex: 0,
          }),
        });
        started = pick;
        loadingVolume = pick;
        const { volumeSettings, images } = get();
        const [settings, imgs] = await Promise.all([
          client.getVolumeSettings(volumeId),
          client.inspectImages(volumeId),
        ]);
        if (!selection.isVolumePickCurrent(pick)) {
          return;
        }
        // A write or export may already have refreshed the selected book.
        // Each opening read can replace only the data it started with.
        const state = get();
        const loaded = {
          ...(state.volumeSettings === volumeSettings && {
            volumeSettings: h.withQueuedOptimistic(volumeId, settings),
          }),
          ...(state.images === images && { images: imgs }),
        };
        if (
          cachedTarget &&
          state.diagnostics === cachedTarget.diagnostics &&
          settings.compiled_signature_plan == null
        ) {
          rt.compiledByVol.delete(volumeId);
          // If a chapter was picked while the stale cached compile still looked live, clear any
          // lingering preview from the previous book immediately as the cache is dropped.
          selection.showForPick(selection.volumeScope(pick), {
            clearPreviewIfMismatch: !selection.isPickCurrent(pick),
            extra: {
              ...loaded,
              diagnostics: null,
              compiledPdfBytes: null,
              compileState: 'idle',
              activeSpreadPage: 1,
            },
          });
        } else {
          set(loaded);
        }
        if (targetNode === undefined && firstNode !== null) {
          try {
            const ch = await client.readChapter(firstNode, 0, 80, STUDIO_READ_CHAPTER_OPTS);
            if (!selection.isVolumePickCurrent(pick)) return;
            selection.showForPick(pick, { chapter: ch });
          } catch {
            selection.showForPick(pick, { chapter: null });
          }
        }
        if (get().canvasView === 'imposed' && hadSheets) {
          return loadInitialSheets(client, pick, async (current) => {
            const compiled = await client.compileBook(volumeId, { fetchPdf: false });
            if (!current()) return;
            const s = get();
            const leafId = s.selectedNodeId !== null
              ? chapterLocation(s.structure, s.selectedNodeId).leafId
              : s.activeChapter?.node_id ?? null;
            const landingPage = compileLandingPage({
              ...selectionPageInput(s, {
                diagnostics: compiled.diagnostics,
                readingBlock: leafId !== null ? (rt.textReadingBlockByNode.get(leafId) ?? 0) : 0,
                includePreviewOffset: true,
              }),
              volumeId,
              activeSpreadPage: s.activeSpreadPage,
              preservePage: false,
              openingUntouched: rt.bookOpeningUntouched,
            });
            cacheCompiledVolume(
              rt.compiledByVol,
              volumeId,
              {
                diagnostics: compiled.diagnostics,
                compiledPdfBytes: compiled.pdfBytes,
                activeSpreadPage: landingPage,
              },
              s.memoryProfile,
              s.isPdfProject,
            );
            set({
              diagnostics: compiled.diagnostics,
              compiledPdfBytes: compiled.pdfBytes,
              activeSpreadPage: landingPage,
            });
            const compiledSettings = await client.getVolumeSettings(volumeId);
            if (!current()) return;
            set({ volumeSettings: h.withQueuedOptimistic(volumeId, compiledSettings) });
          });
        }
        if (get().diagnostics || targetNode !== undefined) return true;
        // A node picked during the switch renders its own preview; do not supersede it. When a
        // stale cached compile made the book look compiled at the moment of that pick, drop any
        // old-book preview and render the picked chapter if Spread view is active.
        if (!selection.isPickCurrent(pick)) {
          if (cachedTarget && selection.isVolumePickCurrent(pick)) {
            selection.showForPick(selection.volumeScope(pick), { clearPreviewIfMismatch: true });
            if (
              get().canvasView === 'spread' &&
              get().chapterPreview?.node_id !== get().selectedNodeId
            ) {
              await internals.refreshQuickPreview(volumeId, get().selectedNodeId);
            }
          }
          return true;
        }
        const previewPick = selection.beginPreview({ pick, volumeId });
        try {
          const previewPages = MEMORY_PROFILE_VIEW[get().memoryProfile].previewPages;
          const prev = await client.previewChapterSvg(
            volumeId,
            firstNode ?? undefined,
            previewPages,
            0,
            true,
          );
          selection.showForPick(previewPick, {
            preview: prev,
            extra: { previewSpreadPage: (prev.page_offset ?? 0) + 1 },
          });
        } catch {
          selection.showForPick(previewPick, { preview: null });
        }
        return true;
      },
      deps.i18n.t('busy.openVolume', { id: volumeId }),
      'structural',
    );
    if (loadingVolume === started) loadingVolume = null;
    return opened && started && selection.isPickCurrent(started) ? started : null;
  };

  const switchBookForNode: StoreInternals['switchBookForNode'] = (nodeId) => {
    const state = get();
    const { volumeId } = chapterLocation(state.structure, nodeId);
    return volumeId !== null && volumeId !== state.activeVolumeId
      ? selectVolume(volumeId, nodeId)
      : null;
  };

  return { loadInitialSheets, selectVolume, switchBookForNode };
}
