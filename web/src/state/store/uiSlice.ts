import { parseOversizeError } from '@/client/humanizeError';
import type { MemoryProfile } from '@/client/types';
import { DEFAULT_PAPER_CALIPER_MM } from '@/features/ribbon/caliperStack';
import {
  isDownloadPathname,
  writeCompileLimitOverride,
  writeMemoryProfile,
  writeRibbonCollapsed,
  writeShowPrintGuides,
  writeStoredProblems,
} from './helpers';
import type { RuntimeHelpers } from './runtimeHelpers';
import type {
  AppRoute,
  CanvasViewMode,
  InspectorTabId,
  LeftPaneTab,
  PageDesignTarget,
  RibbonTabId,
  RightToolPanel,
  StoreGet,
  StoreInternals,
  StoreSet,
  StudioActions,
  StudioDeps,
  StudioRuntime,
  StudioState,
} from './types';

export type UiSliceActions = Pick<
  StudioActions,
  | 'setMemoryProfile'
  | 'setMaxCompilePagesOverride'
  | 'setShowPrintGuides'
  | 'setRoute'
  | 'syncRouteFromLocation'
  | 'setRibbonTab'
  | 'setRibbonCollapsed'
  | 'setRibbonSheetOpen'
  | 'setPhoneKeyBarActive'
  | 'setPhoneFindKeyboardOpen'
  | 'setInspectorPeek'
  | 'setInspectorScrollTop'
  | 'returnToInspectorFromPeek'
  | 'setCanvasView'
  | 'switchCanvasView'
  | 'setLeftPaneTab'
  | 'setLeftPaneOpen'
  | 'setInspectorOpen'
  | 'setInspectorTab'
  | 'openInspector'
  | 'toggleInspectorSection'
  | 'clearInspectorReveal'
  | 'setInspectorNudgeLimits'
  | 'setInspectorNudgeState'
  | 'seedInspectorOverride'
  | 'setInspectorOverrideDraft'
  | 'clearInspectorOverrideDrafts'
  | 'setSettingsOpen'
  | 'setBookshelfOpen'
  | 'setExportManuscriptOpen'
  | 'setPresetDialogOpen'
  | 'setReplaceSourceOpen'
  | 'setAssetsOpen'
  | 'setImagesModalOpen'
  | 'setBookOptionsOpen'
  | 'setImposeOptionsOpen'
  | 'setSignaturesDialogOpen'
  | 'setPageDesignTarget'
  | 'setRightToolPanel'
  | 'openQuickFind'
  | 'closeQuickFind'
  | 'closeEditReview'
  | 'patchEditTool'
  | 'triggerEditToolRescan'
  | 'setCommandPaletteOpen'
  | 'noteCommandPaletteSearch'
  | 'pulseSpotlight'
  | 'clearSpotlight'
  | 'setSelectedImageAssetId'
  | 'setActiveSpreadPage'
  | 'setActiveSheetIndex'
  | 'setPreviewSpreadPage'
  | 'openSplitEditor'
  | 'closeSplitEditor'
  | 'setTutorialConfirmOpen'
  | 'setTourStep'
  | 'setDismissedOversize'
  | 'setLatestRelease'
  | 'pushToast'
  | 'dismissToast'
  | 'setToastsPaused'
  | 'openDiagnostics'
  | 'setSettingsFocus'
  | 'clearProblemLog'
  | 'saveCustomThemeCss'
  | 'deleteCustomThemeCss'
>;

