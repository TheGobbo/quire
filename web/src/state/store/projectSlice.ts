import type { StoredDraftMeta } from '@/client/draftStore';
import { summarizeRegisteredFamilies } from '@/client/fontSummary';
import {
  formatByteLimit,
  formatStructuredWarning,
  humanizeWarningText,
  MEMORY_PROFILE_LIMITS,
} from '@/client/humanizeError';
import {
  type AppendOptions,
  type ApplyReplaceManuscriptArgs,
  type CombineOptions,
  type ExportManuscriptInput,
  type ExportPresetArgs,
  type FontRegisterResult,
  type ManuscriptExportReport,
  type PresetApplied,
  type PresetExported,
  type QuireClient,
  QuireError,
  type ReplaceManuscriptStageOptions,
  type ReplaceManuscriptStageReport,
  type StructureReport,
} from '@/client/types';
import { findNodeSummary } from '@/state/structureTree';
import {
  ENGINE_MAX_UNDO_DEPTH,
  STUDIO_READ_CHAPTER_OPTS,
  cacheCompiledVolume,
  findFirstLeafNodeId,
  initialEditToolState,
  slugFile,
  sniffDroppedFileKind,
  structureSlicePatch,
} from './helpers';
import type { RuntimeHelpers } from './runtimeHelpers';
import type {
  ApplyReplaceManuscriptResult,
  CompileState,
  RegisterFontOutcome,
  StoreGet,
  StoreInternals,
  StoreSet,
  StudioActions,
  StudioDeps,
  StudioRuntime,
  StudioStore,
} from './types';

export type ProjectSliceActions = Pick<
  StudioActions,
  | 'connectClient'
  | 'retryConnect'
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
  | 'exportArchive'
  | 'exportManuscript'
  | 'exportPreset'
  | 'applyPreset'
  | 'stageReplaceManuscript'
  | 'applyReplaceManuscript'
  | 'discardReplaceManuscript'
  | 'restoreDraft'
  | 'discardDraft'
  | 'loadMoreTreeNodes'
  | 'loadAllTreeNodes'
  | 'selectVolume'
  | 'refreshAssets'
  | 'registerUserFont'
  | 'registerCraftAsset'
  | 'registerCraftAssetsBatch'
  | 'removeLocalAssets'
  | 'reenableQuarantinedFont'
  | 'removeQuarantinedFont'
  | 'refreshBookshelf'
  | 'saveToBookshelf'
  | 'openFromBookshelf'
  | 'deleteFromBookshelf'
  | 'startTutorial'
  | 'requestTutorial'
  | 'getTraces'
  | 'shutdownLocalServer'
>;

