import { BookMarked, FolderOpen, Upload } from '@/ui/icons';
import { useRef, useState } from 'react';
import { useI18n } from '@/i18n';
import { useStudio } from '@/state/studioStore';
import { QButton } from '@/ui';
import styles from '@/components/studio.module.css';

export function WelcomeDropzone() {
  const { t, formatDate } = useI18n();
  const {
    runtime,
    recoveredDraft,
    bookshelf,
    importEpub,
    loadArchive,
    restoreDraft,
    discardDraft,
    openFromBookshelf,
  } = useStudio();
  const [dragging, setDragging] = useState(false);
  const epubInputRef = useRef<HTMLInputElement | null>(null);
  const archiveInputRef = useRef<HTMLInputElement | null>(null);

  const handleFile = (file: File | undefined) => {
    if (!file) return;
    if (file.name.toLowerCase().endsWith('.quire')) {
      void loadArchive(file);
    } else {
      void importEpub(file);
    }
  };

  return (
    <div className={styles.welcomeWrap} data-testid="welcome-dropzone">
      {recoveredDraft && (
        <div className={`${styles.banner} ${styles.bannerWarn}`} data-testid="draft-recovery-banner">
          <span>
            {t('canvas.draftFound', {
              title: recoveredDraft.title,
              date: formatDate(recoveredDraft.savedAtUnix),
            })}
          </span>
          <div style={{ display: 'flex', gap: 6, flexShrink: 0 }}>
            <QButton variant="primary" size="xs" testId="btn-restore-draft" onClick={restoreDraft}>
              {t('canvas.restoreDraft')}
            </QButton>
            <QButton variant="ghost" size="xs" testId="btn-discard-draft" onClick={discardDraft}>
              {t('canvas.discardDraft')}
            </QButton>
          </div>
        </div>
      )}

      <div
        className={`${styles.dropzone} ${dragging ? styles.dropzoneActive : ''}`}
        onDragOver={(e) => {
          e.preventDefault();
          setDragging(true);
        }}
        onDragLeave={() => setDragging(false)}
        onDrop={(e) => {
          e.preventDefault();
          setDragging(false);
          handleFile(e.dataTransfer.files?.[0]);
        }}
      >
        <Upload size={34} strokeWidth={1.5} color="var(--q-accent)" aria-hidden="true" />
        <h1 className={styles.welcomeTitle}>{t('canvas.welcomeTitle')}</h1>
        <p className={styles.welcomeBody}>{t('canvas.welcomeBody')}</p>

        <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap', justifyContent: 'center' }}>
          <QButton
            variant="primary"
            size="md"
            icon={<Upload size={15} />}
            testId="welcome-import-epub"
            ariaLabel="Choose EPUB File"
            onClick={() => epubInputRef.current?.click()}
          >
            {t('file.importEpub')}
          </QButton>
          <QButton
            variant="secondary"
            size="md"
            icon={<FolderOpen size={15} />}
            testId="welcome-open-archive"
            ariaLabel="Open .quire File"
            onClick={() => archiveInputRef.current?.click()}
          >
            {t('file.openArchive')}
          </QButton>
        </div>

        <span style={{ fontSize: 'var(--q-text-xs)', color: 'var(--q-ink-muted)' }}>
          {t('canvas.dropHint')}
        </span>

        <input
          ref={epubInputRef}
          type="file"
          accept=".epub,application/epub+zip"
          className="q-sr-only"
          data-testid="input-import-epub"
          onChange={(e) => {
            handleFile(e.target.files?.[0]);
            e.target.value = '';
          }}
        />
        <input
          ref={archiveInputRef}
          type="file"
          accept=".quire,application/octet-stream"
          className="q-sr-only"
          data-testid="input-open-archive"
          onChange={(e) => {
            handleFile(e.target.files?.[0]);
            e.target.value = '';
          }}
        />
      </div>

      {runtime?.capabilities.bookshelf && bookshelf.length > 0 && (
        <div className={styles.banner} style={{ flexDirection: 'column', alignItems: 'stretch' }}>
          <div style={{ display: 'flex', alignItems: 'center', gap: 6, fontWeight: 600 }}>
            <BookMarked size={15} aria-hidden="true" />
            <span>{t('bookshelf.title')}</span>
          </div>
          <div style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
            {bookshelf.slice(0, 5).map((entry) => (
              <div key={entry.project_id} className={styles.diagRow}>
                <span>
                  <strong>{entry.title}</strong> · {formatDate(entry.saved_at_unix)}
                </span>
                <QButton
                  variant="secondary"
                  size="xs"
                  testId={`welcome-shelf-open-${entry.project_id}`}
                  onClick={() => void openFromBookshelf(entry.project_id)}
                >
                  {t('common.open')}
                </QButton>
              </div>
            ))}
          </div>
        </div>
      )}
    </div>
  );
}
