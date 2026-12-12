import {
  Assets,
  BookMarked,
  FileDown,
  FileText,
  FolderOpen,
  GraduationCap,
  Package,
  Replace,
  Save,
  SlidersHorizontal,
  Upload,
  X,
} from '@/ui/icons';
import { type RefObject } from 'react';
import styles from '@/components/studio.module.css';
import { useI18n } from '@/i18n';
import { MANUSCRIPT_ACCEPT } from '@/state/store/helpers';
import { useStudioShallow } from '@/state/studioStore';
import { QButton, QToolbar, QToolbarGroup, QToolbarSeparator } from '@/ui';
import { ribbonCmdProps } from './ribbonLabels';

export interface FileImportRefs {
  epub: RefObject<HTMLInputElement | null>;
  pdf: RefObject<HTMLInputElement | null>;
  archive: RefObject<HTMLInputElement | null>;
}

/**
 * Hidden file pickers mounted in the shell (`phone/spec.md` §2.19) so closing a phone tab sheet
 * while the OS file dialog is open never unmounts the input or drops the pick.
 */
export function FileImportInputs({
  epubRef,
  pdfRef,
  archiveRef,
}: {
  epubRef: RefObject<HTMLInputElement | null>;
  pdfRef: RefObject<HTMLInputElement | null>;
  archiveRef: RefObject<HTMLInputElement | null>;
}) {
  const { t } = useI18n();
  const { importDroppedFile, importDroppedFiles, appendManuscript, loadArchive } = useStudioShallow(
    (s) => ({
      importDroppedFile: s.importDroppedFile,
      importDroppedFiles: s.importDroppedFiles,
      appendManuscript: s.appendManuscript,
      loadArchive: s.loadArchive,
    }),
  );

  return (
    <>
      <input
        ref={epubRef}
        type="file"
        accept={MANUSCRIPT_ACCEPT}
        multiple
        tabIndex={-1}
        aria-label={t('file.importEpub')}
        className="q-sr-only"
        data-testid="ribbon-input-epub"
        onChange={(e) => {
          if (e.target.files && e.target.files.length > 0) {
            void importDroppedFiles(e.target.files);
          }
          e.target.value = '';
        }}
      />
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
      <input
        ref={pdfRef}
        type="file"
        accept=".pdf,application/pdf"
        tabIndex={-1}
        aria-label={t('file.importPdf')}
        className="q-sr-only"
        data-testid="ribbon-input-pdf"
        onChange={(e) => {
          const f = e.target.files?.[0];
          if (f) void importDroppedFile(f);
          e.target.value = '';
        }}
      />
      <input
        ref={archiveRef}
        type="file"
        accept=".quire,application/octet-stream"
        tabIndex={-1}
        aria-label={t('file.openArchive')}
        className="q-sr-only"
        data-testid="ribbon-input-archive"
        onChange={(e) => {
          const f = e.target.files?.[0];
          if (f) void loadArchive(f);
          e.target.value = '';
        }}
      />
    </>
  );
}

export function FileTab({ importRefs }: { importRefs: FileImportRefs }) {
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
      <QToolbarGroup label={t('file.group.open')}>
        <QButton
          variant="ribbon"
          icon={<Upload />}
          title={t('tip.importEpub')}
          testId="ribbon-import-epub"
          onClick={() => importRefs.epub.current?.click()}
          {...cmdLabel(t('file.importEpub'))}
        />
        <QButton
          variant="ribbon"
          icon={<FileText />}
          title={t('tip.importPdf')}
          testId="ribbon-import-pdf"
          onClick={() => importRefs.pdf.current?.click()}
          {...cmdLabel(t('file.importPdf'))}
        />
        <QButton
          variant="ribbon"
          icon={<FolderOpen />}
          title={t('tip.openArchive')}
          testId="ribbon-open-archive"
          onClick={() => importRefs.archive.current?.click()}
          {...cmdLabel(t('file.openArchive'))}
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
