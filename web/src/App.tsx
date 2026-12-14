import { lazy, type ReactNode, useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { resetQuireBrowserStorage } from '@/client/browserStorageReset';
import { humanizeError } from '@/client/humanizeError';
import { LeftPane } from '@/components/LeftPane';
import { BareTopBar, EmptyShellTopBar } from '@/components/TopBar';
import styles from '@/components/studio.module.css';
import { BusyOverlay } from '@/features/canvas/BusyOverlay';
import { OversizeGuidance } from '@/features/canvas/OversizeGuidance';
import { setPhoneKeyBarHostEl } from '@/features/canvas/phoneKeyBarHost';
import { SpreadView } from '@/features/canvas/SpreadView';
import { CraftInspectorDock } from '@/features/inspector/CraftInspectorDock';
import { StudioLanding } from '@/features/landing/StudioLanding';
import { QuarantinedFontBanner } from '@/features/panels/FontQuarantine';
import { activeTypesetWarnings } from '@/features/panels/inspectorWarnings';
import { SettingsDialog } from '@/features/panels/SettingsDialog';
import { SpotlightLayer } from '@/features/panels/SpotlightLayer';
import { StatusBar } from '@/features/panels/StatusBar';
import { Ribbon } from '@/features/ribbon/Ribbon';
import { TutorialProvider, useTutorial } from '@/features/tutorial/TutorialRuntime';
import { I18nProvider, type LocaleMessages, useI18n } from '@/i18n';
import { StudioProvider, useStudioShallow, useStudioStoreApi } from '@/state/studioStore';
import { ThemeProvider } from '@/theme/ThemeProvider';
import {
  createSplitController,
  HoverTipLayer,
  LazySlot,
  modalDialogOpen,
  QButton,
  QDialog,
  QErrorBoundary,
  type QErrorBoundaryLabels,
  QSplitHandle,
  QSplitPane,
  QSplitPanel,
  QToastStack,
  QUiLabelsProvider,
  type QUiLabels,
  useBackDismiss,
  useKeyboardInset,
  useMediaQuery,
  usePhoneLayout,
} from '@/ui';
import { BookOpen, ChevronDown, ChevronLeft, ChevronUp, TriangleAlert, X } from '@/ui/icons';

// Conditional route, canvas view, and dock chunks loaded on demand.
const DownloadView = lazy(() =>
  import('@/features/panels/DownloadView').then((m) => ({ default: m.DownloadView })),
);
const EditReviewPanel = lazy(() =>
  import('@/features/editReview/EditReviewPanel').then((m) => ({ default: m.EditReviewPanel })),
);
const TextEditView = lazy(() =>
  import('@/features/canvas/TextEditView').then((m) => ({ default: m.TextEditView })),
);
const ImposedSheetView = lazy(() =>
  import('@/features/canvas/ImposedSheetView').then((m) => ({ default: m.ImposedSheetView })),
);

// Conditional modal dialog chunks loaded only while open.
const IllustrationsDialog = lazy(() =>
  import('@/features/illustrations/IllustrationsDialog').then((m) => ({
    default: m.IllustrationsDialog,
  })),
);
const BookPagesDialog = lazy(() =>
  import('@/features/bookPages/BookPagesDialog').then((m) => ({ default: m.BookPagesDialog })),
);
const SplitBooksDialog = lazy(() =>
  import('@/features/splits/SplitBooksDialog').then((m) => ({ default: m.SplitBooksDialog })),
);
const AssetsDialog = lazy(() =>
  import('@/features/panels/AssetsDialog').then((m) => ({ default: m.AssetsDialog })),
);
const CommandPalette = lazy(() =>
  import('@/features/panels/CommandPalette').then((m) => ({ default: m.CommandPalette })),
);
const SignaturesMapDialog = lazy(() =>
  import('@/features/panels/SignaturesMapDialog').then((m) => ({
    default: m.SignaturesMapDialog,
  })),
);
const BookshelfDialog = lazy(() =>
  import('@/features/panels/BookshelfDialog').then((m) => ({ default: m.BookshelfDialog })),
);
const ExportPreflightDialog = lazy(() =>
  import('@/features/panels/ExportPreflightDialog').then((m) => ({
    default: m.ExportPreflightDialog,
  })),
);
const ReplaceSourceDialog = lazy(() =>
  import('@/features/replaceSource/ReplaceSourceDialog').then((m) => ({
    default: m.ReplaceSourceDialog,
  })),
);
const PresetDialog = lazy(() =>
  import('@/features/presets/PresetDialog').then((m) => ({ default: m.PresetDialog })),
);
const ExportManuscriptDialog = lazy(() =>
  import('@/features/exportManuscript/ExportManuscriptDialog').then((m) => ({
    default: m.ExportManuscriptDialog,
  })),
);
const CombineImportDialog = lazy(() =>
  import('@/features/importCombine/CombineImportDialog').then((m) => ({
    default: m.CombineImportDialog,
  })),
);

// Tutorial UI chunks loaded only when the tutorial or its confirmation dialog is active.
const TutorialConfirmDialog = lazy(() =>
  import('@/features/tutorial/TutorialConfirmDialog').then((m) => ({
    default: m.TutorialConfirmDialog,
  })),
);
const TutorialRail = lazy(() =>
  import('@/features/tutorial/TutorialDock').then((m) => ({ default: m.TutorialRail })),
);
const TutorialPin = lazy(() =>
  import('@/features/tutorial/TutorialDock').then((m) => ({ default: m.TutorialPin })),
);
const TutorialBottom = lazy(() =>
  import('@/features/tutorial/TutorialStrip').then((m) => ({ default: m.TutorialBottom })),
);
const TutorialLayer = lazy(() =>
  import('@/features/tutorial/TutorialStrip').then((m) => ({ default: m.TutorialLayer })),
);

function useChunkLoadRecovery() {
  const { t } = useI18n();
  const store = useStudioStoreApi();
  const notifyLoadError = useCallback(() => {
    store.getState().pushToast('danger', t('errorBoundary.title'), {
      label: t('errorBoundary.reload'),
      onClick: () => window.location.reload(),
    });
  }, [store, t]);
  const handleTutorialChunkError = useCallback(() => {
    const state = store.getState();
    if (state.tutorialStep !== null) {
      state.setTutorialStep(null);
      notifyLoadError();
    }
  }, [store, notifyLoadError]);
  return { store, notifyLoadError, handleTutorialChunkError };
}

function MissingGlyphBanner() {
  const { diagnostics, chapterPreview, canTypeset, projectGen, activeVolumeId } = useStudioShallow(
    (s) => ({
      diagnostics: s.diagnostics,
      chapterPreview: s.chapterPreview,
      canTypeset: s.capabilities.can_typeset,
      projectGen: s.projectGen,
      activeVolumeId: s.activeVolumeId,
    }),
  );
  if (!canTypeset) return null;
  const warning = activeTypesetWarnings({ diagnostics, chapterPreview }).find(
    (w) => w.code === 'missing_glyphs',
  );
  if (!warning) return null;
  return (
    <MissingGlyphNotice
      key={`${projectGen}:${activeVolumeId}:${warning.message}`}
      samples={warning.detail?.kind === 'missing_glyphs' ? warning.detail.samples : null}
    />
  );
}

function MissingGlyphNotice({ samples }: { samples: string | null }) {
  const { t } = useI18n();
  const { setAssetsOpen } = useStudioShallow((s) => ({ setAssetsOpen: s.setAssetsOpen }));
  const [dismissed, setDismissed] = useState(false);
  if (dismissed) return null;
  return (
    <section
      className={styles.guidance}
      role="alert"
      aria-labelledby="missing-glyph-title"
      data-testid="missing-glyph-banner"
    >
      <div className={styles.guidanceInfo}>
        <span className={styles.guidanceIcon} aria-hidden="true">
          <TriangleAlert />
        </span>
        <div className={styles.guidanceCopy}>
          <h2 className={styles.guidanceTitle} id="missing-glyph-title">
            {t('glyphBanner.title')}
          </h2>
          {samples && (
            <bdi dir="ltr" className={styles.guidanceSamples}>
              {samples}
            </bdi>
          )}
        </div>
      </div>
      <div className={styles.guidanceActions}>
        <QButton
          variant="primary"
          size="xs"
          testId="btn-missing-glyph-add-font"
          onClick={() => setAssetsOpen(true)}
        >
          {t('glyphBanner.addFont')}
        </QButton>
        <QButton
          variant="ghost"
          size="xs"
          icon={<X size={13} />}
          ariaLabel={t('oversize.dismiss')}
          title={t('oversize.dismiss')}
          testId="missing-glyph-dismiss"
          onClick={() => setDismissed(true)}
        />
      </div>
    </section>
  );
}

function ReplaceBookConfirmDialog() {
  const { t, tp } = useI18n();
  const {
    isLocalBookshelf,
    pendingReplace,
    textDraftCount,
    confirmPendingReplace,
    cancelPendingReplace,
    exportArchive,
  } = useStudioShallow((s) => ({
    isLocalBookshelf: s.runtime?.capabilities.bookshelf ?? false,
    pendingReplace: s.pendingReplace,
    textDraftCount: Object.keys(s.textDrafts).length,
    confirmPendingReplace: s.confirmPendingReplace,
    cancelPendingReplace: s.cancelPendingReplace,
    exportArchive: s.exportArchive,
  }));
  const [saving, setSaving] = useState(false);
  const closing = pendingReplace?.kind === 'close';
  return (
    <QDialog
      open={Boolean(pendingReplace)}
      onOpenChange={(open) => {
        if (!open && !saving) cancelPendingReplace();
      }}
      title={closing ? t('close.confirmTitle') : t('replace.confirmTitle')}
      size="sm"
      testId="replace-book-confirm"
      confirm
      footer={
        <>
          <QButton
            variant="secondary"
            size="sm"
            disabled={saving}
            dialogDismiss
            onClick={cancelPendingReplace}
          >
            {t('common.cancel')}
          </QButton>
          <QButton
            variant="secondary"
            size="sm"
            disabled={saving}
            testId={closing ? 'save-before-close-book' : 'save-before-replace-book'}
            onClick={async () => {
              setSaving(true);
              try {
                await exportArchive();
              } finally {
                setSaving(false);
              }
            }}
          >
            {t('replace.saveFirst')}
          </QButton>
          <QButton
            variant="danger"
            size="sm"
            disabled={saving}
            testId={closing ? 'confirm-close-book' : 'confirm-replace-book'}
            onClick={() => void confirmPendingReplace()}
          >
            {closing ? t('close.confirmAction') : t('replace.confirmAction')}
          </QButton>
        </>
      }
    >
      {pendingReplace && (
        <div style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
          <p style={{ margin: 0, fontSize: 'var(--q-text-sm)', color: 'var(--q-ink-secondary)' }}>
            {pendingReplace.kind === 'close'
              ? t(isLocalBookshelf ? 'close.confirmBody' : 'close.confirmBodyBrowser', {
                  title: pendingReplace.title,
                })
              : t(isLocalBookshelf ? 'replace.confirmBody' : 'replace.confirmBodyBrowser', {
                  title: pendingReplace.title,
                  incoming: pendingReplace.incomingName ?? '',
                })}
          </p>
          {textDraftCount > 0 && (
            <p
              role="note"
              data-testid="replace-unsaved-drafts-note"
              className={`${styles.optHint} ${styles.optHintWarn}`}
            >
              {tp('edit.unsavedDraftsExcluded', textDraftCount)}
            </p>
          )}
        </div>
      )}
    </QDialog>
  );
}

/** Center canvas column: oversize guidance, missing-glyph banner, the active view, side-by-side edit proofing, and busy card. */
function CanvasArea() {
  const { t } = useI18n();
  const { store, notifyLoadError, handleTutorialChunkError } = useChunkLoadRecovery();
  const isPhone = usePhoneLayout();
  const { canvasView, canEditText, rightToolPanel, tutorialActive } = useStudioShallow((s) => ({
    canvasView: s.canvasView,
    canEditText: s.capabilities.can_edit_text,
    rightToolPanel: s.rightToolPanel,
    tutorialActive: s.tutorialStep !== null,
  }));
  const [dismissedCjkHintKey, setDismissedCjkHintKey] = useState<string | null>(null);
  const rulesInDrawer = useMediaQuery('(max-width: 720px)');
  // Stacking needs space for both panels below the ribbon. In short landscape they fit side by side.
  const shortWindow = useMediaQuery('(max-height: 599px)');
  const narrowWindow = useMediaQuery('(max-width: 479px)');
  const stackReview = rulesInDrawer && (!shortWindow || narrowWindow);
  // Pixel minimums can consume the whole workspace after rotating a short phone.
  const compactSplit = rulesInDrawer && shortWindow;
  const reviewMin = stackReview ? (compactSplit ? 44 : '200px') : '260px';
  const textMin = compactSplit ? 40 : stackReview ? '180px' : '260px';
  const showEditReview = canEditText && canvasView === 'edit' && rightToolPanel !== null;
  const showSplitEditReview = showEditReview && !isPhone;

  const handleCanvasViewError = useCallback(() => {
    store.getState().switchCanvasView('spread', { syncPosition: false });
    notifyLoadError();
  }, [store, notifyLoadError]);

  const handleEditReviewError = useCallback(() => {
    store.getState().closeEditReview('close');
    notifyLoadError();
  }, [store, notifyLoadError]);

  const canvasColumn = (
    <div className={styles.canvasColumn} data-testid="canvas-area" data-q-toast-area="">
      {canvasView !== 'edit' && <OversizeGuidance />}
      <QuarantinedFontBanner />
      {canvasView !== 'edit' && <MissingGlyphBanner />}
      {canvasView === 'edit' && canEditText ? (
        <LazySlot resetKey={canvasView} onError={handleCanvasViewError}>
          <TextEditView
            dismissedCjkHintKey={dismissedCjkHintKey}
            onDismissCjkHint={setDismissedCjkHintKey}
          />
        </LazySlot>
      ) : canvasView === 'imposed' ? (
        <LazySlot resetKey={canvasView} onError={handleCanvasViewError}>
          <ImposedSheetView />
        </LazySlot>
      ) : (
        <SpreadView />
      )}
      <BusyOverlay />
    </div>
  );

  if (isPhone) {
    return (
      <div className={styles.canvasHost}>
        <div className={styles.canvasRow}>{canvasColumn}</div>
        {showEditReview && (
          <LazySlot resetKey={rightToolPanel} onError={handleEditReviewError}>
            <EditReviewPanel />
          </LazySlot>
        )}
        <CraftInspectorDock />
      </div>
    );
  }

  return (
    <div className={styles.canvasHost}>
      <QSplitPane
        orientation={stackReview ? 'vertical' : 'horizontal'}
        autoSaveId={showSplitEditReview && !stackReview ? 'quire-edit-review-split-v1' : undefined}
        ariaLabel={t('edit.resizeReview')}
        className={styles.mainSplit}
      >
        {showSplitEditReview && (
          <QSplitPanel
            key="edit-review-pane"
            id="edit-review-pane"
            defaultSize={stackReview ? 54 : compactSplit ? 50 : 42}
            minSize={reviewMin}
            maxSize={stackReview ? 75 : 64}
          >
            <LazySlot resetKey={rightToolPanel} onError={handleEditReviewError}>
              <EditReviewPanel />
            </LazySlot>
          </QSplitPanel>
        )}
        {showSplitEditReview && (
          <QSplitHandle
            key="edit-review-handle"
            orientation={stackReview ? 'vertical' : 'horizontal'}
            ariaLabel={t('edit.resizeReview')}
          />
        )}
        <QSplitPanel
          key="edit-text-pane"
          id="edit-text-pane"
          minSize={showSplitEditReview ? textMin : undefined}
        >
          <div className={styles.canvasRow}>
            {canvasColumn}
            {!showSplitEditReview && (
              <CraftInspectorDock
                topSlot={
                  tutorialActive ? (
                    <LazySlot resetKey={tutorialActive} onError={handleTutorialChunkError}>
                      <TutorialPin />
                    </LazySlot>
                  ) : undefined
                }
              />
            )}
          </div>
        </QSplitPanel>
      </QSplitPane>
    </div>
  );
}

/** Phone 36px Return bar shown when Review or Craft Inspector steps aside to peek at the book. */
function PhoneReturnBar() {
  const { t, formatNumber } = useI18n();
  const {
    rightToolPanel,
    editTool,
    inspectorPeek,
    patchEditTool,
    setInspectorPeek,
    returnToInspectorFromPeek,
    jumpToBlock,
    setActiveSpreadPage,
    switchCanvasView,
  } = useStudioShallow((s) => ({
    rightToolPanel: s.rightToolPanel,
    editTool: s.editTool,
    inspectorPeek: s.inspectorPeek,
    patchEditTool: s.patchEditTool,
    setInspectorPeek: s.setInspectorPeek,
    returnToInspectorFromPeek: s.returnToInspectorFromPeek,
    jumpToBlock: s.jumpToBlock,
    setActiveSpreadPage: s.setActiveSpreadPage,
    switchCanvasView: s.switchCanvasView,
  }));

  let config: {
    label: string;
    total: number;
    pos: number;
    onBack: () => void;
    onStep: (delta: number) => void;
  } | null = null;

  if (rightToolPanel !== null && editTool.peeking) {
    const items = editTool.peekItems;
    const total = items.length;
    const curIdx = editTool.currentOccurrenceKey
      ? items.findIndex((it) => it.key === editTool.currentOccurrenceKey)
      : -1;
    const pos = curIdx >= 0 ? curIdx : 0;
    config = {
      label: rightToolPanel === 'smart' ? t('edit.smartTypography') : t('edit.findReplace'),
      total,
      pos,
      onBack: () => patchEditTool({ peeking: false }),
      onStep: (delta: number) => {
        if (total === 0) return;
        const next = (pos + delta + total) % total;
        const item = items[next];
        if (!item) return;
        patchEditTool({ currentOccurrenceKey: item.key });
        void jumpToBlock(item.nodeId, item.blockIndex ?? 0);
      },
    };
  } else if (inspectorPeek) {
    const items = inspectorPeek.items;
    const total = items.length;
    const pos = total > 0 ? Math.max(0, Math.min(inspectorPeek.index, total - 1)) : 0;
    config = {
      label: t('status.inspectorToggle'),
      total,
      pos,
      onBack: returnToInspectorFromPeek,
      onStep: (delta: number) => {
        if (total === 0) return;
        const next = (pos + delta + total) % total;
        const item = items[next];
        if (!item) return;
        setInspectorPeek({ items, index: next });
        if (item.kind === 'spread' && item.page !== undefined) {
          setActiveSpreadPage(item.page);
          switchCanvasView('spread', { syncPosition: false });
        } else if (item.kind === 'text' && item.nodeId !== undefined) {
          void jumpToBlock(item.nodeId, item.blockIndex ?? 0);
        }
      },
    };
  }

  if (!config) return null;

  return (
    <div className={styles.phoneBottomSlot}>
      <div
        className={styles.phoneReturnBar}
        data-testid="phone-return-bar"
        data-q-sheet-inert-target=""
      >
        <QButton
          variant="ghost"
          size="xs"
          icon={<ChevronLeft size={14} />}
          className={styles.phoneReturnBack}
          testId="phone-return-back"
          onClick={config.onBack}
        >
          {config.label}
        </QButton>
        {config.total > 0 && (
          <>
            <QButton
              variant="ghost"
              size="xs"
              icon={<ChevronUp size={14} />}
              ariaLabel={t('edit.findPrev')}
              disabled={config.total <= 1}
              testId="phone-return-prev"
              onClick={() => config.onStep(-1)}
            />
            <span className={styles.phoneReturnPos} data-testid="phone-return-pos">
              {t('edit.findOfTotal', {
                current: formatNumber(config.pos + 1, 0),
                total: formatNumber(config.total, 0),
              })}
            </span>
            <QButton
              variant="ghost"
              size="xs"
              icon={<ChevronDown size={14} />}
              ariaLabel={t('edit.findNext')}
              disabled={config.total <= 1}
              testId="phone-return-next"
              onClick={() => config.onStep(1)}
            />
          </>
        )}
      </div>
    </div>
  );
}

/** Main workspace area: the landing with no book, or a horizontal split of LeftPane and CanvasArea. */
function WorkspaceBody({
  hasStructure,
  leftPaneOpen,
  isMobileDrawer,
  setLeftPaneOpen,
  fileDragActive,
}: {
  hasStructure: boolean;
  leftPaneOpen: boolean;
  isMobileDrawer: boolean;
  setLeftPaneOpen: (open: boolean) => void;
  fileDragActive: boolean;
}) {
  const { t } = useI18n();
  const navSplit = usePinnedPanelWidth('left-nav', hasStructure && leftPaneOpen && !isMobileDrawer);
  const mobileDrawerActive = hasStructure && leftPaneOpen && isMobileDrawer;
  const drawerRef = useRef<HTMLDivElement | null>(null);
  const backgroundRef = useRef<HTMLDivElement | null>(null);
  const drawerOpenerRef = useRef<HTMLElement | null>(null);

  // Mark the covered canvas shell inert while the mobile drawer overlay is open.
  useEffect(() => {
    const bg = backgroundRef.current;
    if (!bg) return;
    bg.inert = mobileDrawerActive;
    return () => {
      bg.inert = false;
    };
  }, [mobileDrawerActive]);

  // Move initial focus into the mobile drawer, contain Tab/Shift+Tab inside it, and restore focus
  // when closing.
  useEffect(() => {
    if (!mobileDrawerActive) return;
    const prevActive = document.activeElement;
    drawerOpenerRef.current =
      prevActive instanceof HTMLElement && prevActive !== document.body ? prevActive : null;

    const getFocusable = (): HTMLElement[] => {
      const root = drawerRef.current;
      if (!root) return [];
      const selector =
        'a[href], button:not([disabled]), input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])';
      return Array.from(root.querySelectorAll<HTMLElement>(selector)).filter(
        (el) => el.getClientRects().length > 0 && !el.closest('[inert]'),
      );
    };

    const frame = window.requestAnimationFrame(() => {
      const root = drawerRef.current;
      if (!root || root.contains(document.activeElement)) return;
      const focusable = getFocusable();
      if (focusable.length > 0) focusable[0].focus();
      else root.focus();
    });

    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key !== 'Tab') return;
      if (
        document.querySelector(
          '[role="alertdialog"], [role="dialog"]:not([data-testid="left-pane-drawer"])',
        ) !== null
      ) {
        return;
      }
      const root = drawerRef.current;
      if (!root) return;
      const focusable = getFocusable();
      if (focusable.length === 0) {
        e.preventDefault();
        root.focus();
        return;
      }
      const first = focusable[0];
      const last = focusable[focusable.length - 1];
      const active = document.activeElement;
      if (!active || !root.contains(active)) {
        e.preventDefault();
        (e.shiftKey ? last : first).focus();
        return;
      }
      if (e.shiftKey && active === first) {
        e.preventDefault();
        last.focus();
      } else if (!e.shiftKey && active === last) {
        e.preventDefault();
        first.focus();
      }
    };
    window.addEventListener('keydown', onKeyDown, true);

    return () => {
      window.cancelAnimationFrame(frame);
      window.removeEventListener('keydown', onKeyDown, true);
      const opener = drawerOpenerRef.current;
      drawerOpenerRef.current = null;
      window.requestAnimationFrame(() => {
        if (document.querySelector('[role="dialog"], [role="alertdialog"]') !== null) return;
        const target =
          opener &&
          opener.isConnected &&
          opener.getClientRects().length > 0 &&
          !opener.closest('[inert]')
            ? opener
            : document.querySelector<HTMLElement>('[data-testid="toggle-left-pane"]');
        if (target && target.isConnected && target.getClientRects().length > 0) {
          target.focus();
        }
      });
    };
  }, [mobileDrawerActive]);

  return (
    <div className={styles.workspaceBody}>
      <div className={styles.workspaceBodyInner} data-q-sheet-inert-target="">
        {!hasStructure ? (
          <div className={styles.canvasColumn}>
            <QuarantinedFontBanner />
            <StudioLanding fileDragActive={fileDragActive} />
            <BusyOverlay />
          </div>
        ) : leftPaneOpen && !isMobileDrawer ? (
          <QSplitPane
            orientation="horizontal"
            autoSaveId="quire-main-split-v2"
            ariaLabel={t('pane.resizeNav')}
            className={styles.mainSplit}
            controller={navSplit.controller}
            onLayoutCommit={navSplit.onLayoutCommit}
          >
            <QSplitPanel id="left-nav" defaultSize="260px" minSize="160px" maxSize="420px">
              <LeftPane />
            </QSplitPanel>
            <QSplitHandle orientation="horizontal" ariaLabel={t('pane.resizeNav')} />
            <QSplitPanel id="center-canvas" minSize="200px">
              <CanvasArea />
            </QSplitPanel>
          </QSplitPane>
        ) : (
          <>
            <div ref={backgroundRef} className={styles.mainSplit}>
              <CanvasArea />
            </div>
            {leftPaneOpen && isMobileDrawer && (
              <>
                <div
                  className={styles.drawerScrim}
                  data-testid="left-pane-scrim"
                  aria-hidden="true"
                  onClick={() => setLeftPaneOpen(false)}
                />
                <div
                  ref={drawerRef}
                  role="dialog"
                  aria-modal="true"
                  aria-label={t('pane.navAria')}
                  tabIndex={-1}
                  className={styles.leftPaneDrawer}
                  data-testid="left-pane-drawer"
                >
                  <LeftPane onRequestClose={() => setLeftPaneOpen(false)} />
                </div>
              </>
            )}
          </>
        )}
      </div>
    </div>
  );
}

