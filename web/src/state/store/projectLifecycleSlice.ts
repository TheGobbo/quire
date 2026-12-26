import { formatBookChanges, openedBookToast } from '@/client/humanizeError';
import {
  type AppendInput,
  type ApplyReplaceManuscriptArgs,
  type CombineInput,
  type QuireClient,
  QuireError,
  type ReplaceManuscriptStageOptions,
  type ReplaceManuscriptStageReport,
  type StructureReport,
} from '@/client/types';
import { parseDraftKey } from '@/features/canvas/readingSync';
import { findNodeDisplayTitle } from '@/state/structureTree';
import {
  matchesTutorialBook,
  onTutorialBook,
  type TutorialProgress,
  TUTORIAL_STEP_COUNT,
} from '@/features/tutorial/progress';
import {
  checkBrowserImportFileSize,
  STUDIO_READ_CHAPTER_OPTS,
  closeModalPatch,
  currentReport,
  findFirstLeafNodeId,
  initialEditToolState,
  initialSplitToolState,
  MEMORY_PROFILE_VIEW,
  sniffDroppedFileKind,
  structureSlicePatch,
} from './helpers';
import { readLocalFile, type RuntimeHelpers } from './runtimeHelpers';
import { renderedSheets, showSheets } from './renderedSheets';
import { createBookNavigation } from './bookNavigation';
import { rereadChapter } from './chapterWindow';
import { outcomeUnknown, retryRead } from './writeRecovery';
import type { SelectionController } from './selection';
import type {
  ApplyReplaceManuscriptResult,
  CompileState,
  DetachedTextDraft,
  SliceSet,
  SliceStatePatch,
  StoreGet,
  StoreInternals,
  StudioActions,
  StudioDeps,
  StudioRuntime,
  StudioState,
  StudioStore,
  TextDraft,
} from './types';

export type ProjectLifecycleSliceActions = Pick<
  StudioActions,
  | 'closeProject'
  | 'discardDetachedTextDraft'
  | 'requestCloseProject'
  | 'confirmPendingReplace'
  | 'cancelPendingReplace'
  | 'importManuscript'
  | 'openCombineImport'
  | 'closeCombineImport'
  | 'importManuscripts'
  | 'appendManuscript'
  | 'importPdf'
  | 'loadArchive'
  | 'importDroppedFile'
  | 'importDroppedFiles'
  | 'stageReplaceManuscript'
  | 'applyReplaceManuscript'
  | 'discardReplaceManuscript'
  | 'loadMoreTreeNodes'
  | 'loadAllTreeNodes'
  | 'selectVolume'
  | 'startTutorial'
  | 'resumeTutorial'
  | 'removeTutorial'
  | 'requestTutorial'
>;

// A retired engine cannot verify a write or its target. Keep both versions if
// the user continued typing after Save, even when a later book reuses the key.
function detachTextDrafts(state: StudioStore): DetachedTextDraft[] {
  const drafts = [...state.detachedTextDrafts];
  const chapters = new Map<number | string, DetachedTextDraft[]>();
  const keep = (key: string, draft: TextDraft, submitted: boolean) => {
    const block = parseDraftKey(key);
    const chapter = block?.nodeId ?? key;
    const entries = chapters.get(chapter) ?? [];
    chapters.set(chapter, entries);
    entries.push({
      id: `${state.projectGen}:${key}:${submitted ? 'save' : 'draft'}`,
      bookTitle: state.structure?.title ?? '',
      chapterTitle: findNodeDisplayTitle(state.structure?.tree ?? [], block?.nodeId ?? null) ?? '',
      blockIndex: block?.blockIndex ?? null,
      submitted,
      value: draft.value,
      format: draft.format,
    });
  };
  for (const [key, draft] of Object.entries(state.textDrafts)) keep(key, draft, false);
  for (const [key, save] of Object.entries(state.savingText)) {
    const draft = state.textDrafts[key];
    if (draft?.value !== save.value || draft.format !== save.format) keep(key, save, true);
  }
  // Only this session has chapter identities. Stable sorting keeps each current
  // draft ahead of its unconfirmed save, even when paragraphs were edited out of order.
  for (const entries of chapters.values()) {
    entries.sort((a, b) => (a.blockIndex ?? 0) - (b.blockIndex ?? 0));
    for (const entry of entries) drafts.push(entry);
  }
  return drafts;
}

/**
 * Open-book lifecycle: load, combine, append, replace source, close, volume and tree paging,
 * and the tutorial. Owns the load machinery other slices reach through `StoreInternals`.
 */
