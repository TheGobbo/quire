import {
  BookOpen,
  Download,
  FileEdit,
  Layers,
  Moon,
  PanelLeft,
  Power,
  Redo2,
  Settings,
  Sun,
  Undo2,
} from '@/ui/icons';
import { useEffect, useState } from 'react';
import { useI18n } from '@/i18n';
import { type CanvasViewMode, useStudio } from '@/state/studioStore';
import { useTheme } from '@/theme/ThemeProvider';
import { QBadge, QButton, QDialog, QSegmentedControl, QSelect } from '@/ui';
import styles from './studio.module.css';

export function TopBar() {
  const { t } = useI18n();
  const { resolved, toggle } = useTheme();
  const {
    runtime,
    structure,
    activeVolumeId,
    canvasView,
    leftPaneOpen,
    setCanvasView,
    setLeftPaneOpen,
    setSettingsOpen,
    setRoute,
    selectVolume,
    undo,
    redo,
    shutdownLocalServer,
  } = useStudio();
  const [quitOpen, setQuitOpen] = useState(false);

  // Keyboard shortcuts: Ctrl/Cmd+Z for Undo, Ctrl/Cmd+Shift+Z or Ctrl+Y for Redo.
  useEffect(() => {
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
  }, [structure?.undo_depth, structure?.redo_depth, undo, redo]);

  const volumeOptions = (structure?.volumes ?? []).map((v) => ({
    value: String(v.volume_id),
    label: v.subtitle ? `Vol ${v.volume_id}: ${v.subtitle}` : `Vol ${v.volume_id}: ${v.title}`,
  }));

  return (
    <>
      <header className={styles.topBar} data-testid="top-bar">
        <div className={styles.topGroup}>
          <QButton
            variant="ghost"
            size="xs"
            icon={<PanelLeft size={15} />}
            ariaLabel={t('pane.collapse')}
            testId="toggle-left-pane"
            active={leftPaneOpen}
            onClick={() => setLeftPaneOpen(!leftPaneOpen)}
          />
          <span className={styles.brandMark}>
            <img src="/favicon.svg" alt="" className={styles.brandIcon} />
            <span>{t('app.name')}</span>
          </span>
          <span className={styles.projectTitle} data-testid="project-title" title={structure?.title}>
            {structure?.title ?? t('app.untitled')}
          </span>
          {runtime && (
            <QBadge
              tone={runtime.mode === 'local_native' ? 'ok' : 'neutral'}
              testId="runtime-badge"
            >
              {runtime.mode === 'local_native' ? 'Native' : 'Browser WASM'}
            </QBadge>
          )}
          <QButton
            variant="ghost"
            size="xs"
            icon={<Undo2 size={14} />}
            ariaLabel={t('topbar.undo')}
            title={`${t('topbar.undo')} (${structure?.undo_depth ?? 0})`}
            disabled={!structure || structure.undo_depth === 0}
            testId="btn-undo"
            onClick={undo}
          >
            {(structure?.undo_depth ?? 0) > 0 ? String(structure?.undo_depth) : undefined}
          </QButton>
          <QButton
            variant="ghost"
            size="xs"
            icon={<Redo2 size={14} />}
            ariaLabel={t('topbar.redo')}
            title={`${t('topbar.redo')} (${structure?.redo_depth ?? 0})`}
            disabled={!structure || structure.redo_depth === 0}
            testId="btn-redo"
            onClick={redo}
          >
            {(structure?.redo_depth ?? 0) > 0 ? String(structure?.redo_depth) : undefined}
          </QButton>
        </div>

        <div className={styles.topGroup}>
          {volumeOptions.length > 0 && (
            <QSelect
              compact
              ariaLabel={t('topbar.volumeLabel')}
              value={String(activeVolumeId)}
              options={volumeOptions}
              testId="volume-selector"
              minWidth={150}
              onChange={(v) => void selectVolume(Number(v))}
            />
          )}
          <QSegmentedControl<CanvasViewMode>
            ariaLabel="Canvas view"
            value={canvasView}
            testId="canvas-view-switch"
            onChange={setCanvasView}
            options={[
              {
                value: 'spread',
                label: t('topbar.viewSpread'),
                icon: <BookOpen size={13} />,
                testId: 'view-mode-spread',
              },
              {
                value: 'edit',
                label: t('topbar.viewEdit'),
                icon: <FileEdit size={13} />,
                testId: 'view-mode-edit',
              },
              {
                value: 'imposed',
                label: t('topbar.viewImposed'),
                icon: <Layers size={13} />,
                testId: 'view-mode-imposed',
              },
            ]}
          />
        </div>

        <div className={styles.topGroup}>
          <QButton
            variant="ghost"
            size="xs"
            icon={resolved === 'dark' ? <Sun size={14} /> : <Moon size={14} />}
            ariaLabel={t('topbar.toggleTheme')}
            testId="btn-theme-toggle"
            onClick={toggle}
          />
          <QButton
            variant="ghost"
            size="xs"
            icon={<Download size={14} />}
            testId="btn-download-page"
            onClick={() => setRoute('download')}
          >
            {t('topbar.downloadApp')}
          </QButton>
          <QButton
            variant="secondary"
            size="xs"
            icon={<Settings size={14} />}
            testId="btn-settings"
            onClick={() => setSettingsOpen(true)}
          >
            {t('topbar.settings')}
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
      </header>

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
