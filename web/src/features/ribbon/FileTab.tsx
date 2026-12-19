import {
  Assets,
  BookMarked,
  FileDown,
  FolderOpen,
  GraduationCap,
  Palette,
  Replace,
  Save,
  X,
} from '@/ui/icons';
import { useI18n } from '@/i18n';
import { useStudioShallow } from '@/state/studioStore';
import { QButton, QToolbar, QToolbarGroup, QToolbarSeparator } from '@/ui';
import { ribbonCmdProps } from './ribbonLabels';

export function FileTab({ onOpen }: { onOpen: () => void }) {
  const { locale, t } = useI18n();
  const cmdLabel = (label: string) => ribbonCmdProps(label, locale);
  const {
    hasProject,
    canTypeset,
    isLocalBookshelf,
    saveProject,
    savingProject,
    setExportManuscriptOpen,
    setPresetDialogOpen,
    setReplaceSourceOpen,
    setBookshelfOpen,
    setAssetsOpen,
    requestTutorial,
    requestCloseProject,
    structuralBusy,
  } = useStudioShallow((s) => ({
    hasProject: s.structure !== null,
    canTypeset: s.capabilities.can_typeset,
    isLocalBookshelf: s.runtime?.capabilities.bookshelf ?? false,
    saveProject: s.saveProject,
    savingProject: s.savingProject,
    setExportManuscriptOpen: s.setExportManuscriptOpen,
    setPresetDialogOpen: s.setPresetDialogOpen,
    setReplaceSourceOpen: s.setReplaceSourceOpen,
    setBookshelfOpen: s.setBookshelfOpen,
    setAssetsOpen: s.setAssetsOpen,
    requestTutorial: s.requestTutorial,
    requestCloseProject: s.requestCloseProject,
    structuralBusy: s.structuralBusy,
  }));

  return (
    <QToolbar
      ariaLabel={t('ribbon.tab.file')}
      testId="ribbon-panel-file"
      scrollLeftLabel={t('ribbon.scrollLeft')}
      scrollRightLabel={t('ribbon.scrollRight')}
    >
      <QToolbarGroup label={t('file.group.start')}>
        <QButton
          variant="ribbon"
          icon={<FolderOpen />}
          title={t('tip.openFile')}
          disabled={structuralBusy}
          testId="ribbon-open-file"
          onClick={onOpen}
          {...cmdLabel(t('file.openFile'))}
        />
        <QButton
          variant="ribbon"
          icon={<BookMarked />}
          title={t(isLocalBookshelf ? 'tip.bookshelf' : 'tip.browserShelf')}
          testId="ribbon-open-bookshelf"
          onClick={() => setBookshelfOpen(true)}
          {...cmdLabel(t('file.bookshelfOpen'))}
        />
        <QButton
          variant="ribbon"
          icon={<GraduationCap />}
          title={t('tip.tutorial')}
          disabled={structuralBusy}
          testId="ribbon-tutorial-book"
          onClick={requestTutorial}
          {...cmdLabel(t('file.tutorialBook'))}
        />
      </QToolbarGroup>

      <QToolbarSeparator />

      <QToolbarGroup label={t('file.group.saveExport')} disabled={!hasProject}>
        <QButton
          variant="ribbon"
          icon={<Save />}
          title={t(isLocalBookshelf ? 'tip.saveNative' : 'tip.saveBrowser')}
          disabled={!hasProject || structuralBusy || savingProject}
          busy={savingProject}
          testId="ribbon-save"
          onClick={saveProject}
          {...cmdLabel(t('common.save'))}
        />
        {/* An imported PDF opens it too: the .quire file is the one choice left to it. */}
        <QButton
          variant="ribbon"
          icon={<FileDown />}
          title={t('tip.export')}
          disabled={!hasProject}
          testId="ribbon-export"
          onClick={() => setExportManuscriptOpen(true)}
          {...cmdLabel(t('file.export'))}
        />
      </QToolbarGroup>

      <QToolbarSeparator />

      <QToolbarGroup label={t('ribbon.group.book')} disabled={!hasProject}>
        <QButton
          variant="ribbon"
          icon={<Replace />}
          title={
            !canTypeset && hasProject
              ? t('tip.replaceSourceDisabledPdf')
              : t('tip.replaceSource')
          }
          disabled={!hasProject || !canTypeset}
          testId="ribbon-replace-source"
          onClick={() => setReplaceSourceOpen(true)}
          {...cmdLabel(t('file.replaceSource'))}
        />
        <QButton
          variant="ribbon"
          icon={<X />}
          title={t('topbar.closeBookHome')}
          disabled={!hasProject}
          testId="ribbon-close-book"
          onClick={requestCloseProject}
          {...cmdLabel(t('file.closeBook'))}
        />
      </QToolbarGroup>

      <QToolbarSeparator />

      {/* What every book draws on: fonts and ornaments, which open with no book too, and presets. */}
      <QToolbarGroup label={t('file.group.library')}>
        <QButton
          variant="ribbon"
          icon={<Assets />}
          title={t('tip.assets')}
          testId="ribbon-manage-assets"
          onClick={() => setAssetsOpen(true)}
          {...cmdLabel(t('file.manageAssets'))}
        />
        <QButton
          variant="ribbon"
          icon={<Palette />}
          title={t('tip.stylePresets')}
          disabled={!hasProject}
          testId="ribbon-style-presets"
          onClick={() => setPresetDialogOpen(true)}
          {...cmdLabel(t('file.stylePresets'))}
        />
      </QToolbarGroup>
    </QToolbar>
  );
}
