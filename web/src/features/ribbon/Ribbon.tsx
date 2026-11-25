import { useI18n } from '@/i18n';
import { type RibbonTabId, useStudio } from '@/state/studioStore';
import { QTabs, QTabsList, QTabsPanel, QTabsTab } from '@/ui';
import { EditTab } from './EditTab';
import { FileTab } from './FileTab';
import { ImagesTab } from './ImagesTab';
import { ImpositionTab } from './ImpositionTab';
import { StructureTab } from './StructureTab';
import { TypesetTab } from './TypesetTab';

export function Ribbon() {
  const { t } = useI18n();
  const { ribbonTab, setRibbonTab } = useStudio();

  return (
    <nav aria-label="Craft ribbon" data-testid="craft-ribbon">
      <QTabs<RibbonTabId> value={ribbonTab} onChange={setRibbonTab}>
        <QTabsList ariaLabel="Ribbon tabs">
          <QTabsTab value="file" testId="ribbon-tab-file">
            {t('ribbon.tab.file')}
          </QTabsTab>
          <QTabsTab value="structure" testId="ribbon-tab-structure">
            {t('ribbon.tab.structure')}
          </QTabsTab>
          <QTabsTab value="edit" testId="ribbon-tab-edit">
            {t('ribbon.tab.edit')}
          </QTabsTab>
          <QTabsTab value="typeset" testId="ribbon-tab-typeset">
            {t('ribbon.tab.typeset')}
          </QTabsTab>
          <QTabsTab value="images" testId="ribbon-tab-images">
            {t('ribbon.tab.images')}
          </QTabsTab>
          <QTabsTab value="impose" testId="ribbon-tab-impose">
            {t('ribbon.tab.impose')}
          </QTabsTab>
        </QTabsList>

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
        <QTabsPanel value="images">
          <ImagesTab />
        </QTabsPanel>
        <QTabsPanel value="impose">
          <ImpositionTab />
        </QTabsPanel>
      </QTabs>
    </nav>
  );
}
