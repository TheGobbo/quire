import { type ReactNode, useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { humanizeError } from '@/client/humanizeError';
import { canWriteHostLibrary } from '@/client/types';
import { LeftPane } from '@/components/LeftPane';
import { BareTopBar } from '@/components/TopBar';
import styles from '@/components/studio.module.css';
import { BusyOverlay } from '@/features/canvas/BusyOverlay';
import { ImposedSheetView } from '@/features/canvas/ImposedSheetView';
import { OversizeGuidance } from '@/features/canvas/OversizeGuidance';
import { SpreadView } from '@/features/canvas/SpreadView';
import { TextEditView } from '@/features/canvas/TextEditView';
import { WelcomeDropzone } from '@/features/canvas/WelcomeDropzone';
import { AssetsDialog } from '@/features/panels/AssetsDialog';
import { BookshelfDialog } from '@/features/panels/BookshelfDialog';
import { CommandPalette } from '@/features/panels/CommandPalette';
import { DownloadView } from '@/features/panels/DownloadView';
import { EditToolPanel } from '@/features/panels/EditToolPanel';
import { ExportPreflightDialog } from '@/features/panels/ExportPreflightDialog';
import { ImagesDialog } from '@/features/panels/ImagesDialog';
import { InspectorDrawer } from '@/features/panels/InspectorDrawer';
import { PageDesignDialog } from '@/features/panels/PageDesignDialog';
import { SettingsDialog } from '@/features/panels/SettingsDialog';
import { SignaturesMapDialog } from '@/features/panels/SignaturesMapDialog';
import { SplitDialogs } from '@/features/panels/SplitDialogs';
import { SpotlightLayer } from '@/features/panels/SpotlightLayer';
import { GuidedTour, TutorialConfirmDialog } from '@/features/panels/GuidedTour';
import { StatusBar } from '@/features/panels/StatusBar';
import { Ribbon } from '@/features/ribbon/Ribbon';
import { I18nProvider, type LocaleMessages, useI18n } from '@/i18n';
import { StudioProvider, useStudioShallow } from '@/state/studioStore';
import { ThemeProvider } from '@/theme/ThemeProvider';
import {
  createSplitController,
  HoverTipLayer,
  modalDialogOpen,
  QButton,
  QDialog,
  QInput,
  QSplitHandle,
  QSplitPane,
  QSplitPanel,
  QToastStack,
  QUiLabelsProvider,
  type QUiLabels,
  useMediaQuery,
} from '@/ui';
import { BookOpen, X } from '@/ui/icons';

function MissingGlyphBanner() {
  const { t } = useI18n();
  const {
    diagnostics,
    chapterPreview,
    canTypeset,
    runtime,
    setAssetsOpen,
    setRibbonTab,
    pulseSpotlight,
  } = useStudioShallow((s) => ({
    diagnostics: s.diagnostics,
    chapterPreview: s.chapterPreview,
    canTypeset: s.capabilities.can_typeset,
    runtime: s.runtime,
    setAssetsOpen: s.setAssetsOpen,
    setRibbonTab: s.setRibbonTab,
    pulseSpotlight: s.pulseSpotlight,
  }));
  const [dismissedKey, setDismissedKey] = useState<string | null>(null);
  if (!canTypeset) return null;
  // A full compile reports for the whole book and has the last word, even with no warnings.
  // Before one, the Quick Preview reports for its chapter.
  const sourceWarnings =
    (diagnostics ? diagnostics.structured_warnings : chapterPreview?.structured_warnings) ?? [];
  const glyphWarnings = sourceWarnings
    .filter((w) => w.code === 'missing_glyphs')
    .map((w) => w.message);
  if (glyphWarnings.length === 0) return null;
  const key = glyphWarnings.join('|');
  if (dismissedKey === key) return null;
  const canUploadFont = canWriteHostLibrary(runtime);
  return (
    <div
      className={`${styles.banner} ${styles.bannerWarn} ${styles.inlineBanner}`}
      data-testid="missing-glyph-banner"
    >
      <div style={{ display: 'flex', flexDirection: 'column', gap: 2 }}>
        <strong>{t('glyphBanner.title')}</strong>
        <span style={{ fontSize: 'var(--q-text-xs)' }}>{t('glyphBanner.body')}</span>
      </div>
      <div className={styles.ribbonRow}>
        <QButton
          variant="primary"
          size="xs"
          testId="btn-missing-glyph-add-font"
          onClick={() => {
            if (canUploadFont) {
              setAssetsOpen(true);
            } else {
              setRibbonTab('typeset');
              window.setTimeout(
                () => pulseSpotlight('[data-testid="select-font-family"]', t('palette.cmd.font.beacon')),
                60,
              );
            }
          }}
        >
          {canUploadFont ? t('glyphBanner.addFont') : t('palette.cmd.font.beacon')}
        </QButton>
        <QButton
          variant="ghost"
          size="xs"
          icon={<X size={13} />}
          ariaLabel={t('oversize.dismiss')}
          onClick={() => setDismissedKey(key)}
        />
      </div>
    </div>
  );
}

function ReplaceBookConfirmDialog() {
  const { t } = useI18n();
  const { pendingReplace, confirmPendingReplace, cancelPendingReplace, exportArchive } =
    useStudioShallow((s) => ({
      pendingReplace: s.pendingReplace,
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
          <QButton variant="secondary" size="sm" disabled={saving} onClick={cancelPendingReplace}>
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
        <p style={{ margin: 0, fontSize: 'var(--q-text-sm)', color: 'var(--q-ink-secondary)' }}>
          {pendingReplace.kind === 'close'
            ? t('close.confirmBody', { title: pendingReplace.title })
            : t('replace.confirmBody', {
                title: pendingReplace.title,
                incoming: pendingReplace.incomingName ?? '',
              })}
        </p>
      )}
    </QDialog>
  );
}

/** Center canvas column: oversize guidance, missing-glyph banner, the active view, side-by-side edit tools, and busy card. */
function CanvasArea() {
  const { canvasView, canEditText } = useStudioShallow((s) => ({
    canvasView: s.canvasView,
    canEditText: s.capabilities.can_edit_text,
  }));
  return (
    <div className={styles.canvasHost}>
      <div className={styles.canvasRow}>
        <div className={styles.canvasColumn} data-testid="canvas-area">
          {canvasView !== 'edit' && <OversizeGuidance />}
          {canvasView !== 'edit' && <MissingGlyphBanner />}
          {canvasView === 'edit' && canEditText ? (
            <TextEditView />
          ) : canvasView === 'imposed' ? (
            <ImposedSheetView />
          ) : (
            <SpreadView />
          )}
          <BusyOverlay />
        </div>
        {canEditText && <EditToolPanel />}
      </div>
    </div>
  );
}

/** Main workspace area: empty dropzone, or horizontal split of LeftPane and CanvasArea. */
function WorkspaceBody({
  hasStructure,
  leftPaneOpen,
  isMobileDrawer,
  setLeftPaneOpen,
}: {
  hasStructure: boolean;
  leftPaneOpen: boolean;
  isMobileDrawer: boolean;
  setLeftPaneOpen: (open: boolean) => void;
}) {
  const { t } = useI18n();
  const navSplit = usePinnedPanelWidth('left-nav', hasStructure && leftPaneOpen && !isMobileDrawer);

  return (
    <div className={styles.workspaceBody}>
      {!hasStructure ? (
        <div className={styles.canvasColumn}>
          <div className={styles.canvasStage}>
            <WelcomeDropzone />
          </div>
          <BusyOverlay />
        </div>
      ) : leftPaneOpen && !isMobileDrawer ? (
        <QSplitPane
          orientation="horizontal"
          autoSaveId="quire-main-split-v2"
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
          <div className={styles.mainSplit}>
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
              <div className={styles.leftPaneDrawer} data-testid="left-pane-drawer">
                <LeftPane onRequestClose={() => setLeftPaneOpen(false)} />
              </div>
            </>
          )}
        </>
      )}
    </div>
  );
}