/** Conditionally mounts modals & top-layer overlays only while active, keeping Ctrl+K global. */
function StudioOverlays() {
  const { store, notifyLoadError, handleTutorialChunkError } = useChunkLoadRecovery();
  const {
    activeModal,
    bookshelfOpen,
    settingsOpen,
    exportPreflightOpen,
    combineImportOpen,
    pendingReplaceOpen,
    spotlightActive,
    toasts,
    dismissToast,
    setToastsPaused,
    setCommandPaletteOpen,
  } = useStudioShallow((s) => ({
    activeModal: s.activeModal?.kind ?? null,
    bookshelfOpen: s.bookshelfOpen,
    settingsOpen: s.settingsOpen,
    exportPreflightOpen: s.exportPreflight !== null,
    combineImportOpen: s.pendingCombineFiles !== null,
    pendingReplaceOpen: s.pendingReplace !== null,
    spotlightActive: s.spotlight !== null,
    toasts: s.toasts,
    dismissToast: s.dismissToast,
    setToastsPaused: s.setToastsPaused,
    setCommandPaletteOpen: s.setCommandPaletteOpen,
  }));

  const {
    active: tutorialActive,
    arrivalKey: tutorialArrivalKey,
    burst: tutorialBurst,
    endBurst,
  } = useTutorial();
  // Keep TutorialLayer mounted once opened in a session so the Finish card's file picker
  // and confetti burst outlive finishTutorial().
  const showTutorialLayer =
    tutorialActive || tutorialBurst !== null || !tutorialArrivalKey.startsWith('0:0:');

  const handleTutorialLayerError = useCallback(() => {
    endBurst();
    handleTutorialChunkError();
  }, [endBurst, handleTutorialChunkError]);

  const commandPaletteOpen = activeModal === 'commandPalette';

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k') {
        e.preventDefault();
        // The shortcut still closes the palette; it never opens it over another dialog.
        if (!commandPaletteOpen && modalDialogOpen(e)) return;
        setCommandPaletteOpen(!commandPaletteOpen);
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [commandPaletteOpen, setCommandPaletteOpen]);

  return (
    <>
      {activeModal === 'images' && (
        <LazySlot
          resetKey={activeModal}
          onError={() => {
            store.getState().setImagesModalOpen(false);
            notifyLoadError();
          }}
        >
          <IllustrationsDialog />
        </LazySlot>
      )}
      {activeModal === 'pageDesign' && (
        <LazySlot
          resetKey={activeModal}
          onError={() => {
            store.getState().setPageDesignTarget(null);
            notifyLoadError();
          }}
        >
          <BookPagesDialog />
        </LazySlot>
      )}
      {bookshelfOpen && (
        <LazySlot
          resetKey={bookshelfOpen}
          onError={() => {
            store.getState().setBookshelfOpen(false);
            notifyLoadError();
          }}
        >
          <BookshelfDialog />
        </LazySlot>
      )}
      {activeModal === 'exportManuscript' && (
        <LazySlot
          resetKey={activeModal}
          onError={() => {
            store.getState().setExportManuscriptOpen(false);
            notifyLoadError();
          }}
        >
          <ExportManuscriptDialog />
        </LazySlot>
      )}
      {activeModal === 'preset' && (
        <LazySlot
          resetKey={activeModal}
          onError={() => {
            store.getState().setPresetDialogOpen(false);
            notifyLoadError();
          }}
        >
          <PresetDialog />
        </LazySlot>
      )}
      {activeModal === 'replaceSource' && (
        <LazySlot
          resetKey={activeModal}
          onError={() => {
            store.getState().setReplaceSourceOpen(false);
            notifyLoadError();
          }}
        >
          <ReplaceSourceDialog />
        </LazySlot>
      )}
      {activeModal === 'assets' && (
        <LazySlot
          resetKey={activeModal}
          onError={() => {
            store.getState().setAssetsOpen(false);
            notifyLoadError();
          }}
        >
          <AssetsDialog />
        </LazySlot>
      )}
      {settingsOpen && <SettingsDialog />}
      {activeModal === 'splitBooks' && (
        <LazySlot
          resetKey={activeModal}
          onError={() => {
            store.getState().closeSplitEditor();
            notifyLoadError();
          }}
        >
          <SplitBooksDialog />
        </LazySlot>
      )}
      {activeModal === 'signatures' && (
        <LazySlot
          resetKey={activeModal}
          onError={() => {
            store.getState().setSignaturesDialogOpen(false);
            notifyLoadError();
          }}
        >
          <SignaturesMapDialog />
        </LazySlot>
      )}
      {commandPaletteOpen && (
        <LazySlot
          resetKey={commandPaletteOpen}
          onError={() => {
            store.getState().setCommandPaletteOpen(false);
            notifyLoadError();
          }}
        >
          <CommandPalette />
        </LazySlot>
      )}
      {exportPreflightOpen && (
        <LazySlot
          resetKey={exportPreflightOpen}
          onError={() => {
            store.getState().cancelExportPreflight();
            notifyLoadError();
          }}
        >
          <ExportPreflightDialog />
        </LazySlot>
      )}
      {activeModal === 'tutorialConfirm' && (
        <LazySlot
          resetKey={activeModal}
          onError={() => {
            store.getState().setTutorialConfirmOpen(false);
            notifyLoadError();
          }}
        >
          <TutorialConfirmDialog />
        </LazySlot>
      )}
      {combineImportOpen && (
        <LazySlot
          resetKey={combineImportOpen}
          onError={() => {
            store.getState().closeCombineImport();
            notifyLoadError();
          }}
        >
          <CombineImportDialog />
        </LazySlot>
      )}
      {pendingReplaceOpen && <ReplaceBookConfirmDialog />}
      <div data-testid="tutorial-layer-host">
        <LazySlot resetKey={tutorialArrivalKey} onError={handleTutorialLayerError}>
          {showTutorialLayer ? <TutorialLayer /> : null}
        </LazySlot>
      </div>
      {spotlightActive && <SpotlightLayer />}
      <HoverTipLayer />
      <QToastStack toasts={toasts} onDismiss={dismissToast} onPauseChange={setToastsPaused} />
    </>
  );
}

