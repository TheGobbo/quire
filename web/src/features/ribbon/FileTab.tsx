import {
  BookMarked,
  Download,
  FileDown,
  FolderOpen,
  Layers,
  Palette,
  Ruler,
  Save,
  Settings,
  Upload,
} from '@/ui/icons';
import { useRef } from 'react';
import { useI18n } from '@/i18n';
import { useStudio } from '@/state/studioStore';
import { QButton, QToolbar, QToolbarGroup, QToolbarSeparator } from '@/ui';

export function FileTab() {
  const { t } = useI18n();
  const {
    runtime,
    structure,
    importEpub,
    loadArchive,
    exportArchive,
    saveToBookshelf,
    setBookshelfOpen,
    setAssetsOpen,
    setSettingsOpen,
    setRoute,
    downloadReadingPdf,
    imposeActiveVolume,
    downloadCalibrationSheet,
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

      <QToolbarGroup label={t('file.group.source')}>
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
      </QToolbarGroup>

      <QToolbarSeparator />

      <QToolbarGroup label={t('file.group.bookshelf')}>
        <QButton
          variant="ribbon"
          icon={<BookMarked size={17} />}
          testId="ribbon-open-bookshelf"
          onClick={() => setBookshelfOpen(true)}
        >
          {t('file.bookshelfOpen')}
        </QButton>
        {runtime?.capabilities.bookshelf && (
          <QButton
            variant="ribbon"
            icon={<Save size={17} />}
            disabled={!hasProject}
            testId="ribbon-save-bookshelf"
            onClick={() => void saveToBookshelf()}
          >
            {t('file.bookshelfSave')}
          </QButton>
        )}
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
        <QButton
          variant="ribbon"
          icon={<Layers size={17} />}
          disabled={!hasProject}
          testId="ribbon-export-imposed-pdf"
          onClick={() => void imposeActiveVolume(true)}
        >
          {t('file.exportImposedPdf')}
        </QButton>
        <QButton
          variant="ribbon"
          icon={<Ruler size={17} />}
          testId="ribbon-export-calibration"
          onClick={downloadCalibrationSheet}
        >
          {t('file.exportCalibration')}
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

      <QToolbarGroup label={t('file.group.studio')}>
        <QButton
          variant="ribbon"
          icon={<Settings size={17} />}
          testId="ribbon-open-settings"
          onClick={() => setSettingsOpen(true)}
        >
          {t('file.settings')}
        </QButton>
        <QButton
          variant="ribbon"
          icon={<Download size={17} />}
          testId="ribbon-open-download"
          onClick={() => setRoute('download')}
        >
          {t('file.downloadNative')}
        </QButton>
      </QToolbarGroup>
    </QToolbar>
  );
}
