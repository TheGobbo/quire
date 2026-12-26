import { createStore, type StoreApi } from 'zustand/vanilla';
import { createBrowserDraftStore } from '@/client/draftStore';
import { createQuireClient } from '@/client/factory';
import { readAutoCheckUpdates } from '@/client/updateCheck';
import { syncCachedPdfDocuments } from '@/features/canvas/pdfDocuments';
import { defaultTranslator } from '@/i18n';
import { createAssetsSlice } from './assetsSlice';
import { createBookshelfSlice } from './bookshelfSlice';
import { createConnectionSlice } from './connectionSlice';
import { createEditorSlice } from './editorSlice';
import { createExportSlice } from './exportSlice';
import {
  EMPTY_CAPABILITIES,
  initialEditToolState,
  initialSplitToolState,
  isDownloadPathname,
  LEFT_PANE_DRAWER_MAX_WIDTH,
  MEMORY_PROFILE_VIEW,
  readCompileLimitOverride,
  readMemoryProfile,
  readRibbonCollapsed,
  readShowPrintGuides,
  readStoredProblems,
  triggerBrowserDownload,
  TUTORIAL_BOOK_URL,
} from './helpers';
import { createLayoutSlice } from './layoutSlice';
import { createProjectLifecycleSlice } from './projectLifecycleSlice';
import { createRenderSlice } from './renderSlice';
import { createRuntimeHelpers } from './runtimeHelpers';
import { createSelectionController, INITIAL_SELECTION } from './selection';
import { createSplitToolSlice } from './splitToolSlice';
import { createStructureSlice } from './structureSlice';
import type {
  I18nBridge,
  SliceSet,
  StorageLike,
  StoreInternals,
  StudioDeps,
  StudioRuntime,
  StudioState,
  StudioStore,
  ThemeBridge,
} from './types';
import { createWordReviewSlice } from './wordReviewSlice';
import { createUiSlice } from './uiSlice';

export type ReloadBlockReason = 'drafts' | 'save_failed' | 'deleted' | 'busy' | 'unsaved' | 'changed';

export interface ReloadSnapshot {
  projectGen: number;
  editRevision: number;
}

export type ReloadAuthorization =
  | { ok: true; snapshot: ReloadSnapshot }
  | { ok: false; reason: ReloadBlockReason; hasTextDrafts: boolean };

export interface StudioStoreHandle {
  store: StoreApi<StudioStore>;
  localStorage: StorageLike | null;
  setI18n: (i18n: I18nBridge) => void;
  setThemeBridge: (theme: ThemeBridge) => void;
  hasPendingPatches: () => boolean;
  flushBrowserSave: () => Promise<boolean>;
  authorizeReload: (expected?: ReloadSnapshot) => ReloadAuthorization;
  prepareForReload: () => Promise<ReloadAuthorization>;
  activate: () => void;
  dispose: () => void;
}

function safeStorage(getter: () => Storage): Storage | null {
  try {
    return getter();
  } catch {
    return null;
  }
}

function defaultStudioDeps(): StudioDeps {
  const hasWindow = typeof window !== 'undefined';
  return {
    createClient: createQuireClient,
    browserDraftStore: createBrowserDraftStore(),
    localStorage: hasWindow ? safeStorage(() => window.localStorage) : null,
    sessionStorage: hasWindow ? safeStorage(() => window.sessionStorage) : null,
    triggerDownload: triggerBrowserDownload,
    fetchTutorialFile: async () => {
      const resp = await fetch(TUTORIAL_BOOK_URL, { cache: 'no-store' });
      if (!resp.ok) throw new Error(`HTTP ${resp.status} for ${TUTORIAL_BOOK_URL}`);
      const blob = await resp.blob();
      return new File([blob], 'canterville-ghost.epub', { type: 'application/epub+zip' });
    },
    getPathname: () => (hasWindow ? window.location.pathname : '/studio'),
    pushPathname: (path: string) => {
      if (hasWindow && window.history?.pushState) {
        window.history.pushState({}, '', path);
      }
    },
    getViewportWidth: () => (hasWindow ? window.innerWidth : 1280),
    i18n: defaultTranslator,
    theme: {
      attachNativeThemeCss: () => {},
      reloadNativeThemeCss: () => {},
    },
  };
}

