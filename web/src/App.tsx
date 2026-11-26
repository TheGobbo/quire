import { useEffect, useState } from 'react';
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
import { SettingsDialog } from '@/features/panels/SettingsDialog';
import { SplitDialogs } from '@/features/panels/SplitDialogs';
import { SpotlightLayer } from '@/features/panels/SpotlightLayer';
import { GuidedTour, TutorialConfirmDialog } from '@/features/panels/GuidedTour';
import { StatusBar } from '@/features/panels/StatusBar';
import { Ribbon } from '@/features/ribbon/Ribbon';
import { I18nProvider, useI18n } from '@/i18n';
import { StudioProvider, useStudio } from '@/state/studioStore';
import { ThemeProvider } from '@/theme/ThemeProvider';
import { HoverTipLayer, QButton, QInput, QSplitHandle, QSplitPane, QSplitPanel, QToastStack } from '@/ui';

/** Center canvas column: oversize guidance, the active view, side-by-side edit tools, and busy card. */
function CanvasArea() {
  const { canvasView, isPdfProject } = useStudio();
  return (
    <div className={styles.canvasRow}>
      <div className={styles.canvasColumn} data-testid="canvas-area">
        {canvasView !== 'edit' && <OversizeGuidance />}
        {canvasView === 'edit' && !isPdfProject ? (
          <TextEditView />
        ) : canvasView === 'imposed' ? (
          <ImposedSheetView />
        ) : (
          <SpreadView />
        )}
        <BusyOverlay />
      </div>
      {!isPdfProject && <EditToolPanel />}
    </div>
  );
}

function StudioShell() {
  const { t } = useI18n();
  const {
    ready,
    initError,
    authRequired,
    serverStopped,
    runtime,
    route,
    structure,
    activeVolumeId,
    volumeSettings,
    compileState,
    lastError,
    lastToast,
    dryRunSummary,
    diagnostics,
    canvasView,
    leftPaneOpen,
    toasts,
    busyLabel,
    tourStep,
    dismissToast,
    importEpub,
    importPdf,
    loadArchive,
    submitAuthToken,
  } = useStudio();

  const [windowDragOver, setWindowDragOver] = useState(false);
  const [tokenInput, setTokenInput] = useState('');
  const [tokenBusy, setTokenBusy] = useState(false);

  // Global drag-and-drop for .epub / .pdf / .quire anywhere on the Studio window
  useEffect(() => {
    const onDragOver = (e: DragEvent) => {
      if (e.dataTransfer?.types?.includes('Files')) {
        e.preventDefault();
        setWindowDragOver(true);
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
      const file = e.dataTransfer?.files?.[0];
      if (!file) return;
      const lower = file.name.toLowerCase();
      if (lower.endsWith('.quire')) {
        void loadArchive(file);
      } else if (lower.endsWith('.pdf')) {
        void importPdf(file);
      } else if (lower.endsWith('.epub')) {
        void importEpub(file);
      }
    };
    window.addEventListener('dragover', onDragOver);
    window.addEventListener('dragleave', onDragLeave);
    window.addEventListener('drop', onDrop);
    return () => {
      window.removeEventListener('dragover', onDragOver);
      window.removeEventListener('dragleave', onDragLeave);
      window.removeEventListener('drop', onDrop);
    };
  }, [importEpub, importPdf, loadArchive]);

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
    return (
      <div className={styles.studioShell} data-testid="studio-init-error">
        <BareTopBar />
        <div className={styles.welcomeWrap}>
          <div className={`${styles.banner} ${styles.bannerWarn}`}>
            <span>Failed to initialize Quire engine: {initError}</span>
          </div>
        </div>
      </div>
    );
  }

  const telemetryAttrs = {
    'data-quire-studio': '',
    'data-quire-runtime': runtime?.mode ?? 'initializing',
    'data-quire-source-kind': structure?.source_kind ?? '',
    'data-quire-compile-state': compileState,
    'data-quire-volume-id': String(activeVolumeId),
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
    'data-quire-page-direction': volumeSettings?.layout.page_direction ?? 'ltr',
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
          <div className={styles.canvasStage}>
            <div className={styles.welcomeWrap} style={{ textAlign: 'center' }}>
              <p className={styles.welcomeBody}>{t('common.loading')}</p>
            </div>
          </div>
        </>
      ) : (
        <>
          <Ribbon />

          <div className={styles.workspaceBody}>
            {!structure ? (
              <div className={styles.canvasColumn}>
                <div className={styles.canvasStage}>
                  <WelcomeDropzone />
                </div>
                <BusyOverlay />
              </div>
            ) : leftPaneOpen ? (
              <QSplitPane
                orientation="horizontal"
                autoSaveId="quire-main-split-v2"
                className={styles.mainSplit}
              >
                <QSplitPanel id="left-nav" defaultSize="260px" minSize="200px" maxSize="420px">
                  <LeftPane />
                </QSplitPanel>
                <QSplitHandle orientation="horizontal" ariaLabel="Resize navigation pane" />
                <QSplitPanel id="center-canvas" minSize="380px">
                  <CanvasArea />
                </QSplitPanel>
              </QSplitPane>
            ) : (
              <div className={styles.mainSplit}>
                <CanvasArea />
              </div>
            )}
          </div>

          <InspectorDrawer />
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

      <ImagesDialog />
      <BookshelfDialog />
      <AssetsDialog />
      <SettingsDialog />
      <SplitDialogs />
      <CommandPalette />
      <ExportPreflightDialog />
      <TutorialConfirmDialog />
      <GuidedTour />
      <SpotlightLayer />
      <HoverTipLayer />
      <QToastStack toasts={toasts} onDismiss={dismissToast} />
    </div>
  );
}

export function App() {
  return (
    <ThemeProvider>
      <I18nProvider>
        <StudioProvider>
          <StudioShell />
        </StudioProvider>
      </I18nProvider>
    </ThemeProvider>
  );
}