/**
 * Keeps a split panel at its pixel width when the window resizes, so the canvas absorbs the
 * change. The split stores percentages, which would otherwise shrink the panel with the window.
 * The width follows the user's own drags and key presses on the handle.
 */
function usePinnedPanelWidth(panelId: string, active: boolean) {
  const [controller] = useState(createSplitController);
  const widthRef = useRef<number | null>(null);
  // The split's own percentages, against the group's width, after a drag or key press ends.
  const onLayoutCommit = useCallback(
    (layout: number[]) => {
      const group = document.getElementById(panelId)?.parentElement;
      if (group && layout[0] !== undefined) {
        widthRef.current = (layout[0] / 100) * group.getBoundingClientRect().width;
      }
    },
    [panelId],
  );
  useEffect(() => {
    const group = active ? document.getElementById(panelId)?.parentElement : null;
    if (!group) return;
    let groupWidth = group.getBoundingClientRect().width;
    let frame = 0;
    const startWidth = document.getElementById(panelId)?.getBoundingClientRect().width;
    if (widthRef.current === null && startWidth) widthRef.current = startWidth;
    const observer = new ResizeObserver(() => {
      const next = group.getBoundingClientRect().width;
      if (Math.abs(next - groupWidth) < 0.5) return;
      groupWidth = next;
      cancelAnimationFrame(frame);
      // The split re-measures its space in an animation frame after the resize; pin the panel
      // in the frame after that, or the pixel size is converted against the old width.
      frame = requestAnimationFrame(() => {
        frame = requestAnimationFrame(() => {
          const px = widthRef.current;
          if (px !== null) controller.resize(panelId, `${Math.round(px)}px`);
        });
      });
    });
    observer.observe(group);
    return () => {
      cancelAnimationFrame(frame);
      observer.disconnect();
    };
  }, [active, controller, panelId]);
  return { controller, onLayoutCommit };
}

