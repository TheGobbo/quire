import {
  lazy,
  type ReactNode,
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from 'react';
import { DEFAULT_FONT_FAMILY } from '@/client/fontSummary';
import { CanvasViewSwitch, TopBarEnd, TopBarStart } from '@/components/TopBar';
import styles from '@/components/studio.module.css';
import { BookFileInput } from '@/features/BookFileInput';
import { TutorialToggle } from '@/features/tutorial/TutorialToggle';
import { type MessageKey, useI18n } from '@/i18n';
import { selectCurrentSheets, suspendedModalOf } from '@/state/store/helpers';
import { type RibbonTabId, useStudioShallow, useStudioStoreApi } from '@/state/studioStore';
import { ChevronDown, ChevronUp, FolderOpen, FolderTree, Pencil, Printer, Type } from '@/ui/icons';
import {
  flushFocusedNumberInput,
  LazyDialogSlot,
  QPendingSpinner,
  QSheet,
  QTabs,
  QTabsList,
  QTabsPanel,
  QTabsTab,
  QToolbarVariantProvider,
  useMediaQuery,
  usePhoneLayout,
} from '@/ui';
import { EditTab } from './EditTab';
import { FileTab } from './FileTab';
import { ImpositionTab } from './ImpositionTab';
import {
  type GroupKind,
  type StructureDialogActions,
  StructureDialogs,
  StructureTab,
} from './StructureTab';
import { TypesetTab } from './TypesetTab';

const BookOptionsDialog = lazy(() =>
  import('@/features/bookOptions/BookOptionsDialog').then((m) => ({
    default: m.BookOptionsDialog,
  })),
);
const ImposeOptionsDialog = lazy(() =>
  import('@/features/imposeOptions/ImposeOptionsDialog').then((m) => ({
    default: m.ImposeOptionsDialog,
  })),
);

const TABS: { id: RibbonTabId; label: MessageKey; icon: ReactNode }[] = [
  { id: 'file', label: 'ribbon.tab.file', icon: <FolderOpen size={15} /> },
  { id: 'structure', label: 'ribbon.tab.structure', icon: <FolderTree size={15} /> },
  { id: 'edit', label: 'ribbon.tab.edit', icon: <Pencil size={15} /> },
  { id: 'typeset', label: 'ribbon.tab.typeset', icon: <Type size={15} /> },
  { id: 'impose', label: 'ribbon.tab.impose', icon: <Printer size={15} /> },
];

/**
 * The single header row (brand, title, ribbon tabs, view switch, settings) above the command
 * panel. On desktop, double-clicking a tab or pressing the chevron folds the panel away for
 * reading. On portrait phones (`usePhoneLayout()`), Variant A tab sheets replace the inline panel:
 * tapping a tab opens its bottom sheet with full-size labelled controls (`DA-10` shared tab JSX).
 */
export function Ribbon() {
  const { locale, t, tp, formatNumber } = useI18n();
  const store = useStudioStoreApi();
  const notifyLoadError = useCallback(() => {
    store.getState().pushToast('danger', t('errorBoundary.title'), {
      label: t('errorBoundary.reload'),
      onClick: () => window.location.reload(),
    });
  }, [store, t]);
  const {
    structure,
    isPdfProject,
    activeVolumeId,
    capabilities,
    ribbonTab,
    ribbonCollapsed: foldedByUser,
    editing,
    ribbonSheetOpen,
    diagnostics,
    imposedOutput,
    compileState,
    typographyPending,
    bookOptionsMounted,
    imposeOptionsMounted,
    loadedStructureFonts,
    loadedAssetFonts,
    layoutFontFamily,
    setRibbonTab,
    setRibbonCollapsed,
    setRibbonSheetOpen,
  } = useStudioShallow((s) => ({
    structure: s.structure,
    isPdfProject: s.isPdfProject,
    activeVolumeId: s.activeVolumeId,
    capabilities: s.capabilities,
    ribbonTab: s.ribbonTab,
    ribbonCollapsed: s.ribbonCollapsed,
    editing: s.canvasView === 'edit' && (s.editFindBarOpen || s.rightToolPanel !== null),
    ribbonSheetOpen: s.ribbonSheetOpen,
    diagnostics: s.diagnostics,
    imposedOutput: selectCurrentSheets(s),
    compileState: s.compileState,
    typographyPending: s.typographyPending,
    bookOptionsMounted:
      s.activeModal?.kind === 'bookOptions' || suspendedModalOf(s) === 'bookOptions',
    imposeOptionsMounted:
      s.activeModal?.kind === 'imposeOptions' || suspendedModalOf(s) === 'imposeOptions',
    loadedStructureFonts: s.structure?.loaded_font_families,
    loadedAssetFonts: s.localAssets?.loaded_font_families,
    layoutFontFamily: s.volumeSettings?.layout.font_family,
    setRibbonTab: s.setRibbonTab,
    setRibbonCollapsed: s.setRibbonCollapsed,
    setRibbonSheetOpen: s.setRibbonSheetOpen,
  }));

  const hasStructure = structure !== null;
  // True when the first click of the current gesture expanded the ribbon, so the double-click
  // that completes the same gesture must not fold it again.
  const gestureExpanded = useRef(false);
  // True when `QTabs.onChange` just switched tabs in the current click so `onClick` does not toggle closed.
  const phoneJustSwitched = useRef(false);
  const compactTabs = useMediaQuery('(max-width: 560px)');
  const isPhone = usePhoneLayout();
  // Leave room for both search rows and the manuscript in short landscape windows.
  // A tab click can reveal the ribbon without saving this temporary fold as a preference.
  const shortEditor = useMediaQuery('(max-height: 409px)') && editing;
  const [revealed, setRevealed] = useState(false);
  if (revealed && !shortEditor) setRevealed(false);
  const ribbonCollapsed = foldedByUser || (shortEditor && !revealed);
  const ribbonPanelsRef = useRef<HTMLDivElement | null>(null);

  // Shell-mounted file inputs and Structure dialogs so closing a phone tab sheet never drops a pick or dialog.
  const bookInputRef = useRef<HTMLInputElement | null>(null);
  const openFile = () => bookInputRef.current?.click();
  const [groupOpen, setGroupOpen] = useState(false);
  const [renameOpen, setRenameOpen] = useState(false);
  const [lastGroupKind, setLastGroupKind] = useState<GroupKind>('volume');
  const structureDialogActions = useMemo<StructureDialogActions>(
    () => ({
      openGroup: () => setGroupOpen(true),
      openRename: () => setRenameOpen(true),
    }),
    [],
  );

  const fontFamilies = useMemo(
    () =>
      Array.from(
        new Set([
          ...(loadedStructureFonts ?? []),
          ...(loadedAssetFonts ?? []),
          layoutFontFamily ?? DEFAULT_FONT_FAMILY,
        ]),
      ).sort(),
    [loadedStructureFonts, loadedAssetFonts, layoutFontFamily],
  );

  // Leaving phone layout closes any open ephemeral phone tab sheet cleanly.
  useEffect(() => {
    if (!isPhone && ribbonSheetOpen) {
      setRibbonSheetOpen(false);
    }
  }, [isPhone, ribbonSheetOpen, setRibbonSheetOpen]);

  const typesetCompiling = ribbonTab === 'typeset' && compileState === 'compiling';

  // Dynamic font-metrics guard: if any desktop ribbon command label still overflows two lines or
  // its 82px box after static formatting, widen that command to --q-ribbon-btn-w-wide.
  useLayoutEffect(() => {
    if (isPhone || ribbonCollapsed) return;
    const panels = ribbonPanelsRef.current;
    if (!panels) return;

    const fitRibbonLabels = () => {
      const buttons = panels.querySelectorAll<HTMLElement>('[data-q-slot="button"]');
      const candidates: Array<{ button: HTMLElement; label: HTMLElement }> = [];
      // Pass 1 (pure DOM writes): clear dynamic width overrides before measuring.
      for (const button of buttons) {
        const label = button.querySelector<HTMLElement>('[data-q-slot="ribbon-label"]');
        if (!label) continue;
        if (button.hasAttribute('data-ribbon-wide')) {
          button.removeAttribute('data-ribbon-wide');
        }
        candidates.push({ button, label });
      }
      // Pass 2 (pure DOM reads): measure all candidates in one layout pass.
      const needsWide: HTMLElement[] = [];
      for (const { button, label } of candidates) {
        if (!label.getClientRects().length) continue;
        const style = getComputedStyle(label);
        if (style.whiteSpace === 'nowrap') continue;
        const lineHeight = parseFloat(style.lineHeight);
        if (
          (Number.isFinite(lineHeight) &&
            lineHeight > 0 &&
            label.scrollHeight > 2 * lineHeight + 1) ||
          label.scrollWidth > label.clientWidth + 1
        ) {
          needsWide.push(button);
        }
      }
      // Pass 3 (pure DOM writes): apply wide overrides without interleaving layout reads.
      for (const button of needsWide) {
        button.setAttribute('data-ribbon-wide', '');
      }
    };

    fitRibbonLabels();
    let cancelled = false;
    const fonts = document.fonts;
    if (fonts && typeof fonts.ready?.then === 'function') {
      void fonts.ready.then(() => {
        if (!cancelled) fitRibbonLabels();
      });
    }
    return () => {
      cancelled = true;
    };
  }, [isPhone, ribbonCollapsed, ribbonTab, locale, hasStructure, typesetCompiling]);

  const activeEstimate = structure?.volumes.find((v) => v.volume_id === activeVolumeId);
  const pages =
    diagnostics?.total_pages ??
    structure?.pdf_source?.page_count ??
    activeEstimate?.estimated_pages ??
    null;
  const plan =
    diagnostics?.signature_plan ??
    imposedOutput?.plan ??
    activeEstimate?.estimated_signature_plan ??
    null;
  const sheetCount = plan?.total_sheets ?? 0;
  const isEstimated = !isPdfProject && !diagnostics;
  const typesetPending = typographyPending || compileState === 'compiling';
  const imposePending = compileState === 'imposing';

  const activeTabMeta = TABS.find((tab) => tab.id === ribbonTab) ?? TABS[0];

  const phoneSheetReadout =
    ribbonTab === 'typeset' && pages !== null && pages > 0 ? (
      <span
        className={styles.ribbonSheetReadout}
        aria-busy={typesetPending || undefined}
        data-testid="phone-ribbon-readout"
      >
        <span className={styles.ribbonSheetSpinnerSlot} aria-hidden={!typesetPending}>
          <QPendingSpinner pending={typesetPending} variant="compact" label={t('common.loading')} />
        </span>
        <span>
          {t(isEstimated ? 'status.pagesEst' : 'status.pages', {
            pages: formatNumber(pages, 0),
          })}
        </span>
      </span>
    ) : ribbonTab === 'impose' && sheetCount > 0 ? (
      <span
        className={styles.ribbonSheetReadout}
        aria-busy={imposePending || undefined}
        data-testid="phone-ribbon-readout"
      >
        <span className={styles.ribbonSheetSpinnerSlot} aria-hidden={!imposePending}>
          <QPendingSpinner pending={imposePending} variant="compact" label={t('common.loading')} />
        </span>
        <span>{tp('status.sheets', sheetCount)}</span>
      </span>
    ) : null;

  const renderActiveSheetTab = () => {
    switch (ribbonTab) {
      case 'file':
        return <FileTab onOpen={openFile} />;
      case 'structure':
        return <StructureTab dialogController={structureDialogActions} />;
      case 'edit':
        return <EditTab />;
      case 'typeset':
        return <TypesetTab fontFamilies={fontFamilies} />;
      case 'impose':
        return <ImpositionTab />;
    }
  };

  return (
    <>
      <BookFileInput ref={bookInputRef} />
      <BookFileInput append testId="ribbon-input-append" />
      {(groupOpen || renameOpen) && (
        <StructureDialogs
          groupOpen={groupOpen}
          renameOpen={renameOpen}
          onGroupOpenChange={setGroupOpen}
          onRenameOpenChange={setRenameOpen}
          lastGroupKind={lastGroupKind}
          onCommitGroupKind={setLastGroupKind}
        />
      )}
      {bookOptionsMounted && (
        <LazyDialogSlot
          resetKey={bookOptionsMounted}
          title={t('typeset.bookOptionsTitle')}
          onClose={() => store.getState().setBookOptionsOpen(false)}
          onError={notifyLoadError}
        >
          <BookOptionsDialog fontFamilies={fontFamilies} />
        </LazyDialogSlot>
      )}
      {imposeOptionsMounted && (
        <LazyDialogSlot
          resetKey={imposeOptionsMounted}
          title={t('impose.optionsTitle')}
          onClose={() => store.getState().setImposeOptionsOpen(false)}
          onError={notifyLoadError}
        >
          <ImposeOptionsDialog />
        </LazyDialogSlot>
      )}

      <QTabs<RibbonTabId>
        value={ribbonTab}
        onChange={(nextTab) => {
          if (isPhone) {
            phoneJustSwitched.current = true;
            setRibbonTab(nextTab);
            setRibbonSheetOpen(true);
            window.requestAnimationFrame(() => {
              phoneJustSwitched.current = false;
            });
            return;
          }
          setRibbonTab(nextTab);
        }}
        testId="craft-ribbon"
        className={styles.ribbonRoot}
      >
        <header
          className={styles.topBar}
          data-testid="top-bar"
          data-ribbon-collapsed={!isPhone && ribbonCollapsed ? '' : undefined}
        >
          <TopBarStart />
          <QTabsList
            compact={compactTabs}
            ariaLabel={t('ribbon.tabsAria')}
            scrollKey={`${compactTabs}:${hasStructure}`}
          >
            {TABS.map((tab) => {
              // Without a book only File has anything to act on.
              const noBook = !hasStructure && tab.id !== 'file';
              const capabilityDisabled =
                hasStructure &&
                ((tab.id === 'structure' && !capabilities.can_edit_structure) ||
                  (tab.id === 'edit' && !capabilities.can_edit_text) ||
                  (tab.id === 'typeset' && !capabilities.can_typeset) ||
                  (tab.id === 'impose' && !capabilities.can_impose));
              const disabled = noBook || capabilityDisabled;
              const labelText = t(tab.label);
              const isSelected = ribbonTab === tab.id;
              const folded = !isPhone && ribbonCollapsed && isSelected;
              let hint = compactTabs ? labelText : undefined;
              if (capabilityDisabled && tab.id !== 'impose') {
                hint = t('ribbon.pdfOnlyEpub');
              } else if (!disabled && !isPhone && (folded || !compactTabs)) {
                hint = ribbonCollapsed ? t('ribbon.expand') : t('ribbon.toggleHint');
              }
              return (
                <QTabsTab
                  key={tab.id}
                  value={tab.id}
                  icon={tab.icon}
                  ariaLabel={labelText}
                  disabled={disabled}
                  ariaExpanded={isPhone ? ribbonSheetOpen && isSelected : isSelected ? !ribbonCollapsed : undefined}
                  ariaControls={
                    isPhone && ribbonSheetOpen && isSelected ? 'phone-ribbon-sheet' : undefined
                  }
                  testId={`ribbon-tab-${tab.id}`}
                  title={hint}
                  onClick={(clickCount) => {
                    if (disabled) return;
                    if (isPhone) {
                      if (phoneJustSwitched.current) {
                        phoneJustSwitched.current = false;
                        return;
                      }
                      if (isSelected) {
                        setRibbonSheetOpen(!ribbonSheetOpen);
                      }
                      return;
                    }
                    if (clickCount > 1) return;
                    gestureExpanded.current = ribbonCollapsed;
                    if (shortEditor) setRevealed(true);
                    if (foldedByUser) setRibbonCollapsed(false);
                  }}
                  onDoubleClick={() => {
                    if (disabled || isPhone) return;
                    if (gestureExpanded.current) {
                      gestureExpanded.current = false;
                      return;
                    }
                    setRibbonCollapsed(!ribbonCollapsed);
                  }}
                >
                  {folded ? (
                    <span className={styles.foldedTabLabel}>
                      {labelText}
                      <ChevronDown size={12} aria-hidden="true" />
                    </span>
                  ) : (
                    labelText
                  )}
                </QTabsTab>
              );
            })}
          </QTabsList>
          <span className={styles.topSpacer} />
          <CanvasViewSwitch />
          <TopBarEnd leading={<TutorialToggle />} />
        </header>

        {!isPhone && (
          <div ref={ribbonPanelsRef} className={styles.ribbonPanels} hidden={ribbonCollapsed}>
            <QTabsPanel value="file">
              <FileTab onOpen={openFile} />
            </QTabsPanel>
            <QTabsPanel value="structure">
              <StructureTab dialogController={structureDialogActions} />
            </QTabsPanel>
            <QTabsPanel value="edit">
              <EditTab />
            </QTabsPanel>
            <QTabsPanel value="typeset">
              <TypesetTab fontFamilies={fontFamilies} />
            </QTabsPanel>
            <QTabsPanel value="impose">
              <ImpositionTab />
            </QTabsPanel>
            <button
              type="button"
              className={styles.ribbonCollapse}
              aria-label={t('ribbon.collapse')}
              data-q-tip={t('ribbon.collapse')}
              data-testid="ribbon-collapse"
              onClick={() => setRibbonCollapsed(true)}
            >
              <ChevronUp size={14} aria-hidden="true" />
            </button>
          </div>
        )}
      </QTabs>

      {isPhone && (
        <QSheet
          open={ribbonSheetOpen}
          onOpenChange={setRibbonSheetOpen}
          size="auto"
          id="phone-ribbon-sheet"
          testId="phone-ribbon-sheet"
          closeTestId="phone-ribbon-close"
          title={t(activeTabMeta.label)}
          icon={activeTabMeta.icon}
          reserveReadout
          readout={phoneSheetReadout}
          bodyScrollable={false}
          closeAriaLabel={t('common.close')}
          returnFocusTo={() =>
            document.querySelector<HTMLElement>(`[data-testid="ribbon-tab-${ribbonTab}"]`)
          }
        >
          <QToolbarVariantProvider
            variant="sheet"
            onSheetAction={() => {
              flushFocusedNumberInput(document.getElementById('phone-ribbon-sheet'));
              setRibbonSheetOpen(false);
            }}
          >
            {renderActiveSheetTab()}
          </QToolbarVariantProvider>
        </QSheet>
      )}
    </>
  );
}
