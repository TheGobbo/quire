import {
  Assets,
  BookMarked,
  FileDown,
  FolderOpen,
  GraduationCap,
  Package,
  Replace,
  Save,
  SlidersHorizontal,
  X,
} from '@/ui/icons';
import styles from '@/components/studio.module.css';
import { useI18n } from '@/i18n';
import { MANUSCRIPT_ACCEPT } from '@/state/store/helpers';
import { useStudioSelector, useStudioShallow } from '@/state/studioStore';
import { QButton, QToolbar, QToolbarGroup, QToolbarSeparator } from '@/ui';
import { ribbonCmdProps } from './ribbonLabels';

export function AppendManuscriptInput() {
  const { t } = useI18n();
  const appendManuscript = useStudioSelector((s) => s.appendManuscript);
  return (
    <input
      type="file"
      accept={MANUSCRIPT_ACCEPT}
      tabIndex={-1}
      aria-label={t('file.appendManuscript')}
      className="q-sr-only"
      data-testid="ribbon-input-append"
      onChange={(e) => {
        const f = e.target.files?.[0];
        if (f) void appendManuscript(f);
        e.target.value = '';
      }}
    />
  );
}

export function FileTab({ onOpen }: { onOpen: () => void }) {
  const { locale, t, tp } = useI18n();
  const cmdLabel = (label: string) => ribbonCmdProps(label, locale, styles.ribbonBtnWide);
  const {
    hasProject,
    canTypeset,
    isLocalBookshelf,
    textDraftCount,
    exportArchive,
    setExportManuscriptOpen,
    setPresetDialogOpen,
    setReplaceSourceOpen,
    setBookshelfOpen,
    setAssetsOpen,
    requestExportPdf,
    requestTutorial,
    requestCloseProject,
    structuralBusy,
  } = useStudioShallow((s) => ({
    hasProject: s.structure !== null,
    canTypeset: s.capabilities.can_typeset,
    isLocalBookshelf: s.runtime?.capabilities.bookshelf ?? false,
    textDraftCount: Object.keys(s.textDrafts).length,
    exportArchive: s.exportArchive,
    setExportManuscriptOpen: s.setExportManuscriptOpen,
    setPresetDialogOpen: s.setPresetDialogOpen,
    setReplaceSourceOpen: s.setReplaceSourceOpen,
    setBookshelfOpen: s.setBookshelfOpen,
    setAssetsOpen: s.setAssetsOpen,
    requestExportPdf: s.requestExportPdf,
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
          testId="ribbon-open-file"
          onClick={onOpen}
          {...cmdLabel(t('file.openFile'))}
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

      <QToolbarGroup label={t('file.group.book')} disabled={!hasProject}>
        <QButton
          variant="ribbon"
          icon={<Save />}
          title={
            textDraftCount > 0
              ? `${t('tip.exportArchive')} (${tp('edit.unsavedDraftsExcluded', textDraftCount)})`
              : t('tip.exportArchive')
          }
          disabled={!hasProject}
          testId="ribbon-export-archive"
          onClick={exportArchive}
          {...cmdLabel(t('file.exportArchive'))}
        />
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
          icon={<SlidersHorizontal />}
          title={t('tip.stylePresets')}
          disabled={!hasProject}
          testId="ribbon-style-presets"
          onClick={() => setPresetDialogOpen(true)}
          {...cmdLabel(t('file.stylePresets'))}
        />
        <QButton
          variant="ribbon"
          icon={<FileDown />}
          title={!canTypeset && hasProject ? t('tip.readingPdfDisabledPdf') : t('tip.readingPdf')}
          disabled={!hasProject || !canTypeset}
          testId="ribbon-export-reading-pdf"
          onClick={() => void requestExportPdf('reading')}
          {...cmdLabel(t('file.exportReadingPdf'))}
        />
        <QButton
          variant="ribbon"
          icon={<Package />}
          title={
            !canTypeset && hasProject
              ? t('tip.exportManuscriptDisabledPdf')
              : t('tip.exportManuscript')
          }
          disabled={!hasProject || !canTypeset}
          testId="ribbon-export-manuscript"
          onClick={() => setExportManuscriptOpen(true)}
          {...cmdLabel(t('file.exportManuscript'))}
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

      <QToolbarGroup label={t('file.group.library')}>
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
          icon={<Assets />}
          title={t('tip.assets')}
          testId="ribbon-manage-assets"
          onClick={() => setAssetsOpen(true)}
          {...cmdLabel(t('file.manageAssets'))}
        />
      </QToolbarGroup>
    </QToolbar>
  );
}
