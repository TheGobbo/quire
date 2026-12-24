import {
  lazy,
  type ReactNode,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
} from 'react';
import { flushSync } from 'react-dom';
import { DEFAULT_FONT_FAMILY } from '@/client/fontSummary';
import { CanvasViewSwitch, TopBarEnd, TopBarStart } from '@/components/TopBar';
import styles from '@/components/studio.module.css';
import { BookFileInput } from '@/features/BookFileInput';
import { TutorialToggle } from '@/features/tutorial/TutorialToggle';
import { type MessageKey, useI18n } from '@/i18n';
import { selectCurrentSheets, suspendedModalsOf } from '@/state/store/helpers';
import { ribbonTabEnabled } from '@/state/store/ribbonTabs';
import { type RibbonTabId, useStudioShallow, useStudioStoreApi } from '@/state/studioStore';
import { ChevronDown, ChevronUp, FileEdit, FolderOpen, Printer, Type } from '@/ui/icons';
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
  modalDialogOpen,
} from '@/ui';
import { DesignTab } from './DesignTab';
import { FileTab } from './FileTab';
import { ManuscriptTab } from './ManuscriptTab';
import { PrintTab } from './PrintTab';
import type { GroupKind } from './StructureDialogs';

const StructureDialogs = lazy(() =>
  import('./StructureDialogs').then((m) => ({ default: m.StructureDialogs })),
);

const BookOptionsDialog = lazy(() =>
  import('@/features/bookOptions/BookOptionsDialog').then((m) => ({
    default: m.BookOptionsDialog,
  })),
);
const PagePaperDialog = lazy(() =>
  import('@/features/pagePaper/PagePaperDialog').then((m) => ({
    default: m.PagePaperDialog,
  })),
);
const ImposeOptionsDialog = lazy(() =>
  import('@/features/imposeOptions/ImposeOptionsDialog').then((m) => ({
    default: m.ImposeOptionsDialog,
  })),
);

const TABS: { id: RibbonTabId; label: MessageKey; icon: ReactNode }[] = [
  { id: 'file', label: 'ribbon.tab.file', icon: <FolderOpen size={15} /> },
  { id: 'manuscript', label: 'ribbon.tab.manuscript', icon: <FileEdit size={15} /> },
  { id: 'design', label: 'ribbon.tab.design', icon: <Type size={15} /> },
  { id: 'print', label: 'ribbon.tab.print', icon: <Printer size={15} /> },
];

/**
 * The single header row (brand, title, ribbon tabs, view switch, settings) above the command
 * panel. On desktop, double-clicking a tab or pressing the chevron folds the panel away for
 * reading. On portrait phones (`usePhoneLayout()`), Variant A tab sheets replace the inline panel:
 * tapping a tab opens its bottom sheet with full-size labelled controls (`DA-10` shared tab JSX).
 */
