import { type ReactNode, useRef } from 'react';
import { CanvasViewSwitch, TopBarEnd, TopBarStart } from '@/components/TopBar';
import styles from '@/components/studio.module.css';
import { type MessageKey, useI18n } from '@/i18n';
import { type RibbonTabId, useStudioShallow } from '@/state/studioStore';
import { ChevronUp, FolderOpen, FolderTree, Pencil, Printer, Type } from '@/ui/icons';
import { QTabs, QTabsList, QTabsPanel, QTabsTab, useMediaQuery } from '@/ui';
import { EditTab } from './EditTab';
import { FileTab } from './FileTab';
import { ImpositionTab } from './ImpositionTab';
import { StructureTab } from './StructureTab';
import { TypesetTab } from './TypesetTab';

const TABS: { id: RibbonTabId; label: MessageKey; icon: ReactNode }[] = [
  { id: 'file', label: 'ribbon.tab.file', icon: <FolderOpen size={15} /> },
  { id: 'structure', label: 'ribbon.tab.structure', icon: <FolderTree size={15} /> },
  { id: 'edit', label: 'ribbon.tab.edit', icon: <Pencil size={15} /> },
  { id: 'typeset', label: 'ribbon.tab.typeset', icon: <Type size={15} /> },
  { id: 'impose', label: 'ribbon.tab.impose', icon: <Printer size={15} /> },
];

/**
 * The single header row (brand, title, ribbon tabs, view switch, settings) above the command
 * panel. Double-clicking a tab or pressing the chevron folds the panel away for reading.
 */
export function Ribbon() {
  const { t } = useI18n();
  const {
    hasStructure,
    capabilities,
    ribbonTab,
    ribbonCollapsed,
    setRibbonTab,
    setRibbonCollapsed,
  } = useStudioShallow((s) => ({
    hasStructure: s.structure !== null,
    capabilities: s.capabilities,
    ribbonTab: s.ribbonTab,
    ribbonCollapsed: s.ribbonCollapsed,
    setRibbonTab: s.setRibbonTab,
    setRibbonCollapsed: s.setRibbonCollapsed,
  }));
  // True when the first click of the current gesture expanded the ribbon, so the double-click
  // that completes the same gesture must not fold it again.
  const gestureExpanded = useRef(false);
  const compactTabs = useMediaQuery('(max-width: 560px)');

  return (
    <QTabs<RibbonTabId>
      value={ribbonTab}
      onChange={setRibbonTab}
      testId="craft-ribbon"
      className={styles.ribbonRoot}
    >
      <header
        className={styles.topBar}
        data-testid="top-bar"
        data-ribbon-collapsed={ribbonCollapsed ? '' : undefined}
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
            return (
              <QTabsTab
                key={tab.id}
                value={tab.id}
                icon={tab.icon}
                ariaLabel={labelText}
                disabled={disabled}
                testId={`ribbon-tab-${tab.id}`}
                title={
                  noBook
                    ? compactTabs
                      ? labelText
                      : undefined
                    : capabilityDisabled
                      ? tab.id === 'impose'
                        ? compactTabs
                          ? labelText
                          : undefined
                        : t('ribbon.pdfOnlyEpub')
                      : compactTabs
                        ? labelText
                        : t('ribbon.toggleHint')
                }
                onClick={(clickCount) => {
                  if (disabled || clickCount > 1) return;
                  gestureExpanded.current = ribbonCollapsed;
                  if (ribbonCollapsed) setRibbonCollapsed(false);
                }}
                onDoubleClick={() => {
                  if (disabled) return;
                  if (gestureExpanded.current) {
                    gestureExpanded.current = false;
                    return;
                  }
                  setRibbonCollapsed(!ribbonCollapsed);
                }}
              >
                {labelText}
              </QTabsTab>
            );
          })}
        </QTabsList>
        <span className={styles.topSpacer} />
        <CanvasViewSwitch />
        <TopBarEnd />
      </header>

      <div className={styles.ribbonPanels} hidden={ribbonCollapsed}>
        <QTabsPanel value="file">
          <FileTab />
        </QTabsPanel>
        <QTabsPanel value="structure">
          <StructureTab />
        </QTabsPanel>
        <QTabsPanel value="edit">
          <EditTab />
        </QTabsPanel>
        <QTabsPanel value="typeset">
          <TypesetTab />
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
    </QTabs>
  );
}
