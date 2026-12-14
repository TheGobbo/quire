import React, { createContext, useContext, useEffect, useRef, useState } from 'react';
import { useStore } from 'zustand';
import { useShallow } from 'zustand/react/shallow';
import type { StoreApi } from 'zustand/vanilla';
import { TUTORIAL_STEP_COUNT } from '@/features/tutorial/progress';
import { useI18n } from '@/i18n';
import { useTheme } from '@/theme/ThemeProvider';
import { isBackDismissPopState } from '@/ui';
import { createStudioStore, type StudioStoreHandle } from './store/createStudioStore';
import {
  activeModalOf,
  selectPageDesignTarget,
  TUTORIAL_BOOK_COVER_URL,
  TUTORIAL_BOOK_URL,
  TUTORIAL_MINUTES,
} from './store/helpers';
import type {
  AppRoute,
  BusyKind,
  CanvasViewMode,
  CompileState,
  ExportPreflightState,
  InspectorPeekItem,
  InspectorTabId,
  LeftPaneTab,
  PageDesignTarget,
  RibbonTabId,
  RightToolPanel,
  SpotlightTarget,
  StudioActions,
  StudioState,
  StudioStore,
} from './store/types';

export {
  activeModalOf,
  selectPageDesignTarget,
  TUTORIAL_BOOK_COVER_URL,
  TUTORIAL_BOOK_URL,
  TUTORIAL_MINUTES,
  TUTORIAL_STEP_COUNT,
  createStudioStore,
  type AppRoute,
  type BusyKind,
  type CanvasViewMode,
  type CompileState,
  type ExportPreflightState,
  type InspectorPeekItem,
  type InspectorTabId,
  type LeftPaneTab,
  type PageDesignTarget,
  type RibbonTabId,
  type RightToolPanel,
  type SpotlightTarget,
  type StudioActions,
  type StudioState,
  type StudioStore,
  type StudioStoreHandle,
};

export const StudioStoreContext = createContext<StoreApi<StudioStore> | null>(null);

