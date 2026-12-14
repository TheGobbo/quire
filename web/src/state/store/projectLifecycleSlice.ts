import { formatStructuredWarning } from '@/client/humanizeError';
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
import {
  clearTutorialProgress,
  matchesTutorialBook,
  TUTORIAL_STEP_COUNT,
} from '@/features/tutorial/progress';
import {
  STUDIO_READ_CHAPTER_OPTS,
  cacheCompiledVolume,
  closeModalPatch,
  commitTutorialProgress,
  forgetTutorialBook,
  findFirstLeafNodeId,
  initialEditToolState,
  MEMORY_PROFILE_VIEW,
  sniffDroppedFileKind,
  structureSlicePatch,
} from './helpers';
import type { RuntimeHelpers } from './runtimeHelpers';
import type { SelectionController, SelectionPick } from './selection';
import type {
  ApplyReplaceManuscriptResult,
  CompileState,
  SliceSet,
  SliceStatePatch,
  StoreGet,
  StoreInternals,
  StudioActions,
  StudioDeps,
  StudioRuntime,
  StudioStore,
} from './types';

export type ProjectLifecycleSliceActions = Pick<
  StudioActions,
  | 'closeProject'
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
  | 'requestTutorial'
>;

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
  enqueueImport: StoreInternals['enqueueImport'];
  guardReplaceOrRun: StoreInternals['guardReplaceOrRun'];
} {
  const resetRuntimeForProjectTransition = (opts: {
    bumpImportSeq: boolean;
    savedUndoDepth: number;
  }) => {
    h.cancelDraftSnapshot();
    for (const toast of get().toasts) {
      if (toast.tone === 'ok') h.dismissToast(toast.id);
    }
    rt.draftBlockedByFull = false;
    rt.shelfCapacityFreed = false;
    rt.draftFullWarnedGen = null;
    if (rt.previewDebounceTimer !== null) {
      globalThis.clearTimeout(rt.previewDebounceTimer);
      rt.previewDebounceTimer = null;
    }
    if (rt.imposeTimer !== null) {
      globalThis.clearTimeout(rt.imposeTimer);
      rt.imposeTimer = null;
    }
    get().clearSpotlight();
    h.clearPendingPatches();
    rt.previewFollowUp = null;
    rt.pendingPreviewRefresh = false;
    rt.pendingReimpose = false;
    h.invalidateOutput();
    rt.loadingMoreBlocks.clear();

    rt.imposeSeq += 1;
    selection.resetSequences();
    if (opts.bumpImportSeq) {
      rt.importSeq += 1;
    }
    rt.spreadNavSeq = 0;
    rt.lastSyncedSpreadSeq = 0;
    rt.textNavSeq = 0;
    rt.lastSyncedTextSeq = 0;
    rt.lastNavSource = null;
    rt.textReadingBlockByNode.clear();
    rt.textDraftBases.clear();

    rt.savedRevision = rt.editRevision;
    rt.savedUndoDepth = opts.savedUndoDepth;
    rt.lastUndoDepth = opts.savedUndoDepth;
    rt.savedShelfEntry = null;
  };

  const closeProjectDialogsPatch = (): SliceStatePatch => ({
    activeModal: null,
    ribbonSheetOpen: false,
    inspectorOpen: false,
    inspectorPeek: null,
    inspectorScrollTop: 0,
    phoneKeyBarActive: false,
    phoneFindKeyboardOpen: false,
    inspectorOpenSections: [],
    inspectorHasOpened: false,
    inspectorReveal: null,
    inspectorNudgeMaxLeading: null,
    inspectorNudgeMaxTracking: null,
    inspectorNudgeState: null,
    inspectorSeedOverride: null,
    inspectorOverrideDrafts: {},
    typographyPending: false,
    bookshelfOpen: false,
    exportPreflight: null,
    rightToolPanel: null,
    editFindBarOpen: false,
    editTool: initialEditToolState(),
    pendingCombineFiles: null,
  });

  const projectResetBasePatch = (
    s: StudioStore,
    report: StructureReport | null,
  ): SliceStatePatch => ({
    assetVersion: s.assetVersion + 1,
    browserSave: null,
    ...closeProjectDialogsPatch(),
    selectedImageAssetId: null,
    tutorialStep: null,
    tutorialBookOpen: false,
    dismissedOversize: null,
    dryRunSummary: null,
    exportedImposedPdfCount: 0,
    smartTypographyCount: 0,
    lastGroupedNode: null,
    focusedBlock: null,
    pendingTextScrollBlock: null,
    pendingVolumeId: null,
    textScrollTops: {},
    textSelection: null,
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
      clearTutorialProgress(deps.localStorage);
      set({ tutorialProgress: null });
      return;
    }
    if (!docId || get().bookshelf.some((b) => b.id === docId) || get().recoveredDraft?.id === docId) {
      return;
    }
    forgetTutorialBook(deps.localStorage, set, progress, docId);
  };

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
    const current = () => seq === rt.imposeSeq && unchanged();
    set({ compileState: 'imposing' });
    try {
      await prepare(current);
      if (!current()) return get().projectGen === pick.gen;
      const imposed = await client.imposePdf(pick.volumeId);
      if (!current()) return get().projectGen === pick.gen;
      set((s) => ({
        compiledPdfBytes: s.memoryProfile === 'low_memory' ? null : s.compiledPdfBytes,
        imposedOutput: imposed,
        reimposeOwed: false,
        compileState: 'ready',
      }));
      return true;
    } catch (err) {
      if (!current()) return get().projectGen === pick.gen;
      set({ compileState: 'error' });
      h.reportProblem(err, null);
      return false;
    } finally {
      const s = get();
      if (!rt.disposed && seq === rt.imposeSeq && h.isStillActive(pick.gen, pick.volumeId) &&
          s.compileState === 'imposing' && !unchanged()) {
        // Do not wait for the opening task from inside itself. Only retry sheets for
        // an already compiled book, and leave a newer request in charge of its state.
        const settings = s.volumeSettings;
        if (settings && s.diagnostics && s.canvasView === 'imposed') {
          set({ reimposeOwed: true });
          internals.scheduleAutoImpose(pick.volumeId, settings.paper_caliper_mm, 0);
        } else {
          set({ compileState: s.diagnostics ? 'ready' : 'idle' });
        }
      }
    }
  };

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
    rt.savedShelfEntry = opts?.savedShelfEntry ?? null;

    const volId =
      report.volumes.find((v) => v.volume_id === preferredVolId)?.volume_id ??
      report.volumes[0]?.volume_id ??
      1;

    const firstNode = isPdf
      ? null
      : (report.volumes[0]?.first_node ?? findFirstLeafNodeId(report.tree));

    const preservedDocId = opts?.preserveDocId ?? null;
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
        browserSave: h.browserAutosaves() ? (opts?.skipInitialDraft ? 'saved' : 'pending') : null,
        compileState: isPdf ? 'imposing' : 'idle',
        ribbonTab: isPdf ? 'impose' : 'typeset',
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

    if (isPdf) {
      return loadInitialSheets(client, openPick, async (current) => {
        const [settings, assets, compiled] = await Promise.all([
          client.getVolumeSettings(volId),
          client.listLocalAssets(),
          client.compileBook(volId, { fetchPdf: false }),
        ]);
        if (!current()) return;
        set({
          volumeSettings: settings,
          localAssets: assets,
          diagnostics: compiled.diagnostics,
          compiledPdfBytes: compiled.pdfBytes,
        });
      });
    } else {
      try {
        const [settings, imgs, assets] = await Promise.all([
          client.getVolumeSettings(volId),
          client.inspectImages(volId),
          client.listLocalAssets(),
        ]);
        if (get().projectGen !== nextGen) return false;
        if (!selection.isVolumePickCurrent(openPick)) {
          set({ localAssets: assets });
          return true;
        }
        set({ volumeSettings: h.withQueuedOptimistic(volId, settings), images: imgs, localAssets: assets });
        if (firstNode !== null) {
          const ch = await client.readChapter(firstNode, 0, 80, STUDIO_READ_CHAPTER_OPTS);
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
            const prev = await client.previewChapterSvg(volId, firstNode ?? undefined, previewPages);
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
      const imposed = restoreSheets ? await client.imposePdf(volId) : null;
      if (!current()) return false;
      set((s) => ({
        diagnostics: compiled.diagnostics,
        compiledPdfBytes: imposed && s.memoryProfile === 'low_memory' ? null : compiled.pdfBytes,
        imposedOutput: imposed,
        reimposeOwed: false,
        activeSheetIndex: imposed?.outputPdfPages
          ? Math.max(0, Math.min(imposed.outputPdfPages - 1, s.activeSheetIndex))
          : s.activeSheetIndex,
        compileState: 'ready',
      }));
      return true;
    } catch (error) {
      if (!current()) return false;
      void internals.invalidateCompiled(false);
      set({ compileState: 'error' });
      throw error;
    }
  };

  const refreshStructureAndSettings = async (
    volId?: number,
    limit = get().treeLimit,
    opts?: {
      fromHistory?: boolean;
      historyEvicted?: boolean;
      fallbackNodeId?: number | null;
      removedNodeId?: number | null;
    },
  ): Promise<{ report: StructureReport; volumeId: number; nodeReplaced: boolean } | null> => {
    const client = get().client;
    if (!client) return null;
    const gen = get().projectGen;
    // Every caller has committed a mutation. Drop typeset output before any
    // follow-up read can fail. PDF history still needs its previous sheet view.
    if (!get().isPdfProject) void internals.invalidateCompiled(false);
    const previous = selection.snapshot();
    let report: StructureReport;
    try {
      report = deps.browserDraftStore.withShelfTitle(await client.inspectStructure(0, limit));
    } catch (error) {
      if (get().projectGen !== gen) return null;
      h.markUnsaved();
      const book = get().structure;
      if (book) h.scheduleDraftSnapshot(book.title, book.asset_bytes);
      if (get().isPdfProject) await internals.invalidateCompiled(false);
      else selection.showForPick(previous, { chapter: null, preview: null });
      throw error;
    }
    if (get().projectGen !== gen) return null;

    // Reconcile the active book and selected node only once the report arrives, so picks made
    // while the structure was read stay intact.
    const refreshed = selection.refreshInPlace({
      expectedGen: gen,
      report,
      preferredVolumeId: volId,
      fallbackNodeId: opts?.fallbackNodeId,
      removedNodeId: opts?.removedNodeId,
      extra: structureSlicePatch(report),
    });
    if (opts?.fromHistory) {
      h.syncHistoryDirty(report.undo_depth, opts.historyEvicted);
    } else {
      h.markUnsaved();
    }
    h.scheduleDraftSnapshot(report.title, report.asset_bytes);

    const nextVolId = refreshed.volumeId;
    try {
      const [settings, imgs] = await Promise.all([
        client.getVolumeSettings(nextVolId),
        client.inspectImages(nextVolId),
      ]);
      if (get().projectGen !== gen) return null;
      if (selection.isVolumePickCurrent(refreshed.pick)) {
        set({ volumeSettings: h.withQueuedOptimistic(nextVolId, settings), images: imgs });
      }
    } catch (error) {
      if (get().projectGen !== gen) return null;
      if (get().isPdfProject) await internals.invalidateCompiled(false);
      else selection.showForPick(refreshed.pick, { chapter: null, preview: null });
      throw error;
    }
    if (get().isPdfProject && !(await refreshPdfAfterWrite(client, nextVolId, !!opts?.fromHistory))) {
      return null;
    }
    return { report, volumeId: nextVolId, nodeReplaced: refreshed.nodeReplaced };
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
  const guardReplaceOrRun = async (
    incomingName: string | undefined,
    changeBook: () => Promise<boolean>,
  ): Promise<boolean> => {
    // Once the engine has accepted a replacement, it must publish the matching
    // shelf id before another drop can run, even if that next file is invalid.
    if (rt.opening) {
      if (incomingName !== undefined) return false;
      // Home is available as soon as the book appears, before its first preview finishes.
      await rt.opening;
    }
    if (rt.disposed || get().pendingReplace) return false;
    const action = () => {
      if (rt.opening) return Promise.resolve(false);
      return incomingName === undefined ? changeBook() : startOpening(changeBook);
    };
    const { structure, projectGen } = get();
    if (!structure) return action();
    const current = () => !rt.disposed && get().projectGen === projectGen;
    const ask = (
      browserReason?: NonNullable<StudioStore['pendingReplace']>['browserReason'],
      proceed = action,
    ) => {
      rt.pendingReplace = async () => {
        if (current()) await proceed();
      };
      set({
        pendingReplace: {
          kind: incomingName === undefined ? 'close' : 'replace',
          title: structure.title || deps.i18n.t('app.untitled'),
          incomingName,
          browserReason,
        },
      });
      return false;
    };
    // A just-clicked Save Block can still be applying the draft in the engine.
    // Let its caller clear the submitted draft before deciding what would be lost.
    const pending = h.pendingBookWrites();
    if (pending) await pending;
    if (!current() || rt.opening || get().pendingReplace) return false;
    if (!h.browserAutosaves()) return hasUnsavedWork() ? ask() : action();

    if (get().browserSave === 'deleted' && !h.hasPendingPatches()) return ask('deleted');

    const saveAndLeave = async (): Promise<boolean> => {
      const { browserSave, textDrafts } = get();
      if (browserSave !== 'saved' || h.hasPendingPatches() || rt.editRevision !== rt.savedRevision) {
        const saved = await h.withBusy(deps.i18n.t('busy.browserSave'), h.flushBrowserSave, 'structural');
        if (!current() || textDrafts !== get().textDrafts) return false;
        if (!saved) return get().browserSave === 'failed' ? ask('storage') : false;
      }
      return action();
    };
    return Object.keys(get().textDrafts).length ? ask('text', saveAndLeave) : saveAndLeave();
  };

  const announceImportedReport = (report: StructureReport) => {
    if (report.source_kind === 'pdf') {
      const pp = report.pdf_source?.page_count ?? 0;
      h.pushToast('ok', deps.i18n.tp('toast.importedPages', pp, { title: report.title }));
    } else {
      const count =
        report.volumes.reduce((sum, v) => sum + v.chapter_count, 0) || report.chapter_count;
      h.pushToast('ok', deps.i18n.tp('toast.importedChapters', count, { title: report.title }));
    }
  };

  const importSingleFile = (
    file: File,
    busyLabel: string,
    load: (client: QuireClient, bytes: Uint8Array) => Promise<StructureReport>,
    onLoaded?: (report: StructureReport) => void,
  ) =>
    enqueueImport(async (isLatest) => {
      const ok = await h.runAction(
        async (client) => {
          const bytes = new Uint8Array(await file.arrayBuffer());
          if (!isLatest()) return false;
          const report = await load(client, bytes);
          if (!isLatest()) return false;
          set({ recoveredDraft: null, treeLimit: 200, tutorialStep: null });
          if (!(await syncAfterProjectLoad(report, 1)) || !isLatest()) return false;
          onLoaded?.(report);
          return true;
        },
        busyLabel,
        'open',
      );
      return ok === true;
    });

  const importManuscriptDirect = (file: File, source: 'file' | 'tutorial') =>
    importSingleFile(
      file,
      source === 'tutorial'
        ? deps.i18n.t('busy.tutorial')
        : deps.i18n.t('busy.importEpub', { name: file.name }),
      (client, bytes) => client.importManuscript(file.name, bytes),
      source === 'file' ? announceImportedReport : undefined,
    );

  const importManuscriptsDirect = (files: File[], options?: CombineInput) =>
    enqueueImport(async (isLatest) => {
      const ok = await h.runAction(
        async (client) => {
          const payload: Array<{ filename: string; bytes: Uint8Array }> = [];
          for (const file of files) {
            const bytes = new Uint8Array(await file.arrayBuffer());
            if (!isLatest()) return false;
            payload.push({ filename: file.name, bytes });
          }
          const report = await client.importManuscripts(payload, options);
          if (!isLatest()) return false;
          set({ recoveredDraft: null, treeLimit: 200, tutorialStep: null });
          if (!(await syncAfterProjectLoad(report, 1)) || !isLatest()) return false;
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
      deps.i18n.t('busy.importPdf', { name: file.name }),
      (client, bytes) => client.importPdf(file.name, bytes),
      announceImportedReport,
    );

  const loadArchiveDirect = (file: File) =>
    importSingleFile(
      file,
      deps.i18n.t('busy.openArchive', { name: file.name }),
      (client, bytes) => client.loadProjectArchive(file.name, bytes),
      (report) => h.pushToast('ok', deps.i18n.t('toast.loadedArchive', { title: report.title })),
    );

  const launchTutorial = async () => {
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
        const previous = get().tutorialProgress;
        const replacedDraftId =
          h.browserAutosaves() || matchesTutorialBook(previous, get().recoveredDraft?.id)
            ? previous?.bookId : null;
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
          projectGen: s.projectGen + 1,
        }));
        // switchCanvasView also leaves the Impose tab before import so ImposedSheetView
        // cannot trigger a competing auto-impose while the tutorial book loads.
        get().switchCanvasView('spread', { syncPosition: false });
        if (await importManuscriptDirect(file, 'tutorial')) {
          set((s) => ({
            canvasView: 'spread',
            tutorialRunId: s.tutorialRunId + 1,
            tutorialStep: 0,
            tutorialBookOpen: true,
          }));
          // An explicit library save waits for this opening task before moving the record.
          const bookId = get().activeShelfDocId ?? '';
          commitTutorialProgress(deps.localStorage, set, {
            v: 1,
            bookId,
            step: 1,
            total: TUTORIAL_STEP_COUNT,
            status: 'active',
            updatedAt: Date.now(),
          });
          if (replacedDraftId && replacedDraftId !== bookId) {
            await deps.browserDraftStore.delete(replacedDraftId);
            if (h.browserAutosaves()) await h.refreshShelfState();
          }
        }
      },
      'structural',
    );
    return get().tutorialBookOpen;
  };

  let loadingVolume: SelectionPick | null = null;
  const actions: ProjectLifecycleSliceActions = {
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
        await h.refreshShelfState();
        forgetTutorialBookIfGone(closedBrowserDocId, wasTutorialBookOpen);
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

    confirmPendingReplace: async () => {
      const fn = rt.pendingReplace;
      rt.pendingReplace = null;
      set({ pendingReplace: null });
      if (fn) await fn();
    },

    cancelPendingReplace: () => {
      rt.pendingReplace = null;
      set({ pendingReplace: null });
    },

    importManuscript: (file: File) =>
      guardReplaceOrRun(file.name, () => importManuscriptDirect(file, 'file')),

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

    appendManuscript: async (file: File, options?: AppendInput): Promise<boolean> => {
      await h.waitForPendingPatches();
      const startState = get();
      if (!startState.structure || !startState.capabilities.can_typeset) {
        return false;
      }
      const gen = startState.projectGen;
      const prevChapters = startState.structure.chapter_count;
      const prevUndoDepth = startState.structure.undo_depth;
      const ok = await h.runAction(
        async (client) => {
          const bytes = new Uint8Array(await file.arrayBuffer());
          if (gen !== get().projectGen) return false;
          const report = await client.appendManuscript(file.name, bytes, options);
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
          for (const warn of report.structured_warnings ?? []) {
            if (warn.detail?.kind === 'undo_budget_exceeded') {
              h.pushToast('warn', formatStructuredWarning(warn, deps.i18n));
            }
          }
          return true;
        },
        deps.i18n.t('busy.appendManuscript', { name: file.name }),
        'structural',
      );
      return ok === true;
    },

    importPdf: (file: File) => guardReplaceOrRun(file.name, () => importPdfDirect(file)),

    loadArchive: async (file: File) => {
      await guardReplaceOrRun(file.name, () => loadArchiveDirect(file));
    },

    importDroppedFile: async (file: File) => {
      const head = new Uint8Array(await file.slice(0, 1024).arrayBuffer());
      const kind = sniffDroppedFileKind(file.name, head);
      if (kind === 'archive') {
        await get().loadArchive(file);
      } else if (kind === 'pdf') {
        await get().importPdf(file);
      } else {
        await get().importManuscript(file);
      }
    },

    importDroppedFiles: async (files: FileList | readonly File[]) => {
      const list = Array.from(files);
      if (list.length === 0) return;
      if (list.length === 1) {
        await get().importDroppedFile(list[0]!);
        return;
      }
      get().openCombineImport(list);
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
              report = await client.applyReplaceManuscript(args);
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
              nodeId: get().selectedNodeId,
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
                peekItems: [],
                peeking: false,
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
              deps.i18n.tp('toast.replacedManuscriptSource', refreshed.report.chapter_count, {
                count:
                  deps.i18n.formatNumber?.(refreshed.report.chapter_count, 0) ??
                  String(refreshed.report.chapter_count),
              }),
            );
            for (const warn of report.structured_warnings ?? []) {
              if (warn.detail?.kind === 'undo_budget_exceeded') {
                h.pushToast('warn', formatStructuredWarning(warn, deps.i18n));
              }
            }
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
        const report = deps.browserDraftStore.withShelfTitle(await client.inspectStructure(0, nextLimit));
        if (get().projectGen !== gen) return;
        set(structureSlicePatch(report));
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
        const report = deps.browserDraftStore.withShelfTitle(await client.inspectStructure(0, targetLimit));
        if (get().projectGen !== gen) return null;
        set({ treeLimit: targetLimit, ...structureSlicePatch(report) });
        return report;
      });
    },

    selectVolume: async (volumeId: number) => {
      const settled = h.booksSettled();
      if (settled) {
        // The work in flight may renumber the books: remember the picked book by its chapters and
        // open the book that holds them once the work is done, unless the user has picked since.
        const snap = selection.snapshot();
        const waiting = selection.beginWaitingBookPick();
        const bookRef = selection.captureBookRef(volumeId);
        set({ pendingVolumeId: volumeId });
        await settled;
        const stillWaiting =
          selection.isUserPickCurrent(snap) && selection.isWaitingBookPickCurrent(waiting);
        if (!stillWaiting) {
          if (selection.isWaitingBookPickCurrent(waiting) && get().pendingVolumeId === volumeId) {
            set({ pendingVolumeId: null });
          }
          return;
        }
        const targetVolId = selection.resolveBookRef(bookRef);
        set({ pendingVolumeId: null });
        if (targetVolId !== null) await get().selectVolume(targetVolId);
        return;
      }
      const cur = get();
      const targetVol = cur.structure?.volumes.find((v) => v.volume_id === volumeId);
      const firstNode = targetVol?.first_node ?? null;
      const sameBook = volumeId === cur.activeVolumeId;
      // A repeated click keeps the switch that owns the settings, cache check and first sheets.
      if (sameBook && loadingVolume && selection.isPickCurrent(loadingVolume)) {
        set({ activeSpreadPage: 1, previewSpreadPage: 1, activeSheetIndex: 0 });
        return;
      }
      // Returning to the start of a loaded book only supersedes the chapter pick.
      if (sameBook && cur.volumeSettings && (cur.compiledPdfBytes || cur.imposedOutput)) {
        const pick = selection.pick({
          volumeId,
          ...(firstNode !== null ? { nodeId: firstNode } : {}),
          bumpVolume: false,
          bumpNode: firstNode !== null,
          extra: (s) => ({
            pendingVolumeId: null,
            activeSpreadPage: 1,
            previewSpreadPage: 1,
            activeSheetIndex: 0,
            inspectorPeek: null,
            inspectorScrollTop: 0,
            editTool:
              s.editTool.peeking || s.editTool.peekItems.length > 0
                ? { ...s.editTool, peeking: false, peekItems: [] }
                : s.editTool,
          }),
        });
        if (firstNode !== null) {
          await h.runAction(async (client) => {
            const ch = await client.readChapter(firstNode, 0, 80, STUDIO_READ_CHAPTER_OPTS);
            selection.showForPick(pick, { chapter: ch });
          });
        }
        return;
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
      let started: SelectionPick | null = null;
      await h.runAction(
        async (client) => {
          if (rt.imposeTimer !== null) {
            globalThis.clearTimeout(rt.imposeTimer);
            rt.imposeTimer = null;
          }
          rt.imposeSeq += 1;
          // Switching books selects the book's first node, so it is a pick: it supersedes earlier
          // picks, and a node picked while the switch still awaits keeps its chapter and preview.
          const pick = selection.pick({
            volumeId,
            nodeId: firstNode,
            ...(!sameBook && { chapter: null, preview: null }),
            bumpVolume: true,
            bumpNode: firstNode !== null,
            extra: (s) => ({
              pendingVolumeId: null,
              ...(!sameBook && { volumeSettings: null, images: [] }),
              inspectorOverrideDrafts: {},
              inspectorPeek: null,
              inspectorScrollTop: 0,
              editTool:
                s.editTool.peeking || s.editTool.peekItems.length > 0
                  ? { ...s.editTool, peeking: false, peekItems: [] }
                  : s.editTool,
              diagnostics: cachedTarget?.diagnostics ?? null,
              compiledPdfBytes: cachedTarget?.compiledPdfBytes ?? null,
              imposedOutput: null,
              reimposeOwed: false,
              compileState: cachedTarget ? 'ready' : 'idle',
              activeSpreadPage: cachedTarget?.activeSpreadPage ?? 1,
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
          if (firstNode !== null) {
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
              cacheCompiledVolume(
                rt.compiledByVol,
                volumeId,
                {
                  diagnostics: compiled.diagnostics,
                  compiledPdfBytes: compiled.pdfBytes,
                  activeSpreadPage: 1,
                },
                get().memoryProfile,
                get().isPdfProject,
              );
              set({ diagnostics: compiled.diagnostics, compiledPdfBytes: compiled.pdfBytes });
              const compiledSettings = await client.getVolumeSettings(volumeId);
              if (!current()) return;
              set({ volumeSettings: h.withQueuedOptimistic(volumeId, compiledSettings) });
            });
          }
          if (get().diagnostics) return true;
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
          try {
            const previewPick = selection.beginPreview({ pick, volumeId });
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
            selection.showForPick(pick, { preview: null });
          }
          return true;
        },
        deps.i18n.t('busy.openVolume', { id: volumeId }),
        'structural',
      );
      if (loadingVolume === started) loadingVolume = null;
    },

    startTutorial: async () => {
      set({ ...closeProjectDialogsPatch(), settingsOpen: false });
      if (h.browserAutosaves()) {
        await guardReplaceOrRun(deps.i18n.t('bookshelf.tutorialTitle'), launchTutorial);
      } else {
        await startOpening(launchTutorial);
      }
    },

    resumeTutorial: async () => {
      const progress = get().tutorialProgress;
      if (progress?.status !== 'active') return false;
      const entry = get().bookshelf.find((b) => matchesTutorialBook(progress, b.id, b.bookKey));
      const recovered = get().recoveredDraft;
      // Local Native keeps an unsaved tutorial book as a recovery draft, not as a library entry.
      const fromDraft = !entry && matchesTutorialBook(progress, recovered?.id);
      if (!entry && !fromDraft) {
        const runBefore = get().tutorialRunId;
        await get().startTutorial();
        return get().tutorialRunId > runBefore;
      }
      const opened = entry
        ? await get().openFromBookshelf(entry.id, {
            bookKey: entry.bookKey,
            asCopy: entry.lockState === 'other_tab',
          })
        : await get().restoreDraft(progress.bookId);
      if (!opened) return false;
      set((s) => ({
        tutorialRunId: s.tutorialRunId + 1,
        tutorialStep: progress.step - 1,
        tutorialBookOpen: true,
      }));
      // A library entry keeps its id while open; the browser shelf and a restored draft open
      // under the id the open book now autosaves to.
      const nativeLibraryEntry = entry !== undefined && rt.shelf?.kind === 'local_bookshelf';
      commitTutorialProgress(deps.localStorage, set, {
        ...progress,
        bookId: nativeLibraryEntry ? entry.id : (get().activeShelfDocId ?? progress.bookId),
        updatedAt: Date.now(),
      });
      return true;
    },

    requestTutorial: () => {
      // Replacing the sample is deliberate. Ordinary browser books stay on the shelf.
      if ((get().structure && !h.browserAutosaves()) || get().tutorialProgress?.bookId) {
        get().setTutorialConfirmOpen(true);
      } else {
        void get().startTutorial();
      }
    },
  };

  return {
    actions,
    resetWorkspaceState,
    syncAfterProjectLoad,
    refreshStructureAndSettings,
    enqueueImport,
    guardReplaceOrRun,
  };
}