function StudioShell() {
  const { t, formatNumber } = useI18n();
  const { store, notifyLoadError, handleTutorialChunkError } = useChunkLoadRecovery();
  const {
    ready,
    bootProgress,
    initError,
    serverStopped,
    runtimeMode,
    route,
    hasStructure,
    sourceKind,
    activeVolumeId,
    hasUnsavedChanges,
    textDraftCount,
    pageDirection,
    compileState,
    lastError,
    lastToast,
    dryRunSummary,
    diagnostics,
    canvasView,
    leftPaneOpen,
    setLeftPaneOpen,
    fitLeftPaneToWidth,
    busyLabel,
    tutorialStep,
    phoneKeyBarActive,
    phoneFindKeyboardOpen,
    rightToolPanel,
    editPeeking,
    inspectorPeekActive,
    importDroppedFiles,
    retryConnect,
  } = useStudioShallow((s) => ({
    ready: s.ready,
    bootProgress: s.bootProgress,
    initError: s.initError,
    serverStopped: s.serverStopped,
    runtimeMode: s.runtime?.mode ?? 'initializing',
    route: s.route,
    hasStructure: s.structure !== null,
    sourceKind: s.structure?.source_kind ?? '',
    activeVolumeId: s.activeVolumeId,
    hasUnsavedChanges: s.hasUnsavedChanges,
    textDraftCount: Object.keys(s.textDrafts).length,
    pageDirection: s.volumeSettings?.layout.page_direction ?? 'ltr',
    compileState: s.compileState,
    lastError: s.lastError,
    lastToast: s.lastToast,
    dryRunSummary: s.dryRunSummary,
    diagnostics: s.diagnostics,
    canvasView: s.canvasView,
    leftPaneOpen: s.leftPaneOpen,
    setLeftPaneOpen: s.setLeftPaneOpen,
    fitLeftPaneToWidth: s.fitLeftPaneToWidth,
    busyLabel: s.busyLabel,
    tutorialStep: s.tutorialStep,
    phoneKeyBarActive: s.phoneKeyBarActive,
    phoneFindKeyboardOpen: s.phoneFindKeyboardOpen,
    rightToolPanel: s.rightToolPanel,
    editPeeking: s.editTool.peeking,
    inspectorPeekActive: s.inspectorPeek !== null,
    importDroppedFiles: s.importDroppedFiles,
    retryConnect: s.retryConnect,
  }));

  const isPhone = usePhoneLayout();
  useKeyboardInset(isPhone);
  const isMobileDrawer = useMediaQuery('(max-width: 720px)');
  const [windowDragOver, setWindowDragOver] = useState(false);

  useBackDismiss(hasStructure && leftPaneOpen && isMobileDrawer, () => setLeftPaneOpen(false));

  // A pinned nav pane never becomes a modal drawer over the work when the window narrows past the
  // drawer breakpoint: it closes on the way down and reopens on the way back up.
  const wasMobileDrawerRef = useRef(isMobileDrawer);
  const paneClosedByNarrowingRef = useRef(false);
  useEffect(() => {
    if (wasMobileDrawerRef.current === isMobileDrawer) return;
    wasMobileDrawerRef.current = isMobileDrawer;
    if (isMobileDrawer && leftPaneOpen) {
      paneClosedByNarrowingRef.current = true;
      fitLeftPaneToWidth(false);
    } else if (!isMobileDrawer && paneClosedByNarrowingRef.current) {
      paneClosedByNarrowingRef.current = false;
      if (!leftPaneOpen) fitLeftPaneToWidth(true);
    }
  }, [isMobileDrawer, leftPaneOpen, fitLeftPaneToWidth]);

  useEffect(() => {
    if (!isMobileDrawer || !leftPaneOpen || !hasStructure) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key !== 'Escape' || e.defaultPrevented) return;
      // Yield to any modal dialog or alert open above the drawer; only dismiss this drawer when
      // no higher modal layer owns the Escape press.
      if (
        document.querySelector(
          '[role="alertdialog"], [role="dialog"]:not([data-testid="left-pane-drawer"])',
        ) !== null
      ) {
        return;
      }
      e.preventDefault();
      setLeftPaneOpen(false);
    };
    window.addEventListener('keydown', onKeyDown, true);
    return () => window.removeEventListener('keydown', onKeyDown, true);
  }, [isMobileDrawer, leftPaneOpen, hasStructure, setLeftPaneOpen]);

  // Global drag-and-drop for .epub / .pdf / .quire anywhere on the Studio window.
  // A clean Book Options dialog intentionally allows book drops (verified by 07-pdf-import.spec.ts),
  // whereas dirty dialogs, confirmation alerts, and all other modals block background book replacement.
  useEffect(() => {
    const windowDropBlocked = (): boolean =>
      route !== 'studio' ||
      document.querySelector(
        '[role="alertdialog"], [data-q-confirm="true"], [data-q-dirty="true"], [role="dialog"]:not([data-testid="typeset-craft-dialog"])',
      ) !== null;
    const onDragOver = (e: DragEvent) => {
      if (e.dataTransfer?.types?.includes('Files')) {
        // Always claim the drag so the browser never navigates to the file.
        e.preventDefault();
        if (!windowDropBlocked()) setWindowDragOver(true);
      }
    };
    const onDragLeave = (e: DragEvent) => {
      if (e.relatedTarget === null) {
        setWindowDragOver(false);
      }
    };
    const onDrop = (e: DragEvent) => {
      e.preventDefault();
      setWindowDragOver(false);
      // Do not replace the book behind non-studio routes, dirty dialogs, confirmation alerts,
      // or modal dialogs that own their own workflow.
      if (windowDropBlocked()) return;
      const dropped = e.dataTransfer?.files;
      if (!dropped || dropped.length === 0) return;
      void importDroppedFiles(dropped);
    };
    window.addEventListener('dragover', onDragOver);
    window.addEventListener('dragleave', onDragLeave);
    window.addEventListener('drop', onDrop);
    return () => {
      window.removeEventListener('dragover', onDragOver);
      window.removeEventListener('dragleave', onDragLeave);
      window.removeEventListener('drop', onDrop);
    };
  }, [importDroppedFiles, route]);

  if (serverStopped) {
    return (
      <div className={styles.studioShell} data-testid="server-stopped-view">
        <div className={styles.welcomeWrap} style={{ textAlign: 'center' }}>
          <h1 className={styles.welcomeTitle}>{t('app.name')}</h1>
          <p className={styles.welcomeBody}>{t('topbar.quitDone')}</p>
        </div>
      </div>
    );
  }

  if (initError) {
    const human = humanizeError(initError, t);
    const displayError = human.localized
      ? human.message
      : t('app.initFailed', { error: human.message });
    return (
      <div className={styles.studioShell} data-testid="studio-init-error">
        <BareTopBar />
        <div className={styles.welcomeWrap}>
          <div className={`${styles.banner} ${styles.bannerWarn}`}>
            <span>{displayError}</span>
            <QButton variant="primary" size="sm" testId="btn-retry-init" onClick={retryConnect}>
              {t('common.refresh')}
            </QButton>
          </div>
        </div>
      </div>
    );
  }

  const telemetryAttrs = {
    'data-quire-studio': '',
    'data-quire-runtime': runtimeMode,
    'data-quire-source-kind': sourceKind,
    'data-quire-compile-state': compileState,
    'data-quire-volume-id': hasStructure ? String(activeVolumeId) : '',
    'data-quire-unsaved': hasUnsavedChanges ? 'true' : 'false',
    'data-quire-text-drafts': String(textDraftCount),
    'data-quire-pages': diagnostics ? String(diagnostics.total_pages) : '',
    'data-quire-sheets': diagnostics ? String(diagnostics.signature_plan.total_sheets) : '',
    'data-quire-signatures': diagnostics
      ? String(diagnostics.signature_plan.sheets_per_sig.length)
      : '',
    'data-quire-blanks': diagnostics ? String(diagnostics.signature_plan.blank_pages) : '',
    'data-quire-spine-mm': diagnostics ? diagnostics.estimated_spine_mm.toFixed(1) : '',
    'data-quire-short-trailing': diagnostics
      ? String(diagnostics.short_trailing_pages.length)
      : '',
    'data-quire-widows': diagnostics ? String(diagnostics.widows_and_orphans.length) : '',
    'data-quire-image-warnings': diagnostics ? String(diagnostics.image_warnings.length) : '',
    'data-quire-page-direction': pageDirection,
    'data-quire-canvas-view': canvasView,
    'data-quire-last-toast': lastToast ?? '',
    'data-quire-last-error': lastError ?? '',
    'data-quire-dry-run-summary': dryRunSummary ?? '',
    'data-quire-busy': busyLabel ?? '',
    'data-quire-tutorial-step': tutorialStep !== null ? String(tutorialStep + 1) : '',
  };

  return (
    <div className={styles.studioShell} {...telemetryAttrs}>
      {route === 'download' ? (
        <>
          <BareTopBar />
          <LazySlot
            resetKey={route}
            onError={() => {
              store.getState().setRoute('studio');
              notifyLoadError();
            }}
          >
            <DownloadView />
          </LazySlot>
        </>
      ) : !ready ? (
        <>
          <BareTopBar />
          <div className={styles.bootLoadingStage} data-testid="studio-loading">
            <div
              className={styles.busyCard}
              role="status"
              aria-live="polite"
              aria-label={t('common.loading')}
            >
              <span className={styles.busyMark} aria-hidden="true">
                <BookOpen />
              </span>
              <div className={styles.bootCardBody}>
                <p className={styles.busyTitle}>
                  <span>{t('common.loading').replace(/(?:\u2026|\.{3})$/, '')}</span>
                  <span className={styles.loadingDots} aria-hidden="true">
                    <span className={styles.loadingDot}>.</span>
                    <span className={styles.loadingDot}>.</span>
                    <span className={styles.loadingDot}>.</span>
                  </span>
                </p>
                {bootProgress && (() => {
                  const hasDeterminatePct =
                    bootProgress.phase === 'downloading' && bootProgress.total > 0;
                  const pct = hasDeterminatePct
                    ? Math.min(100, Math.round((bootProgress.loaded / bootProgress.total) * 100))
                    : undefined;
                  const label =
                    bootProgress.phase === 'compiling' ||
                    (bootProgress.loaded <= 0 && bootProgress.total <= 0)
                      ? t('common.compilingEngine')
                      : hasDeterminatePct
                        ? t('common.loadingEnginePct', {
                            pct: pct!,
                            loaded: formatNumber(bootProgress.loaded / (1024 * 1024), 1, 1),
                            total: formatNumber(bootProgress.total / (1024 * 1024), 1, 1),
                          })
                        : t('common.loadingEngineMb', {
                            loaded: formatNumber(bootProgress.loaded / (1024 * 1024), 1, 1),
                          });
                  return (
                    <div className={styles.bootProgressWrap} data-testid="boot-progress">
                      <div
                        className={styles.bootProgressTrack}
                        role="progressbar"
                        aria-valuemin={0}
                        aria-valuemax={100}
                        aria-valuenow={pct}
                      >
                        <div
                          className={`${styles.bootProgressFill} ${
                            hasDeterminatePct ? '' : styles.bootProgressIndeterminate
                          }`}
                          style={hasDeterminatePct ? { width: `${pct}%` } : undefined}
                        />
                      </div>
                      <p className={styles.bootProgressText}>{label}</p>
                    </div>
                  );
                })()}
              </div>
            </div>
          </div>
        </>
      ) : (
        hasStructure ? (
          <>
            <Ribbon />

            <div className={styles.workspaceRow}>
              <WorkspaceBody
                hasStructure
                leftPaneOpen={leftPaneOpen}
                isMobileDrawer={isMobileDrawer}
                setLeftPaneOpen={setLeftPaneOpen}
                fileDragActive={windowDragOver}
              />
              {tutorialStep !== null && (
                <LazySlot resetKey={tutorialStep} onError={handleTutorialChunkError}>
                  <TutorialRail />
                </LazySlot>
              )}
            </div>

            {tutorialStep !== null && (
              <LazySlot resetKey={tutorialStep} onError={handleTutorialChunkError}>
                <TutorialBottom />
              </LazySlot>
            )}

            {isPhone && phoneKeyBarActive ? (
              <div className={styles.phoneBottomSlot}>
                <div
                  id="q-phone-keybar-host"
                  ref={setPhoneKeyBarHostEl}
                  className={styles.phoneBottomSlotInner}
                  data-q-sheet-inert-target=""
                />
              </div>
            ) : isPhone && ((rightToolPanel !== null && editPeeking) || inspectorPeekActive) ? (
              <PhoneReturnBar />
            ) : isPhone && phoneFindKeyboardOpen ? null : (
              <StatusBar />
            )}
          </>
        ) : (
          <>
            <EmptyShellTopBar />
            <WorkspaceBody
              hasStructure={false}
              leftPaneOpen={leftPaneOpen}
              isMobileDrawer={isMobileDrawer}
              setLeftPaneOpen={setLeftPaneOpen}
              fileDragActive={windowDragOver}
            />
          </>
        )
      )}

      {windowDragOver && hasStructure && (
        <div
          style={{
            position: 'fixed',
            inset: 0,
            zIndex: 180,
            background: 'var(--q-accent-subtle)',
            border: '3px dashed var(--q-accent)',
            display: 'flex',
            alignItems: 'center',
            justifyContent: 'center',
            pointerEvents: 'none',
          }}
        >
          <div className={styles.banner}>
            <strong>{t('canvas.dropHint')}</strong>
          </div>
        </div>
      )}

      <StudioOverlays />
    </div>
  );
}

