import {
  BookOpen,
  FileEdit,
  Layers,
  Moon,
  PanelLeft,
  Power,
  Redo2,
  Search,
  Settings,
  Sun,
  Undo2,
} from '@/ui/icons';
import { useEffect, useState } from 'react';
import { useI18n } from '@/i18n';
import { type CanvasViewMode, useStudio } from '@/state/studioStore';
import { useTheme } from '@/theme/ThemeProvider';
import { QButton, QDialog, QSegmentedControl } from '@/ui';
import styles from './studio.module.css';

/**
 * Leading half of the single header row: pane toggle, brand, book title, undo / redo.
 * `bare` drops the workspace controls (download page, loading and error screens).
 */
export function TopBarStart({ bare = false }: { bare?: boolean }) {
  const { t } = useI18n();
  const { structure, leftPaneOpen, setLeftPaneOpen, undo, redo, requestCloseProject } =
    useStudio();

  // Keyboard shortcuts: Ctrl/Cmd+Z for Undo, Ctrl/Cmd+Shift+Z or Ctrl+Y for Redo.
  useEffect(() => {
    if (bare) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (!(e.ctrlKey || e.metaKey)) return;
      const target = e.target as HTMLElement | null;
      if (target && (target.tagName === 'INPUT' || target.tagName === 'TEXTAREA')) return;
      const key = e.key.toLowerCase();
      if (key === 'z' && !e.shiftKey) {
        if ((structure?.undo_depth ?? 0) > 0) {
          e.preventDefault();
          void undo();
        }
      } else if ((key === 'z' && e.shiftKey) || key === 'y') {
        if ((structure?.redo_depth ?? 0) > 0) {
          e.preventDefault();
          void redo();
        }
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [bare, structure?.undo_depth, structure?.redo_depth, undo, redo]);

  return (
    <div className={`${styles.topGroup} ${styles.topGroupStart}`}>
      {!bare && structure && (
        <QButton
          variant="ghost"
          size="xs"
          className={styles.brandButton}
          ariaLabel={`${t('app.name')}: ${t('topbar.closeBookHome')}`}
          title={t('topbar.closeBookHome')}
          testId="btn-close-book-home"
          onClick={requestCloseProject}
        >
          {t('app.name')}
        </QButton>
      )}
      {!bare && (
        <QButton
          variant="ghost"
          size="xs"
          icon={<PanelLeft size={15} />}
          ariaLabel={t('pane.collapse')}
          title={t('tip.leftPane')}
          testId="toggle-left-pane"
          active={leftPaneOpen && Boolean(structure)}
          pressed={leftPaneOpen && Boolean(structure)}
          disabled={!structure}
          onClick={() => setLeftPaneOpen(!leftPaneOpen)}
        />
      )}
      {bare && (
        <span className={styles.brandMark}>
          <span>{t('app.name')}</span>
        </span>
      )}
      {!bare && (
        <span className={styles.projectTitle} data-testid="project-title" title={structure?.title}>
          {structure?.title ?? t('app.name')}
        </span>
      )}
      {!bare && (
        <>
          <QButton
            variant="ghost"
            size="xs"
            icon={<Undo2 size={14} />}
            ariaLabel={t('topbar.undo')}
            title={`${t('topbar.undo')} (${structure?.undo_depth ?? 0})`}
            disabled={!structure || structure.undo_depth === 0}
            testId="btn-undo"
            onClick={undo}
          />
          <QButton
            variant="ghost"
            size="xs"
            icon={<Redo2 size={14} />}
            ariaLabel={t('topbar.redo')}
            title={`${t('topbar.redo')} (${structure?.redo_depth ?? 0})`}
            disabled={!structure || structure.redo_depth === 0}
            testId="btn-redo"
            onClick={redo}
          />
          <span className={styles.topDivider} aria-hidden="true" />
        </>
      )}
    </div>
  );
}

/**
 * Trailing half of the header row: view switch, theme, Settings and (Native) Quit, plus the
 * busy progress thread along the header's bottom edge.
 */
export function TopBarEnd({ bare = false }: { bare?: boolean }) {
  const { t } = useI18n();
  const { resolved, toggle } = useTheme();
  const {
    runtime,
    structure,
    isPdfProject,
    canvasView,
    switchCanvasView,
    setSettingsOpen,
    setCommandPaletteOpen,
    shutdownLocalServer,
    busyLabel,
  } = useStudio();
  const [quitOpen, setQuitOpen] = useState(false);

  // Workflow order, matching the ribbon tabs they pair with (Edit, Typeset, Impose).
  const viewOptions = [
    ...(isPdfProject
      ? []
      : [
          {
            value: 'edit' as const,
            label: t('topbar.viewEdit'),
            icon: <FileEdit size={13} />,
            title: t('tip.viewEdit'),
            testId: 'view-mode-edit',
          },
        ]),
    {
      value: 'spread' as const,
      label: t('topbar.viewSpread'),
      icon: <BookOpen size={13} />,
      title: t('tip.viewSpread'),
      testId: 'view-mode-spread',
    },
    {
      value: 'imposed' as const,
      label: t('topbar.viewImposed'),
      icon: <Layers size={13} />,
      title: t('tip.viewImposed'),
      testId: 'view-mode-imposed',
    },
  ];

  return (
    <>
      <div className={`${styles.topGroup} ${styles.topGroupEnd}`}>
        {!bare && structure && (
          <QSegmentedControl<CanvasViewMode>
            ariaLabel="Canvas view"
            value={canvasView}
            testId="canvas-view-switch"
            collapseLabels
            // The store keeps view and ribbon tab coupled (Text -> Edit, Sheets -> Impose,
            // Spread leaves Impose for Typeset).
            onChange={switchCanvasView}
            options={viewOptions}
          />
        )}
        {!bare && (
          <QButton
            variant="ghost"
            size="xs"
            icon={<Search size={14} />}
            ariaLabel={t('palette.trigger')}
            title={t('palette.triggerHint')}
            testId="btn-command-palette"
            onClick={() => setCommandPaletteOpen(true)}
          >
            <span className={styles.kbdHint}>Ctrl+K</span>
          </QButton>
        )}
        <QButton
          variant="ghost"
          size="xs"
          icon={resolved === 'dark' ? <Sun size={14} /> : <Moon size={14} />}
          ariaLabel={t('topbar.toggleTheme')}
          title={t('topbar.toggleTheme')}
          testId="btn-theme-toggle"
          onClick={toggle}
        />
        <QButton
          variant="ghost"
          size="xs"
          icon={<Settings size={14} />}
          ariaLabel={t('topbar.settings')}
          title={t('tip.settings')}
          testId="btn-settings"
          onClick={() => setSettingsOpen(true)}
        >
          <span className={styles.settingsLabel}>{t('topbar.settings')}</span>
        </QButton>
        {runtime?.capabilities.canShutdown && (
          <QButton
            variant="danger"
            size="xs"
            icon={<Power size={14} />}
            ariaLabel={t('topbar.quitNative')}
            title={t('topbar.quitNative')}
            testId="btn-quit-native"
            agentConfirm="Stop the local Quire server process?"
            onClick={() => setQuitOpen(true)}
          />
        )}
      </div>
      {busyLabel && (
        <div
          className={styles.progressTrack}
          role="progressbar"
          aria-label={busyLabel}
          data-testid="busy-progress"
        >
          <div className={styles.progressThread} />
        </div>
      )}

      <QDialog
        open={quitOpen}
        onOpenChange={setQuitOpen}
        title={t('topbar.quitConfirmTitle')}
        description={t('topbar.quitConfirmBody')}
        testId="quit-confirm-dialog"
        footer={
          <>
            <QButton variant="secondary" onClick={() => setQuitOpen(false)}>
              {t('common.cancel')}
            </QButton>
            <QButton
              variant="danger"
              testId="confirm-quit-native"
              agentConfirm="Stop the local Quire server?"
              onClick={async () => {
                setQuitOpen(false);
                await shutdownLocalServer();
              }}
            >
              {t('topbar.quitNative')}
            </QButton>
          </>
        }
      >
        <p style={{ margin: 0, fontSize: 'var(--q-text-sm)', color: 'var(--q-ink-secondary)' }}>
          {t('topbar.quitConfirmBody')}
        </p>
      </QDialog>
    </>
  );
}

/** Header row without ribbon tabs, for screens outside the Studio workspace. */
export function BareTopBar() {
  return (
    <header className={styles.topBar} data-testid="top-bar">
      <TopBarStart bare />
      <span className={styles.topSpacer} />
      <TopBarEnd bare />
    </header>
  );
}
