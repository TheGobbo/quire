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
  | 'setCanvasView'
  | 'switchCanvasView'
  | 'setLeftPaneTab'
  | 'setLeftPaneOpen'
  | 'setInspectorOpen'
  | 'setInspectorTab'
  | 'setSettingsOpen'
  | 'setBookshelfOpen'
  | 'setAssetsOpen'
  | 'setImagesModalOpen'
  | 'setBookOptionsOpen'
  | 'setImposeOptionsOpen'
  | 'setSignaturesDialogOpen'
  | 'setPageDesignTarget'
  | 'setRightToolPanel'
  | 'setCommandPaletteOpen'
  | 'noteCommandPaletteSearch'
  | 'pulseSpotlight'
  | 'clearSpotlight'
  | 'setSelectedImageAssetId'
  | 'setActiveSpreadPage'
  | 'setActiveSheetIndex'
  | 'setPreviewSpreadPage'
  | 'openAutoSplit'
  | 'closeAutoSplit'
  | 'setExplicitSplitsOpen'
  | 'setTutorialConfirmOpen'
  | 'setTourStep'
  | 'setDismissedOversize'
  | 'setLatestRelease'
  | 'pushToast'
  | 'dismissToast'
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
      if (client && !client.info.capabilities.canOverrideCompileLimit) {
        h.pushToast('warn', deps.i18n.t('settings.compileLimitLanRestricted'));
        return;
      }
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
      set({
        ribbonTab: tab,
        ribbonCollapsed: false,
        rightToolPanel: tab !== 'edit' ? null : state.rightToolPanel,
        canvasView: nextCanvasView,
      });
      if (opts?.syncPosition !== false && prevCanvasView !== nextCanvasView) {
        internals.syncReadingPosition(prevCanvasView, nextCanvasView);
      }
    },

    setCanvasView: (view: CanvasViewMode, opts?: { syncPosition?: boolean }) => {
      const prev = get().canvasView;
      if (view === 'edit' && !get().capabilities.can_edit_text) return;
      if (view === 'imposed' && !get().capabilities.can_impose) return;
      set({ canvasView: view });
      if (opts?.syncPosition !== false && prev !== view) {
        internals.syncReadingPosition(prev, view);
      }
    },

    switchCanvasView: (view: CanvasViewMode, opts?: { syncPosition?: boolean }) => {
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
    setLeftPaneOpen: (open: boolean) => set({ leftPaneOpen: open }),
    setInspectorOpen: (open: boolean) => set({ inspectorOpen: open }),
    setInspectorTab: (tab: InspectorTabId) => set({ inspectorTab: tab }),
    setSettingsOpen: (open: boolean) => set({ settingsOpen: open }),
    setBookshelfOpen: (open: boolean) => set({ bookshelfOpen: open }),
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

    setPageDesignTarget: (target: PageDesignTarget | null) => {
      const prev = get().pageDesignTarget;
      set({ pageDesignTarget: target });
      if (prev === null || target !== null) return;
      if (prev.returnToBookOptions) {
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

    setRightToolPanel: (panel: RightToolPanel) => set({ rightToolPanel: panel }),
    setCommandPaletteOpen: (open: boolean) => set({ commandPaletteOpen: open }),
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
    openAutoSplit: (targetPages?: number) => set({ autoSplitRequest: { targetPages } }),
    closeAutoSplit: () => set({ autoSplitRequest: null }),
    setExplicitSplitsOpen: (open: boolean) => set({ explicitSplitsOpen: open }),
    setTutorialConfirmOpen: (open: boolean) => set({ tutorialConfirmOpen: open }),
    setTourStep: (step: number | null) => set({ tourStep: step }),
    setDismissedOversize: (key: string | null) => set({ dismissedOversize: key }),
    setLatestRelease: (manifest) => set({ latestRelease: manifest }),

    pushToast: h.pushToast,
    dismissToast: h.dismissToast,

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
