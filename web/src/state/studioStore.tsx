import React, { createContext, useContext, useEffect, useRef, useState } from 'react';
import { useStore } from 'zustand';
import { useShallow } from 'zustand/react/shallow';
import type { StoreApi } from 'zustand/vanilla';
import { type StudioUpdateHandler, subscribeStudioUpdate } from '@/client/studioCache';
import { checkNativeUpdateIfDue, writeDismissedUpdateVersion } from '@/client/updateCheck';
import { APP_VERSION } from '@/client/version';
import { TUTORIAL_STEP_COUNT } from '@/features/tutorial/progress';
import { useI18n } from '@/i18n';
import { useTheme } from '@/theme/ThemeProvider';
import { isBackDismissPopState, useBeforeUnloadGuard } from '@/ui';
import {
  createStudioStore,
  type ReloadAuthorization,
  type StudioStoreHandle,
} from './store/createStudioStore';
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
  ProofingTool,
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
  type ProofingTool,
  type SpotlightTarget,
  type StudioActions,
  type StudioState,
  type StudioStore,
  type StudioStoreHandle,
};

export const StudioStoreContext = createContext<StoreApi<StudioStore> | null>(null);

/** Browser-only side effects isolated here so StudioProvider itself never re-renders children. */
export function StudioLifecycle({ handle }: { handle: StudioStoreHandle }) {
  const { t } = useI18n();
  const { store } = handle;
  const route = useStore(store, (s) => s.route);
  const ready = useStore(store, (s) => s.ready);
  const runtimeMode = useStore(store, (s) => s.runtime?.mode ?? null);
  const runtimeVersion = useStore(store, (s) => s.runtime?.version ?? APP_VERSION);
  const autoCheckUpdates = useStore(store, (s) => s.autoCheckUpdates);
  const hasStructure = useStore(store, (s) => s.structure !== null);
  const hasDetachedText = useStore(store, (s) => s.detachedTextDrafts.length > 0);
  const hasReloadBlocker = useStore(
    store,
    (s) =>
      Object.keys(s.textDrafts).length > 0 ||
      s.detachedTextDrafts.length > 0 ||
      s.openingProject ||
      s.savingProject ||
      s.browserSave === 'pending' ||
      s.browserSave === 'failed' ||
      s.browserSave === 'deleted' ||
      (s.structure !== null && s.hasUnsavedChanges),
  );
  const canvasView = useStore(store, (s) => s.canvasView);
  const hasDiagnostics = useStore(store, (s) => s.diagnostics !== null);
  const hasCompiledPdf = useStore(store, (s) => s.compiledPdfBytes !== null);
  const activeVolumeId = useStore(store, (s) => s.activeVolumeId);
  const tutorialQueryHandledRef = useRef(false);
  const pwaReloadApplyRef = useRef<StudioUpdateHandler | null>(null);
  const pwaReloadPendingReasonRef = useRef<'blockers' | 'other_tabs' | 'timeout' | 'retry_on_focus' | null>(null);
  const pwaReloadExplicitDismissRef = useRef(false);
  const pwaReloadInFlightRef = useRef(false);
  const pwaToastIdRef = useRef<number | null>(null);
  const suppressPwaDismissRef = useRef(false);
  const tRef = useRef(t);
  const hasPwaReloadToast = useStore(store, (s) =>
    s.toasts.some((toast) =>
      toast.id === pwaToastIdRef.current ||
      toast.message === t('toast.pwaUpdateReady') ||
      toast.message === t('toast.pwaUpdateCloseOtherTabs') ||
      toast.message === t('toast.pwaUpdateActivateFailed') ||
      toast.message === t('toast.pwaUpdateBlockedBySave') ||
      toast.message === t('toast.pwaUpdateBlockedByDrafts'),
    ),
  );
  useEffect(() => {
    tRef.current = t;
  }, [t]);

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

    const dispose = () => {
      if (cancelled) return;
      cancelled = true;
      handle.dispose();
    };
    const onPageHide = (e: PageTransitionEvent) => {
      // WebKit can signal visibilitychange after pagehide. Retire pending saves with the
      // client so they cannot restart an engine on exit. A cached page still owns both.
      if (!e.persisted) dispose();
    };
    window.addEventListener('pagehide', onPageHide);
    return () => {
      window.removeEventListener('pagehide', onPageHide);
      dispose();
    };
  }, [handle, store]);

  useBeforeUnloadGuard(hasStructure || hasDetachedText, () => {
    const state = store.getState();
    return state.detachedTextDrafts.length > 0 || state.hasUnsavedChanges ||
      state.browserSave === 'pending' || state.browserSave === 'failed' ||
      Object.keys(state.textDrafts).length > 0 || handle.hasPendingPatches();
  });

  useEffect(() => {
    if (!hasStructure) return;
    // Mobile browsers may suspend a background tab without sending beforeunload.
    const onVisibility = () => {
      const state = store.getState();
      if (document.hidden && !state.structuralBusy &&
        (state.browserSave === 'pending' || handle.hasPendingPatches())) {
        void handle.flushBrowserSave();
      }
    };
    document.addEventListener('visibilitychange', onVisibility);
    return () => document.removeEventListener('visibilitychange', onVisibility);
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

  // Local Native quiet daily update check: opt-out in Settings, 24h throttled, silent on error.
  useEffect(() => {
    if (!ready || runtimeMode !== 'local_native' || !autoCheckUpdates) return;
    let cancelled = false;
    const storage = handle.localStorage;
    void checkNativeUpdateIfDue({
      isNative: true,
      currentVersion: runtimeVersion,
      autoCheckEnabled: autoCheckUpdates,
      storage,
    }).then((outcome) => {
      if (cancelled || outcome.status !== 'available') return;
      const state = store.getState();
      state.setLatestRelease(outcome.manifest);
      if (outcome.notify) {
        const version = outcome.manifest.version;
        state.pushToast(
          'neutral',
          tRef.current('toast.updateAvailable', { version }),
          {
            label: tRef.current('common.download'),
            onClick: () => store.getState().setRoute('download'),
          },
          {
            onDismiss: () => {
              writeDismissedUpdateVersion(storage, version);
            },
          },
        );
      }
    });
    return () => {
      cancelled = true;
    };
  }, [ready, runtimeMode, runtimeVersion, autoCheckUpdates, handle, store]);

  // Browser PWA update notice: when a new build finishes installing while Studio is open,
  // offer one quiet Reload toast and require a confirmed clean working copy both before
  // activating the waiting worker and immediately before reloading on `controllerchange`.
  const offerPwaUpdateToastRef = useRef<(applyUpdate: StudioUpdateHandler) => void>(() => {});
  const isPwaToastVisibleRef = useRef<() => boolean>(() => false);
  useEffect(() => {
    const pwaMessages = () => {
      const tr = tRef.current;
      return new Set([
        tr('toast.pwaUpdateReady'),
        tr('toast.pwaUpdateCloseOtherTabs'),
        tr('toast.pwaUpdateActivateFailed'),
        tr('toast.pwaUpdateBlockedBySave'),
        tr('toast.pwaUpdateBlockedByDrafts'),
      ]);
    };

    const isPwaToastVisible = () => {
      const msgs = pwaMessages();
      return store
        .getState()
        .toasts.some((toast) => toast.id === pwaToastIdRef.current || msgs.has(toast.message));
    };
    isPwaToastVisibleRef.current = isPwaToastVisible;

    const showPwaToast = (
      tone: 'neutral' | 'warn',
      message: string,
      action?: { label: string; onClick: () => void },
    ) => {
      const state = store.getState();
      const msgs = pwaMessages();
      const existing = state.toasts.filter(
        (toast) => toast.id === pwaToastIdRef.current || msgs.has(toast.message),
      );
      // Replace any active PWA update toast so at most one Reload notice is ever visible.
      suppressPwaDismissRef.current = true;
      try {
        for (const toast of existing) state.dismissToast(toast.id);
      } finally {
        suppressPwaDismissRef.current = false;
      }
      let pushedId: number | null = null;
      state.pushToast(tone, message, action, {
        onDismiss: () => {
          if (suppressPwaDismissRef.current) return;
          if (pushedId !== null && pwaToastIdRef.current === pushedId) {
            pwaToastIdRef.current = null;
          }
          pwaReloadExplicitDismissRef.current = true;
          pwaReloadPendingReasonRef.current = null;
        },
      });
      pushedId = store.getState().toasts.at(-1)?.id ?? null;
      pwaToastIdRef.current = pushedId;
    };

    const showBlockedToast = (
      auth: Extract<ReloadAuthorization, { ok: false }>,
      applyUpdate: StudioUpdateHandler,
    ) => {
      pwaReloadPendingReasonRef.current = 'blockers';
      if (auth.reason === 'drafts') {
        showPwaToast(
          'warn',
          tRef.current('toast.pwaUpdateBlockedByDrafts'),
          auth.hasTextDrafts
            ? {
                label: tRef.current('replace.reviewDrafts'),
                onClick: () => {
                  // Clicking the toast action navigates to drafts rather than dismissing the update.
                  pwaReloadExplicitDismissRef.current = false;
                  pwaReloadPendingReasonRef.current = 'blockers';
                  void store.getState().jumpToTextDraft();
                },
              }
            : undefined,
        );
        return;
      }
      showPwaToast('warn', tRef.current('toast.pwaUpdateBlockedBySave'), {
        label: tRef.current('common.reload'),
        onClick: () => void requestReload(applyUpdate),
      });
    };

    const requestReload = async (applyUpdate: StudioUpdateHandler) => {
      pwaReloadExplicitDismissRef.current = false;
      pwaReloadInFlightRef.current = true;
      try {
        const auth = await handle.prepareForReload();
        if (!auth.ok) {
          showBlockedToast(auth, applyUpdate);
          return;
        }
        const result = await applyUpdate({
          canReload: () => handle.authorizeReload(auth.snapshot).ok,
        });
        if (result === 'reloading' || result === 'unavailable') {
          pwaReloadPendingReasonRef.current = null;
          pwaReloadApplyRef.current = null;
          return;
        }
        if (result === 'deferred_other_tabs') {
          pwaReloadPendingReasonRef.current = 'other_tabs';
          showPwaToast('warn', tRef.current('toast.pwaUpdateCloseOtherTabs'), {
            label: tRef.current('common.reload'),
            onClick: () => void requestReload(applyUpdate),
          });
          return;
        }
        if (result === 'timeout') {
          pwaReloadPendingReasonRef.current = 'timeout';
          showPwaToast('warn', tRef.current('toast.pwaUpdateActivateFailed'), {
            label: tRef.current('common.reload'),
            onClick: () => void requestReload(applyUpdate),
          });
          return;
        }
        // Mid-activation edit, draft, or project switch raced controllerchange: keep retry alive.
        const recheck = handle.authorizeReload(auth.snapshot);
        if (!recheck.ok) {
          showBlockedToast(recheck, applyUpdate);
        } else {
          offerToast(applyUpdate);
        }
      } finally {
        pwaReloadInFlightRef.current = false;
      }
    };

    const offerToast = (applyUpdate: StudioUpdateHandler) => {
      const readyMessage = tRef.current('toast.pwaUpdateReady');
      if (store.getState().toasts.some((toast) => toast.message === readyMessage)) return;
      showPwaToast('neutral', readyMessage, {
        label: tRef.current('common.reload'),
        onClick: () => void requestReload(applyUpdate),
      });
    };

    offerPwaUpdateToastRef.current = offerToast;
    if (!ready || runtimeMode !== 'browser_wasm') return;
    return subscribeStudioUpdate((applyUpdate) => {
      pwaReloadApplyRef.current = applyUpdate;
      pwaReloadPendingReasonRef.current = null;
      pwaReloadExplicitDismissRef.current = false;
      offerToast(applyUpdate);
    });
  }, [ready, runtimeMode, handle, store]);

  // Re-offer Reload once blocking drafts/save states clear, or when a warning toast auto-expires
  // without user dismissal, or when returning focus to this tab while no PWA toast is visible.
  useEffect(() => {
    if (!ready || runtimeMode !== 'browser_wasm') return;
    if (pwaReloadInFlightRef.current || pwaReloadExplicitDismissRef.current) return;
    const apply = pwaReloadApplyRef.current;
    const reason = pwaReloadPendingReasonRef.current;
    if (!apply || !reason) return;
    if (reason === 'blockers' && !hasReloadBlocker) {
      pwaReloadPendingReasonRef.current = null;
      offerPwaUpdateToastRef.current(apply);
      return;
    }
    if ((reason === 'other_tabs' || reason === 'timeout') && !hasPwaReloadToast) {
      // Re-offer once after timer expiry, then wait for tab focus/visibility return so we never spam.
      pwaReloadPendingReasonRef.current = 'retry_on_focus';
      offerPwaUpdateToastRef.current(apply);
    }
  }, [ready, runtimeMode, hasReloadBlocker, hasPwaReloadToast]);

  useEffect(() => {
    if (!ready || runtimeMode !== 'browser_wasm') return;
    const reofferOnReturn = () => {
      if (typeof document !== 'undefined' && document.hidden) return;
      if (pwaReloadInFlightRef.current || pwaReloadExplicitDismissRef.current) return;
      if (isPwaToastVisibleRef.current()) return;
      const apply = pwaReloadApplyRef.current;
      const reason = pwaReloadPendingReasonRef.current;
      if (!apply || !reason) return;
      if (reason === 'other_tabs' || reason === 'timeout' || reason === 'retry_on_focus') {
        offerPwaUpdateToastRef.current(apply);
      }
    };
    window.addEventListener('focus', reofferOnReturn);
    document.addEventListener('visibilitychange', reofferOnReturn);
    return () => {
      window.removeEventListener('focus', reofferOnReturn);
      document.removeEventListener('visibilitychange', reofferOnReturn);
    };
  }, [ready, runtimeMode]);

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
