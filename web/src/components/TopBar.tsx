import {
  BookOpen,
  Check,
  FileEdit,
  Layers,
  Moon,
  PanelLeft,
  Pencil,
  Power,
  Redo2,
  Save,
  Search,
  Settings,
  Sun,
  TriangleAlert,
  Undo2,
} from '@/ui/icons';
import { type ReactNode, useEffect, useLayoutEffect, useRef, useState } from 'react';
import { APP_VERSION, compareCalVer } from '@/client/version';
import { printPass } from '@/features/printSummary';
import { landingHrefFor, useI18n } from '@/i18n';
import { type CanvasViewMode, useStudioShallow } from '@/state/studioStore';
import { useTheme } from '@/theme/ThemeProvider';
import { BrandMark, flushFocusedNumberInput, modalDialogOpen, QButton, QDialog, QFilename, QSegmentedControl } from '@/ui';
import styles from './studio.module.css';

const SAVE_STATES = {
  failed: ['toast.browserSaveFailed', TriangleAlert],
  deleted: ['bookshelf.removedHere', TriangleAlert],
  pending: ['busy.browserSave', Save],
  drafts: ['bookshelf.draftsPending', Pencil],
  saved: ['bookshelf.savedHere', Check],
} as const;

/**
 * Leading half of the single header row: pane toggle, brand, book title, undo / redo.
 * `bare` drops the workspace controls (download page, loading and error screens).
 */
