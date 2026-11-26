import { BookMarked, FileDown, FolderOpen, GraduationCap, Palette, Save, Upload } from '@/ui/icons';
import { useRef } from 'react';
import { useI18n } from '@/i18n';
import { useStudio } from '@/state/studioStore';
import { QButton, QToolbar, QToolbarGroup, QToolbarSeparator } from '@/ui';

export function FileTab() {
  const { t } = useI18n();
  const {
    structure,
    importEpub,
    loadArchive,
    exportArchive,
    setBookshelfOpen,
    setAssetsOpen,
    downloadReadingPdf,
    requestTutorial,
    busyLabel,
  } = useStudio();
  const epubRef = useRef<HTMLInputElement | null>(null);
  const archiveRef = useRef<HTMLInputElement | null>(null);
  const hasProject = Boolean(structure);

  return (
    <QToolbar ariaLabel={t('ribbon.tab.file')} testId="ribbon-panel-file">
      <input
        ref={epubRef}
        type="file"
        accept=".epub,application/epub+zip"
        className="q-sr-only"
        data-testid="ribbon-input-epub"
        onChange={(e) => {
          const f = e.target.files?.[0];
          if (f) void importEpub(f);
          e.target.value = '';
        }}
      />
      <input
        ref={archiveRef}
        type="file"
        accept=".quire,application/octet-stream"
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
          testId="ribbon-import-epub"
          onClick={() => epubRef.current?.click()}
        >
          {t('file.importEpub')}
        </QButton>
        <QButton
          variant="ribbon"
          icon={<FolderOpen size={17} />}
          testId="ribbon-open-archive"
          onClick={() => archiveRef.current?.click()}
        >
          {t('file.openArchive')}
        </QButton>
        <QButton
          variant="ribbon"
          icon={<Save size={17} />}
          disabled={!hasProject}
          testId="ribbon-export-archive"
          onClick={exportArchive}
        >
          {t('file.exportArchive')}
        </QButton>
        <QButton
          variant="ribbon"
          icon={<BookMarked size={17} />}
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
          disabled={!hasProject}
          testId="ribbon-export-reading-pdf"
          onClick={downloadReadingPdf}
        >
          {t('file.exportReadingPdf')}
        </QButton>
      </QToolbarGroup>

      <QToolbarSeparator />

      <QToolbarGroup label={t('file.group.assets')}>
        <QButton
          variant="ribbon"
          icon={<Palette size={17} />}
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
          disabled={Boolean(busyLabel)}
          testId="ribbon-tutorial-book"
          onClick={requestTutorial}
        >
          {t('file.tutorialBook')}
        </QButton>
      </QToolbarGroup>
    </QToolbar>
  );
}