export function Ribbon() {
  const { t, tp, formatNumber } = useI18n();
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
    sidePanel,
    ribbonSheetOpen,
    diagnostics,
    imposedOutput,
    compileState,
    typographyPending,
    bookOptionsMounted,
    pagePaperMounted,
    imposeOptionsMounted,
    structureDialog,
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
    sidePanel: s.inspectorOpen,
    ribbonSheetOpen: s.ribbonSheetOpen,
    diagnostics: s.diagnostics,
    imposedOutput: selectCurrentSheets(s),
    compileState: s.compileState,
    typographyPending: s.typographyPending,
    bookOptionsMounted:
      s.activeModal?.kind === 'bookOptions' || suspendedModalsOf(s).includes('bookOptions'),
    pagePaperMounted: s.activeModal?.kind === 'pagePaper',
    imposeOptionsMounted: s.activeModal?.kind === 'imposeOptions',
    structureDialog:
      s.activeModal?.kind === 'renameNode' || s.activeModal?.kind === 'groupNodes' ? s.activeModal : null,
    loadedStructureFonts: s.structure?.loaded_font_families,
    loadedAssetFonts: s.localAssets?.loaded_font_families,
    layoutFontFamily: s.volumeSettings?.layout.font_family,
    setRibbonTab: s.setRibbonTab,
    setRibbonCollapsed: s.setRibbonCollapsed,
    setRibbonSheetOpen: s.setRibbonSheetOpen,
  }));

  const closeStructureDialog = () => {
    const s = store.getState();
    if (structureDialog?.kind === 'renameNode') s.setRenameNodeTarget(null);
    else s.setGroupNodesOpen(false);
  };
  const hasStructure = structure !== null;
  // True when the first click of the current gesture expanded the ribbon, so the double-click
  // that completes the same gesture must not fold it again.
  const gestureExpanded = useRef(false);
  // True when `QTabs.onChange` just switched tabs in the current click so `onClick` does not toggle closed.
  const phoneJustSwitched = useRef(false);
  const compactTabs = useMediaQuery('(max-width: 560px)');
  const isPhone = usePhoneLayout();
  // Leave room for the Craft Inspector beside the guide in short landscape windows.
  // A tab click or Find can reveal the ribbon without saving the fold as a preference.
  const shortWindow = useMediaQuery('(max-height: 409px)') && sidePanel;
  const [revealed, setRevealed] = useState(false);
  if (revealed && !shortWindow) setRevealed(false);
  const ribbonCollapsed = foldedByUser || (shortWindow && !revealed);

  useEffect(() => {
    const find = (event: KeyboardEvent) => {
      if (!(event.ctrlKey || event.metaKey) || event.key.toLowerCase() !== 'f' || event.isComposing ||
        event.defaultPrevented || modalDialogOpen(event)) return;
      const s = store.getState();
      if (s.canvasView !== 'edit' || !s.capabilities.can_edit_text || s.activeModal) return;
      event.preventDefault();
      if (isPhone) {
        s.setProofingTool('find');
        return;
      }
      flushSync(() => {
        s.setRibbonTab('manuscript');
        setRevealed(true);
      });
      document.querySelector<HTMLInputElement>('#ribbon-search')?.select();
    };
    window.addEventListener('keydown', find);
    return () => window.removeEventListener('keydown', find);
  }, [store, isPhone]);
  // Shell-mounted file inputs and Manuscript dialogs so closing a phone tab sheet never drops a pick or dialog.
  const bookInputRef = useRef<HTMLInputElement | null>(null);
  const openFile = () => bookInputRef.current?.click();
  const [lastGroupKind, setLastGroupKind] = useState<GroupKind>('volume');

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
    ribbonTab === 'design' && pages !== null && pages > 0 ? (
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
    ) : ribbonTab === 'print' && sheetCount > 0 ? (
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
      case 'manuscript':
        return <ManuscriptTab inSheet />;
      case 'design':
        return <DesignTab fontFamilies={fontFamilies} />;
      case 'print':
        return <PrintTab />;
    }
  };

  return (
    <>
      <BookFileInput ref={bookInputRef} />
      <BookFileInput append testId="ribbon-input-append" />
      {structureDialog && (
        <LazyDialogSlot
          resetKey={structureDialog.kind}
          title={t(structureDialog.kind === 'renameNode' ? 'structure.renameTitle' : 'structure.groupSelected')}
          onClose={closeStructureDialog}
          onError={notifyLoadError}
        >
          <StructureDialogs
            dialog={structureDialog}
            onClose={closeStructureDialog}
            lastGroupKind={lastGroupKind}
            onCommitGroupKind={setLastGroupKind}
          />
        </LazyDialogSlot>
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
      {pagePaperMounted && (
        <LazyDialogSlot
          resetKey={pagePaperMounted}
          title={t('typeset.pagePaper')}
          onClose={() => store.getState().setPagePaperOpen(false)}
          onError={notifyLoadError}
        >
          <PagePaperDialog />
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
              const disabled = !ribbonTabEnabled(tab.id, { structure, capabilities });
              const labelText = t(tab.label);
              const isSelected = ribbonTab === tab.id;
              const folded = !isPhone && ribbonCollapsed && isSelected;
              let hint = compactTabs ? labelText : undefined;
              // An imported PDF keeps File and Print; the other tabs need a manuscript.
              if (disabled && hasStructure) {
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
                    if (shortWindow) setRevealed(true);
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
          <div className={styles.ribbonPanels} hidden={ribbonCollapsed}>
            <QTabsPanel value="file" className={styles.compactCommands}>
              <FileTab onOpen={openFile} />
            </QTabsPanel>
            <QTabsPanel value="manuscript" className={styles.compactCommands}>
              <ManuscriptTab />
            </QTabsPanel>
            <QTabsPanel value="design">
              <DesignTab fontFamilies={fontFamilies} />
            </QTabsPanel>
            <QTabsPanel value="print" className={styles.compactCommands}>
              <PrintTab />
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