export function createUiSlice(
  set: StoreSet,
  get: StoreGet,
  rt: StudioRuntime,
  deps: StudioDeps,
  h: RuntimeHelpers,
  internals: StoreInternals,
): UiSliceActions {
  /** Shared reducer patch for every path that closes Edit Review or Quick Find cleanly. */
  const closeEditToolPatch = (
    state: StudioState,
    opts: { closeQuickFind?: boolean; returnToQuick?: boolean } = {},
  ) => {
    const returnToQuick = Boolean(opts.returnToQuick && state.rightToolPanel === 'find');
    const restoreLeftPane = state.rightToolPanel !== null && state.editTool.leftPaneAutoOpened;
    return {
      rightToolPanel: null as RightToolPanel,
      editFindBarOpen: returnToQuick
        ? true
        : opts.closeQuickFind
          ? false
          : state.editFindBarOpen,
      ...(restoreLeftPane ? { leftPaneOpen: false } : {}),
      editTool: {
        ...state.editTool,
        leftPaneAutoOpened: false,
        peeking: false,
        skippedKeys: [] as string[],
        skipsResetChapter: null,
        ...(!returnToQuick
          ? {
              nodeMatchCounts: {},
              activeChapterMarks: {},
              currentOccurrenceKey: null,
              peekItems: [],
            }
          : {}),
      },
    };
  };

  return {
    setMemoryProfile: (profile: MemoryProfile) => {
      if (profile === 'low_memory') {
        rt.compiledByVol.clear();
      }
      set({ memoryProfile: profile });
      writeMemoryProfile(deps.localStorage, profile);
      void get()
        .client?.setMemoryProfile?.(profile)
        .catch(() => {
          // Ignore if client isn't connected yet; connectClient syncs on init.
        });
    },

    setMaxCompilePagesOverride: async (maxPages: number | null) => {
      const client = get().client;
      if (client?.setMaxCompilePagesOverride) {
        try {
          await client.setMaxCompilePagesOverride(maxPages);
        } catch (err) {
          const msg = err instanceof Error ? err.message : String(err);
          h.pushToast('danger', msg);
          return;
        }
      }
      writeCompileLimitOverride(deps.localStorage, maxPages);
      set((s) => ({
        maxCompilePagesOverride: maxPages,
        dismissedOversize: null,
        lastOversizeError: null,
        lastError:
          s.lastOversizeError || (s.lastError && parseOversizeError(s.lastError))
            ? null
            : s.lastError,
      }));
    },

    setShowPrintGuides: (show: boolean) => {
      set({ showPrintGuides: show });
      writeShowPrintGuides(deps.localStorage, show);
    },

    setRoute: (next: AppRoute) => {
      set((s) => ({
        route: next,
        downloadOpenedFromStudio:
          next === 'download' ? s.route === 'studio' || s.downloadOpenedFromStudio : false,
      }));
      const studioPath = get().client?.info.mode === 'local_native' ? '/' : '/studio';
      const targetPath = next === 'download' ? '/download' : studioPath;
      if (deps.getPathname() !== targetPath) {
        deps.pushPathname(targetPath);
      }
    },

    syncRouteFromLocation: (pathname: string) => {
      const next: AppRoute = isDownloadPathname(pathname) ? 'download' : 'studio';
      set((s) => ({
        route: next,
        downloadOpenedFromStudio:
          next === 'download' ? s.route === 'studio' || s.downloadOpenedFromStudio : false,
      }));
    },

    setRibbonCollapsed: (collapsed: boolean) => {
      set({ ribbonCollapsed: collapsed });
      writeRibbonCollapsed(deps.localStorage, collapsed);
    },

    setRibbonSheetOpen: (open: boolean) => set({ ribbonSheetOpen: open }),
    setPhoneKeyBarActive: (active: boolean) => set({ phoneKeyBarActive: active }),
    setPhoneFindKeyboardOpen: (open: boolean) => set({ phoneFindKeyboardOpen: open }),
    setInspectorPeek: (peek) =>
      set((s) => ({
        inspectorPeek: peek,
        inspectorOpen: peek ? false : s.inspectorOpen,
      })),
    setInspectorScrollTop: (top) => set({ inspectorScrollTop: top }),
    returnToInspectorFromPeek: () =>
      set({
        inspectorPeek: null,
        inspectorOpen: true,
      }),

    setRibbonTab: (tab: RibbonTabId, opts?: { syncPosition?: boolean }) => {
      const state = get();
      if (!state.structure && tab !== 'file') return;
      if (tab === 'structure' && !state.capabilities.can_edit_structure) return;
      if (tab === 'edit' && !state.capabilities.can_edit_text) return;
      if (tab === 'typeset' && !state.capabilities.can_typeset) return;
      if (tab === 'impose' && !state.capabilities.can_impose) return;

      // Close Book Options cleanly (flushing any deferred preview refresh) when leaving Typeset.
      if (tab !== 'typeset' && state.bookOptionsOpen) {
        get().setBookOptionsOpen(false);
      }
      // Close Impose Options cleanly (flushing any deferred preview or re-impose) when leaving Impose.
      if (tab !== 'impose' && state.imposeOptionsOpen) {
        get().setImposeOptionsOpen(false);
      }

      const prevCanvasView = state.canvasView;
      let nextCanvasView = prevCanvasView;
      if (tab === 'typeset' && state.capabilities.can_typeset) {
        nextCanvasView = 'spread';
      } else if (tab === 'edit' && state.capabilities.can_edit_text) {
        nextCanvasView = 'edit';
      } else if (tab === 'impose') {
        nextCanvasView = 'imposed';
      } else if (tab === 'structure' && prevCanvasView === 'imposed') {
        nextCanvasView = 'spread';
      }

      writeRibbonCollapsed(deps.localStorage, false);
      const leavingEdit = tab !== 'edit' || nextCanvasView !== 'edit';
      set({
        ribbonTab: tab,
        ribbonCollapsed: false,
        ...(leavingEdit ? closeEditToolPatch(state, { closeQuickFind: true }) : {}),
        canvasView: nextCanvasView,
      });
      if (opts?.syncPosition !== false && prevCanvasView !== nextCanvasView) {
        internals.syncReadingPosition(prevCanvasView, nextCanvasView);
      }
    },

    setCanvasView: (view: CanvasViewMode, opts?: { syncPosition?: boolean }) => {
      const state = get();
      const prev = state.canvasView;
      if (view === 'edit' && !state.capabilities.can_edit_text) return;
      if (view === 'imposed' && !state.capabilities.can_impose) return;
      const leavingEdit = view !== 'edit';
      set({
        canvasView: view,
        ...(leavingEdit ? closeEditToolPatch(state, { closeQuickFind: true }) : {}),
      });
      if (opts?.syncPosition !== false && prev !== view) {
        internals.syncReadingPosition(prev, view);
      }
    },

    switchCanvasView: (view: CanvasViewMode, opts?: { syncPosition?: boolean }) => {
      set({ ribbonSheetOpen: false });
      if (view === 'edit') {
        get().setRibbonTab('edit', opts);
      } else if (view === 'imposed') {
        get().setRibbonTab('impose', opts);
      } else {
        get().setCanvasView('spread', opts);
        const state = get();
        if (state.ribbonTab === 'impose' && state.capabilities.can_typeset) {
          get().setRibbonTab('typeset', { syncPosition: false });
        }
      }
    },

    setLeftPaneTab: (tab: LeftPaneTab) => set({ leftPaneTab: tab }),
    setLeftPaneOpen: (open: boolean) =>
      set((s) => ({
        leftPaneOpen: open,
        ...(open ? { ribbonSheetOpen: false } : {}),
        // Manual pane toggle overrides auto-restore on review close (Edit spec 2.3).
        editTool: s.editTool.leftPaneAutoOpened
          ? { ...s.editTool, leftPaneAutoOpened: false }
          : s.editTool,
      })),
    setInspectorOpen: (open: boolean) => {
      if (open) {
        get().openInspector();
        return;
      }
      set({ inspectorOpen: false, inspectorPeek: null, inspectorScrollTop: 0 });
    },
    setInspectorTab: (tab: InspectorTabId) => {
      set((s) => {
        const has = s.inspectorOpenSections.includes(tab);
        const nextSections = has ? s.inspectorOpenSections : [...s.inspectorOpenSections, tab];
        return {
          inspectorOpenSections: nextSections,
          inspectorReveal: { section: tab, token: (s.inspectorReveal?.token ?? 0) + 1 },
        };
      });
    },
    openInspector: (opts) => {
      set((s) => {
        const isPdf = s.isPdfProject;
        let nextSections = s.inspectorOpenSections;
        let reveal: InspectorTabId | undefined = opts?.reveal;

        if (isPdf) {
          nextSections = ['warnings'];
          reveal = 'warnings';
        } else if (opts?.sections) {
          nextSections = [...new Set(opts.sections)];
          reveal = reveal ?? nextSections[0];
        } else if (opts?.addSections) {
          nextSections = [...new Set([...s.inspectorOpenSections, ...opts.addSections])];
          reveal = reveal ?? opts.addSections[0];
        } else if (!s.inspectorHasOpened) {
          const initial: InspectorTabId[] = [];
          const diag = s.diagnostics;
          if (diag) {
            if (diag.short_trailing_pages.length > 0) initial.push('trailing');
            if (diag.widows_and_orphans.length > 0) initial.push('widows');
            if (diag.image_warnings.length > 0) initial.push('images');
            if (
              diag.warnings.length > 0 ||
              (s.structure?.import_warnings?.length ?? 0) > 0 ||
              (s.structure?.warnings?.length ?? 0) > 0
            ) {
              initial.push('warnings');
            }
          } else {
            const imgCount =
              s.images.filter((i) => i.severity !== 'ok').length +
              (s.volumeSettings?.artwork_diagnostics ?? []).filter((i) => i.severity !== 'ok').length;
            if (imgCount > 0) initial.push('images');
            const warnCount =
              (s.structure?.import_warnings?.length ?? 0) +
              (s.structure?.warnings?.length ?? 0) +
              (s.volumeSettings?.warnings?.length ?? 0);
            if (warnCount > 0) initial.push('warnings');
          }
          nextSections = initial;
          reveal = reveal ?? initial[0];
        }

        const nextReveal = reveal
          ? { section: reveal, token: (s.inspectorReveal?.token ?? 0) + 1 }
          : s.inspectorReveal;
        return {
          inspectorOpen: true,
          inspectorPeek: null,
          ribbonSheetOpen: false,
          ...(s.rightToolPanel !== null ? closeEditToolPatch(s, { returnToQuick: true }) : {}),
          inspectorHasOpened: true,
          inspectorOpenSections: nextSections,
          inspectorReveal: nextReveal,
        };
      });
    },
    toggleInspectorSection: (section: InspectorTabId) => {
      set((s) => {
        const has = s.inspectorOpenSections.includes(section);
        const nextSections = has
          ? s.inspectorOpenSections.filter((id) => id !== section)
          : [...s.inspectorOpenSections, section];
        return {
          inspectorOpenSections: nextSections,
        };
      });
    },
    clearInspectorReveal: () => set({ inspectorReveal: null }),
    setInspectorNudgeLimits: (maxLeading, maxTracking) =>
      set({
        inspectorNudgeMaxLeading: maxLeading,
        inspectorNudgeMaxTracking: maxTracking,
      }),
    setInspectorNudgeState: (entry) => set({ inspectorNudgeState: entry }),
    seedInspectorOverride: (seed) =>
      set((s) => ({
        inspectorSeedOverride: seed
          ? { ...seed, token: (s.inspectorSeedOverride?.token ?? 0) + 1 }
          : null,
      })),
    setInspectorOverrideDraft: (nodeId, draft) =>
      set((s) => {
        if (draft === null) {
          if (!(nodeId in s.inspectorOverrideDrafts)) return s;
          const next = { ...s.inspectorOverrideDrafts };
          delete next[nodeId];
          return { inspectorOverrideDrafts: next };
        }
        return {
          inspectorOverrideDrafts: {
            ...s.inspectorOverrideDrafts,
            [nodeId]: draft,
          },
        };
      }),
    clearInspectorOverrideDrafts: () => set({ inspectorOverrideDrafts: {} }),
    setSettingsOpen: (open: boolean) =>
      set((s) => ({ settingsOpen: open, ribbonSheetOpen: open ? false : s.ribbonSheetOpen })),
    setBookshelfOpen: (open: boolean) => {
      set((s) => ({ bookshelfOpen: open, ribbonSheetOpen: open ? false : s.ribbonSheetOpen }));
      if (
        !open &&
        rt.draftBlockedByFull &&
        rt.shelfCapacityFreed &&
        rt.shelf?.kind === 'browser_storage'
      ) {
        const st = get().structure;
        rt.shelfCapacityFreed = false;
        if (st) {
          rt.draftBlockedByFull = false;
          h.scheduleDraftSnapshot(st.title, st.asset_bytes);
        }
      }
    },
    setExportManuscriptOpen: (open: boolean) =>
      set((s) => {
        if (open && (!s.structure || !s.capabilities.can_typeset)) return s;
        return {
          exportManuscriptOpen: open,
          ribbonSheetOpen: open ? false : s.ribbonSheetOpen,
        };
      }),
    setPresetDialogOpen: (open: boolean) =>
      set((s) => {
        if (open && !s.structure) return s;
        return {
          presetDialogOpen: open,
          ribbonSheetOpen: open ? false : s.ribbonSheetOpen,
        };
      }),
    setReplaceSourceOpen: (open: boolean) =>
      set((s) => {
        if (open && (!s.structure || !s.capabilities.can_typeset)) return s;
        return {
          replaceSourceOpen: open,
          ribbonSheetOpen: open ? false : s.ribbonSheetOpen,
        };
      }),
    setAssetsOpen: (open: boolean, options?: { returnToBookOptions?: boolean }) => {
      if (open) {
        set({
          assetsOpen: true,
          assetsReturnToBookOptions: Boolean(options?.returnToBookOptions),
        });
        return;
      }
      const wasOpen = get().assetsOpen;
      const returnTo = get().assetsReturnToBookOptions;
      set({ assetsOpen: false, assetsReturnToBookOptions: false });
      if (!wasOpen) return;
      if (returnTo) {
        // Book Options flushes any deferred preview refresh when it closes itself.
        get().setBookOptionsOpen(true);
        return;
      }
      if (rt.pendingPreviewRefresh) {
        rt.pendingPreviewRefresh = false;
        const s = get();
        void internals.refreshQuickPreview(s.activeVolumeId, s.selectedNodeId);
      }
    },

    setImagesModalOpen: (open: boolean, focusAssetId?: string | null) => {
      set((s) => ({
        imagesModalOpen: open,
        selectedImageAssetId: focusAssetId !== undefined ? focusAssetId : s.selectedImageAssetId,
      }));
      if (!open) {
        if (rt.pendingPreviewRefresh) {
          const closeGen = get().projectGen;
          void Promise.resolve().then(() => {
            if (
              !rt.pendingPreviewRefresh ||
              rt.disposed ||
              get().imagesModalOpen ||
              get().projectGen !== closeGen
            ) {
              return;
            }
            rt.pendingPreviewRefresh = false;
            const s = get();
            void internals.refreshQuickPreview(s.activeVolumeId, s.selectedNodeId);
          });
        }
        return;
      }
      const { client, activeVolumeId, projectGen } = get();
      if (!client) return;
      client.inspectImages(activeVolumeId).then(
        (imgs) => {
          const cur = get();
          if (cur.projectGen === projectGen && cur.activeVolumeId === activeVolumeId) {
            set({ images: imgs });
          }
        },
        () => {
          // Keep the last known list if the engine cannot re-read it.
        },
      );
    },

    setBookOptionsOpen: (open: boolean) => {
      set((s) => ({
        bookOptionsOpen: open,
        sawBookOptions: open ? true : s.sawBookOptions,
      }));
      if (!open && rt.pendingPreviewRefresh) {
        rt.pendingPreviewRefresh = false;
        const s = get();
        void internals.refreshQuickPreview(s.activeVolumeId, s.selectedNodeId);
      }
    },

    setImposeOptionsOpen: (open: boolean) => {
      set((s) => ({
        imposeOptionsOpen: open,
        sawImposeOptions: open ? true : s.sawImposeOptions,
      }));
      const s = get();
      if (!open && !s.signaturesDialogOpen) {
        if (rt.pendingPreviewRefresh) {
          rt.pendingPreviewRefresh = false;
          void internals.refreshQuickPreview(s.activeVolumeId, s.selectedNodeId);
        }
        if (rt.pendingReimpose) {
          rt.pendingReimpose = false;
          if (s.imposedOutput !== null) {
            const caliper = s.volumeSettings?.paper_caliper_mm ?? DEFAULT_PAPER_CALIPER_MM;
            internals.scheduleAutoImpose(s.activeVolumeId, caliper, 0);
          }
        }
      }
    },

    setSignaturesDialogOpen: (open: boolean, options?: { returnToImposeOptions?: boolean }) => {
      if (open) {
        set({
          signaturesDialogOpen: true,
          signaturesReturnToImposeOptions: Boolean(options?.returnToImposeOptions),
        });
        return;
      }
      const wasOpen = get().signaturesDialogOpen;
      const returnTo =
        options?.returnToImposeOptions === false ? false : get().signaturesReturnToImposeOptions;
      set({ signaturesDialogOpen: false, signaturesReturnToImposeOptions: false });
      if (!wasOpen) return;
      if (returnTo) {
        // Impose Options flushes any deferred preview refresh or re-impose when it closes itself.
        get().setImposeOptionsOpen(true);
        return;
      }
      const s = get();
      if (!s.imposeOptionsOpen) {
        if (rt.pendingPreviewRefresh) {
          rt.pendingPreviewRefresh = false;
          void internals.refreshQuickPreview(s.activeVolumeId, s.selectedNodeId);
        }
        if (rt.pendingReimpose) {
          rt.pendingReimpose = false;
          if (s.imposedOutput !== null) {
            const caliper = s.volumeSettings?.paper_caliper_mm ?? DEFAULT_PAPER_CALIPER_MM;
            internals.scheduleAutoImpose(s.activeVolumeId, caliper, 0);
          }
        }
      }
    },

    setPageDesignTarget: (
      target: PageDesignTarget | null,
      opts?: { skipReturnToBookOptions?: boolean },
    ) => {
      if (target !== null && !get().capabilities.can_typeset) return;
      const prev = get().pageDesignTarget;
      set({ pageDesignTarget: target });
      if (prev === null || target !== null) return;
      if (prev.returnToBookOptions && !opts?.skipReturnToBookOptions) {
        // Book Options flushes the deferred preview refresh when it closes itself.
        get().setBookOptionsOpen(true);
        return;
      }
      if (rt.pendingPreviewRefresh) {
        rt.pendingPreviewRefresh = false;
        const s = get();
        void internals.refreshQuickPreview(s.activeVolumeId, s.selectedNodeId);
      }
    },

    setRightToolPanel: (panel: RightToolPanel) => {
      const state = get();
      if (panel !== null) {
        if (!state.structure || !state.capabilities.can_edit_text) return;
        const prevCanvasView = state.canvasView;
        const needLeftPane = !state.leftPaneOpen && deps.getViewportWidth() > 720;
        const switchingMode = state.rightToolPanel !== panel;
        writeRibbonCollapsed(deps.localStorage, false);
        set((s) => ({
          ribbonTab: 'edit',
          ribbonCollapsed: false,
          ribbonSheetOpen: false,
          canvasView: 'edit',
          rightToolPanel: panel,
          editFindBarOpen: false,
          inspectorOpen: false,
          inspectorPeek: null,
          leftPaneOpen: needLeftPane ? true : s.leftPaneOpen,
          editTool: {
            ...s.editTool,
            leftPaneAutoOpened: needLeftPane ? true : s.editTool.leftPaneAutoOpened,
            peeking: false,
            skipsResetChapter: null,
            ...(switchingMode
              ? {
                  skippedKeys: [],
                  currentOccurrenceKey: null,
                  listScrollTop: 0,
                  peekItems: [],
                }
              : {}),
          },
        }));
        if (prevCanvasView !== 'edit') {
          internals.syncReadingPosition(prevCanvasView, 'edit');
        }
        return;
      }
      set((s) => closeEditToolPatch(s));
    },

    openQuickFind: () => {
      const state = get();
      if (!state.structure || !state.capabilities.can_edit_text) return;
      const prevCanvasView = state.canvasView;
      writeRibbonCollapsed(deps.localStorage, false);
      set((s) => ({
        ribbonTab: 'edit',
        ribbonCollapsed: false,
        ribbonSheetOpen: false,
        canvasView: 'edit',
        ...closeEditToolPatch(s, { returnToQuick: false }),
        editFindBarOpen: true,
      }));
      if (prevCanvasView !== 'edit') {
        internals.syncReadingPosition(prevCanvasView, 'edit');
      }
    },

    closeQuickFind: () => {
      set((s) => closeEditToolPatch(s, { closeQuickFind: true }));
    },

    closeEditReview: (mode: 'close' | 'return_to_quick' = 'close') => {
      set((s) => closeEditToolPatch(s, { returnToQuick: mode === 'return_to_quick' }));
    },

    patchEditTool: (patch) =>
      set((s) => ({
        editTool: { ...s.editTool, ...patch },
      })),

    triggerEditToolRescan: (nodeId = null) =>
      set((s) => ({
        editTool: {
          ...s.editTool,
          rescanToken: s.editTool.rescanToken + 1,
          rescanNodeId: nodeId,
        },
      })),
    setCommandPaletteOpen: (open: boolean) =>
      set((s) => ({ commandPaletteOpen: open, ribbonSheetOpen: open ? false : s.ribbonSheetOpen })),
    noteCommandPaletteSearch: () => {
      if (!get().sawCommandPaletteSearch) set({ sawCommandPaletteSearch: true });
    },

    clearSpotlight: () => {
      if (rt.spotlightTimer !== null) {
        globalThis.clearTimeout(rt.spotlightTimer);
        rt.spotlightTimer = null;
      }
      set({ spotlight: null });
    },

    pulseSpotlight: (selector: string, label?: string) => {
      if (rt.spotlightTimer !== null) {
        globalThis.clearTimeout(rt.spotlightTimer);
      }
      set({ spotlight: { selector, label } });
      if (!rt.disposed) {
        rt.spotlightTimer = globalThis.setTimeout(() => {
          rt.spotlightTimer = null;
          set({ spotlight: null });
        }, 4500);
      }
    },

    setSelectedImageAssetId: (assetId: string | null) => set({ selectedImageAssetId: assetId }),
    setActiveSpreadPage: (page: number) => {
      rt.spreadNavSeq += 1;
      rt.lastNavSource = 'spread';
      set({ activeSpreadPage: page });
    },
    setActiveSheetIndex: (idx: number) => set({ activeSheetIndex: idx }),
    setPreviewSpreadPage: (page: number) => {
      rt.spreadNavSeq += 1;
      rt.lastNavSource = 'spread';
      set({ previewSpreadPage: page });
    },
    openSplitEditor: (targetPages?: number) => {
      if (!get().capabilities.can_split_volumes) return;
      set({ splitEditorRequest: { targetPages } });
    },
    closeSplitEditor: () => set({ splitEditorRequest: null }),
    setTutorialConfirmOpen: (open: boolean) => set({ tutorialConfirmOpen: open }),
    setTourStep: (step: number | null) => set({ tourStep: step }),
    setDismissedOversize: (key: string | null) => set({ dismissedOversize: key }),
    setLatestRelease: (manifest) => set({ latestRelease: manifest }),

    pushToast: h.pushToast,
    dismissToast: h.dismissToast,
    setToastsPaused: h.setToastsPaused,

    openDiagnostics: () => set({ settingsFocus: 'diagnostics', settingsOpen: true }),
    setSettingsFocus: (focus: 'diagnostics' | null) => set({ settingsFocus: focus }),
    clearProblemLog: () => {
      writeStoredProblems(deps.sessionStorage, []);
      set({ problemLog: [] });
    },

    saveCustomThemeCss: async (cssText: string): Promise<boolean> => {
      const res = await h.runAction(async (client) => {
        if (!client.saveCustomThemeCss) return false;
        const info = await client.saveCustomThemeCss(cssText);
        set((s) => ({
          runtime: s.runtime
            ? {
                ...s.runtime,
                customThemeCssPresent: info.custom_theme_css_present,
                customThemeCssPath: info.custom_theme_css_path ?? s.runtime.customThemeCssPath,
              }
            : s.runtime,
        }));
        deps.theme.reloadNativeThemeCss();
        h.pushToast('ok', deps.i18n.t('toast.themeApplied'));
        return true;
      });
      return res === true;
    },

    deleteCustomThemeCss: async (): Promise<boolean> => {
      const res = await h.runAction(async (client) => {
        if (!client.deleteCustomThemeCss) return false;
        await client.deleteCustomThemeCss();
        set((s) => ({
          runtime: s.runtime ? { ...s.runtime, customThemeCssPresent: false } : s.runtime,
        }));
        deps.theme.reloadNativeThemeCss();
        h.pushToast('neutral', deps.i18n.t('toast.themeReset'));
        return true;
      });
      return res === true;
    },
  };
}