/** Conditionally mounts modals & top-layer overlays only while active, keeping Ctrl+K global. */
function StudioOverlays() {
  const {
    imagesModalOpen,
    pageDesignOpen,
    bookshelfOpen,
    assetsOpen,
    settingsOpen,
    splitDialogOpen,
    signaturesDialogOpen,
    commandPaletteOpen,
    exportPreflightOpen,
    tutorialConfirmOpen,
    pendingReplaceOpen,
    spotlightActive,
    toasts,
    dismissToast,
    setCommandPaletteOpen,
  } = useStudioShallow((s) => ({
    imagesModalOpen: s.imagesModalOpen,
    pageDesignOpen: s.pageDesignTarget !== null,
    bookshelfOpen: s.bookshelfOpen,
    assetsOpen: s.assetsOpen,
    settingsOpen: s.settingsOpen,
    splitDialogOpen: s.autoSplitRequest !== null || s.explicitSplitsOpen,
    signaturesDialogOpen: s.signaturesDialogOpen,
    commandPaletteOpen: s.commandPaletteOpen,
    exportPreflightOpen: s.exportPreflight !== null,
    tutorialConfirmOpen: s.tutorialConfirmOpen,
    pendingReplaceOpen: s.pendingReplace !== null,
    spotlightActive: s.spotlight !== null,
    toasts: s.toasts,
    dismissToast: s.dismissToast,
    setCommandPaletteOpen: s.setCommandPaletteOpen,
  }));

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
      {imagesModalOpen && <ImagesDialog />}
      {pageDesignOpen && <PageDesignDialog />}
      {bookshelfOpen && <BookshelfDialog />}
      {assetsOpen && <AssetsDialog />}
      {settingsOpen && <SettingsDialog />}
      {splitDialogOpen && <SplitDialogs />}
      {signaturesDialogOpen && <SignaturesMapDialog />}
      {commandPaletteOpen && <CommandPalette />}
      {exportPreflightOpen && <ExportPreflightDialog />}
      {tutorialConfirmOpen && <TutorialConfirmDialog />}
      {pendingReplaceOpen && <ReplaceBookConfirmDialog />}
      <GuidedTour />
      {spotlightActive && <SpotlightLayer />}
      <HoverTipLayer />
      <QToastStack toasts={toasts} onDismiss={dismissToast} />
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
  const {
    ready,
    bootProgress,
    initError,
    authRequired,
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
    inspectorOpen,
    busyLabel,
    tourStep,
    importDroppedFile,
    submitAuthToken,
    retryConnect,
  } = useStudioShallow((s) => ({
    ready: s.ready,
    bootProgress: s.bootProgress,
    initError: s.initError,
    authRequired: s.authRequired,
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
    inspectorOpen: s.inspectorOpen,
    busyLabel: s.busyLabel,
    tourStep: s.tourStep,
    importDroppedFile: s.importDroppedFile,
    submitAuthToken: s.submitAuthToken,
    retryConnect: s.retryConnect,
  }));

  const isMobileDrawer = useMediaQuery('(max-width: 720px)');
  const isShortViewport = useMediaQuery('(max-height: 500px)');
  const inspectorSplitActive = inspectorOpen && !isMobileDrawer && !isShortViewport;
  const [windowDragOver, setWindowDragOver] = useState(false);
  const [tokenInput, setTokenInput] = useState('');
  const [tokenBusy, setTokenBusy] = useState(false);

  useEffect(() => {
    if (!isMobileDrawer || !leftPaneOpen || !hasStructure) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key !== 'Escape') return;
      if (modalDialogOpen(e)) return;
      e.preventDefault();
      setLeftPaneOpen(false);
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [isMobileDrawer, leftPaneOpen, hasStructure, setLeftPaneOpen]);

  // Global drag-and-drop for .epub / .pdf / .quire anywhere on the Studio window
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
      const file = e.dataTransfer?.files?.[0];
      if (!file) return;
      void importDroppedFile(file);
    };
    window.addEventListener('dragover', onDragOver);
    window.addEventListener('dragleave', onDragLeave);
    window.addEventListener('drop', onDrop);
    return () => {
      window.removeEventListener('dragover', onDragOver);
      window.removeEventListener('dragleave', onDragLeave);
      window.removeEventListener('drop', onDrop);
    };
  }, [importDroppedFile, route]);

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

  if (authRequired) {
    return (
      <div className={styles.studioShell} data-testid="auth-token-gate">
        <BareTopBar />
        <div className={styles.canvasStage}>
          <form
            className={styles.welcomeWrap}
            style={{ maxWidth: 460 }}
            onSubmit={async (e) => {
              e.preventDefault();
              if (!tokenInput.trim() || tokenBusy) return;
              setTokenBusy(true);
              try {
                await submitAuthToken(tokenInput);
              } finally {
                setTokenBusy(false);
              }
            }}
          >
            <div className={styles.dropzone} style={{ alignItems: 'stretch', textAlign: 'start' }}>
              <h1 className={styles.welcomeTitle}>{t('auth.title')}</h1>
              <p className={styles.welcomeBody}>{t('auth.body')}</p>
              {authRequired.invalid && (
                <div className={`${styles.banner} ${styles.bannerWarn}`} data-testid="auth-token-error">
                  <span>{t('auth.invalidToken')}</span>
                </div>
              )}
              <QInput
                type="password"
                label={t('auth.tokenLabel')}
                value={tokenInput}
                onChange={setTokenInput}
                placeholder={t('auth.tokenPlaceholder')}
                testId="auth-token-input"
              />
              <div>
                <QButton
                  type="submit"
                  variant="primary"
                  size="md"
                  disabled={!tokenInput.trim() || tokenBusy}
                  testId="auth-token-submit"
                >
                  {t('auth.connect')}
                </QButton>
              </div>
            </div>
          </form>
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
    'data-quire-tour-step': tourStep !== null ? String(tourStep + 1) : '',
  };

  return (
    <div className={styles.studioShell} {...telemetryAttrs}>
      {route === 'download' ? (
        <>
          <BareTopBar />
          <DownloadView />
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
                {bootProgress && (
                  <div className={styles.bootProgressWrap} data-testid="boot-progress">
                    <div
                      className={styles.bootProgressTrack}
                      role="progressbar"
                      aria-valuemin={0}
                      aria-valuemax={100}
                      aria-valuenow={
                        bootProgress.phase === 'compiling'
                          ? 100
                          : bootProgress.total > 0
                            ? Math.min(100, Math.round((bootProgress.loaded / bootProgress.total) * 100))
                            : undefined
                      }
                    >
                      <div
                        className={`${styles.bootProgressFill} ${
                          bootProgress.phase === 'downloading' && bootProgress.total <= 0
                            ? styles.bootProgressIndeterminate
                            : ''
                        }`}
                        style={
                          bootProgress.phase === 'compiling'
                            ? { width: '100%' }
                            : bootProgress.total > 0
                              ? {
                                  width: `${Math.min(100, Math.round((bootProgress.loaded / bootProgress.total) * 100))}%`,
                                }
                              : undefined
                        }
                      />
                    </div>
                    <p className={styles.bootProgressText}>
                      {bootProgress.phase === 'compiling'
                        ? t('common.compilingEngine')
                        : bootProgress.total > 0
                          ? t('common.loadingEnginePct', {
                              pct: Math.min(
                                100,
                                Math.round((bootProgress.loaded / bootProgress.total) * 100),
                              ),
                              loaded: formatNumber(bootProgress.loaded / (1024 * 1024), 1, 1),
                              total: formatNumber(bootProgress.total / (1024 * 1024), 1, 1),
                            })
                          : t('common.loadingEngineMb', {
                              loaded: formatNumber(bootProgress.loaded / (1024 * 1024), 1, 1),
                            })}
                    </p>
                  </div>
                )}
              </div>
            </div>
          </div>
        </>
      ) : (
        <>
          <Ribbon />

          {inspectorSplitActive ? (
            <QSplitPane
              orientation="vertical"
              autoSaveId="quire-inspector-split-v1"
              className={styles.verticalSplit}
            >
              <QSplitPanel id="workspace-main" minSize="180px">
                <WorkspaceBody
                  hasStructure={hasStructure}
                  leftPaneOpen={leftPaneOpen}
                  isMobileDrawer={isMobileDrawer}
                  setLeftPaneOpen={setLeftPaneOpen}
                />
              </QSplitPanel>
              <QSplitHandle orientation="vertical" ariaLabel={t('pane.resizeInspector')} />
              <QSplitPanel
                id="craft-inspector-panel"
                defaultSize="260px"
                minSize="120px"
                maxSize={65}
              >
                <InspectorDrawer />
              </QSplitPanel>
            </QSplitPane>
          ) : (
            <>
              <WorkspaceBody
                hasStructure={hasStructure}
                leftPaneOpen={leftPaneOpen}
                isMobileDrawer={isMobileDrawer}
                setLeftPaneOpen={setLeftPaneOpen}
              />
              {inspectorOpen && <InspectorDrawer />}
            </>
          )}

          <StatusBar />
        </>
      )}

      {windowDragOver && (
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
      dismissDialog: t('common.dismissDialog'),
      dismissNotice: t('common.dismissNotice'),
      increaseValue: (label) => t('common.increaseValue', { label }),
      decreaseValue: (label) => t('common.decreaseValue', { label }),
      fallbackValueLabel: t('common.value'),
    }),
    [t],
  );
  return <QUiLabelsProvider value={uiLabels}>{children}</QUiLabelsProvider>;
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
        <UiLabelsBridge>
          <StudioProvider>
            <StudioShell />
          </StudioProvider>
        </UiLabelsBridge>
      </I18nProvider>
    </ThemeProvider>
  );
}