export function createProjectLifecycleSlice(
  set: SliceSet,
  get: StoreGet,
  rt: StudioRuntime,
  deps: StudioDeps,
  h: RuntimeHelpers,
  internals: StoreInternals,
  selection: SelectionController,
): {
  actions: ProjectLifecycleSliceActions;
  resetWorkspaceState: StoreInternals['resetWorkspaceState'];
  syncAfterProjectLoad: StoreInternals['syncAfterProjectLoad'];
  refreshStructureAndSettings: StoreInternals['refreshStructureAndSettings'];
  ensureBookSelection: StoreInternals['ensureBookSelection'];
  switchBookForNode: StoreInternals['switchBookForNode'];
  enqueueImport: StoreInternals['enqueueImport'];
  guardReplaceOrRun: StoreInternals['guardReplaceOrRun'];
} {
  const resetRuntimeForProjectTransition = (opts: {
    bumpImportSeq: boolean;
    savedUndoDepth: number;
  }) => {
    h.cancelDraftSnapshot();
    rt.explicitSave = null;
    rt.pendingReplace = null;
    for (const toast of get().toasts) {
      if ((toast.tone === 'ok' && !toast.persistent) || toast.id === rt.nativeLargeDraftWarning?.id) {
        h.dismissToast(toast.id);
      }
    }
    rt.draftBlockedByFull = false;
    rt.shelfCapacityFreed = false;
    rt.draftFullWarnedGen = null;
    internals.cancelQueuedPreview();
    if (rt.imposeTimer !== null) {
      globalThis.clearTimeout(rt.imposeTimer);
      rt.imposeTimer = null;
    }
    get().clearSpotlight();
    h.clearPendingPatches();
    rt.pendingPreviewRefresh = false;
    rt.pendingReimpose = false;
    h.invalidateOutput();
    rt.loadingMoreBlocks.clear();

    rt.imposeSeq += 1;
    selection.resetSequences();
    if (opts.bumpImportSeq) {
      rt.importSeq += 1;
    }
    rt.textNavSeq = 0;
    rt.navAuthority = null;
    rt.bookOpeningUntouched = true;
    rt.textReadingBlockByNode.clear();
    rt.textDraftBases.clear();

    rt.savedRevision = rt.editRevision;
    rt.savedUndoDepth = opts.savedUndoDepth;
    rt.lastUndoDepth = opts.savedUndoDepth;
    rt.savedShelfEntry = null;
  };

  const closeProjectDialogsPatch = (): SliceStatePatch => ({
    activeModal: null,
    formatGuideOpen: false,
    ribbonSheetOpen: false,
    inspectorOpen: false,
    inspectorPeek: null,
    inspectorScrollTop: 0,
    phoneKeyBarActive: false,
    inspectorOpenSections: [],
    inspectorHasOpened: false,
    inspectorReveal: null,
    inspectorPrintReport: null,
    inspectorNudgeMaxLeading: null,
    inspectorNudgeMaxTracking: null,
    inspectorNudgeState: null,
    inspectorSeedOverride: null,
    inspectorOverrideDrafts: {},
    typographyPending: false,
    impositionPending: false,
    bookshelfOpen: false,
    exportPreflight: null,
    editTool: initialEditToolState(),
    acceptedWords: null,
    splitTool: initialSplitToolState(),
    pendingCombineFiles: null,
  });

  const projectResetBasePatch = (
    s: StudioStore,
    report: StructureReport | null,
  ): SliceStatePatch => ({
    assetVersion: s.assetVersion + 1,
    savingProject: false,
    browserSave: null,
    pendingReplace: null,
    ...closeProjectDialogsPatch(),
    selectedImageAssetId: null,
    tutorialStep: null,
    tutorialBookOpen: false,
    dismissedOversize: null,
    dryRunSummary: null,
    printPreparations: 0,
    exportedImposedPdfCount: 0,
    smartTypographyCount: 0,
    lastGroupedNode: null,
    focusedBlock: null,
    pendingTextScrollBlock: null,
    pendingVolumeId: null,
    textScrollPositions: {},
    textSelection: null,
    textRewrite: null,
    savingText: {},
    ...structureSlicePatch(report),
    volumeSettings: null,
    images: [],
    diagnostics: null,
    compiledPdfBytes: null,
    imposedOutput: null,
    reimposeOwed: false,
    lastError: null,
    lastOversizeError: null,
    activeSpreadPage: 1,
    activeSheetIndex: 0,
    textDrafts: {},
    textBlockErrors: {},
    hasUnsavedChanges: false,
  });

  const resetWorkspaceState = (nextCompileState: CompileState) => {
    rt.structureUnknownGen = null;
    rt.structureReadEpoch += 1;
    rt.structureUnknownEpoch = rt.structureReadEpoch;
    resetRuntimeForProjectTransition({ bumpImportSeq: true, savedUndoDepth: 0 });
    deps.browserDraftStore.releaseActiveDoc();
    selection.pick({
      volumeId: 1,
      nodeId: null,
      chapter: null,
      preview: null,
      report: null,
      bumpVolume: false,
      bumpNode: false,
      extra: (s) => ({
        ...projectResetBasePatch(s, null),
        detachedTextDrafts: nextCompileState === 'error' ? detachTextDrafts(s) : s.detachedTextDrafts,
        projectGen: s.projectGen + 1,
        activeShelfDocId: null,
        treeLimit: 200,
        compileState: nextCompileState,
        previewSpreadPage: 1,
        ribbonTab: 'file',
        canvasView: 'spread',
      }),
    });
  };

  /** After a book was closed or replaced: a tutorial record on it goes once no copy of it is left. */
  const forgetTutorialBookIfGone = (docId: string | null, wasTutorialBookOpen = false) => {
    const progress = get().tutorialProgress;
    if (wasTutorialBookOpen && progress?.status === 'active' && progress.bookId === '') {
      h.tutorial.retire();
      return;
    }
    if (!docId || get().bookshelf.some((b) => b.id === docId) || get().recoveredDraft?.id === docId) {
      return;
    }
    h.tutorial.forget(docId);
  };

  const { loadInitialSheets, selectVolume, switchBookForNode } = createBookNavigation(
    set, get, rt, deps, h, internals, selection,
  );

  const syncAfterProjectLoad: StoreInternals['syncAfterProjectLoad'] = async (
    report,
    preferredVolId = 1,
    opts,
  ) => {
    const client = get().client;
    if (!client) return false;
    const isPdf = report.source_kind === 'pdf';
    const nextGen = get().projectGen + 1;
    const wasTutorialBookOpen = get().tutorialBookOpen;
    const prevNativeDraftId =
      rt.shelf?.kind === 'local_bookshelf'
        ? (deps.browserDraftStore.getActiveDocId() ?? get().activeShelfDocId)
        : null;
    // Do not bump rt.importSeq here: syncAfterProjectLoad runs inside enqueueImport's own turn.
    resetRuntimeForProjectTransition({ bumpImportSeq: false, savedUndoDepth: report.undo_depth });
    rt.structureUnknownGen = null;
    rt.structureReadEpoch += 1;
    rt.structureUnknownEpoch = rt.structureReadEpoch;
    rt.savedShelfEntry = opts?.savedShelfEntry ?? null;

    const volId =
      report.volumes.find((v) => v.volume_id === preferredVolId)?.volume_id ??
      report.volumes[0]?.volume_id ??
      1;

    const firstNode = isPdf
      ? null
      : (report.volumes[0]?.first_node ?? findFirstLeafNodeId(report.tree));

    const preservedDocId = opts?.preserveDocId ?? null;
    // Publish the sample claim with its book. A later image/preview read can fail
    // even though the engine has already accepted the document.
    const entry = opts?.savedShelfEntry;
    if (entry || preservedDocId) h.tutorial.sync(false);
    const tutorialBookOpen = !isPdf && entry !== 'unknown' && matchesTutorialBook(
      get().tutorialProgress, entry?.id ?? preservedDocId, entry?.bookKey,
    );
    // The tree is clickable as soon as the structure is published below, so a node picked while
    // this load still awaits keeps its chapter and preview over the load's first-node replies.
    const openPick = selection.pick({
      volumeId: volId,
      nodeId: firstNode,
      chapter: null,
      preview: null,
      report,
      bumpVolume: false,
      bumpNode: false,
      extra: (s) => ({
        ...projectResetBasePatch(s, report),
        projectGen: nextGen,
        openingProject: false,
        activeShelfDocId: preservedDocId,
        tutorialBookOpen,
        browserSave: h.browserAutosaves() ? (opts?.skipInitialDraft ? 'saved' : 'pending') : null,
        compileState: isPdf ? 'imposing' : 'idle',
        ribbonTab: isPdf ? 'print' : 'design',
        canvasView: isPdf ? 'imposed' : 'spread',
      }),
    });
    if (wasTutorialBookOpen) {
      forgetTutorialBookIfGone(null, true);
    }
    if (opts?.markUnsaved) {
      h.markUnsaved();
    }

    if (prevNativeDraftId && prevNativeDraftId !== preservedDocId) {
      await deps.browserDraftStore.delete(prevNativeDraftId);
      forgetTutorialBookIfGone(prevNativeDraftId);
      if (get().projectGen !== nextGen) return false;
    }

    if (!preservedDocId && client.info.capabilities.draftRecovery) {
      const candidate = await deps.browserDraftStore.startNewDoc(
        () => get().projectGen === nextGen && !rt.disposed,
      );
      if (!candidate) return false;
      set({ activeShelfDocId: candidate });
    }
    // Preview or imposition failures must not strand a successfully imported book.
    if (!opts?.skipInitialDraft) h.scheduleDraftSnapshot(report.title, report.asset_bytes);

    const currentVolume = () => !rt.disposed && selection.isVolumePickCurrent(openPick);
    if (isPdf) {
      const ready = await loadInitialSheets(client, openPick, async (current) => {
        const [settings, assets, compiled] = await Promise.all([
          retryRead(() => client.getVolumeSettings(volId), current),
          retryRead(() => client.listLocalAssets(), current),
          retryRead(() => client.compileBook(volId, { fetchPdf: false }), current),
        ]);
        if (!current()) return;
        set({
          volumeSettings: h.withQueuedOptimistic(volId, settings),
          localAssets: assets,
          diagnostics: compiled.diagnostics,
          compiledPdfBytes: compiled.pdfBytes,
        });
      });
      if (!ready && currentVolume() && !get().volumeSettings) internals.requireLayoutRead();
      return ready;
    } else {
      try {
        const [settings, imgs, assets] = await Promise.all([
          retryRead(() => client.getVolumeSettings(volId), currentVolume),
          retryRead(() => client.inspectImages(volId), currentVolume),
          retryRead(() => client.listLocalAssets(), currentVolume),
        ]);
        if (get().projectGen !== nextGen) return false;
        if (!selection.isVolumePickCurrent(openPick)) {
          set({ localAssets: assets });
          return true;
        }
        set({ volumeSettings: h.withQueuedOptimistic(volId, settings), images: imgs, localAssets: assets });
        if (firstNode !== null) {
          const ch = await retryRead(
            () => client.readChapter(firstNode, 0, 80, STUDIO_READ_CHAPTER_OPTS),
            () => !rt.disposed && selection.isPickCurrent(openPick),
          );
          if (get().projectGen !== nextGen) return false;
          selection.showForPick(openPick, { chapter: ch });
        } else {
          selection.showForPick(openPick, { chapter: null });
        }
        // Fast initial single-chapter SVG preview so canvas shows real typography immediately.
        if (selection.isPickCurrent(openPick)) {
          try {
            const previewPick = selection.beginPreview({ pick: openPick, volumeId: volId });
            const previewPages = MEMORY_PROFILE_VIEW[get().memoryProfile].previewPages;
            const prev = await retryRead(
              () => client.previewChapterSvg(volId, firstNode ?? undefined, previewPages),
              () => !rt.disposed && selection.isPickCurrent(previewPick),
            );
            if (get().projectGen !== nextGen) return false;
            selection.showForPick(previewPick, {
              preview: prev,
              extra: { previewSpreadPage: 1 },
            });
          } catch {
            if (get().projectGen !== nextGen) return false;
            // Non-fatal if preview cannot render yet (e.g. empty chapter or missing font).
          }
        }
      } catch (err) {
        if (get().projectGen !== nextGen) return false;
        if (currentVolume() && !get().volumeSettings) internals.requireLayoutRead();
        h.reportProblem(err, null);
        return false;
      }
    }
    return get().projectGen === nextGen;
  };

  // Keep the previous sheets on screen during a PDF refresh. A failed refresh
  // must retire them, since the history step or preset already changed the book.
  const refreshPdfAfterWrite = async (client: QuireClient, volId: number, fromHistory: boolean) => {
    h.invalidateOutput();
    const seq = ++rt.imposeSeq;
    const unchanged = h.captureOutput();
    const current = () => unchanged() && get().activeVolumeId === volId && seq === rt.imposeSeq;
    try {
      const compiled = fromHistory && get().canvasView === 'imposed'
        ? await client.compileBook(volId, { fetchPdf: false })
        : await client.compileBook(volId);
      if (!current()) return false;
      const state = get();
      const restoreSheets = fromHistory && (state.canvasView === 'imposed' || state.imposedOutput !== null);
      if (restoreSheets) set({ compileState: 'imposing' });
      const imposed = restoreSheets && state.volumeSettings
        ? renderedSheets(state.volumeSettings, await client.imposePdf(volId))
        : null;
      if (!current()) return false;
      set((s) => ({
        diagnostics: compiled.diagnostics,
        compiledPdfBytes: imposed && s.memoryProfile === 'low_memory' ? null : compiled.pdfBytes,
        ...showSheets(s, imposed),
        compileState: 'ready',
      }));
      if (imposed?.plan) {
        rt.lastImposedMeta = {
          volumeId: volId,
          plan: imposed.plan,
          imposition: imposed.imposition,
          outputPdfPages: imposed.outputPdfPages,
          stale: false,
        };
      } else if (rt.lastImposedMeta?.volumeId === volId) {
        rt.lastImposedMeta = null;
      }
      return true;
    } catch (error) {
      if (!current()) return false;
      void internals.invalidateCompiled(false);
      set({ compileState: 'error' });
      throw error;
    }
  };

  // A split can move the selected chapter even if both volume IDs still exist.
  // Reading settings for the old ID alone cannot establish what to print.
  let missingStructureGen: number | null = null;
  const refreshStructureAndSettings: StoreInternals['refreshStructureAndSettings'] = async (
    volId,
    limit = get().treeLimit,
    opts,
  ) => {
    const client = get().client;
    if (!client) return null;
    const gen = get().projectGen;
    // Every caller has committed a mutation. Drop typeset output before any
    // follow-up read can fail. PDF history still needs its previous sheet view.
    if (!get().isPdfProject) void internals.invalidateCompiled(false);
    const previous = selection.snapshot();
    const startedAt = get().structure?.state_version;
    const current = () => !rt.disposed && get().projectGen === gen;
    let readEpoch = h.beginStructureRead();
    let report: StructureReport;
    try {
      report = deps.browserDraftStore.withShelfTitle(await retryRead(
        () => {
          readEpoch = h.beginStructureRead();
          return client.inspectStructure(0, limit);
        },
        current,
      ));
    } catch (error) {
      if (!current()) return null;
      missingStructureGen = gen;
      h.markStructureUnknown(gen);
      if (!opts?.recovery) {
        h.markUnsaved();
        if (h.browserAutosaves()) {
          const book = get().structure;
          if (book) h.scheduleDraftSnapshot(book.title, book.asset_bytes);
        }
      }
      if (get().structure?.state_version !== startedAt) throw error;
      if (get().isPdfProject) await internals.invalidateCompiled(false);
      else selection.showForPick(previous, { chapter: null, preview: null });
      throw error;
    }
    const latest = currentReport(get().structure, report);
    if (!current() || !latest) return null;
    report = latest;
    const stillLatest = () => current() && (get().structure?.state_version ?? 0) <= report.state_version;

    // Reconcile the active book and selected node only once the report arrives, so picks made
    // while the structure was read stay intact.
    const refreshed = selection.refreshInPlace({
      expectedGen: gen,
      report,
      preferredVolumeId: volId,
      selectResult: opts?.selectResult,
      fallbackNodeId: opts?.fallbackNodeId,
      removedNodeId: opts?.removedNodeId,
      // An unconfirmed write or a move another writer joined reads as a new change.
      extra: structureSlicePatch(report, !!opts?.fromHistory && !opts.historyEvicted),
    });
    const recoveredUnknown = missingStructureGen === gen || rt.structureUnknownGen === gen;
    const structuralMove =
      Boolean(refreshed.changed) ||
      Boolean(opts?.fromHistory) ||
      Boolean(opts?.selectResult) ||
      opts?.removedNodeId != null ||
      Boolean(opts?.changedChapters && opts.changedChapters.length > 0);
    if (structuralMove) {
      rt.navAuthority = null;
      if (opts?.changedChapters) {
        for (const cid of opts.changedChapters) rt.textReadingBlockByNode.delete(cid);
      }
    }
    if (!opts?.recovery) {
      if (opts?.fromHistory) {
        h.syncHistoryDirty(report.undo_depth, opts.historyEvicted);
      } else {
        h.markUnsaved();
      }
      const fresh = h.noteStructureFresh(gen, report, { readEpoch, schedule: false });
      if (fresh && missingStructureGen === gen) missingStructureGen = null;
      if (h.browserAutosaves() || fresh) {
        h.scheduleDraftSnapshot(report.title, report.asset_bytes);
      }
    } else {
      const fresh = h.noteStructureFresh(gen, report, { readEpoch, rescheduleIfDirty: recoveredUnknown });
      if (fresh && missingStructureGen === gen) missingStructureGen = null;
    }

    const { pick, leafId, needsChapter } = refreshed;
    const nextVolId = pick.volumeId;
    const loaded = get().activeChapter;
    const readText = leafId !== undefined &&
      (needsChapter || opts?.recovery || opts?.fromHistory || opts?.changedChapters?.includes(leafId));
    try {
      const [settings, imgs, chapter] = await Promise.all([
        client.getVolumeSettings(nextVolId),
        client.inspectImages(nextVolId),
        readText
          ? h.runAction((c) => rereadChapter(c, leafId, loaded))
          : undefined,
      ]);
      if (!stillLatest()) return null;
      if (selection.isVolumePickCurrent(pick) && (get().volumeSettings?.state_version ?? 0) <= settings.state_version) {
        set({ volumeSettings: h.withQueuedOptimistic(nextVolId, settings), images: imgs });
      }
      if (chapter !== undefined) selection.showForPick(pick, { chapter });
    } catch (error) {
      if (!stillLatest() || !selection.isVolumePickCurrent(pick)) return null;
      internals.requireLayoutRead();
      if (get().isPdfProject) await internals.invalidateCompiled(false);
      else selection.showForPick(pick, { chapter: null, preview: null });
      throw error;
    }
    if (get().isPdfProject && !(await refreshPdfAfterWrite(client, nextVolId, !!opts?.fromHistory))) {
      return null;
    }
    return report;
  };

  const ensureBookSelection = () => {
    const { projectGen, activeVolumeId } = get();
    if (missingStructureGen !== projectGen) return true;
    return h.runAction(() => refreshStructureAndSettings(
      undefined, get().treeLimit, { recovery: true },
    )).then((report) => !!report && h.isStillActive(projectGen, activeVolumeId));
  };

  // Superseding an unread file must never invalidate an import already running in the engine.
  let fileSelection = 0;
  const beginFileSelection = (canReceive: (state: StudioState) => boolean) => {
    const intent = ++fileSelection;
    const { projectGen } = get();
    return () => !rt.disposed && intent === fileSelection && projectGen === get().projectGen && canReceive(get());
  };

  const readFileBytes = async (file: Blob, current: () => boolean) => {
    try {
      return await readLocalFile(file);
    } catch (error) {
      if (current()) h.reportProblem(error, null);
      return null;
    }
  };

  const enqueueImport = (fn: (isLatest: () => boolean) => Promise<boolean>): Promise<boolean> => {
    const mySeq = ++rt.importSeq;
    const run = async (): Promise<boolean> => {
      if (rt.importSeq !== mySeq) return false;
      return fn(() => rt.importSeq === mySeq);
    };
    const next = rt.importQueue.then(run, run);
    rt.importQueue = next;
    return next;
  };

  const hasUnsavedWork = () => {
    const s = get();
    return s.hasUnsavedChanges || Object.keys(s.textDrafts).length > 0 || h.hasPendingPatches();
  };

  const startOpening = (changeBook: () => Promise<boolean>) => {
    if (rt.opening) return Promise.resolve(false);
    const done = changeBook().finally(() => {
      rt.opening = null;
      // A rejected file leaves its predecessor and any uncommitted text in place.
      if (get().openingProject) set({ openingProject: false });
    });
    rt.opening = done;
    set({ openingProject: true });
    return done;
  };

  // Home, Close and every way of opening a book cross the same save boundary.
  // Only unapplied text, an explicit deletion or a failed save can lose browser work.
  const guardReplaceOrRun: StoreInternals['guardReplaceOrRun'] = async (
    incomingName,
    changeBook,
    { stillRequested = () => true, checkpointBookId } = {},
  ): Promise<boolean> => {
    // A delayed Home or Open cannot dismiss a newer task, including the
    // unsaved file list and settings of another Combine dialog.
    const {
      projectGen, activeModal, pendingCombineFiles, bookshelfOpen, settingsOpen, formatGuideOpen, exportPreflight, route,
    } = get();
    const current = () => {
      const now = get();
      return !rt.disposed && now.projectGen === projectGen && now.route === route && !now.serverStopped &&
        now.activeModal === activeModal && now.pendingCombineFiles === pendingCombineFiles &&
        now.bookshelfOpen === bookshelfOpen && now.settingsOpen === settingsOpen &&
        now.formatGuideOpen === formatGuideOpen && now.exportPreflight === exportPreflight;
    };
    // Once the engine has accepted a replacement, it must publish the matching
    // shelf id before another drop can run, even if that next file is invalid.
    if (rt.opening) {
      if (incomingName !== undefined) return false;
      // Home is available as soon as the book appears, before its first preview finishes.
      await rt.opening;
    }
    if (!current() || get().pendingReplace) return false;
    const action = () => {
      if (rt.opening) return Promise.resolve(false);
      return incomingName === undefined ? changeBook() : startOpening(changeBook);
    };
    const { structure } = get();
    if (!structure) return action();
    // A prompt owns one continuation. A late reply must never accept a new
    // request, even when it names the same file and the book hasn't changed.
    const ask = (browserReason?: NonNullable<StudioStore['pendingReplace']>['browserReason']) => {
      // Saving can prune the very checkpoint the user wants to restore. After an
      // uncertain save we may no longer know which library entry owns the book.
      const restoringCheckpoint = checkpointBookId !== undefined &&
        (rt.savedShelfEntry === 'unknown' || checkpointBookId === rt.savedShelfEntry?.id);
      const request: NonNullable<StudioStore['pendingReplace']> = {
        kind: incomingName === undefined ? 'close' : 'replace',
        title: structure.title || deps.i18n.t('app.untitled'),
        incomingName,
        browserReason,
        restoringCheckpoint,
      };
      const ownsPrompt = () => current() && get().pendingReplace === request;
      rt.pendingReplace = async (choice) => {
        if (!ownsPrompt() || rt.explicitSave || rt.opening) return false;
        const drafts = get().textDrafts;
        const unchanged = h.captureWriteRequest();
        if (choice === 'save') {
          if (restoringCheckpoint || Object.keys(drafts).length || !(await get().saveToBookshelf())) return false;
          if (hasUnsavedWork() || rt.savedRevision !== rt.editRevision) return false;
        } else if (browserReason === 'text') {
          // Discard applies only to the paragraphs. Preserve the applied edits
          // or ask separately before losing them too.
          const saved = await flushWorkingCopy();
          if (!ownsPrompt() || drafts !== get().textDrafts) return false;
          if (!saved) return get().browserSave === 'failed' ? ask('storage') : false;
        }
        if (!ownsPrompt() || !unchanged() || drafts !== get().textDrafts ||
            rt.explicitSave || h.pendingBookWrites()) return false;
        get().cancelPendingReplace();
        return action();
      };
      set({ pendingReplace: request });
      return false;
    };
    const flushWorkingCopy = () => {
      if (get().browserSave === 'saved' && rt.editRevision === rt.savedRevision &&
          !h.hasPendingPatches() && !h.pendingBookWrites()) {
        return true;
      }
      return h.withBusy(deps.i18n.t('busy.browserSave'), h.flushBrowserSave, 'structural');
    };

    // Wait for already submitted edits and a Save immediately followed by Home.
    const saving = rt.explicitSave;
    const pending = h.pendingBookWrites();
    if (pending) await pending;
    const confirmed = !saving || await saving;
    if (!current() || rt.opening || rt.explicitSave || get().pendingReplace || !stillRequested()) return false;
    if (!h.browserAutosaves()) return !confirmed || hasUnsavedWork() ? ask() : action();
    if (get().browserSave === 'deleted' && !h.hasPendingPatches()) return ask('deleted');
    const drafts = get().textDrafts;
    if (Object.keys(drafts).length) return ask('text');
    // A later edit can supersede Save while its working copy is still pending.
    if (!confirmed && get().browserSave === 'failed') return ask('storage');
    const saved = flushWorkingCopy();
    if (saved === true) return action();
    const ok = await saved;
    if (!current() || rt.opening || rt.explicitSave || get().pendingReplace ||
        drafts !== get().textDrafts || !stillRequested()) return false;
    if (!ok) return get().browserSave === 'failed' ? ask('storage') : false;
    return hasUnsavedWork() || h.pendingBookWrites() ? false : action();
  };

  const announceImportedReport = (report: StructureReport) => {
    if (report.source_kind === 'pdf') {
      const pp = report.pdf_source?.page_count ?? 0;
      h.pushToast('ok', deps.i18n.tp('toast.importedPages', pp, { title: report.title }));
    } else {
      const count =
        report.volumes.reduce((sum, v) => sum + v.chapter_count, 0) || report.chapter_count;
      // A book that reads as one long chapter offers Split Chapters right where the import lands.
      h.pushToast(
        'ok',
        deps.i18n.tp('toast.importedChapters', count, { title: report.title }),
        report.single_chapter_split_hint
          ? { label: deps.i18n.t('chapterSplit.title'), onClick: () => get().openSplitChapters() }
          : undefined,
      );
    }
  };

  const checkBrowserFileSizeLimit = (
    client: QuireClient,
    file: File,
    kind: 'manuscript' | 'pdf' | 'archive',
  ) => {
    const bounds = get().structure?.bounds.import ?? client.info.importBounds;
    checkBrowserImportFileSize(client.info.mode, bounds, file, kind);
  };

  const importSingleFile = (
    file: File,
    kind: 'manuscript' | 'pdf' | 'archive',
    busyLabel: string,
    loadBytes: (client: QuireClient, bytes: Uint8Array) => Promise<StructureReport>,
    loadFile?: (client: QuireClient, file: File) => Promise<StructureReport> | null,
    onLoaded?: (report: StructureReport) => void,
  ) =>
    enqueueImport(async (isLatest) => {
      const ok = await h.runAction(
        async (client) => {
          checkBrowserFileSizeLimit(client, file, kind);
          let report: StructureReport;
          const streamed = loadFile?.(client, file) ?? null;
          if (streamed) {
            report = await streamed;
          } else {
            const bytes = await readFileBytes(file, isLatest);
            if (!bytes || !isLatest()) return false;
            report = await loadBytes(client, bytes);
          }
          if (!isLatest()) return false;
          set({ recoveredDraft: null, treeLimit: 200, tutorialStep: null });
          if (!(await syncAfterProjectLoad(report, 1)) || !isLatest()) {
            return false;
          }
          onLoaded?.(report);
          return true;
        },
        busyLabel,
        'open',
      );
      return ok === true;
    });

  const importManuscriptDirect = (file: File) =>
    importSingleFile(
      file,
      'manuscript',
      deps.i18n.t('busy.importEpub', { name: file.name }),
      (client, bytes) => client.importManuscript(file.name, bytes),
      (client, f) => client.importManuscriptFile ? client.importManuscriptFile(f) : null,
      announceImportedReport,
    );

  // The page-break lesson starts from isolated lines, so the sample opens with the widow guard
  // off. Writing the setting adds an Undo entry; reopening the book from its own archive keeps
  // the setting and starts the history empty, as a saved book would.
  const importTutorialBook = (file: File) =>
    importSingleFile(file, 'manuscript', deps.i18n.t('busy.tutorial'), async (client, bytes) => {
      const imported = await client.importManuscript(file.name, bytes);
      const volumeId = imported.volumes[0]?.volume_id;
      if (volumeId === undefined) return imported;
      await client.setTypography(volumeId, { widow_orphan_control: false });
      return client.loadProjectArchive(file.name, await client.exportProjectArchive());
    });

  const importManuscriptsDirect = (files: File[], options?: CombineInput) =>
    enqueueImport(async (isLatest) => {
      const ok = await h.runAction(
        async (client) => {
          const payload: Array<{ filename: string; bytes: Uint8Array }> = [];
          for (const file of files) {
            const bytes = await readFileBytes(file, isLatest);
            if (!bytes || !isLatest()) return false;
            payload.push({ filename: file.name, bytes });
          }
          const report = await client.importManuscripts(payload, options);
          if (!isLatest()) return false;
          set({ recoveredDraft: null, treeLimit: 200, tutorialStep: null });
          if (!(await syncAfterProjectLoad(report, 1)) || !isLatest()) {
            return false;
          }
          announceImportedReport(report);
          return true;
        },
        deps.i18n.tp('busy.combineManuscripts', files.length, { count: files.length }),
        'open',
      );
      return ok === true;
    });

  const importPdfDirect = (file: File) =>
    importSingleFile(
      file,
      'pdf',
      deps.i18n.t('busy.importPdf', { name: file.name }),
      (client, bytes) => client.importPdf(file.name, bytes),
      (client, f) => client.importPdfFile ? client.importPdfFile(f) : null,
      announceImportedReport,
    );

  const loadArchiveDirect = (file: File) =>
    importSingleFile(
      file,
      'archive',
      deps.i18n.t('busy.openArchive', { name: file.name }),
      (client, bytes) => client.loadProjectArchive(file.name, bytes),
      (client, f) => client.loadProjectArchiveFile ? client.loadProjectArchiveFile(f) : null,
      (report) => {
        const loaded = deps.i18n.t('toast.loadedArchive', { title: report.title });
        const toast = openedBookToast(report.structured_warnings, loaded, deps.i18n);
        h.pushToast(toast.tone, toast.message);
      },
    );

  const tutorialDraftToReplace = ({ tutorialProgress, recoveredDraft }: StudioState) =>
    h.browserAutosaves() || matchesTutorialBook(tutorialProgress, recoveredDraft?.id)
      ? tutorialProgress?.bookId : undefined;

  const launchTutorial = async (replace: TutorialProgress | null) => {
    // One busy span covers download + import so the canvas card does not blink between them.
    await h.withBusy(
      deps.i18n.t('busy.tutorial'),
      async () => {
        let file: File;
        try {
          file = await deps.fetchTutorialFile();
        } catch (err) {
          h.reportProblem(
            err,
            deps.i18n.t('busy.tutorial'),
            deps.i18n.t('tour.loadFailed'),
          );
          return;
        }
        // Restart retires the working draft. A native library save belongs to the user.
        if (!h.tutorial.sync()) return;
        const replacedDraftId = replace?.bookId;
        // Only cancel in-flight work and bump projectGen once the tutorial bytes are ready
        // to import, so a failed download leaves the currently open book intact.
        rt.imposeSeq += 1;
        if (rt.imposeTimer !== null) {
          globalThis.clearTimeout(rt.imposeTimer);
          rt.imposeTimer = null;
        }
        rt.pendingPreviewRefresh = false;
        rt.pendingReimpose = false;
        set((s) => ({
          ...closeProjectDialogsPatch(),
          settingsOpen: false,
          printPreparations: 0,
          projectGen: s.projectGen + 1,
        }));
        // switchCanvasView also leaves the Print tab before import so ImposedSheetView
        // cannot trigger a competing auto-impose while the tutorial book loads.
        get().switchCanvasView('spread', { syncPosition: false });
        if (await importTutorialBook(file)) {
          const bookId = get().activeShelfDocId ?? '';
          const gen = get().projectGen;
          if (replacedDraftId && replacedDraftId !== bookId && get().tutorialProgress === replace) {
            // The old source can change while we fetch the sample or wait for its lock.
            await deps.browserDraftStore.delete(replacedDraftId, () =>
              !rt.disposed && get().projectGen === gen && get().tutorialProgress === replace && h.tutorial.current());
            if (h.browserAutosaves()) await h.refreshShelfState();
          }
          if (rt.disposed || get().projectGen !== gen) return;
          if (!h.tutorial.update({
            v: 3,
            bookId,
            step: 1,
            total: TUTORIAL_STEP_COUNT,
            status: 'active',
            updatedAt: Date.now(),
          })) return;
          set((s) => ({
            canvasView: 'spread',
            tutorialRunId: s.tutorialRunId + 1,
            tutorialStep: 0,
            tutorialBookOpen: true,
          }));
        }
      },
      'structural',
    );
    return get().tutorialBookOpen;
  };

  // Only a deliberate restart supplies a copy to replace. Continue never retires a book.
  const startLesson = (replace: TutorialProgress | null) => {
    return guardReplaceOrRun(deps.i18n.t('bookshelf.tutorialTitle'), () => launchTutorial(replace));
  };

  // Browser working copies and native recovery drafts share this store. A native library save
  // never passes through it. An unavailable listing is not proof that a saved copy is gone.
  const deleteTutorialDraft = async (id: string, current: () => boolean): Promise<boolean> => {
    const res = await deps.browserDraftStore.delete(id, current);
    if (res.kind === 'deleted' || res.kind === 'not_found') return true;
    // Losing the lesson also vetoes the delete. The session explains that change once.
    if (!current()) return false;
    if (res.kind !== 'error') {
      h.pushToast('warn', deps.i18n.t(
        res.kind === 'conflict' ? 'toast.browserSaveConflict' : 'toast.draftOpenInAnotherTab',
      ));
      return false;
    }
    const listed = await deps.browserDraftStore.list();
    if (!current()) return false;
    if (listed.kind === 'ok' && !listed.entries.some((e) => e.id === id)) return true;
    // A fresh, memory-only sample still needs an exit if storage is completely unavailable.
    const s = get();
    if (listed.kind !== 'ok' && s.tutorialBookOpen && s.browserSave !== 'saved' &&
        !s.bookshelf.some((e) => e.id === id) && s.recoveredDraft?.id !== id) return true;
    h.reportProblem(res.error ?? new Error(deps.i18n.t('toast.draftStorageUnavailable')), null);
    return false;
  };

  const actions: ProjectLifecycleSliceActions = {
    discardDetachedTextDraft: (id) => {
      const { detachedTextDrafts } = get();
      const kept = detachedTextDrafts.filter((draft) => draft.id !== id);
      if (kept.length === detachedTextDrafts.length) return false;
      set({ detachedTextDrafts: kept });
      return true;
    },

    closeProject: async () => {
      const client = get().client;
      const wasTutorialBookOpen = get().tutorialBookOpen;
      const prevNativeDraftId =
        rt.shelf?.kind === 'local_bookshelf'
          ? (deps.browserDraftStore.getActiveDocId() ?? get().activeShelfDocId)
          : null;
      const closedBrowserDocId =
        rt.shelf?.kind === 'browser_storage'
          ? (deps.browserDraftStore.getActiveDocId() ?? get().activeShelfDocId)
          : null;
      resetWorkspaceState('idle');
      if (client) {
        // Advance `importSeq` so any earlier queued import is skipped, and serialize backend close
        // through `rt.importQueue` so a subsequent import/open always starts after `POST /api/close`
        // completes instead of racing with `FileStore::revoke_session`.
        ++rt.importSeq;
        const run = async (): Promise<void> => {
          try {
            await client.closeProject();
          } catch {
            // Best-effort engine cleanup after UI workspace reset.
          }
        };
        const next = rt.importQueue.then(run, run);
        rt.importQueue = next;
        await next;
      }
      if (rt.disposed) return;
      // A native recovery draft is removed on close. Browser books stay on the shelf.
      if (rt.shelf?.kind === 'browser_storage') {
        // A failed listing says nothing about whether the last save survived.
        if (await h.refreshShelfState()) forgetTutorialBookIfGone(closedBrowserDocId, wasTutorialBookOpen);
      } else if (prevNativeDraftId) {
        await deps.browserDraftStore.delete(prevNativeDraftId);
        await h.refreshNativeRecoveryDraft();
        forgetTutorialBookIfGone(prevNativeDraftId, wasTutorialBookOpen);
      } else if (wasTutorialBookOpen) {
        forgetTutorialBookIfGone(null, true);
      }
    },

    requestCloseProject: () => {
      if (!get().structure) return;
      void guardReplaceOrRun(undefined, async () => {
        await get().closeProject();
        return true;
      });
    },

    confirmPendingReplace: async (choice) => {
      const confirm = rt.pendingReplace;
      const request = get().pendingReplace;
      if (!confirm || !request) return false;
      rt.pendingReplace = null;
      try {
        return await confirm(choice);
      } finally {
        // Only the same, still open prompt may retry.
        if (get().pendingReplace === request) rt.pendingReplace = confirm;
      }
    },

    cancelPendingReplace: () => {
      rt.pendingReplace = null;
      set({ pendingReplace: null });
    },

    importManuscript: (file: File) =>
      guardReplaceOrRun(file.name, () => importManuscriptDirect(file)),

    openCombineImport: (files: File[]) => {
      if (files.length === 0) return;
      if (files.length === 1) {
        void get().importDroppedFile(files[0]!);
        return;
      }
      set({ pendingCombineFiles: Array.from(files) });
    },

    closeCombineImport: () => {
      set({ pendingCombineFiles: null });
    },

    importManuscripts: (files: File[], options?: CombineInput) => {
      if (files.length === 0) return Promise.resolve(false);
      const label =
        options?.title?.trim() ||
        deps.i18n.tp('combine.incomingFiles', files.length, { count: files.length });
      // Publishing the new structure closes this batch through projectResetBasePatch.
      // While its preview loads, pendingCombineFiles may already belong to the next batch.
      return guardReplaceOrRun(label, () => importManuscriptsDirect(files, options));
    },

    appendManuscript: async (file: File, options?: AppendInput, canReceive = () => true) => {
      const current = beginFileSelection(canReceive);
      await h.waitForPendingPatches();
      const startState = get();
      if (!startState.structure || !startState.capabilities.can_typeset || !current()) return false;
      const gen = startState.projectGen;
      const prevChapters = startState.structure.chapter_count;
      const prevUndoDepth = startState.structure.undo_depth;
      const ok = await h.whileBooksChange(() =>
        h.runAction(
          async (client) => {
            checkBrowserFileSizeLimit(client, file, 'manuscript');
            const bytes = await readFileBytes(file, current);
            if (!bytes || !current()) return false;
            const report = await h.writeBook(client, () => client.appendManuscript(file.name, bytes, options));
            if (gen !== get().projectGen) return false;
            if (report.undo_depth !== prevUndoDepth + 1) {
              rt.savedUndoDepth = null;
            }
            set((s) => ({ assetVersion: s.assetVersion + 1 }));
            const refreshed = await internals.refreshStructureAndSettings(
              undefined,
              Math.max(get().treeLimit, report.tree.length),
            );
            if (!refreshed || gen !== get().projectGen) return false;
            await internals.invalidateCompiled(true);
            const added = Math.max(1, report.chapter_count - prevChapters);
            h.pushToast(
              'ok',
              deps.i18n.tp('toast.appendedManuscript', added, {
                name: file.name,
                count: added,
              }),
            );
            const notice = formatBookChanges(report.structured_warnings ?? [], deps.i18n);
            if (notice) h.pushToast('warn', notice);
            return true;
          },
          deps.i18n.t('busy.appendManuscript', { name: file.name }),
          'structural',
        ),
      );
      return ok === true;
    },

    importPdf: (file: File) => guardReplaceOrRun(file.name, () => importPdfDirect(file)),

    loadArchive: async (file: File) => {
      await guardReplaceOrRun(file.name, () => loadArchiveDirect(file));
    },

    importDroppedFile: (file) => get().importDroppedFiles([file]),

    importDroppedFiles: async (files, canReceive = () => true) => {
      if (!files.length || rt.disposed || !canReceive(get())) return;
      const current = beginFileSelection(canReceive);
      if (files.length > 1) {
        get().openCombineImport(Array.from(files));
        return;
      }
      const file = files[0]!;
      const head = await readFileBytes(file.slice(0, 1024), current);
      if (!head || !current()) return;
      const kind = sniffDroppedFileKind(file.name, head);
      await guardReplaceOrRun(file.name, () => {
        if (kind === 'archive') return loadArchiveDirect(file);
        if (kind === 'pdf') return importPdfDirect(file);
        return importManuscriptDirect(file);
      }, { stillRequested: current });
    },

    stageReplaceManuscript: async (
      filename: string,
      bytes: Uint8Array,
      options?: Partial<ReplaceManuscriptStageOptions>,
    ): Promise<ReplaceManuscriptStageReport | null> => {
      const genAtStart = get().projectGen;
      await h.waitForPendingPatches();
      const s = get();
      if (s.projectGen !== genAtStart || !s.structure || !s.capabilities.can_typeset) {
        return null;
      }
      return h.runAction(
        async (client) => {
          const report = await client.stageReplaceManuscript(filename, bytes, options);
          if (get().projectGen !== genAtStart) {
            void client.discardReplaceManuscript(report.stage_id).catch(() => {});
            return null;
          }
          return report;
        },
        deps.i18n.t('busy.stageReplaceSource', { name: filename }),
        'structural',
      );
    },

    applyReplaceManuscript: async (
      args: ApplyReplaceManuscriptArgs,
    ): Promise<ApplyReplaceManuscriptResult> => {
      const genAtStart = get().projectGen;
      await h.waitForPendingPatches();
      const startState = get();
      if (
        startState.projectGen !== genAtStart ||
        !startState.structure ||
        !startState.capabilities.can_typeset
      ) {
        return { ok: false };
      }
      const prevUndoDepth = startState.structure.undo_depth;
      let errorCode: string | undefined;
      const ok = await h.whileBooksChange(() =>
        h.runAction(
          async (client) => {
            let report: StructureReport;
            try {
              // The engine can accept a new manuscript even when the reply is lost.
              // Retire before recovery reads publish it or schedule another autosave.
              const retireSample = () => {
                if (!rt.disposed && get().projectGen === genAtStart) h.tutorial.sourceReplaced();
              };
              report = await h.writeBook(client, async () => {
                try {
                  const replaced = await client.applyReplaceManuscript(args);
                  retireSample();
                  return replaced;
                } catch (error) {
                  if (outcomeUnknown(error)) retireSample();
                  throw error;
                }
              });
            } catch (err) {
              if (err instanceof QuireError) {
                errorCode = err.code;
                // Stale preview auto-restages cleanly in ReplaceSourceDialog with an inline notice.
                if (err.code === 'stale_preview') return false;
              }
              throw err;
            }
            if (get().projectGen !== genAtStart) return false;
            if (report.undo_depth !== prevUndoDepth + 1) {
              rt.savedUndoDepth = null;
            }
            h.clearTextDrafts();
            // The replacement can reuse node IDs for entirely different text.
            selection.refreshInPlace({
              expectedGen: genAtStart,
              bumpNode: true,
              chapter: null,
            });
            set((s) => ({
              assetVersion: s.assetVersion + 1,
              ...closeModalPatch(s, 'replaceSource'),
              textBlockErrors: {},
              textSelection: null,
              inspectorOverrideDrafts: {},
              inspectorSeedOverride: null,
              editTool: {
                ...s.editTool,
                skippedKeys: [],
                skipsResetChapter: null,
                currentOccurrenceKey: null,
                nodeMatchCounts: {},
                activeChapterMarks: {},
                rescanToken: s.editTool.rescanToken + 1,
                rescanNodeId: null,
              },
            }));
            const refreshed = await internals.refreshStructureAndSettings(
              undefined,
              Math.max(get().treeLimit, report.tree.length),
            );
            if (!refreshed || get().projectGen !== genAtStart) return false;
            await internals.refreshLoadedChapter(client);
            if (get().projectGen !== genAtStart) return false;
            await internals.invalidateCompiled(true);
            h.pushToast(
              'ok',
              deps.i18n.tp('toast.replacedManuscriptSource', refreshed.chapter_count, {
                count:
                  deps.i18n.formatNumber?.(refreshed.chapter_count, 0) ??
                  String(refreshed.chapter_count),
              }),
            );
            const notice = formatBookChanges(report.structured_warnings ?? [], deps.i18n);
            if (notice) h.pushToast('warn', notice);
            return true;
          },
          deps.i18n.t('busy.applyReplaceSource'),
          'structural',
        ),
      );
      return ok === true ? { ok: true } : { ok: false, code: errorCode };
    },

    discardReplaceManuscript: async (stageId?: string): Promise<void> => {
      const client = get().client;
      if (!client) return;
      try {
        await client.discardReplaceManuscript(stageId);
      } catch {
        // Best-effort cleanup when closing the dialog or switching projects.
      }
    },

    loadMoreTreeNodes: async () => {
      const gen = get().projectGen;
      const nextLimit = get().treeLimit + 300;
      set({ treeLimit: nextLimit });
      await h.runAction(async (client) => {
        const readEpoch = h.beginStructureRead();
        const report = deps.browserDraftStore.withShelfTitle(await client.inspectStructure(0, nextLimit));
        const latest = currentReport(get().structure, report);
        if (!rt.disposed && get().projectGen === gen && latest) {
          set(structureSlicePatch(latest));
          h.noteStructureFresh(gen, latest, { readEpoch });
        }
      });
    },

    loadAllTreeNodes: async (): Promise<StructureReport | null> => {
      const cur = get().structure;
      if (!cur) return null;
      if (!cur.tree_truncated) return cur;
      const gen = get().projectGen;
      // total_nodes counts every literary node, so this limit always covers the whole tree.
      const targetLimit = Math.max(get().treeLimit, cur.total_nodes + 1);
      return h.runAction(async (client) => {
        const readEpoch = h.beginStructureRead();
        const report = deps.browserDraftStore.withShelfTitle(await client.inspectStructure(0, targetLimit));
        const latest = currentReport(get().structure, report);
        if (rt.disposed || get().projectGen !== gen || !latest) return null;
        set({ treeLimit: Math.max(targetLimit, get().treeLimit), ...structureSlicePatch(latest) });
        h.noteStructureFresh(gen, latest, { readEpoch });
        return latest;
      });
    },

    selectVolume: async (volumeId) => {
      await selectVolume(volumeId);
    },

    startTutorial: async () => {
      // Save & Open may discover another recovery draft. Only retire the
      // working copy covered by the original restart confirmation.
      const draftId = tutorialDraftToReplace(get());
      set({ ...closeProjectDialogsPatch(), settingsOpen: false });
      await startLesson(draftId ? get().tutorialProgress : null);
    },

    resumeTutorial: async () => {
      const progress = get().tutorialProgress;
      if (progress?.status !== 'active' || !h.tutorial.sync()) return false;
      const gen = get().projectGen;
      const current = () => !rt.disposed && get().projectGen === gen && get().tutorialProgress === progress;
      const findEntry = () => get().bookshelf.find((b) => matchesTutorialBook(progress, b.id, b.bookKey));
      const fromDraft = () => matchesTutorialBook(progress, get().recoveredDraft?.id);
      // A missing cached entry may be a failed listing, or a first save in another tab.
      if (progress.bookId && !findEntry() && !fromDraft()) {
        const listed = await h.refreshShelfState();
        if (!current()) return false;
        const recovery = h.browserAutosaves() || findEntry() ? 'ready'
          : await h.refreshNativeRecoveryDraft(undefined, progress.bookId);
        if (!current() || !h.tutorial.sync()) return false;
        if (!listed || recovery !== 'ready') {
          h.pushToast('warn', deps.i18n.t(recovery === 'locked' ? 'toast.draftOpenInAnotherTab' : 'toast.draftStorageUnavailable'));
          return false;
        }
      }
      const entry = findEntry();
      if (!entry && !fromDraft()) return startLesson(null);
      const opened = entry
        ? await get().openFromBookshelf(entry.id, { bookKey: entry.bookKey })
        : await get().restoreDraft(progress.bookId);
      if (!opened || !h.tutorial.sync() || get().tutorialProgress !== progress || !get().tutorialBookOpen) return false;
      set((s) => ({
        tutorialRunId: s.tutorialRunId + 1,
        tutorialStep: progress.step - 1,
        tutorialBookOpen: true,
      }));
      return true;
    },

    removeTutorial: async () => {
      const { projectGen, tutorialRunId } = get();
      // Save can move this lesson from a recovery draft to the library. Let it publish
      // the entry before checking ownership, and never transfer a removal to a new visit.
      const saving = rt.explicitSave;
      if (saving && (!await saving || rt.disposed || get().savingProject ||
          get().projectGen !== projectGen || get().tutorialRunId !== tutorialRunId)) return false;
      const { tutorialProgress: progress, structure } = get();
      if (progress?.status !== 'active' || (structure && !get().tutorialBookOpen)) return false;
      const sameRun = () => !rt.disposed && get().projectGen === projectGen &&
        get().tutorialRunId === tutorialRunId && get().tutorialProgress === progress &&
        (!structure || get().tutorialBookOpen);
      const current = () => sameRun() && h.tutorial.current();
      const reconcile = async () => {
        if (sameRun() && !h.tutorial.sync()) await h.refreshShelfState();
      };

      await h.waitForOutput();
      if (!current()) {
        await reconcile();
        return false;
      }
      const browser = rt.shelf?.kind === 'browser_storage';
      const librarySave = !browser && (progress.bookKey ||
        get().bookshelf.some((b) => matchesTutorialBook(progress, b.id, b.bookKey)));
      const draftId = structure
        ? deps.browserDraftStore.getActiveDocId() ?? get().activeShelfDocId
        : librarySave ? null : progress.bookId;
      const { textDrafts, browserSave } = get();
      const revision = rt.editRevision;
      if (structure) h.cancelDraftSnapshot();
      const removed = !draftId || await deleteTutorialDraft(draftId, current);
      if (!sameRun()) return false;
      const edited = rt.editRevision !== revision || get().textDrafts !== textDrafts;
      if (!removed || edited || !current()) {
        // A late edit keeps both the book and the link needed to resume it.
        if (structure && (edited || removed || browserSave === 'pending' || get().hasUnsavedChanges)) {
          h.scheduleDraftSnapshot(structure.title, structure.asset_bytes);
        }
        await reconcile();
        return false;
      }

      if (!h.tutorial.retire()) return false;
      if (structure) await get().closeProject();
      else if (browser) await h.refreshShelfState();
      else await h.refreshNativeRecoveryDraft();
      return true;
    },

    requestTutorial: () => {
      // Save & Open already confirms replacing an edited native book. Only a
      // separate recovery draft can also be lost. Library copies stay put.
      const state = get();
      const nativeBook = state.structure && !h.browserAutosaves();
      const separateDraft = !onTutorialBook(state) && tutorialDraftToReplace(state);
      const willConfirm = nativeBook && hasUnsavedWork() && !separateDraft;
      if (!willConfirm && (nativeBook || state.tutorialProgress?.bookId)) {
        state.setTutorialConfirmOpen(true);
      } else {
        void state.startTutorial();
      }
    },
  };

  return {
    actions,
    resetWorkspaceState,
    syncAfterProjectLoad,
    refreshStructureAndSettings,
    ensureBookSelection,
    switchBookForNode,
    enqueueImport,
    guardReplaceOrRun,
  };
}