/** Browser-only side effects isolated here so StudioProvider itself never re-renders children. */
function StudioLifecycle({ handle }: { handle: StudioStoreHandle }) {
  const { t } = useI18n();
  const { store } = handle;
  const route = useStore(store, (s) => s.route);
  const ready = useStore(store, (s) => s.ready);
  const hasStructure = useStore(store, (s) => s.structure !== null);
  const canvasView = useStore(store, (s) => s.canvasView);
  const hasDiagnostics = useStore(store, (s) => s.diagnostics !== null);
  const hasCompiledPdf = useStore(store, (s) => s.compiledPdfBytes !== null);
  const activeVolumeId = useStore(store, (s) => s.activeVolumeId);
  const tutorialQueryHandledRef = useRef(false);

  // Sync document title with the active route and locale.
  useEffect(() => {
    if (typeof document === 'undefined') return;
    document.title = route === 'download' ? t('app.docTitleDownload') : t('app.docTitleStudio');
  }, [route, t]);

  // Follow browser back/forward navigation (ignoring transient phone sheet layer entries).
  useEffect(() => {
    const onPop = (event: PopStateEvent) => {
      if (isBackDismissPopState(event)) return;
      store.getState().syncRouteFromLocation(window.location.pathname);
    };
    window.addEventListener('popstate', onPop);
    return () => window.removeEventListener('popstate', onPop);
  }, [store]);

  // Connect engine client on mount and dispose cleanly on unload / unmount.
  useEffect(() => {
    let cancelled = false;
    handle.activate();
    void Promise.resolve().then(() => {
      if (!cancelled) void store.getState().connectClient(() => cancelled);
    });

    const onPageHide = (e: PageTransitionEvent) => {
      // Never dispose the worker/HTTP session when the browser preserves the page in BFCache.
      if (!e.persisted) {
        void store.getState().client?.dispose();
      }
    };
    window.addEventListener('pagehide', onPageHide);
    return () => {
      cancelled = true;
      window.removeEventListener('pagehide', onPageHide);
      handle.dispose();
    };
  }, [handle, store]);

  // Warn before leaving the page when there are unsaved changes, uncommitted text drafts, or
  // queued/in-flight setting patches.
  useEffect(() => {
    if (!hasStructure) return;
    const onBeforeUnload = (e: BeforeUnloadEvent) => {
      const s = store.getState();
      if (
        !s.hasUnsavedChanges &&
        s.browserSave !== 'pending' &&
        s.browserSave !== 'failed' &&
        Object.keys(s.textDrafts).length === 0 &&
        !handle.hasPendingPatches()
      ) {
        return;
      }
      e.preventDefault();
      e.returnValue = '';
    };
    // Mobile browsers may suspend a background tab without sending beforeunload.
    const onVisibility = () => {
      const state = store.getState();
      if (document.hidden && !state.structuralBusy &&
        (state.browserSave === 'pending' || handle.hasPendingPatches())) {
        void handle.flushBrowserSave();
      }
    };
    document.addEventListener('visibilitychange', onVisibility);
    window.addEventListener('beforeunload', onBeforeUnload);
    return () => {
      document.removeEventListener('visibilitychange', onVisibility);
      window.removeEventListener('beforeunload', onBeforeUnload);
    };
  }, [hasStructure, handle, store]);

  // ?tutorial=1 opens the tutorial: an active one resumes at its step, otherwise it starts, asking
  // first when a fresh start would replace an earlier tutorial book.
  useEffect(() => {
    if (!ready || route !== 'studio' || hasStructure || tutorialQueryHandledRef.current) return;
    if (typeof window === 'undefined') return;
    const params = new URLSearchParams(window.location.search);
    if (params.get('tutorial') !== '1') return;
    tutorialQueryHandledRef.current = true;
    params.delete('tutorial');
    const nextSearch = params.toString();
    const nextUrl = `${window.location.pathname}${nextSearch ? `?${nextSearch}` : ''}${window.location.hash}`;
    window.history.replaceState({}, '', nextUrl);
    void Promise.resolve().then(() => {
      const s = store.getState();
      if (s.tutorialProgress?.status === 'active') void s.resumeTutorial();
      else s.requestTutorial();
    });
  }, [ready, route, hasStructure, store]);

  // Reading PDF bytes may be absent while viewing imposed sheets (either skipped during an
  // imposed-view compile or released in Low Memory mode); lazily fetch them from the engine when
  // switching back to Spread view.
  useEffect(() => {
    if (canvasView !== 'spread' || !hasDiagnostics || hasCompiledPdf) return;
    const state = store.getState();
    const client = state.client;
    if (!client?.getCompiledPdf) return;
    const gen = state.projectGen;
    let cancelled = false;
    void client
      .getCompiledPdf(activeVolumeId)
      .then((bytes) => {
        if (
          !cancelled &&
          store.getState().projectGen === gen &&
          store.getState().activeVolumeId === activeVolumeId
        ) {
          store.setState((s) => ({
            compiledPdfBytes: bytes,
            imposedOutput: s.memoryProfile === 'low_memory' ? null : s.imposedOutput,
          }));
        }
      })
      .catch(() => {
        // Ignore if compiled cache was cleared; user can click Typeset Full Book.
      });
    return () => {
      cancelled = true;
    };
  }, [canvasView, hasDiagnostics, hasCompiledPdf, activeVolumeId, store]);

  return null;
}

export function StudioProvider({ children }: { children: React.ReactNode }) {
  const { attachNativeThemeCss, reloadNativeThemeCss } = useTheme();
  const { t, tp, formatNumber } = useI18n();
  const [handle] = useState<StudioStoreHandle>(() =>
    createStudioStore({
      i18n: { t, tp, formatNumber },
      theme: { attachNativeThemeCss, reloadNativeThemeCss },
    }),
  );

  // Keep live i18n and theme bridges synced without recreating the store.
  useEffect(() => {
    handle.setI18n({ t, tp, formatNumber });
  }, [handle, t, tp, formatNumber]);

  useEffect(() => {
    handle.setThemeBridge({ attachNativeThemeCss, reloadNativeThemeCss });
  }, [handle, attachNativeThemeCss, reloadNativeThemeCss]);

  return (
    <StudioStoreContext.Provider value={handle.store}>
      <StudioLifecycle handle={handle} />
      {children}
    </StudioStoreContext.Provider>
  );
}

export function useStudioStoreApi(): StoreApi<StudioStore> {
  const store = useContext(StudioStoreContext);
  if (!store) throw new Error('useStudioStoreApi must be used inside StudioProvider');
  return store;
}

/** Subscribes to a single derived slice of StudioStore without re-rendering on unrelated updates. */
export function useStudioSelector<T>(selector: (state: StudioStore) => T): T {
  const store = useStudioStoreApi();
  return useStore(store, selector);
}

/** Multi-field shallow selector helper to avoid re-renders on unrelated store updates. */
export function useStudioShallow<T>(selector: (state: StudioStore) => T): T {
  const store = useStudioStoreApi();
  return useStore(store, useShallow(selector));
}
