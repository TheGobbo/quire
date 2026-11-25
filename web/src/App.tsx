import { useEffect, useState } from 'react';
import { LeftPane } from '@/components/LeftPane';
import { TopBar } from '@/components/TopBar';
import styles from '@/components/studio.module.css';
import { ImposedSheetView } from '@/features/canvas/ImposedSheetView';
import { SpreadView } from '@/features/canvas/SpreadView';
import { TextEditView } from '@/features/canvas/TextEditView';
import { WelcomeDropzone } from '@/features/canvas/WelcomeDropzone';
import { AssetsDialog } from '@/features/panels/AssetsDialog';
import { BookshelfDialog } from '@/features/panels/BookshelfDialog';
import { DownloadView } from '@/features/panels/DownloadView';
import { ImagesDialog } from '@/features/panels/ImagesDialog';
import { InspectorDrawer } from '@/features/panels/InspectorDrawer';
import { SettingsDialog } from '@/features/panels/SettingsDialog';
import { StatusBar } from '@/features/panels/StatusBar';
import { Ribbon } from '@/features/ribbon/Ribbon';
import { I18nProvider, useI18n } from '@/i18n';
import { StudioProvider, useStudio } from '@/state/studioStore';
import { ThemeProvider } from '@/theme/ThemeProvider';
import { QSplitHandle, QSplitPane, QSplitPanel, QToastStack } from '@/ui';

function StudioShell() {
  const { t } = useI18n();
  const {
    ready,
    initError,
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
    dismissToast,
    importEpub,
    loadArchive,
  } = useStudio();

  const [windowDragOver, setWindowDragOver] = useState(false);

  // Global drag-and-drop for .epub / .quire anywhere on the Studio window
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
  }, [importEpub, loadArchive]);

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
    return (
      <div className={styles.studioShell} data-testid="studio-init-error">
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
  };

  return (
    <div className={styles.studioShell} {...telemetryAttrs}>
      <TopBar />

      {route === 'download' ? (
        <DownloadView />
      ) : (
        <>
          <Ribbon />

          <div className={styles.workspaceBody}>
            {!ready ? (
              <div className={styles.canvasStage}>
                <div className={styles.welcomeWrap} style={{ textAlign: 'center' }}>
                  <p className={styles.welcomeBody}>{t('common.loading')}</p>
                </div>
              </div>
            ) : !structure ? (
              <div className={styles.canvasStage}>
                <WelcomeDropzone />
              </div>
            ) : leftPaneOpen ? (
              <QSplitPane
                orientation="horizontal"
                autoSaveId="quire-main-split"
                className={styles.mainSplit}
              >
                <QSplitPanel id="left-nav" defaultSize="270px" minSize="190px" maxSize="440px">
                  <LeftPane />
                </QSplitPanel>
                <QSplitHandle orientation="horizontal" ariaLabel="Resize navigation pane" />
                <QSplitPanel id="center-canvas" minSize="340px">
                  {canvasView === 'edit' ? (
                    <TextEditView />
                  ) : canvasView === 'imposed' ? (
                    <ImposedSheetView />
                  ) : (
                    <SpreadView />
                  )}
                </QSplitPanel>
              </QSplitPane>
            ) : (
              <div className={styles.mainSplit}>
                {canvasView === 'edit' ? (
                  <TextEditView />
                ) : canvasView === 'imposed' ? (
                  <ImposedSheetView />
                ) : (
                  <SpreadView />
                )}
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
            background: 'rgba(139, 58, 43, 0.14)',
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