function UiLabelsBridge({ children }: { children: ReactNode }) {
  const { t } = useI18n();
  const uiLabels = useMemo<QUiLabels>(
    () => ({
      back: t('common.back'),
      close: t('common.close'),
      dismissDialog: t('common.dismissDialog'),
      dismissNotice: t('common.dismissNotice'),
      increaseValue: (label) => t('common.increaseValue', { label }),
      decreaseValue: (label) => t('common.decreaseValue', { label }),
      fallbackValueLabel: t('common.value'),
      showPreview: t('bookOpt.showPreview'),
      hidePreview: t('bookOpt.hidePreview'),
      notToScale: t('impose.preview.notToScale'),
      caseLabels: {
        asWritten: t('bookOpt.caseAsWritten'),
        uppercase: t('bookOpt.caseUppercase'),
        smallCaps: t('bookOpt.caseSmallCaps'),
      },
    }),
    [t],
  );
  return <QUiLabelsProvider value={uiLabels}>{children}</QUiLabelsProvider>;
}

function StudioErrorBoundary({ children }: { children: ReactNode }) {
  const { t } = useI18n();
  const labels = useMemo<QErrorBoundaryLabels>(
    () => ({
      title: t('errorBoundary.title'),
      body: t('errorBoundary.body'),
      reload: t('errorBoundary.reload'),
      resetStorage: t('errorBoundary.resetStorage'),
      resetConfirmTitle: t('errorBoundary.resetConfirmTitle'),
      resetConfirmBody: t('errorBoundary.resetConfirmBody'),
      resetConfirmAction: t('errorBoundary.resetConfirmAction'),
      cancel: t('common.cancel'),
    }),
    [t],
  );
  return (
    <QErrorBoundary labels={labels} onResetStorage={resetQuireBrowserStorage}>
      {children}
    </QErrorBoundary>
  );
}

export function App({
  initialLocale,
  initialMessages,
}: {
  initialLocale?: string;
  initialMessages?: LocaleMessages | null;
} = {}) {
  return (
    <ThemeProvider>
      <I18nProvider initialLocale={initialLocale} initialMessages={initialMessages}>
        <StudioErrorBoundary>
          <UiLabelsBridge>
            <StudioProvider>
              <TutorialProvider>
                <StudioShell />
              </TutorialProvider>
            </StudioProvider>
          </UiLabelsBridge>
        </StudioErrorBoundary>
      </I18nProvider>
    </ThemeProvider>
  );
}
