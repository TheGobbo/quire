import { BookMarked, FolderOpen, GraduationCap, Upload } from '@/ui/icons';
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
    requestTutorial,
    busyLabel,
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

      <div className={styles.welcomeGrid}>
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
          <span className={styles.dropzoneIcon} aria-hidden="true">
            <Upload size={30} strokeWidth={1.75} />
          </span>
          <h1 className={styles.welcomeTitle}>{t('canvas.welcomeTitle')}</h1>
          <p className={styles.welcomeBody}>{t('canvas.welcomeBody')}</p>

          <div className={styles.welcomeActions}>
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

        <section className={styles.tutorialCard} data-testid="welcome-tutorial-card">
          <div className={styles.tutorialHeader}>
            <div className={styles.tutorialCover} aria-hidden="true">
              <span className={styles.tutorialCoverTitle}>{t('canvas.tutorialBookTitle')}</span>
              <MouseMark />
            </div>
            <div>
              <h2 className={styles.tutorialTitle}>{t('canvas.tutorialTitle')}</h2>
              <p className={styles.welcomeBody} style={{ marginBlockStart: 8 }}>
                {t('canvas.tutorialBody')}
              </p>
            </div>
          </div>
          <ol className={styles.tutorialSteps}>
            {(
              [
                'tour.step1.title',
                'tour.step2.title',
                'tour.step3.title',
                'tour.step4.title',
                'tour.step5.title',
                'tour.step6.title',
              ] as const
            ).map((key) => (
              <li key={key}>{t(key)}</li>
            ))}
          </ol>
          <QButton
            variant="secondary"
            size="md"
            icon={<GraduationCap />}
            disabled={Boolean(busyLabel)}
            testId="welcome-tutorial-book"
            className={styles.tutorialCta}
            onClick={requestTutorial}
          >
            {t('canvas.tutorialCta')}
          </QButton>
        </section>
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

/** Small decorative mouse for the tutorial book cover. */
function MouseMark() {
  return (
    <svg className={styles.tutorialCoverMouse} viewBox="0 0 44 34" aria-hidden="true">
      <path d="M6 26c-4 0-5 4-2 5" fill="none" stroke="#f6e7c8" strokeWidth="1.6" strokeLinecap="round" />
      <ellipse cx="20" cy="24" rx="13" ry="8" fill="#f6e7c8" />
      <circle cx="33" cy="18" r="7" fill="#f6e7c8" />
      <circle cx="31" cy="11" r="4" fill="#f6e7c8" />
      <circle cx="31" cy="11" r="2.2" fill="#e8a7a0" />
      <circle cx="36" cy="17" r="1.1" fill="#6e2419" />
      <circle cx="40" cy="20" r="1.2" fill="#e8a7a0" />
    </svg>
  );
}