export function createProjectSlice(
  set: StoreSet,
  get: StoreGet,
  rt: StudioRuntime,
  deps: StudioDeps,
  h: RuntimeHelpers,
  internals: StoreInternals,
): {
  actions: ProjectSliceActions;
  resetWorkspaceState: StoreInternals['resetWorkspaceState'];
  syncAfterProjectLoad: StoreInternals['syncAfterProjectLoad'];
  refreshStructureAndSettings: StoreInternals['refreshStructureAndSettings'];
} {
  const resetRuntimeForProjectTransition = (opts: {
    bumpImportSeq: boolean;
    savedUndoDepth: number;
  }) => {
    if (rt.draftTimer !== null) {
      globalThis.clearTimeout(rt.draftTimer);
      rt.draftTimer = null;
    }
    rt.draftPendingReschedule = null;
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
    rt.compiledByVol.clear();
    rt.loadingMoreBlocks.clear();
    rt.undoScopes.length = 0;
    rt.redoScopes.length = 0;

    rt.imposeSeq += 1;
    rt.previewReqSeq += 1;
    rt.selectVolumeSeq += 1;
    rt.selectNodeSeq += 1;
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
    rt.savedBookshelfProjectId = null;
  };

  const closeProjectDialogsPatch = (): Partial<StudioStore> => ({
    signaturesDialogOpen: false,
    signaturesReturnToImposeOptions: false,
    pageDesignTarget: null,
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
    imposeOptionsOpen: false,
    bookOptionsOpen: false,
    imagesModalOpen: false,
    assetsOpen: false,
    assetsReturnToBookOptions: false,
    bookshelfOpen: false,
    exportManuscriptOpen: false,
    presetDialogOpen: false,
    replaceSourceOpen: false,
    commandPaletteOpen: false,
    splitEditorRequest: null,
    exportPreflight: null,
    rightToolPanel: null,
    editFindBarOpen: false,
    editTool: initialEditToolState(),
    tutorialConfirmOpen: false,
    pendingCombineFiles: null,
  });

  const projectResetBasePatch = (
    s: StudioStore,
    report: StructureReport | null,
  ): Partial<StudioStore> => ({
    assetVersion: s.assetVersion + 1,
    ...closeProjectDialogsPatch(),
    selectedImageAssetId: null,
    tourStep: null,
    dismissedOversize: null,
    dryRunSummary: null,
    exportedArchiveCount: 0,
    smartTypographyCount: 0,
    sawBookOptions: false,
    sawImposeOptions: false,
    sawCommandPaletteSearch: false,
    renamedNodeCount: 0,
    lastGroupedNode: null,
    focusedBlock: null,
    pendingTextScrollBlock: null,
    textScrollTops: {},
    textSelection: null,
    ...structureSlicePatch(report),
    activeChapter: null,
    images: [],
    diagnostics: null,
    compiledPdfBytes: null,
    imposedOutput: null,
    chapterPreview: null,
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
    set((s) => ({
      ...projectResetBasePatch(s, null),
      projectGen: s.projectGen + 1,
      treeLimit: 200,
      activeVolumeId: 1,
      volumeSettings: null,
      selectedNodeId: null,
      compileState: nextCompileState,
      previewSpreadPage: 1,
      ribbonTab: 'file',
      canvasView: 'spread',
    }));
  };

  const syncAfterProjectLoad = async (
    report: StructureReport,
    preferredVolId = 1,
  ): Promise<boolean> => {
    const client = get().client;
    if (!client) return false;
    const isPdf = report.source_kind === 'pdf';
    const nextGen = get().projectGen + 1;
    // Do not bump rt.importSeq here: syncAfterProjectLoad runs inside enqueueImport's own turn.
    resetRuntimeForProjectTransition({ bumpImportSeq: false, savedUndoDepth: report.undo_depth });

    const volId =
      report.volumes.find((v) => v.volume_id === preferredVolId)?.volume_id ??
      report.volumes[0]?.volume_id ??
      1;

    const firstNode = isPdf
      ? null
      : (report.volumes[0]?.first_node ?? findFirstLeafNodeId(report.tree));

    set((s) => ({
      ...projectResetBasePatch(s, report),
      projectGen: nextGen,
      activeVolumeId: volId,
      compileState: isPdf ? 'imposing' : 'idle',
      selectedNodeId: firstNode,
      ribbonTab: isPdf ? 'impose' : 'typeset',
      canvasView: isPdf ? 'imposed' : 'spread',
    }));

    if (isPdf) {
      try {
        const [settings, assets, compiled] = await Promise.all([
          client.getVolumeSettings(volId),
          client.listLocalAssets(),
          client.compileBook(volId),
        ]);
        if (get().projectGen !== nextGen) return false;
        set({
          volumeSettings: settings,
          localAssets: assets,
          diagnostics: compiled.diagnostics,
          compiledPdfBytes: compiled.pdfBytes,
        });
        const imposed = await client.imposePdf(volId);
        if (get().projectGen !== nextGen) return false;
        set((s) => ({
          compiledPdfBytes: s.memoryProfile === 'low_memory' ? null : s.compiledPdfBytes,
          imposedOutput: imposed,
          compileState: 'ready',
        }));
      } catch (err) {
        if (get().projectGen !== nextGen) return false;
        set({ compileState: 'error' });
        h.reportProblem(err, null);
        return false;
      }
      h.scheduleDraftSnapshot(report.title, report.asset_bytes);
      return get().projectGen === nextGen;
    }

    try {
      const [settings, imgs, assets] = await Promise.all([
        client.getVolumeSettings(volId),
        client.inspectImages(volId),
        client.listLocalAssets(),
      ]);
      if (get().projectGen !== nextGen) return false;
      set({
        volumeSettings: settings,
        images: imgs,
        localAssets: assets,
      });
      if (firstNode !== null) {
        const ch = await client.readChapter(firstNode, 0, 80, STUDIO_READ_CHAPTER_OPTS);
        if (get().projectGen !== nextGen) return false;
        set({ activeChapter: ch });
      } else {
        set({ activeChapter: null });
      }
      // Fast initial single-chapter SVG preview so canvas shows real typography immediately.
      try {
        const previewPages = MEMORY_PROFILE_LIMITS[get().memoryProfile].previewPages;
        const prev = await client.previewChapterSvg(volId, firstNode ?? undefined, previewPages);
        if (get().projectGen !== nextGen) return false;
        set({ chapterPreview: prev, previewSpreadPage: 1 });
      } catch {
        if (get().projectGen !== nextGen) return false;
        // Non-fatal if preview cannot render yet (e.g. empty chapter or missing font).
      }
    } catch (err) {
      if (get().projectGen !== nextGen) return false;
      h.reportProblem(err, null);
      return false;
    }
    h.scheduleDraftSnapshot(report.title, report.asset_bytes);
    return get().projectGen === nextGen;
  };

  const refreshStructureAndSettings = async (
    volId = get().activeVolumeId,
    limit = get().treeLimit,
    opts?: { fromHistory?: boolean; historyEvicted?: boolean },
  ): Promise<{
    report: StructureReport;
    volumeId: number;
    selectedNodeId: number | null;
  } | null> => {
    const client = get().client;
    if (!client) return null;
    const gen = get().projectGen;
    const report = await client.inspectStructure(0, limit);
    if (get().projectGen !== gen) return null;

    const nextVolId =
      report.volumes.find((v) => v.volume_id === volId)?.volume_id ??
      report.volumes[0]?.volume_id ??
      1;

    let nextNodeId = get().selectedNodeId;
    if (report.source_kind === 'pdf') {
      nextNodeId = null;
    } else {
      const assignedAll = new Set<number>();
      for (const v of report.volumes) {
        for (const nid of v.node_ids ?? []) assignedAll.add(nid);
      }
      const existsInTree = nextNodeId !== null && findNodeSummary(report.tree, nextNodeId) !== null;
      const existsInVolumes = nextNodeId !== null && assignedAll.has(nextNodeId);
      if (nextNodeId === null || (!existsInTree && !existsInVolumes)) {
        const activeVol = report.volumes.find((v) => v.volume_id === nextVolId);
        nextNodeId = activeVol?.first_node ?? findFirstLeafNodeId(report.tree);
      }
    }

    set({
      ...structureSlicePatch(report),
      activeVolumeId: nextVolId,
      selectedNodeId: nextNodeId,
    });

    const [settings, imgs] = await Promise.all([
      client.getVolumeSettings(nextVolId),
      client.inspectImages(nextVolId),
    ]);
    if (get().projectGen !== gen) return null;
    set({ volumeSettings: settings, images: imgs });
    if (opts?.fromHistory) {
      h.syncHistoryDirty(report.undo_depth, opts.historyEvicted);
    } else {
      h.markUnsaved();
    }
    h.scheduleDraftSnapshot(report.title, report.asset_bytes);
    return { report, volumeId: nextVolId, selectedNodeId: nextNodeId };
  };

  /**
   * Re-reads the active volume's settings after a craft asset is added, replaced or removed.
   * An asset in use as layout artwork changes `artwork_diagnostics`, and the core drops the
   * compiled book when it changes, which `compiled_signature_plan == null` reports.
   */
  const refreshVolumeAfterAssetChange = async (
    client: QuireClient,
    gen: number,
    opts?: { refreshPreview?: boolean },
  ) => {
    const s = get();
    if (!s.structure || s.isPdfProject || gen !== s.projectGen) return;
    const volumeId = s.activeVolumeId;
    const updated = await client.getVolumeSettings(volumeId);
    if (gen !== get().projectGen || get().activeVolumeId !== volumeId) return;
    const invalidatedCompiled = updated.compiled_signature_plan == null && get().diagnostics != null;
    if (invalidatedCompiled) {
      set({
        volumeSettings: updated,
        diagnostics: null,
        compiledPdfBytes: null,
        imposedOutput: null,
        compileState: 'idle',
      });
    } else {
      set({ volumeSettings: updated });
    }
    if (invalidatedCompiled || opts?.refreshPreview) {
      const st = get();
      if (st.assetsOpen || st.bookOptionsOpen || st.pageDesignTarget !== null) {
        rt.pendingPreviewRefresh = true;
      } else {
        void internals.refreshQuickPreview(volumeId, st.selectedNodeId);
      }
    }
  };

  const discoverRecoverableDrafts = async (oomDetected = false): Promise<StoredDraftMeta[]> => {
    if (deps.draftStore.loadDraftsMetaResult) {
      const res = await deps.draftStore.loadDraftsMetaResult(oomDetected);
      if (res.kind === 'ok') {
        rt.draftDiscoveryUncertain = false;
        return res.drafts;
      }
      rt.draftDiscoveryUncertain = true;
      return [];
    }
    try {
      const drafts = deps.draftStore.loadDraftsMeta
        ? await deps.draftStore.loadDraftsMeta(oomDetected)
        : await deps.draftStore.loadDraftMeta(oomDetected).then((d) => (d ? [d] : []));
      rt.draftDiscoveryUncertain = false;
      return drafts;
    } catch {
      rt.draftDiscoveryUncertain = true;
      return [];
    }
  };

  const rotateDraftSlotIfNeeded = () => {
    if (
      rt.draftDiscoveryUncertain ||
      get().recoveredDrafts.length > 0 ||
      get().recoveredDraft !== null
    ) {
      deps.draftStore.allocateFreshSlot?.();
      rt.draftDiscoveryUncertain = false;
    }
  };

  /**
   * Re-reads the asset listing after the engine was lost, so a font the host just quarantined
   * shows its notice at once. One refresh at a time: if the refresh itself crashes the engine,
   * the reset it triggers does not start another.
   */
  let assetRefreshAfterResetPending = false;
  const refreshAssetsAfterReset = () => {
    const client = get().client;
    if (!client || assetRefreshAfterResetPending || rt.disposed) return;
    assetRefreshAfterResetPending = true;
    void client
      .listLocalAssets()
      .then((assets) => {
        if (!rt.disposed && get().client === client) set({ localAssets: assets });
      })
      .catch(() => {
        // Best effort: the listing refreshes again on the next asset action.
      })
      .finally(() => {
        assetRefreshAfterResetPending = false;
      });
  };

  /**
   * Shared tail of the quarantine actions: refreshes the listing, the structure report's
   * loaded families, and the preview, since the set of fonts the core typesets with changed.
   */
  const refreshAfterFontQuarantineChange = async (client: QuireClient, gen: number) => {
    rt.compiledByVol.clear();
    set({ localAssets: await client.listLocalAssets() });
    if (get().structure && gen === get().projectGen) {
      const updated = await client.inspectStructure(0, get().treeLimit);
      if (gen === get().projectGen) {
        set(structureSlicePatch(updated));
      }
    }
    await refreshVolumeAfterAssetChange(client, gen, { refreshPreview: true });
  };

  const handleFatalWorkerReset = (rawError: string, code?: string) => {
    resetWorkspaceState('error');
    h.reportProblem(rawError, 'WASM engine');
    // Reloading the library respawns the engine, which settles the fonts in flight: a panic
    // quarantines them, and a second out-of-memory abort with the same fonts does too.
    if (code === 'wasm_panic' || code === 'wasm_oom') refreshAssetsAfterReset();
    const isOom =
      code === 'wasm_oom' ||
      (code === undefined &&
        !/WASM panic:/i.test(rawError) &&
        /WASM out of memory|out of memory|memory access out of bounds|WebAssembly\.Memory|allocation failed/i.test(
          rawError,
        ));

    void discoverRecoverableDrafts(isOom).then((drafts) => {
      if (drafts.length > 0 && !rt.disposed) {
        set({
          recoveredDrafts: drafts,
          recoveredDraft: drafts[0] ?? null,
        });
      }
    });
  };

  const handleSessionLost = (rawError: string) => {
    const hadProject = get().structure !== null;
    if (hadProject) {
      resetWorkspaceState('error');
    }
    h.reportProblem(rawError, 'Local Native server');
    refreshAssetsAfterReset();
    if (hadProject && get().client?.info.capabilities.draftRecovery) {
      void discoverRecoverableDrafts(false).then((drafts) => {
        if (drafts.length > 0 && !rt.disposed) {
          set({ recoveredDrafts: drafts, recoveredDraft: drafts[0] ?? null });
        }
      });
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

  const guardReplaceOrRun = (
    incomingName: string,
    action: () => Promise<boolean>,
    bypassConfirm = false,
  ): Promise<boolean> => {
    const s = get();
    if (!bypassConfirm && s.structure && hasUnsavedWork()) {
      rt.pendingReplace = async () => {
        await action();
      };
      set({
        pendingReplace: {
          kind: 'replace',
          title: s.structure.title || deps.i18n.t('app.untitled'),
          incomingName,
        },
      });
      return Promise.resolve(false);
    }
    return action();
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

  const importManuscriptDirect = (file: File) =>
    enqueueImport(async (isLatest) => {
      const ok = await h.runAction(
        async (client) => {
          const bytes = new Uint8Array(await file.arrayBuffer());
          if (!isLatest()) return false;
          const report = await client.importManuscript(file.name, bytes);
          if (!isLatest()) return false;
          rotateDraftSlotIfNeeded();
          set({ recoveredDraft: null, recoveredDrafts: [], treeLimit: 200, tourStep: null });
          const synced = await syncAfterProjectLoad(report, 1);
          if (!synced || !isLatest()) return false;
          announceImportedReport(report);
          return true;
        },
        deps.i18n.t('busy.importEpub', { name: file.name }),
        'structural',
      );
      return ok === true;
    });

  const importManuscriptsDirect = (files: File[], options?: CombineOptions) =>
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
          rotateDraftSlotIfNeeded();
          set({
            recoveredDraft: null,
            recoveredDrafts: [],
            treeLimit: 200,
            tourStep: null,
            pendingCombineFiles: null,
          });
          const synced = await syncAfterProjectLoad(report, 1);
          if (!synced || !isLatest()) return false;
          announceImportedReport(report);
          return true;
        },
        deps.i18n.tp('busy.combineManuscripts', files.length, { count: files.length }),
        'structural',
      );
      return ok === true;
    });

  const importPdfDirect = (file: File) =>
    enqueueImport(async (isLatest) => {
      const ok = await h.runAction(
        async (client) => {
          const bytes = new Uint8Array(await file.arrayBuffer());
          if (!isLatest()) return false;
          const report = await client.importPdf(file.name, bytes);
          if (!isLatest()) return false;
          rotateDraftSlotIfNeeded();
          set({ recoveredDraft: null, recoveredDrafts: [], treeLimit: 200, tourStep: null });
          const synced = await syncAfterProjectLoad(report, 1);
          if (!synced || !isLatest()) return false;
          announceImportedReport(report);
          return true;
        },
        deps.i18n.t('busy.importPdf', { name: file.name }),
        'structural',
      );
      return ok === true;
    });

  const loadArchiveDirect = (file: File) =>
    enqueueImport(async (isLatest) => {
      const ok = await h.runAction(
        async (client) => {
          const bytes = new Uint8Array(await file.arrayBuffer());
          if (!isLatest()) return false;
          const report = await client.loadProjectArchive(file.name, bytes);
          if (!isLatest()) return false;
          rotateDraftSlotIfNeeded();
          set({ recoveredDraft: null, recoveredDrafts: [], treeLimit: 200, tourStep: null });
          const synced = await syncAfterProjectLoad(report, 1);
          if (!synced || !isLatest()) return false;
          h.pushToast('ok', deps.i18n.t('toast.loadedArchive', { title: report.title }));
          return true;
        },
        deps.i18n.t('busy.openArchive', { name: file.name }),
        'structural',
      );
      return ok === true;
    });

  const actions: ProjectSliceActions = {
    connectClient: async (isCancelled?: () => boolean) => {
      try {
        const client = await deps.createClient(
          (progress) => {
            if (!isCancelled?.() && !rt.disposed) {
              set({ bootProgress: progress });
            }
          },
          (mode) => {
            if (!isCancelled?.() && !rt.disposed) {
              set({ detectedRuntimeMode: mode });
            }
          },
        );
        if (isCancelled?.() || rt.disposed) {
          await client.dispose();
          return;
        }
        rt.fatalUnsub?.();
        rt.fatalUnsub = client.onFatalReset?.(handleFatalWorkerReset) ?? null;
        rt.sessionLostUnsub?.();
        rt.sessionLostUnsub = client.onSessionLost?.(handleSessionLost) ?? null;
        set({
          initError: null,
          client,
          detectedRuntimeMode: client.info.mode,
          runtime: client.info,
        });
        deps.theme.attachNativeThemeCss(client.info.capabilities.customThemeCss);
        await client.setMemoryProfile?.(get().memoryProfile).catch(() => {
          // Best-effort sync of persisted memory preference.
        });
        const override = get().maxCompilePagesOverride;
        if (override !== null) {
          // The effective limit is whatever the engine accepted.
          let accepted = false;
          if (client.setMaxCompilePagesOverride) {
            try {
              await client.setMaxCompilePagesOverride(override);
              accepted = true;
            } catch (err) {
              console.warn(
                `[quire] compile-limit override refused: ${err instanceof Error ? err.message : String(err)}`,
              );
            }
          }
          if (!accepted && !isCancelled?.() && !rt.disposed) {
            set({ maxCompilePagesOverride: null });
          }
        }

        try {
          const assets = await client.listLocalAssets();
          if (!isCancelled?.() && !rt.disposed) set({ localAssets: assets });
        } catch {
          // Ignore if no fonts loaded yet.
        }
        if (client.listBookshelf) {
          try {
            const shelf = await client.listBookshelf();
            if (!isCancelled?.() && !rt.disposed) set({ bookshelf: shelf });
          } catch {
            // Ignore empty shelf.
          }
        }
        if (client.info.capabilities.draftRecovery) {
          await deps.draftStore.ensureTabLock?.();
          const drafts = await discoverRecoverableDrafts(false);
          if (!isCancelled?.() && !rt.disposed && drafts.length > 0) {
            set({ recoveredDrafts: drafts, recoveredDraft: drafts[0] ?? null });
          }
        }
        if (!isCancelled?.() && !rt.disposed) set({ ready: true, bootProgress: null });
      } catch (err) {
        if (isCancelled?.() || rt.disposed) return;
        set({ bootProgress: null, initError: err instanceof Error ? err.message : String(err) });
      }
    },

    retryConnect: () => {
      set({ initError: null, ready: false });
      void get().connectClient();
    },

    closeProject: async () => {
      const client = get().client;
      resetWorkspaceState('idle');
      if (!client) return;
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
    },

    requestCloseProject: () => {
      const s = get();
      if (!s.structure) return;
      if (hasUnsavedWork()) {
        rt.pendingReplace = async () => {
          await get().closeProject();
          // Discard & Close: clear this tab's active browser draft slot and keep any unrelated slots consistent.
          const activeSlot = deps.draftStore.getActiveSlot?.();
          await deps.draftStore.clearDraft();
          set((cur) => {
            const remaining = activeSlot
              ? cur.recoveredDrafts.filter((d) => d.id !== activeSlot)
              : [];
            return {
              recoveredDrafts: remaining,
              recoveredDraft: remaining[0] ?? null,
            };
          });
        };
        set({
          pendingReplace: {
            kind: 'close',
            title: s.structure.title || deps.i18n.t('app.untitled'),
          },
        });
        return;
      }
      void get().closeProject();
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

    importManuscripts: (files: File[], options?: CombineOptions) => {
      if (files.length === 0) return Promise.resolve(false);
      const label =
        options?.title?.trim() ||
        deps.i18n.tp('combine.incomingFiles', files.length, { count: files.length });
      // Keep `pendingCombineFiles` intact until the combine import actually succeeds so
      // cancelling the replace prompt or hitting an import failure preserves the user's file order.
      return guardReplaceOrRun(label, async () => {
        const ok = await importManuscriptsDirect(files, options);
        if (ok) {
          set({ pendingCombineFiles: null });
        }
        return ok;
      });
    },

    appendManuscript: async (file: File, options?: AppendOptions): Promise<boolean> => {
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
          if (report.undo_depth > prevUndoDepth || prevUndoDepth >= ENGINE_MAX_UNDO_DEPTH) {
            h.recordUndoScope('append_manuscript', []);
          } else {
            rt.undoScopes.length = 0;
            rt.redoScopes.length = 0;
          }
          set((s) => ({ assetVersion: s.assetVersion + 1 }));
          const refreshed = await internals.refreshStructureAndSettings(
            get().activeVolumeId,
            Math.max(get().treeLimit, report.tree.length),
          );
          if (!refreshed || gen !== get().projectGen) return false;
          await internals.invalidateCompiled(true, refreshed.volumeId, refreshed.selectedNodeId);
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

    exportArchive: async () => {
      // Save what the user sees: queued settings patches reach the engine before the archive is cut.
      await h.waitForPendingPatches();
      const revAtStart = rt.editRevision;
      const depthAtStart = get().structure?.undo_depth ?? 0;
      await h.runAction(
        async (client) => {
          const exported = await client.exportProjectArchiveWithReport();
          const fname = slugFile(get().structure?.title ?? 'project', 'project.quire');
          deps.triggerDownload(exported.bytes, fname, 'application/octet-stream');
          set((s) => ({ exportedArchiveCount: s.exportedArchiveCount + 1 }));
          // The downloaded file is at least as new as any shelf copy, so that copy can go.
          rt.savedBookshelfProjectId = null;
          h.markSaved(revAtStart, depthAtStart);
          const notes =
            exported.structured_warnings.length > 0
              ? exported.structured_warnings.map((w) => formatStructuredWarning(w, deps.i18n))
              : exported.warnings.map((w) => humanizeWarningText(w, deps.i18n.t));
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
        },
        deps.i18n.t('busy.exportArchive'),
        'structural',
      );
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
          const { bytes: _bytes, filename: _filename, ...report } = exported;
          void _bytes;
          void _filename;
          exportedReport = report;
          const noteCount =
            report.structured_warnings.length > 0
              ? report.structured_warnings.length
              : report.warnings.length;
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
      await h.runAction(
        async (client) => {
          const res = await client.applyPreset(presetJson, opts);
          if (get().projectGen !== genAtStart) return;
          h.recordUndoScope('apply_preset', []);
          const targetVol = opts?.volumeId ?? get().activeVolumeId;
          const refreshed = await internals.refreshStructureAndSettings(targetVol);
          if (!refreshed || get().projectGen !== genAtStart) return;
          h.scheduleDraftSnapshot(refreshed.report.title, refreshed.report.asset_bytes);
          if (get().capabilities.can_typeset) {
            await internals.invalidateCompiled(true, refreshed.volumeId, refreshed.selectedNodeId);
          } else {
            rt.compiledByVol.clear();
            const out = await client.compileBook(refreshed.volumeId);
            if (get().projectGen !== genAtStart) return;
            set({
              diagnostics: out.diagnostics,
              compiledPdfBytes: out.pdfBytes,
              imposedOutput: null,
              compileState: 'ready',
            });
          }
          applied = res;
          const noteCount =
            res.structured_warnings.length > 0
              ? res.structured_warnings.length
              : res.warnings.length;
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
      );
      return applied;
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
      const ok = await h.runAction(
        async (client) => {
          let report: StructureReport;
          try {
            report = await client.applyReplaceManuscript(args);
          } catch (err) {
            if (err instanceof QuireError) {
              errorCode = err.code;
              // Stale preview auto-restages cleanly in ReplaceSourceDialog with an inline notice (`L2`).
              if (err.code === 'stale_preview') return false;
            }
            throw err;
          }
          if (get().projectGen !== genAtStart) return false;
          if (report.undo_depth !== prevUndoDepth + 1) {
            rt.savedUndoDepth = null;
          }
          if (report.undo_depth > prevUndoDepth || prevUndoDepth >= ENGINE_MAX_UNDO_DEPTH) {
            h.recordUndoScope('replace_manuscript_source', null);
          } else {
            rt.undoScopes.length = 0;
            rt.redoScopes.length = 0;
          }
          h.clearTextDrafts();
          set((s) => ({
            assetVersion: s.assetVersion + 1,
            replaceSourceOpen: false,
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
            get().activeVolumeId,
            Math.max(get().treeLimit, report.tree.length),
          );
          if (!refreshed || get().projectGen !== genAtStart) return false;
          h.scheduleDraftSnapshot(refreshed.report.title, refreshed.report.asset_bytes);
          await internals.invalidateCompiled(true, refreshed.volumeId, refreshed.selectedNodeId);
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

    restoreDraft: async (draftId?: string) => {
      const state = get();
      const target = draftId
        ? (state.recoveredDrafts.find((d) => d.id === draftId) ??
          (state.recoveredDraft?.id === draftId ? state.recoveredDraft : null))
        : (state.recoveredDraft ?? state.recoveredDrafts[0] ?? null);
      if (!target) return;
      const removeDraftFromState = () => {
        set((s) => {
          const remaining = s.recoveredDrafts.filter((d) => d.id !== target.id);
          return {
            recoveredDrafts: remaining,
            recoveredDraft: remaining[0] ?? null,
          };
        });
      };
      // Only treat genuine `.quire` archive corruption (`archive_failed` from `ArchiveError`) as
      // positive draft corruption (`R3B-06`). Never delete on `invalid_input` (used for expired
      // upload tokens / transient validation mismatches), `wasm_oom`, `wasm_panic`, or transport errors.
      const isPositiveDraftCorruptionError = (err: unknown): boolean =>
        err instanceof QuireError && err.code === 'archive_failed';
      await enqueueImport(async (isLatest) => {
        const ok = await h.runAction(
          async (client) => {
            const loaded = await deps.draftStore.loadDraft(target.id);
            if (!isLatest()) return false;
            if (loaded.kind === 'missing' || loaded.kind === 'corrupt') {
              const lockedByOther =
                (await deps.draftStore.isSlotLockedByAnotherTab?.(target.id, target.tabId)) ??
                false;
              if (!isLatest()) return false;
              if (lockedByOther) {
                throw new Error(deps.i18n.t('toast.draftOpenInAnotherTab'));
              }
              await deps.draftStore.clearDraft(target.id);
              removeDraftFromState();
              h.pushToast('warn', deps.i18n.t('toast.draftUnavailable', { title: target.title }));
              return false;
            }
            if (loaded.kind === 'transient_error') {
              // Keep the draft intact on transient IndexedDB errors and surface the error honestly (R3A-01).
              throw loaded.error ?? new Error(deps.i18n.t('toast.draftStorageUnavailable'));
            }
            let report: StructureReport;
            try {
              report = await client.loadProjectArchive('draft.quire', loaded.record.bytes);
            } catch (err) {
              if (!isLatest()) return false;
              if (isPositiveDraftCorruptionError(err)) {
                // Never delete a slot locked by another live tab (e.g. app-version skew) (R3B-07).
                const lockedByOther =
                  (await deps.draftStore.isSlotLockedByAnotherTab?.(target.id, target.tabId)) ??
                  false;
                if (!isLatest()) return false;
                if (!lockedByOther) {
                  await deps.draftStore.clearDraft(target.id);
                  removeDraftFromState();
                  h.pushToast(
                    'warn',
                    deps.i18n.t('toast.draftUnavailable', { title: target.title }),
                  );
                  return false;
                }
              }
              // Keep the draft slot intact on non-corruption errors or when another tab owns the lock.
              throw err;
            }
            if (!isLatest()) return false;
            // Never adopt another tab's slot or the legacy `'active-project'` slot (R3A-08).
            const activeSlot = deps.draftStore.getActiveSlot?.();
            const isForeignOrLegacy = !activeSlot || activeSlot !== target.id;
            if (isForeignOrLegacy) {
              deps.draftStore.allocateFreshSlot?.();
            }
            set({ treeLimit: 200 });
            if (await syncAfterProjectLoad(report, 1)) {
              if (!isLatest()) return false;
              let retiredSource = !isForeignOrLegacy;
              if (!isForeignOrLegacy) {
                deps.draftStore.adoptActiveSlot?.(target.id);
              } else {
                // Hand off into this tab's fresh slot and retire the unlocked source slot atomically
                // in the same IndexedDB transaction so capacity limits never drop an unrelated draft (`R3B-04`, `R3C-03`, `R4-05`).
                const lockedByOther =
                  (await deps.draftStore.isSlotLockedByAnotherTab?.(target.id, target.tabId)) ??
                  false;
                const retireSlotId = !lockedByOther ? target.id : undefined;
                let saved: boolean;
                if (deps.draftStore.saveDraftWithStatus) {
                  const saveRes = await deps.draftStore.saveDraftWithStatus(
                    report.title,
                    loaded.record.bytes,
                    retireSlotId,
                  );
                  saved = saveRes.kind === 'saved';
                  if (saveRes.kind === 'full' && !rt.disposed) {
                    const curGen = get().projectGen;
                    if (rt.draftFullWarnedGen !== curGen) {
                      rt.draftFullWarnedGen = curGen;
                      h.pushToast(
                        'warn',
                        deps.i18n.t('toast.draftStorageFull', { count: saveRes.maxDrafts }),
                      );
                    }
                  }
                } else {
                  saved =
                    (await deps.draftStore.saveDraft(
                      report.title,
                      loaded.record.bytes,
                      retireSlotId,
                    )) !== false;
                }
                if (!isLatest()) return false;
                if (saved && !lockedByOther) {
                  // Idempotent on real IDB (already removed in the save transaction) and keeps
                  // 2-argument test doubles aligned.
                  await deps.draftStore.clearDraft(target.id);
                  retiredSource = true;
                }
              }
              set((s) => {
                const remaining = retiredSource
                  ? s.recoveredDrafts.filter((d) => d.id !== target.id)
                  : s.recoveredDrafts;
                return {
                  recoveredDrafts: remaining,
                  recoveredDraft: remaining[0] ?? null,
                };
              });
              h.markUnsaved();
              h.pushToast('ok', deps.i18n.t('toast.restoredDraft', { title: report.title }));
              return true;
            }
            return false;
          },
          deps.i18n.t('busy.restoreDraft'),
          'structural',
        );
        return ok === true;
      });
    },

    discardDraft: async (draftId?: string) => {
      const state = get();
      const target =
        (draftId ? state.recoveredDrafts.find((d) => d.id === draftId) : undefined) ??
        state.recoveredDraft ??
        state.recoveredDrafts[0];
      const targetId = draftId ?? target?.id;
      if (targetId) {
        const lockedByOther =
          (await deps.draftStore.isSlotLockedByAnotherTab?.(targetId, target?.tabId)) ?? false;
        if (lockedByOther) {
          h.pushToast('warn', deps.i18n.t('toast.draftOpenInAnotherTab'));
          return;
        }
      }
      await deps.draftStore.clearDraft(targetId);
      set((s) => {
        const remaining = targetId ? s.recoveredDrafts.filter((d) => d.id !== targetId) : [];
        return {
          recoveredDrafts: remaining,
          recoveredDraft: remaining[0] ?? null,
        };
      });
    },

    loadMoreTreeNodes: async () => {
      const gen = get().projectGen;
      const nextLimit = get().treeLimit + 300;
      set({ treeLimit: nextLimit });
      await h.runAction(async (client) => {
        const report = await client.inspectStructure(0, nextLimit);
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
        const report = await client.inspectStructure(0, targetLimit);
        if (get().projectGen !== gen) return null;
        set({ treeLimit: targetLimit, ...structureSlicePatch(report) });
        return report;
      });
    },

    selectVolume: async (volumeId: number) => {
      const cur = get();
      const targetVol = cur.structure?.volumes.find((v) => v.volume_id === volumeId);
      const firstNode = targetVol?.first_node ?? null;
      const volSeq = ++rt.selectVolumeSeq;
      const gen = cur.projectGen;
      // Clicking the already-active volume resets cleanly to its start without discarding compiled output.
      if (volumeId === cur.activeVolumeId && (cur.compiledPdfBytes || cur.imposedOutput)) {
        set((s) => ({
          activeSpreadPage: 1,
          previewSpreadPage: 1,
          activeSheetIndex: 0,
          inspectorPeek: null,
          inspectorScrollTop: 0,
          editTool:
            s.editTool.peeking || s.editTool.peekItems.length > 0
              ? { ...s.editTool, peeking: false, peekItems: [] }
              : s.editTool,
          selectedNodeId: firstNode !== null ? firstNode : s.selectedNodeId,
        }));
        if (firstNode !== null) {
          await h.runAction(async (client) => {
            const ch = await client.readChapter(firstNode, 0, 80, STUDIO_READ_CHAPTER_OPTS);
            if (volSeq === rt.selectVolumeSeq && gen === get().projectGen) {
              set({ activeChapter: ch });
            }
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
        cur.activeVolumeId !== volumeId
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
      const imposing = { seq: null as number | null };
      const done = await h.runAction(
        async (client) => {
          if (rt.imposeTimer !== null) {
            globalThis.clearTimeout(rt.imposeTimer);
            rt.imposeTimer = null;
          }
          rt.imposeSeq += 1;
          set((s) => ({
            activeVolumeId: volumeId,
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
            compileState: cachedTarget ? 'ready' : 'idle',
            activeSpreadPage: cachedTarget?.activeSpreadPage ?? 1,
            activeSheetIndex: 0,
            selectedNodeId: firstNode !== null ? firstNode : s.selectedNodeId,
          }));
          const [settings, imgs] = await Promise.all([
            client.getVolumeSettings(volumeId),
            client.inspectImages(volumeId),
          ]);
          if (
            volSeq !== rt.selectVolumeSeq ||
            gen !== get().projectGen ||
            get().activeVolumeId !== volumeId
          ) {
            return;
          }
          const targetStillCompiled = Boolean(
            cachedTarget && settings.compiled_signature_plan != null,
          );
          if (cachedTarget && !targetStillCompiled) {
            rt.compiledByVol.delete(volumeId);
            set({
              volumeSettings: settings,
              images: imgs,
              diagnostics: null,
              compiledPdfBytes: null,
              compileState: 'idle',
              activeSpreadPage: 1,
            });
          } else {
            set({ volumeSettings: settings, images: imgs });
          }
          if (firstNode !== null) {
            try {
              const ch = await client.readChapter(firstNode, 0, 80, STUDIO_READ_CHAPTER_OPTS);
              if (volSeq !== rt.selectVolumeSeq || gen !== get().projectGen) return;
              set({ activeChapter: ch });
            } catch {
              if (volSeq === rt.selectVolumeSeq && gen === get().projectGen) {
                set({ activeChapter: null });
              }
            }
          }
          if (get().canvasView === 'imposed' && hadSheets) {
            const impSeq = ++rt.imposeSeq;
            imposing.seq = impSeq;
            set({ compileState: 'imposing' });
            const compiled = await client.compileBook(volumeId);
            if (
              volSeq !== rt.selectVolumeSeq ||
              gen !== get().projectGen ||
              impSeq !== rt.imposeSeq ||
              get().activeVolumeId !== volumeId
            ) {
              return;
            }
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
            if (
              volSeq !== rt.selectVolumeSeq ||
              gen !== get().projectGen ||
              impSeq !== rt.imposeSeq ||
              get().activeVolumeId !== volumeId
            ) {
              return;
            }
            set({ volumeSettings: h.withQueuedOptimistic(volumeId, compiledSettings) });
            const imposed = await client.imposePdf(volumeId);
            if (
              volSeq !== rt.selectVolumeSeq ||
              gen !== get().projectGen ||
              impSeq !== rt.imposeSeq ||
              get().activeVolumeId !== volumeId
            ) {
              return;
            }
            set({ imposedOutput: imposed, compileState: 'ready' });
            return;
          }
          if (targetStillCompiled) {
            return true;
          }
          try {
            const reqSeq = ++rt.previewReqSeq;
            const previewPages = MEMORY_PROFILE_LIMITS[get().memoryProfile].previewPages;
            const prev = await client.previewChapterSvg(
              volumeId,
              firstNode ?? undefined,
              previewPages,
              0,
              true,
            );
            if (
              reqSeq === rt.previewReqSeq &&
              volSeq === rt.selectVolumeSeq &&
              gen === get().projectGen &&
              get().activeVolumeId === volumeId
            ) {
              set({
                chapterPreview: prev,
                previewSpreadPage: (prev.page_offset ?? 0) + 1,
              });
            }
          } catch {
            if (volSeq === rt.selectVolumeSeq && gen === get().projectGen) {
              set({ chapterPreview: null });
            }
          }
          return true;
        },
        deps.i18n.t('busy.openVolume', { id: volumeId }),
        'structural',
      );
      // A failed compile/impose must not leave the Sheets card spinning on 'imposing'.
      if (
        done === null &&
        imposing.seq !== null &&
        volSeq === rt.selectVolumeSeq &&
        gen === get().projectGen &&
        imposing.seq === rt.imposeSeq &&
        get().activeVolumeId === volumeId
      ) {
        set({ compileState: 'error' });
      }
    },

    refreshAssets: async () => {
      await h.runAction(async (client) => {
        set({ localAssets: await client.listLocalAssets() });
      });
    },

    registerUserFont: async (
      file: File,
      overwrite = true,
      opts?: { silent?: boolean },
    ): Promise<RegisterFontOutcome | null> => {
      const prevFamilies = new Set(get().localAssets?.loaded_font_families ?? []);
      const prevFonts = new Set((get().localAssets?.fonts ?? []).map((f) => f.toLowerCase()));
      return h.runAction(async (client): Promise<RegisterFontOutcome> => {
        const gen = get().projectGen;
        const bytes = new Uint8Array(await file.arrayBuffer());
        let result: FontRegisterResult;
        try {
          result = await client.registerUserFont(file.name, bytes, overwrite);
        } catch (err) {
          if (!overwrite && err instanceof QuireError && err.code === 'asset_exists') {
            return { status: 'conflict', message: err.message };
          }
          throw err;
        }
        rt.compiledByVol.clear();
        set({ localAssets: await client.listLocalAssets() });
        if (get().structure && gen === get().projectGen) {
          const updated = await client.inspectStructure(0, get().treeLimit);
          if (gen === get().projectGen) {
            set(structureSlicePatch(updated));
          }
        }
        await refreshVolumeAfterAssetChange(client, gen, { refreshPreview: true });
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
        return { status: 'ok', result };
      });
    },

    registerCraftAsset: async (
      category: 'initials' | 'ornaments' | 'pages',
      assetId: string,
      file: File,
      overwrite = true,
      opts?: { onConflict?: () => void },
    ): Promise<boolean> => {
      const gen = get().projectGen;
      const ok = await h.runAction(async (client) => {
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
        const bytes = new Uint8Array(await file.arrayBuffer());
        try {
          await client.registerCraftAsset(category, assetId, file.name, bytes, overwrite);
        } catch (err) {
          if (!overwrite && err instanceof QuireError && err.code === 'asset_exists' && opts?.onConflict) {
            opts.onConflict();
            return false;
          }
          throw err;
        }
        const assets = await client.listLocalAssets();
        rt.compiledByVol.clear();
        set((s) => ({ localAssets: assets, assetVersion: s.assetVersion + 1 }));
        await refreshVolumeAfterAssetChange(client, gen);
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
      opts?: { onConflicts?: (conflictIds: string[]) => void },
    ): Promise<string[]> => {
      const uploaded: string[] = [];
      const failed: string[] = [];
      const conflicts: string[] = [];
      const gen = get().projectGen;
      await h.runAction(async (client) => {
        for (const item of items) {
          try {
            const bytes = new Uint8Array(await item.file.arrayBuffer());
            await client.registerCraftAsset(
              category,
              item.assetId,
              item.file.name,
              bytes,
              overwrite,
            );
            uploaded.push(item.assetId);
          } catch (err) {
            if (
              !overwrite &&
              err instanceof QuireError &&
              err.code === 'asset_exists' &&
              opts?.onConflicts
            ) {
              conflicts.push(item.assetId);
            } else {
              failed.push(item.file.name);
            }
          }
        }
        const assets = await client.listLocalAssets();
        if (uploaded.length > 0) rt.compiledByVol.clear();
        set((s) => ({
          localAssets: assets,
          assetVersion: uploaded.length > 0 ? s.assetVersion + 1 : s.assetVersion,
        }));
        if (uploaded.length > 0) {
          await refreshVolumeAfterAssetChange(client, gen);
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
        } else if (failed.length > 0) {
          h.pushToast(
            'danger',
            deps.i18n.t('toast.assetsBatchFailed', {
              count: failed.length,
              names: failed.slice(0, 3).join(', '),
            }),
          );
        }
        if (conflicts.length > 0) {
          opts?.onConflicts?.(conflicts);
        }
      });
      return uploaded;
    },

    removeLocalAssets: async (
      category: 'fonts' | 'initials' | 'ornaments' | 'pages',
      assetIds: readonly string[],
      name: string,
    ): Promise<boolean> => {
      const gen = get().projectGen;
      const ok = await h.runAction(async (client) => {
        if (!client.removeLocalAsset) return false;
        let removedAll = true;
        let firstErr: unknown = null;
        for (const assetId of assetIds) {
          // A throw counts as a failed removal: the refresh below must still run, or the list
          // keeps the files an earlier iteration already deleted.
          try {
            const removed = await client.removeLocalAsset(category, assetId);
            if (!removed) removedAll = false;
          } catch (err) {
            removedAll = false;
            if (firstErr === null) firstErr = err;
          }
        }
        const assets = await client.listLocalAssets();
        rt.compiledByVol.clear();
        set((s) => ({
          localAssets: assets,
          assetVersion: category === 'fonts' ? s.assetVersion : s.assetVersion + 1,
        }));
        // The structure report lists the loaded families too: refresh it so a removed family
        // leaves the font pickers.
        if (category === 'fonts' && get().structure && gen === get().projectGen) {
          const updated = await client.inspectStructure(0, get().treeLimit);
          if (gen === get().projectGen) {
            set(structureSlicePatch(updated));
          }
        }
        await refreshVolumeAfterAssetChange(client, gen, { refreshPreview: category === 'fonts' });
        if (firstErr !== null) {
          h.reportProblem(firstErr, null);
        } else {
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
      const ok = await h.runAction(async (client) => {
        const reenabled = await client.reenableQuarantinedFont(idOrDigest);
        await refreshAfterFontQuarantineChange(client, gen);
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

    removeQuarantinedFont: async (idOrDigest: string, displayName: string): Promise<boolean> => {
      const gen = get().projectGen;
      const ok = await h.runAction(async (client) => {
        if (!client.removeLocalAsset) return false;
        const removed = await client.removeLocalAsset('fonts', idOrDigest);
        await refreshAfterFontQuarantineChange(client, gen);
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

    refreshBookshelf: async () => {
      await h.runAction(async (client) => {
        if (!client.listBookshelf) return;
        set({ bookshelf: await client.listBookshelf() });
      });
    },

    saveToBookshelf: async (projectId?: string, label?: string) => {
      await h.waitForPendingPatches();
      const saved = await h.runAction(async (client) => {
        if (!client.saveToBookshelf) return false;
        const revAtStart = rt.editRevision;
        const depthAtStart = get().structure?.undo_depth ?? 0;
        const entry = await client.saveToBookshelf(projectId, label);
        const shelf = await client.listBookshelf!();
        if (rt.draftTimer !== null) {
          globalThis.clearTimeout(rt.draftTimer);
          rt.draftTimer = null;
        }
        rt.draftPendingReschedule = null;
        rt.draftFullWarnedGen = null;
        const activeSlot = deps.draftStore.getActiveSlot?.();
        await deps.draftStore.clearDraft();
        set((cur) => {
          const remaining = activeSlot
            ? cur.recoveredDrafts.filter((d) => d.id !== activeSlot)
            : [];
          return {
            bookshelf: shelf,
            recoveredDrafts: remaining,
            recoveredDraft: remaining[0] ?? null,
          };
        });
        rt.savedBookshelfProjectId = entry.project_id;
        h.markSaved(revAtStart, depthAtStart);
        h.pushToast('ok', deps.i18n.t('toast.shelfSaved', { title: entry.title }));
        return true;
      });
      return saved === true;
    },

    openFromBookshelf: async (projectId: string, checkpoint?: string) => {
      const label = get().bookshelf.find((b) => b.project_id === projectId)?.title ?? projectId;
      await guardReplaceOrRun(label, () =>
        enqueueImport(async (isLatest) => {
          const ok = await h.runAction(
            async (client) => {
              if (!client.openFromBookshelf) return false;
              const report = await client.openFromBookshelf(projectId, checkpoint);
              if (!isLatest()) return false;
              rotateDraftSlotIfNeeded();
              set({ recoveredDraft: null, recoveredDrafts: [], treeLimit: 200 });
              if (!(await syncAfterProjectLoad(report, 1)) || !isLatest()) return false;
              rt.savedBookshelfProjectId = projectId;
              set({ bookshelfOpen: false });
              h.pushToast('ok', deps.i18n.t('toast.shelfOpened', { title: report.title }));
              return true;
            },
            deps.i18n.t('busy.openShelf'),
            'structural',
          );
          return ok === true;
        }),
      );
    },

    deleteFromBookshelf: async (projectId: string) => {
      const deleted = await h.runAction(async (client) => {
        if (!client.deleteFromBookshelf) return false;
        const title = get().bookshelf.find((b) => b.project_id === projectId)?.title ?? projectId;
        await client.deleteFromBookshelf(projectId);
        const open = get().structure;
        if (rt.savedBookshelfProjectId === projectId && open) {
          // The shelf copy was the open book's only save, so the book is unsaved again. No edit
          // revision or undo depth matches a deleted save.
          rt.savedBookshelfProjectId = null;
          rt.savedRevision = -1;
          rt.savedUndoDepth = null;
          h.syncDirtyFlag(true);
          h.scheduleDraftSnapshot(open.title, open.asset_bytes);
        }
        set({ bookshelf: await client.listBookshelf!() });
        h.pushToast('neutral', deps.i18n.t('toast.shelfDeleted', { title }));
        return true;
      });
      return deleted === true;
    },

    startTutorial: async () => {
      set({
        ...closeProjectDialogsPatch(),
        settingsOpen: false,
      });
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
          if (await importManuscriptDirect(file)) {
            set((s) => ({
              canvasView: 'spread',
              tourRunId: s.tourRunId + 1,
              tourStep: 0,
            }));
          }
        },
        'structural',
      );
    },

    requestTutorial: () => {
      if (get().structure) {
        set({ tutorialConfirmOpen: true });
      } else {
        void get().startTutorial();
      }
    },

    // Reading traces must not go through runAction: that would clear `lastError`, which the
    // Craft Inspector shows next to the traces for debugging.
    getTraces: async (clear = false) => {
      const client = get().client;
      if (!client) return null;
      try {
        return await client.getTraces(clear);
      } catch {
        return null;
      }
    },

    shutdownLocalServer: async () => {
      await h.runAction(async (client) => {
        if (!client.shutdownServer) return;
        await client.shutdownServer();
        set({ serverStopped: true });
      });
    },
  };

  return { actions, resetWorkspaceState, syncAfterProjectLoad, refreshStructureAndSettings };
}
