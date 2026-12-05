import {
  BookMarked,
  FileDown,
  FileText,
  FolderOpen,
  GraduationCap,
  Palette,
  Save,
  Upload,
  X,
} from '@/ui/icons';
import { useRef } from 'react';
import { useI18n } from '@/i18n';
import { useStudioShallow } from '@/state/studioStore';
import { QButton, QToolbar, QToolbarGroup, QToolbarSeparator } from '@/ui';

export function FileTab() {
  const { t, tp } = useI18n();
  const {
    hasProject,
    canTypeset,
    textDraftCount,
    importDroppedFile,
    loadArchive,
    exportArchive,
    setBookshelfOpen,
    setAssetsOpen,
    requestExportPdf,
    requestTutorial,
    requestCloseProject,
    structuralBusy,
  } = useStudioShallow((s) => ({
    hasProject: s.structure !== null,
    canTypeset: s.capabilities.can_typeset,
    textDraftCount: Object.keys(s.textDrafts).length,
    importDroppedFile: s.importDroppedFile,
    loadArchive: s.loadArchive,
    exportArchive: s.exportArchive,
    setBookshelfOpen: s.setBookshelfOpen,
    setAssetsOpen: s.setAssetsOpen,
    requestExportPdf: s.requestExportPdf,
    requestTutorial: s.requestTutorial,
    requestCloseProject: s.requestCloseProject,
    structuralBusy: s.structuralBusy,
  }));
  const epubRef = useRef<HTMLInputElement | null>(null);
  const pdfRef = useRef<HTMLInputElement | null>(null);
  const archiveRef = useRef<HTMLInputElement | null>(null);

  return (
    <QToolbar
      ariaLabel={t('ribbon.tab.file')}
      testId="ribbon-panel-file"
      scrollLeftLabel={t('ribbon.scrollLeft')}
      scrollRightLabel={t('ribbon.scrollRight')}
    >
      <input
        ref={epubRef}
        type="file"
        accept=".epub,application/epub+zip"
        tabIndex={-1}
        aria-label={t('file.importEpub')}
        className="q-sr-only"
        data-testid="ribbon-input-epub"
        onChange={(e) => {
          const f = e.target.files?.[0];
          if (f) void importDroppedFile(f);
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

      <QToolbarGroup label={t('file.group.open')}>
        <QButton
          variant="ribbon"
          icon={<Upload size={17} />}
          title={t('tip.importEpub')}
          testId="ribbon-import-epub"
          onClick={() => epubRef.current?.click()}
        >
          {t('file.importEpub')}
        </QButton>
        <QButton
          variant="ribbon"
          icon={<FileText size={17} />}
          title={t('tip.importPdf')}
          testId="ribbon-import-pdf"
          onClick={() => pdfRef.current?.click()}
        >
          {t('file.importPdf')}
        </QButton>
        <QButton
          variant="ribbon"
          icon={<FolderOpen size={17} />}
          title={t('tip.openArchive')}
          testId="ribbon-open-archive"
          onClick={() => archiveRef.current?.click()}
        >
          {t('file.openArchive')}
        </QButton>
        <QButton
          variant="ribbon"
          icon={<GraduationCap size={17} />}
          title={t('tip.tutorial')}
          disabled={structuralBusy}
          testId="ribbon-tutorial-book"
          onClick={requestTutorial}
        >
          {t('file.tutorialBook')}
        </QButton>
      </QToolbarGroup>

      <QToolbarSeparator />

      <QToolbarGroup label={t('file.group.book')} disabled={!hasProject}>
        <QButton
          variant="ribbon"
          icon={<Save size={17} />}
          title={
            textDraftCount > 0
              ? `${t('tip.exportArchive')} (${tp('edit.unsavedDraftsExcluded', textDraftCount)})`
              : t('tip.exportArchive')
          }
          disabled={!hasProject}
          testId="ribbon-export-archive"
          onClick={exportArchive}
        >
          {t('file.exportArchive')}
        </QButton>
        <QButton
          variant="ribbon"
          icon={<FileDown size={17} />}
          title={!canTypeset && hasProject ? t('tip.readingPdfDisabledPdf') : t('tip.readingPdf')}
          disabled={!hasProject || !canTypeset}
          testId="ribbon-export-reading-pdf"
          onClick={() => requestExportPdf('reading')}
        >
          {t('file.exportReadingPdf')}
        </QButton>
        <QButton
          variant="ribbon"
          icon={<X size={17} />}
          title={t('topbar.closeBookHome')}
          disabled={!hasProject}
          testId="ribbon-close-book"
          onClick={requestCloseProject}
        >
          {t('file.closeBook')}
        </QButton>
      </QToolbarGroup>

      <QToolbarSeparator />

      <QToolbarGroup label={t('file.group.library')}>
        <QButton
          variant="ribbon"
          icon={<BookMarked size={17} />}
          title={t('tip.bookshelf')}
          testId="ribbon-open-bookshelf"
          onClick={() => setBookshelfOpen(true)}
        >
          {t('file.bookshelfOpen')}
        </QButton>
        <QButton
          variant="ribbon"
          icon={<Palette size={17} />}
          title={t('tip.assets')}
          testId="ribbon-manage-assets"
          onClick={() => setAssetsOpen(true)}
        >
          {t('file.manageAssets')}
        </QButton>
      </QToolbarGroup>
    </QToolbar>
  );
}
