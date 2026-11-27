import { BookMarked, Download, FileDown, FileText, FolderOpen, GraduationCap, Palette, Save, Upload } from '@/ui/icons';
import { useRef } from 'react';
import { useI18n } from '@/i18n';
import { useStudio } from '@/state/studioStore';
import { QButton, QToolbar, QToolbarGroup, QToolbarSeparator } from '@/ui';

export function FileTab() {
  const { t } = useI18n();
  const {
    runtime,
    structure,
    isPdfProject,
    importDroppedFile,
    loadArchive,
    exportArchive,
    setBookshelfOpen,
    setAssetsOpen,
    setRoute,
    requestExportPdf,
    requestTutorial,
    busyLabel,
  } = useStudio();
  const epubRef = useRef<HTMLInputElement | null>(null);
  const pdfRef = useRef<HTMLInputElement | null>(null);
  const archiveRef = useRef<HTMLInputElement | null>(null);
  const hasProject = Boolean(structure);

  return (
    <QToolbar ariaLabel={t('ribbon.tab.file')} testId="ribbon-panel-file">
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

      <QToolbarGroup label={t('file.group.project')}>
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
          icon={<Save size={17} />}
          title={t('tip.exportArchive')}
          disabled={!hasProject}
          testId="ribbon-export-archive"
          onClick={exportArchive}
        >
          {t('file.exportArchive')}
        </QButton>
        <QButton
          variant="ribbon"
          icon={<BookMarked size={17} />}
          title={t('tip.bookshelf')}
          testId="ribbon-open-bookshelf"
          onClick={() => setBookshelfOpen(true)}
        >
          {t('file.bookshelfOpen')}
        </QButton>
      </QToolbarGroup>

      <QToolbarSeparator />

      <QToolbarGroup label={t('file.group.export')}>
        <QButton
          variant="ribbon"
          icon={<FileDown size={17} />}
          title={isPdfProject ? t('tip.readingPdfDisabledPdf') : t('tip.readingPdf')}
          disabled={!hasProject || isPdfProject}
          testId="ribbon-export-reading-pdf"
          onClick={() => requestExportPdf('reading')}
        >
          {t('file.exportReadingPdf')}
        </QButton>
      </QToolbarGroup>

      <QToolbarSeparator />

      <QToolbarGroup label={t('file.group.assets')}>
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

      <QToolbarSeparator />

      <QToolbarGroup label={t('file.group.help')}>
        <QButton
          variant="ribbon"
          icon={<GraduationCap size={17} />}
          title={t('tip.tutorial')}
          disabled={Boolean(busyLabel)}
          testId="ribbon-tutorial-book"
          onClick={requestTutorial}
        >
          {t('file.tutorialBook')}
        </QButton>
        {runtime?.mode !== 'local_native' && (
          <QButton
            variant="ribbon"
            icon={<Download size={17} />}
            title={t('tip.downloadNative')}
            testId="ribbon-download-native"
            onClick={() => setRoute('download')}
          >
            {t('file.downloadNative')}
          </QButton>
        )}
      </QToolbarGroup>
    </QToolbar>
  );
}