export function createStudioStore(overrides?: Partial<StudioDeps>): StudioStoreHandle {
  const ownsBrowserDraftStore = !overrides?.browserDraftStore;
  const deps: StudioDeps = {
    ...defaultStudioDeps(),
    ...overrides,
  };
  const initialProblems = readStoredProblems(deps.sessionStorage);

  const rt: StudioRuntime = {
    toastSeq: 1,
    toastTimers: new Map(),
    toastDeadlines: new Map(),
    toastPaused: false,
    problemSeq: initialProblems.reduce((max, p) => Math.max(max, p.id), 0) + 1,
    shelf: null,
    structureReadEpoch: 0,
    structureUnknownGen: null,
    structureUnknownEpoch: 0,
    draftBlockedByFull: false,
    shelfCapacityFreed: false,
    draftFullWarnedGen: null,
    nativeLargeDraftWarning: null,
    draftWriteSeq: 0,
    editorWrites: new Set(),
    shelfRefreshSeq: 0,
    nativeRecoveryRefreshSeq: 0,
    imposeTimer: null,
    imposeSeq: 0,
    exportRequestSeq: 0,
    spotlightTimer: null,
    typoPendingByVol: new Map(),
    typoInFlight: false,
    typoInFlightGen: null,
    typoWaiters: [],
    impPendingByVol: new Map(),
    impInFlight: false,
    impInFlightGen: null,
    impWaiters: [],
    compiledByVol: new Map(),
    importSeq: 0,
    textNavSeq: 0,
    navAuthority: null,
    lastImposedMeta: null,
    bookOpeningUntouched: true,
    textScrollToken: 0,
    textReadingBlockByNode: new Map(),
    textDraftBases: new Map(),
    importQueue: Promise.resolve(),
    opening: null,
    explicitSave: null,
    pendingReplace: null,
    lastProblem: null,
    togglingExclude: new Set(),
    loadingMoreBlocks: new Set(),
    pendingPreviewRefresh: false,
    pendingReimpose: false,
    editRevision: 0,
    savedRevision: 0,
    savedUndoDepth: 0,
    lastUndoDepth: null,
    savedShelfEntry: null,
    structuralBusyStack: [],
    bookChanges: 0,
    bookChangeWaiters: [],
    previewBusyStack: [],
    unlabeledStructuralCount: 0,
    assetFailureUnsub: null,
    fatalUnsub: null,
    sessionLostUnsub: null,
    libraryUnsub: null,
    disposed: false,
  };

  let clearTimersFn: () => void = () => {};
  let clearPendingPatchesFn: () => void = () => {};
  let flushBrowserSave!: () => Promise<boolean>;
  let hasPendingPatchesFn: () => boolean = () => false;
  let browserAutosavesFn: () => boolean = () => false;
  let pendingBookWritesFn: () => Promise<void> | null = () => null;
  let withBusyFn!: <T>(label: string, fn: () => Promise<T>, kind?: 'structural' | 'preview') => Promise<T>;
  let onDocRotatedFn: (newDocId: string) => void = () => {};

  const store = createStore<StudioStore>()((set, get) => {
    const sliceSet: SliceSet = set;
    const selection = createSelectionController(set, get, () => {
      rt.navAuthority = null;
    });
    // Cross-slice internal calls populated synchronously before any action can run.
    const internals = {} as StoreInternals;
    const h = createRuntimeHelpers(sliceSet, get, rt, deps, selection, internals);
    clearTimersFn = h.clearTimers;
    clearPendingPatchesFn = h.clearPendingPatches;
    flushBrowserSave = h.flushBrowserSave;
    hasPendingPatchesFn = h.hasPendingPatches;
    browserAutosavesFn = h.browserAutosaves;
    pendingBookWritesFn = h.pendingBookWrites;
    withBusyFn = h.withBusy;
    onDocRotatedFn = (newDocId: string) => {
      if (rt.disposed) return;
      h.cancelDraftSnapshot();
      rt.draftBlockedByFull = false;
      rt.draftFullWarnedGen = null;
      h.tutorial.releaseDraft();
      sliceSet({ activeShelfDocId: newDocId });
      const st = get().structure;
      if (rt.shelf?.kind === 'browser_storage') {
        rt.savedShelfEntry = null;
        if (st) {
          h.markUnsaved();
          h.scheduleDraftSnapshot(st.title, st.asset_bytes);
        }
      } else if (st && get().hasUnsavedChanges) {
        h.scheduleDraftSnapshot(st.title, st.asset_bytes);
      }
    };

    const render = createRenderSlice(sliceSet, get, rt, deps, h, internals, selection);
    internals.cancelQueuedPreview = render.cancelQueuedPreview;
    internals.refreshQuickPreview = render.refreshQuickPreview;
    internals.previewSettled = render.previewSettled;
    internals.scheduleQuickPreview = render.scheduleQuickPreview;
    internals.invalidateCompiled = render.invalidateCompiled;
    internals.scheduleAutoImpose = render.scheduleAutoImpose;

    const project = createProjectLifecycleSlice(sliceSet, get, rt, deps, h, internals, selection);
    internals.resetWorkspaceState = project.resetWorkspaceState;
    internals.syncAfterProjectLoad = project.syncAfterProjectLoad;
    internals.refreshStructureAndSettings = project.refreshStructureAndSettings;
    internals.ensureBookSelection = project.ensureBookSelection;
    internals.switchBookForNode = project.switchBookForNode;
    internals.enqueueImport = project.enqueueImport;
    internals.guardReplaceOrRun = project.guardReplaceOrRun;
    const connection = createConnectionSlice(sliceSet, get, rt, deps, h, internals);
    const { handleLibraryChange, ...assets } = createAssetsSlice(sliceSet, get, rt, deps, h, internals);
    internals.handleLibraryChange = handleLibraryChange;
    const bookshelf = createBookshelfSlice(sliceSet, get, rt, deps, h, internals);
    const exports = createExportSlice(get, rt, deps, h, internals);

    const layout = createLayoutSlice(sliceSet, get, rt, deps, h, internals);
    internals.requireLayoutRead = layout.requireLayoutRead;
    internals.ensureLayoutSettings = layout.ensureLayoutSettings;
    internals.flushImposition = layout.flushImposition;

    const editor = createEditorSlice(sliceSet, get, rt, deps, h, internals, selection);
    internals.refreshLoadedChapter = editor.refreshLoadedChapter;
    internals.syncReadingPosition = editor.syncReadingPosition;
    internals.openChapterForPage = editor.openChapterForPage;

    const ui = createUiSlice(sliceSet, get, rt, deps, h, internals);
    const structure = createStructureSlice(sliceSet, get, rt, deps, h, internals, selection);
    const words = createWordReviewSlice(sliceSet, get, rt, h, internals);
    const splitTool = createSplitToolSlice(sliceSet, get, deps);

    // A submitted edit can still be awaiting the engine when the user heads Home.
    // Keep the original promise so callers can clear the draft before the exit check.
    const trackEdit = <Args extends unknown[], T>(
      action: (...args: Args) => Promise<T>,
      options?: {
        preview?: (...args: Args) => boolean;
        accepted?: (result: T, ...args: Args) => boolean;
      },
    ) =>
      (...args: Args) => {
        const gen = get().projectGen;
        const submitted = !options?.preview?.(...args);
        if (submitted) h.invalidateWriteRequests();
        const write = action(...args);
        rt.editorWrites.add(write);
        const release = (accepted: boolean) => {
          rt.editorWrites.delete(write);
          if (submitted && !accepted && gen === get().projectGen) h.invalidateWriteRequests();
        };
        void write.then(
          (result) => release(options?.accepted?.(result, ...args) ?? (result !== false && result !== null)),
          () => release(false),
        );
        return write;
      };

    const wide = deps.getViewportWidth() > LEFT_PANE_DRAWER_MAX_WIDTH;
    const initialState: StudioState = {
      ready: false,
      bootProgress: null,
      initError: null,
      serverStopped: false,
      detectedRuntimeMode: null,
      runtime: null,
      client: null,

      route: isDownloadPathname(deps.getPathname()) ? 'download' : 'studio',
      downloadOpenedFromStudio: false,
      ribbonTab: 'file',
      ribbonCollapsed: readRibbonCollapsed(deps.localStorage),
      tutorialProgress: h.tutorial.initial,
      ribbonSheetOpen: false,
      canvasView: 'spread',
      leftPaneTab: 'literary',
      leftPaneOpen: wide,
      leftPaneBeforeNarrowing: wide ? null : false,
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
      activeModal: null,
      settingsOpen: false,
      formatGuideOpen: false,
      themeWrite: null,
      bookshelfOpen: false,
      editTool: initialEditToolState(),
      dictionaries: [],
      acceptedWords: null,
      splitTool: initialSplitToolState(),
      spotlight: null,
      exportPreflight: null,
      selectedImageAssetId: null,
      smartTypographyCount: 0,
      exportedImposedPdfCount: 0,
      showPrintGuides: readShowPrintGuides(deps.localStorage),
      projectGen: 0,
      openingProject: false,
      assetVersion: 0,

      ...INITIAL_SELECTION,
      structure: null,
      structureFromHistory: false,
      isPdfProject: false,
      capabilities: EMPTY_CAPABILITIES,
      treeLimit: 200,
      pendingVolumeId: null,
      volumeSettings: null,
      images: [],
      localAssets: null,
      pendingAssetWrites: { fonts: 0, initials: 0, ornaments: 0, pages: 0 },
      bookshelf: [],
      shelfUsage: null,
      activeShelfDocId: null,

      printPreparations: 0,
      compileState: 'idle',
      lastError: null,
      lastOversizeError: null,
      lastToast: null,
      dryRunSummary: null,
      diagnostics: null,
      compiledPdfBytes: null,
      imposedOutput: null,
      reimposeOwed: false,
      activeSpreadPage: 1,
      breakCue: null,
      activeSheetIndex: 0,

      recoveredDraft: null,
      toasts: [],

      structuralBusyLabel: null,
      previewBusyLabel: null,
      quickPreviewPending: false,
      structuralBusy: false,
      busyLabel: null,
      previewSpreadPage: 1,
      tutorialStep: null,
      tutorialRunId: 0,
      tutorialBookOpen: false,
      focusedBlock: null,
      pendingTextScrollBlock: null,
      textScrollPositions: {},
      textSelection: null,
      textRewrite: null,
      savingText: {},
      pendingCombineFiles: null,
      pendingReplace: null,
      problemLog: initialProblems,
      settingsFocus: null,
      dismissedOversize: null,
      latestRelease: null,
      autoCheckUpdates: readAutoCheckUpdates(deps.localStorage),
      memoryProfile: readMemoryProfile(deps.localStorage),
      maxCompilePagesOverride: readCompileLimitOverride(deps.localStorage),
      lastGroupedNode: null,
      savingProject: false,
      browserSave: null,
      hasUnsavedChanges: false,
      textDrafts: {},
      detachedTextDrafts: [],
      textEditFormat: 'plain',
      textBlockErrors: {},
    };

    return {
      ...initialState,
      ...ui,
      ...project.actions,
      ...connection,
      ...assets,
      registerUserFont: trackEdit(assets.registerUserFont, {
        accepted: (outcome) => outcome?.status === 'ok' && !outcome.result.skippedCorruptCount,
      }),
      reenableQuarantinedFont: trackEdit(assets.reenableQuarantinedFont),
      removeQuarantinedFont: trackEdit(assets.removeQuarantinedFont),
      removeLocalAssets: trackEdit(assets.removeLocalAssets),
      registerCraftAsset: trackEdit(assets.registerCraftAsset),
      registerCraftAssetsBatch: trackEdit(assets.registerCraftAssetsBatch, {
        accepted: (uploaded, _category, items) => uploaded.length === items.length,
      }),
      ...bookshelf,
      ...exports,
      ...structure,
      ...splitTool,
      ...words,
      acceptWords: trackEdit(words.acceptWords),
      removeAcceptedWords: trackEdit(words.removeAcceptedWords),
      appendManuscript: trackEdit(project.actions.appendManuscript),
      ...editor.actions,
      editBlock: trackEdit(h.textWrites.order(editor.actions.editBlock)),
      deleteBlock: trackEdit(editor.actions.deleteBlock),
      deleteBlocks: trackEdit(editor.actions.deleteBlocks),
      replaceText: trackEdit(
        (opts, onPatternFault) => opts.dryRun
          ? editor.actions.replaceText(opts, onPatternFault)
          : h.textWrites.rewrite('all', () => editor.actions.replaceText(opts, onPatternFault)),
        { preview: (opts) => !!opts.dryRun },
      ),
      applySmartTypography: trackEdit(
        (opts) => opts.dryRun
          ? editor.actions.applySmartTypography(opts)
          : h.textWrites.rewrite('all', () => editor.actions.applySmartTypography(opts)),
        { preview: (opts) => !!opts.dryRun },
      ),
      configureImage: trackEdit(editor.actions.configureImage),
      setImageDpiCaps: trackEdit(editor.actions.setImageDpiCaps),
      replaceBookAsset: trackEdit(editor.actions.replaceBookAsset),
      applyBookAssetBatch: trackEdit(editor.actions.applyBookAssetBatch, {
        accepted: (result) => result.ok,
      }),
      ...layout.actions,
      nudgeTrailingPages: trackEdit(layout.actions.nudgeTrailingPages, { preview: (opts) => opts.dryRun }),
      ...render.actions,
    };
  });
  store.subscribe((s, previous) => {
    if (s.compiledPdfBytes !== previous.compiledPdfBytes ||
        s.imposedOutput?.pdfBytes !== previous.imposedOutput?.pdfBytes ||
        s.memoryProfile !== previous.memoryProfile) {
      syncCachedPdfDocuments(
        [s.compiledPdfBytes, s.imposedOutput?.pdfBytes],
        MEMORY_PROFILE_VIEW[s.memoryProfile].maxPdfPixels,
      );
    }
  });
  // Pages turn, chapters open and books recompile through many actions. One rule covers them all,
  // so a mark never comes back with a spread the reader has already left.
  store.subscribe((s) => {
    const cue = s.breakCue;
    if (cue && (s.canvasView !== 'spread' || s.diagnostics?.widows_and_orphans !== cue.lines ||
      s.activeSpreadPage !== cue.page || s.selectedNodeId !== cue.nodeId)) {
      store.setState({ breakCue: null });
    }
  });

  let unsubDocRotation: (() => void) | null = null;
  const attachDocRotation = () => {
    if (unsubDocRotation) return;
    unsubDocRotation = deps.browserDraftStore.onActiveDocRotated((newDocId) => {
      onDocRotatedFn(newDocId);
    });
  };
  attachDocRotation();

  const authorizeReload = (expected?: ReloadSnapshot): ReloadAuthorization => {
    const s = store.getState();
    const textDraftCount = Object.keys(s.textDrafts).length;
    const hasDrafts = textDraftCount > 0 || s.detachedTextDrafts.length > 0;
    if (rt.disposed || s.serverStopped) {
      return { ok: false, reason: 'busy', hasTextDrafts: textDraftCount > 0 };
    }
    if (
      expected &&
      (s.projectGen !== expected.projectGen || rt.editRevision !== expected.editRevision)
    ) {
      return {
        ok: false,
        reason: hasDrafts ? 'drafts' : 'changed',
        hasTextDrafts: textDraftCount > 0,
      };
    }
    if (hasDrafts) {
      return { ok: false, reason: 'drafts', hasTextDrafts: textDraftCount > 0 };
    }
    if (
      rt.opening ||
      rt.explicitSave ||
      pendingBookWritesFn() ||
      hasPendingPatchesFn() ||
      s.openingProject ||
      s.savingProject
    ) {
      return { ok: false, reason: 'busy', hasTextDrafts: false };
    }
    if (s.structure) {
      if (browserAutosavesFn()) {
        if (s.browserSave === 'deleted') {
          return { ok: false, reason: 'deleted', hasTextDrafts: false };
        }
        if (s.browserSave === 'failed') {
          return { ok: false, reason: 'save_failed', hasTextDrafts: false };
        }
        if (s.browserSave !== 'saved' || rt.editRevision !== rt.savedRevision) {
          return { ok: false, reason: 'unsaved', hasTextDrafts: false };
        }
      } else if (s.hasUnsavedChanges || rt.editRevision !== rt.savedRevision) {
        return { ok: false, reason: 'unsaved', hasTextDrafts: false };
      }
    }
    return {
      ok: true,
      snapshot: { projectGen: s.projectGen, editRevision: rt.editRevision },
    };
  };

  const prepareForReload = async (): Promise<ReloadAuthorization> => {
    const startGen = store.getState().projectGen;
    const saving = rt.explicitSave;
    const pending = pendingBookWritesFn();
    if (pending) await pending;
    const confirmed = !saving || (await saving);
    const afterWait = store.getState();
    if (rt.disposed || afterWait.serverStopped) {
      return { ok: false, reason: 'busy', hasTextDrafts: false };
    }
    const textDraftCount = Object.keys(afterWait.textDrafts).length;
    const hasDrafts = textDraftCount > 0 || afterWait.detachedTextDrafts.length > 0;
    if (afterWait.projectGen !== startGen) {
      return {
        ok: false,
        reason: hasDrafts ? 'drafts' : 'changed',
        hasTextDrafts: textDraftCount > 0,
      };
    }
    if (hasDrafts) {
      return { ok: false, reason: 'drafts', hasTextDrafts: textDraftCount > 0 };
    }
    if (afterWait.structure && browserAutosavesFn()) {
      if (afterWait.browserSave === 'deleted' && !hasPendingPatchesFn()) {
        return { ok: false, reason: 'deleted', hasTextDrafts: false };
      }
      if (!confirmed && afterWait.browserSave === 'failed') {
        return { ok: false, reason: 'save_failed', hasTextDrafts: false };
      }
      const needsFlush =
        afterWait.browserSave !== 'saved' ||
        rt.editRevision !== rt.savedRevision ||
        hasPendingPatchesFn() ||
        Boolean(pendingBookWritesFn());
      if (needsFlush) {
        const flushed = await withBusyFn(
          deps.i18n.t('busy.browserSave'),
          flushBrowserSave,
          'structural',
        );
        if (!flushed) {
          const afterFlush = store.getState();
          const draftsAfter = Object.keys(afterFlush.textDrafts).length;
          if (draftsAfter > 0 || afterFlush.detachedTextDrafts.length > 0) {
            return { ok: false, reason: 'drafts', hasTextDrafts: draftsAfter > 0 };
          }
          if (afterFlush.projectGen !== startGen) {
            return { ok: false, reason: 'changed', hasTextDrafts: false };
          }
          if (afterFlush.browserSave === 'deleted') {
            return { ok: false, reason: 'deleted', hasTextDrafts: false };
          }
          if (afterFlush.browserSave === 'failed') {
            return { ok: false, reason: 'save_failed', hasTextDrafts: false };
          }
          if (hasPendingPatchesFn() || pendingBookWritesFn() || rt.opening || rt.explicitSave) {
            return { ok: false, reason: 'busy', hasTextDrafts: false };
          }
          return { ok: false, reason: 'save_failed', hasTextDrafts: false };
        }
      }
    }
    return authorizeReload({ projectGen: startGen, editRevision: rt.editRevision });
  };

  return {
    store,
    localStorage: deps.localStorage,
    setI18n: (i18n: I18nBridge) => {
      deps.i18n = i18n;
    },
    setThemeBridge: (theme: ThemeBridge) => {
      deps.theme = theme;
    },
    flushBrowserSave,
    hasPendingPatches: () => !!rt.explicitSave || hasPendingPatchesFn() || rt.editorWrites.size > 0 || rt.bookChanges > 0,
    authorizeReload,
    prepareForReload,
    activate: () => {
      rt.disposed = false;
      attachDocRotation();
    },
    dispose: () => {
      rt.disposed = true;
      syncCachedPdfDocuments([]);
      unsubDocRotation?.();
      unsubDocRotation = null;
      clearTimersFn();
      clearPendingPatchesFn();
      rt.assetFailureUnsub?.();
      rt.assetFailureUnsub = null;
      rt.fatalUnsub?.();
      rt.fatalUnsub = null;
      rt.sessionLostUnsub?.();
      rt.sessionLostUnsub = null;
      rt.libraryUnsub?.();
      rt.libraryUnsub = null;
      rt.shelf = null;
      if (ownsBrowserDraftStore) {
        deps.browserDraftStore.dispose();
      } else {
        deps.browserDraftStore.releaseActiveDoc();
      }
      const client = store.getState().client;
      if (client) {
        store.setState({ client: null });
        void client.dispose();
      }
    },
  };
}