export function TopBarStart({ bare = false }: { bare?: boolean }) {
  const { t, locale } = useI18n();
  const {
    hasStructure,
    title,
    browserSave,
    hasDrafts,
    undoDepth,
    redoDepth,
    leftPaneOpen,
    setLeftPaneOpen,
    undo,
    redo,
    requestCloseProject,
    saveProject,
    runtimeMode,
    setRoute,
  } = useStudioShallow((s) => ({
    hasStructure: s.structure !== null,
    title: s.structure?.title,
    browserSave: s.browserSave,
    hasDrafts: Object.keys(s.textDrafts).length > 0,
    undoDepth: s.structure?.undo_depth ?? 0,
    redoDepth: s.structure?.redo_depth ?? 0,
    leftPaneOpen: s.leftPaneOpen,
    setLeftPaneOpen: s.setLeftPaneOpen,
    undo: s.undo,
    redo: s.redo,
    requestCloseProject: s.requestCloseProject,
    saveProject: s.saveProject,
    runtimeMode: s.runtime?.mode ?? s.detectedRuntimeMode,
    setRoute: s.setRoute,
  }));

  const saveState = browserSave === 'saved' && hasDrafts ? 'drafts' : browserSave;
  const [status, StatusIcon] = SAVE_STATES[saveState ?? 'saved'];

  const bareHome: { label: string; href?: string; onClick?: () => void } | null =
    runtimeMode === 'browser_wasm'
      ? { label: t('canvas.backToOverview'), href: landingHrefFor(locale) }
      : runtimeMode === 'local_native'
        ? { label: t('download.backToStudio'), onClick: () => setRoute('studio') }
        : null;

  // The project owns Save, including when the paragraph editor has focus.
  useEffect(() => {
    if (bare) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (!(e.ctrlKey || e.metaKey)) return;
      const target = e.target instanceof HTMLElement ? e.target : null;
      if (hasStructure && e.key.toLowerCase() === 's' && !e.altKey && !e.shiftKey && e.ctrlKey !== e.metaKey) {
        if (e.defaultPrevented || e.isComposing) return;
        e.preventDefault();
        if (e.repeat || modalDialogOpen(e)) return;
        const key = target?.closest<HTMLElement>('[data-q-draft-key]')?.dataset.qDraftKey;
        const measurement = target?.closest('[data-q-slot="ribbon-toolbar"] [data-q-slot="number-input"]');
        if (measurement && target instanceof HTMLInputElement && target === document.activeElement) {
          // Commit through the field's normal blur handler before Save waits for layout edits.
          flushFocusedNumberInput(measurement);
          if (document.activeElement === document.body) target.focus({ preventScroll: true });
        } else if (!key && (target?.isContentEditable || target?.closest('input, textarea, select, [role="textbox"]'))) {
          return;
        }
        void saveProject(key);
        return;
      }
      if (target && (target.tagName === 'INPUT' || target.tagName === 'TEXTAREA')) return;
      // An open dialog or a rich-text field owns its own undo: leave the book's history alone.
      if (modalDialogOpen(e)) return;
      if (document.activeElement instanceof HTMLElement && document.activeElement.isContentEditable) {
        return;
      }
      const key = e.key.toLowerCase();
      if (key === 'z' && !e.shiftKey) {
        if (undoDepth > 0) {
          e.preventDefault();
          void undo();
        }
      } else if ((key === 'z' && e.shiftKey) || key === 'y') {
        if (redoDepth > 0) {
          e.preventDefault();
          void redo();
        }
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [bare, hasStructure, saveProject, undoDepth, redoDepth, undo, redo]);

  return (
    <div className={`${styles.topGroup} ${styles.topGroupStart}`}>
      {!bare && hasStructure && (
        <QButton
          variant="ghost"
          size="xs"
          className={styles.brandButton}
          ariaLabel={t('common.colonPair', { a: t('app.name'), b: t('topbar.closeBookHome') })}
          title={t('topbar.closeBookHome')}
          testId="btn-close-book-home"
          onClick={requestCloseProject}
        >
          <BrandMark
            variant="glyph"
            size={18}
            className={`${styles.brandLogo} ${styles.brandCompactIcon}`}
            testId="topbar-brand-mark"
          />
          <span className={styles.brandCompactLabel}>{t('app.name')}</span>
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
          active={hasStructure && leftPaneOpen}
          pressed={hasStructure && leftPaneOpen}
          disabled={!hasStructure}
          onClick={() => setLeftPaneOpen(!leftPaneOpen)}
        />
      )}
      {bare &&
        (bareHome ? (
          <QButton
            variant="ghost"
            size="xs"
            className={styles.brandButton}
            ariaLabel={t('common.colonPair', { a: t('app.name'), b: bareHome.label })}
            title={bareHome.label}
            testId="bare-brand-home"
            href={bareHome.href}
            onClick={bareHome.onClick}
          >
            <BrandMark variant="glyph" size={18} className={styles.brandLogo} testId="topbar-brand-mark" />
            {t('app.name')}
          </QButton>
        ) : (
          <span className={styles.brandMark}>
            <BrandMark variant="glyph" size={18} className={styles.brandLogo} testId="topbar-brand-mark" />
            <span>{t('app.name')}</span>
          </span>
        ))}
      {!bare && (
        <span className={styles.projectTitle} data-testid="project-title">
          <QFilename name={title ?? t('app.name')} fixed focusable />
          {browserSave && (
            <span
              role="img"
              aria-label={t(status)}
              data-q-tip={t(status)}
              data-testid="browser-save-status"
              data-state={saveState}
              className={styles.saveStatus}
            >
              <StatusIcon size={13} />
            </span>
          )}
        </span>
      )}
      {!bare && (
        <>
          <QButton
            variant="ghost"
            size="xs"
            icon={<Undo2 size={14} />}
            ariaLabel={t('topbar.undo')}
            title={`${t('topbar.undo')} (${undoDepth})`}
            disabled={!hasStructure || undoDepth === 0}
            testId="btn-undo"
            tutorialTarget="btn-undo"
            onClick={undo}
          />
          <QButton
            variant="ghost"
            size="xs"
            icon={<Redo2 size={14} />}
            ariaLabel={t('topbar.redo')}
            title={`${t('topbar.redo')} (${redoDepth})`}
            disabled={!hasStructure || redoDepth === 0}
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
 * Canvas view mode switcher (Text, Spread, Sheets). Lives inline in the header row on desktop and
 * pairs with the workflow tabs on Row 2 on compact phone widths.
 */
export function CanvasViewSwitch() {
  const { locale, t } = useI18n();
  const { hasStructure, canEditText, canvasView, duplexMode, switchCanvasView } = useStudioShallow((s) => ({
    hasStructure: s.structure !== null,
    canEditText: s.capabilities.can_edit_text,
    canvasView: s.canvasView,
    duplexMode: s.volumeSettings?.imposition.duplex_mode,
    switchCanvasView: s.switchCanvasView,
  }));
  const switchWrapRef = useRef<HTMLDivElement | null>(null);

  // Reserve the controls and a readable title first. Wrap the tabs only if even
  // the icon-only view switch cannot share their row.
  useLayoutEffect(() => {
    if (!hasStructure) return;
    const wrap = switchWrapRef.current;
    const bar = wrap?.closest<HTMLElement>('[data-testid="top-bar"]');
    if (!wrap || !bar) return;

    const tabs = bar.querySelector<HTMLElement>('[data-q-slot="tabs-list"]');
    const start = bar.querySelector<HTMLElement>(`.${styles.topGroupStart}`);
    const crowded = () =>
      bar.scrollWidth > bar.clientWidth + 1 || (start && start.scrollWidth > start.clientWidth);

    const measure = () => {
      const compact = tabs?.hasAttribute('data-q-compact') ?? false;
      bar.toggleAttribute('data-wrap-tabs', compact);
      wrap.removeAttribute('data-view-words');
      if (compact) return;

      if (crowded()) {
        wrap.setAttribute('data-view-words', 'none');
        if (crowded()) bar.setAttribute('data-wrap-tabs', '');
      }

      // Optional view labels only spend spare space. In a wrapped header the title
      // can otherwise shrink to its padding before the label fit check notices.
      const others = Array.from(
        bar.querySelectorAll<HTMLElement>(`button, [role="tab"], .${styles.projectTitle}`),
      ).filter((el) => !wrap.contains(el) && el.getClientRects().length > 0);
      const baselineHeight = bar.clientHeight;
      const baselineWidths = others.map((el) => el.getBoundingClientRect().width);

      const fits = () => {
        if (bar.clientHeight > baselineHeight || crowded()) return false;
        const segments = wrap.querySelectorAll<HTMLElement>('[data-q-slot="segmented-item"]');
        for (const seg of segments) {
          if (seg.scrollWidth > seg.clientWidth + 1) return false;
        }
        for (let i = 0; i < others.length; i++) {
          const el = others[i];
          if (el.getClientRects().length > 0 && el.getBoundingClientRect().width < baselineWidths[i] - 0.5) {
            return false;
          }
        }
        return true;
      };

      wrap.setAttribute('data-view-words', 'all');
      if (fits()) return;
      // Tab changes also switch the canvas. Reserve its longest choice so a
      // shorter word never moves the title, Undo/Redo or the entire tab strip.
      const choices = wrap.querySelectorAll<HTMLElement>('[data-q-slot="segmented-item"]');
      const widest = Math.max(0, ...Array.from(choices, (el) => el.getBoundingClientRect().width));
      wrap.style.setProperty('--view-choice-w', `${widest}px`);
      wrap.setAttribute('data-view-words', 'selected');
      if (fits()) return;
      wrap.setAttribute('data-view-words', 'none');
    };

    measure();
    // A browser font change can resize the tab words without resizing the viewport.
    // Observe the text, not the header whose row count we change.
    let frame = 0;
    const observer = new ResizeObserver(() => {
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(measure);
    });
    bar.querySelectorAll('[data-q-slot="tabs-tab-label"]').forEach((label) => observer.observe(label));
    window.addEventListener('resize', measure);
    let mutationObserver: MutationObserver | null = null;
    if (typeof MutationObserver !== 'undefined') {
      mutationObserver = new MutationObserver((records) => {
        if (records.every((r) => wrap.contains(r.target))) return;
        measure();
      });
      mutationObserver.observe(bar, {
        childList: true,
        subtree: true,
        characterData: true,
        attributes: true,
        attributeFilter: ['hidden', 'data-q-compact'],
      });
    }
    let cancelled = false;
    const fonts = document.fonts;
    if (fonts && typeof fonts.ready?.then === 'function') {
      void fonts.ready.then(() => {
        if (!cancelled) measure();
      });
    }
    return () => {
      cancelled = true;
      observer.disconnect();
      cancelAnimationFrame(frame);
      bar.removeAttribute('data-wrap-tabs');
      window.removeEventListener('resize', measure);
      mutationObserver?.disconnect();
    };
  }, [hasStructure, locale, canvasView, canEditText]);

  if (!hasStructure) return null;

  // Workflow order, matching the ribbon tabs they pair with (Edit, Typeset, Impose).
  const pass = printPass(t, duplexMode);
  const viewOptions = [
    ...(canEditText
      ? [
          {
            value: 'edit' as const,
            label: t('topbar.viewEdit'),
            icon: <FileEdit size={13} />,
            title: t('tip.viewEdit'),
            testId: 'view-mode-edit',
          },
        ]
      : []),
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
      title: pass ? `${t('topbar.viewImposed')} · ${pass}` : t('tip.viewImposed'),
      testId: 'view-mode-imposed',
    },
  ];

  return (
    <div ref={switchWrapRef} className={styles.topViewSwitch} data-tutorial-views="">
      <QSegmentedControl<CanvasViewMode>
        ariaLabel={t('topbar.canvasViewAria')}
        value={canvasView}
        testId="canvas-view-switch"
        labels="collapse"
        // The store keeps view and ribbon tab coupled (Text -> Edit, Sheets -> Impose,
        // Spread leaves Impose for Typeset).
        onChange={switchCanvasView}
        options={viewOptions}
      />
    </div>
  );
}

/**
 * Trailing half of the header row: Search, Theme, Settings and (Native) Quit, plus the
 * busy progress thread along the header's bottom edge.
 */
export function TopBarEnd({
  bare = false,
  emptyShell = false,
  leading,
}: {
  bare?: boolean;
  /** The workspace-less header: no Search, and Quit as a quiet text button. */
  emptyShell?: boolean;
  /** Controls placed before Search in the same group, e.g. the tutorial toggle. */
  leading?: ReactNode;
}) {
  const { t, tp } = useI18n();
  const { resolved, toggle } = useTheme();
  const {
    canShutdown,
    openingProject,
    textDraftCount,
    runtimeMode,
    runtimeVersion,
    latestRelease,
    setSettingsOpen,
    setCommandPaletteOpen,
    shutdownLocalServer,
    busyLabel,
  } = useStudioShallow((s) => ({
    canShutdown: s.runtime?.capabilities.canShutdown ?? false,
    openingProject: s.openingProject,
    textDraftCount: Object.keys(s.textDrafts).length,
    runtimeMode: s.runtime?.mode ?? s.detectedRuntimeMode,
    runtimeVersion: s.runtime?.version ?? APP_VERSION,
    latestRelease: s.latestRelease,
    setSettingsOpen: s.setSettingsOpen,
    setCommandPaletteOpen: s.setCommandPaletteOpen,
    shutdownLocalServer: s.shutdownLocalServer,
    busyLabel: s.busyLabel,
  }));
  const [quit, setQuit] = useState<'closed' | 'confirm' | 'pending'>('closed');
  const quitting = quit === 'pending';
  const updateAvailable =
    runtimeMode === 'local_native' &&
    latestRelease !== null &&
    compareCalVer(runtimeVersion, latestRelease.version) < 0;
  const settingsTitle = updateAvailable
    ? t('topbar.settingsUpdateAvailable', { version: latestRelease.version })
    : t('tip.settings');
  const settingsAria = updateAvailable
    ? t('topbar.settingsUpdateAvailable', { version: latestRelease.version })
    : t('topbar.settings');

  return (
    <>
      <div className={`${styles.topGroup} ${styles.topGroupEnd}`}>
        {leading}
        {!bare && !emptyShell && (
          <QButton
            variant="ghost"
            size="xs"
            icon={<Search size={14} />}
            ariaLabel={t('palette.trigger')}
            title={t('palette.triggerHint')}
            testId="btn-command-palette"
            onClick={() => setCommandPaletteOpen(true)}
          />
        )}
        <QButton
          variant="ghost"
          size="xs"
          className={!bare && !emptyShell ? styles.phoneHideTheme : undefined}
          icon={resolved === 'dark' ? <Sun size={14} /> : <Moon size={14} />}
          ariaLabel={t('topbar.toggleTheme')}
          title={t('topbar.toggleTheme')}
          testId="btn-theme-toggle"
          onClick={toggle}
        />
        <QButton
          variant="ghost"
          size="xs"
          icon={
            <span className={styles.settingsIconWrap}>
              <Settings size={14} />
              {updateAvailable && (
                <span
                  className={styles.settingsUpdateDot}
                  aria-hidden="true"
                  data-testid="settings-update-dot"
                />
              )}
            </span>
          }
          ariaLabel={settingsAria}
          title={settingsTitle}
          testId="btn-settings"
          onClick={() => setSettingsOpen(true)}
        >
          <span className={styles.settingsLabel}>{t('topbar.settings')}</span>
        </QButton>
        {canShutdown && emptyShell && (
          <>
            <span className={styles.topDivider} aria-hidden="true" />
            <QButton
              variant="ghost"
              size="xs"
              className={styles.quietQuit}
              title={t('topbar.quitNative')}
              testId="btn-quit-native"
              agentConfirm={t('topbar.quitConfirmAgent')}
              disabled={openingProject}
              onClick={() => setQuit('confirm')}
            >
              {t('topbar.quit')}
            </QButton>
          </>
        )}
        {canShutdown && !emptyShell && (
          <QButton
            variant="danger"
            size="xs"
            icon={<Power size={14} />}
            ariaLabel={t('topbar.quitNative')}
            title={t('topbar.quitNative')}
            testId="btn-quit-native"
            agentConfirm={t('topbar.quitConfirmAgent')}
            disabled={openingProject}
            onClick={() => setQuit('confirm')}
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
        open={quit !== 'closed'}
        onOpenChange={(open) => {
          if (!open) setQuit('closed');
        }}
        title={t('topbar.quitConfirmTitle')}
        testId="quit-confirm-dialog"
        confirm
        dismissDisabled={quitting}
        footer={({ requestClose }) => (
          <>
            <QButton variant="secondary" dialogDismiss disabled={quitting} onClick={requestClose}>
              {t('common.cancel')}
            </QButton>
            <QButton
              variant="danger"
              testId="confirm-quit-native"
              agentConfirm={t('topbar.quitConfirmAgent')}
              busy={quitting}
              reserveBusyWidth
              disabled={openingProject}
              onClick={async () => {
                setQuit('pending');
                setQuit(await shutdownLocalServer() ? 'closed' : 'confirm');
              }}
            >
              {t('topbar.quitNative')}
            </QButton>
          </>
        )}
      >
        <p className={styles.preflightLead}>{t('topbar.quitConfirmBody')}</p>
        {textDraftCount > 0 && (
          <p role="note" className={`${styles.optHint} ${styles.optHintWarn}`}>
            {tp('topbar.quitDrafts', textDraftCount)}
          </p>
        )}
      </QDialog>
    </>
  );
}

/** Header row without ribbon tabs, for screens outside the Studio workspace. */
export function BareTopBar() {
  return (
    <header className={styles.topBar} data-testid="top-bar" data-bare="">
      <TopBarStart bare />
      <span className={styles.topSpacer} />
      <TopBarEnd bare />
    </header>
  );
}

/** Header for the empty shell (no book open): brand, the Overview link in the browser, and Settings. */
export function EmptyShellTopBar() {
  const { t, locale } = useI18n();
  const browser = useStudioShallow((s) => (s.runtime?.mode ?? s.detectedRuntimeMode) === 'browser_wasm');
  return (
    <header className={`${styles.topBar} ${styles.emptyShellBar}`} data-testid="top-bar" data-empty-shell="">
      <div className={`${styles.topGroup} ${styles.topGroupStart}`}>
        <span className={styles.emptyBrand}>
          <BrandMark variant="glyph" size={18} className={styles.brandLogo} testId="topbar-brand-mark" />
          <span>{t('app.name')}</span>
        </span>
        {browser && (
          <>
            <span className={styles.topDivider} aria-hidden="true" />
            <QButton
              variant="ghost"
              size="xs"
              className={styles.quietLink}
              href={landingHrefFor(locale)}
              title={t('topbar.overviewTip')}
              testId="welcome-back-to-overview"
            >
              {t('topbar.overview')}
            </QButton>
          </>
        )}
      </div>
      <span className={styles.topSpacer} />
      <TopBarEnd emptyShell />
    </header>
  );
}
