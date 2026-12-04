import { ArrowLeft, BookMarked, FileText, FolderOpen, GraduationCap, Upload } from '@/ui/icons';
import { useRef, useState } from 'react';
import { landingHrefFor, useI18n } from '@/i18n';
import { TUTORIAL_BOOK_COVER_URL, useStudioShallow } from '@/state/studioStore';
import { TOUR_STEP_TITLES } from '@/features/panels/GuidedTour';
import { QButton } from '@/ui';
import styles from '@/components/studio.module.css';

export function WelcomeDropzone() {
  const { t, formatDate, locale } = useI18n();
  const {
    runtime,
    recoveredDraft,
    bookshelf,
    importDroppedFile,
    loadArchive,
    restoreDraft,
    discardDraft,
    openFromBookshelf,
    setBookshelfOpen,
    requestTutorial,
    busyLabel,
  } = useStudioShallow((s) => ({
    runtime: s.runtime,
    recoveredDraft: s.recoveredDraft,
    bookshelf: s.bookshelf,
    importDroppedFile: s.importDroppedFile,
    loadArchive: s.loadArchive,
    restoreDraft: s.restoreDraft,
    discardDraft: s.discardDraft,
    openFromBookshelf: s.openFromBookshelf,
    setBookshelfOpen: s.setBookshelfOpen,
    requestTutorial: s.requestTutorial,
    busyLabel: s.busyLabel,
  }));
  const [dragging, setDragging] = useState(false);
  const epubInputRef = useRef<HTMLInputElement | null>(null);
  const pdfInputRef = useRef<HTMLInputElement | null>(null);
  const archiveInputRef = useRef<HTMLInputElement | null>(null);

  const handleDropFile = (file: File | undefined) => {
    if (!file) return;
    void importDroppedFile(file);
  };

  return (
    <div className={styles.welcomeWrap} data-testid="welcome-dropzone">
      {/* The browser Studio lives under /studio; the overview page at / explains Quire. */}
      {runtime?.mode === 'browser_wasm' && (
        <a
          href={landingHrefFor(locale)}
          className={styles.textLink}
          style={{
            alignSelf: 'flex-start',
            display: 'inline-flex',
            alignItems: 'center',
            gap: 4,
          }}
          data-testid="welcome-back-to-overview"
        >
          <ArrowLeft size={13} aria-hidden="true" />
          {t('canvas.backToOverview')}
        </a>
      )}
      {recoveredDraft && (
        <div className={`${styles.banner} ${styles.bannerAccent}`} data-testid="draft-recovery-banner">
          <span>
            {t(recoveredDraft.afterOom ? 'canvas.draftFoundAfterOom' : 'canvas.draftFound', {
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
            handleDropFile(e.dataTransfer.files?.[0]);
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
              ariaLabel={t('canvas.chooseEpubAria')}
              onClick={() => epubInputRef.current?.click()}
            >
              {t('file.importEpub')}
            </QButton>
            <QButton
              variant="secondary"
              size="md"
              icon={<FileText size={15} />}
              testId="welcome-import-pdf"
              ariaLabel={t('canvas.choosePdfAria')}
              onClick={() => pdfInputRef.current?.click()}
            >
              {t('file.importPdf')}
            </QButton>
            <QButton
              variant="secondary"
              size="md"
              icon={<FolderOpen size={15} />}
              testId="welcome-open-archive"
              ariaLabel={t('canvas.openArchiveAria')}
              onClick={() => archiveInputRef.current?.click()}
            >
              {t('file.openArchive')}
            </QButton>
          </div>


          <input
            ref={epubInputRef}
            type="file"
            accept=".epub,application/epub+zip"
            tabIndex={-1}
            aria-label={t('file.importEpub')}
            className="q-sr-only"
            data-testid="input-import-epub"
            onChange={(e) => {
              handleDropFile(e.target.files?.[0]);
              e.target.value = '';
            }}
          />
          <input
            ref={pdfInputRef}
            type="file"
            accept=".pdf,application/pdf"
            tabIndex={-1}
            aria-label={t('file.importPdf')}
            className="q-sr-only"
            data-testid="input-import-pdf"
            onChange={(e) => {
              handleDropFile(e.target.files?.[0]);
              e.target.value = '';
            }}
          />
          <input
            ref={archiveInputRef}
            type="file"
            accept=".quire,application/octet-stream"
            tabIndex={-1}
            aria-label={t('file.openArchive')}
            className="q-sr-only"
            data-testid="input-open-archive"
            onChange={(e) => {
              const f = e.target.files?.[0];
              if (f) void loadArchive(f);
              e.target.value = '';
            }}
          />
        </div>

        <section className={styles.tutorialCard} data-testid="welcome-tutorial-card">
          <div className={styles.tutorialHeader}>
            <img
              src={TUTORIAL_BOOK_COVER_URL}
              alt={t('canvas.tutorialBookTitle')}
              className={styles.tutorialCoverImg}
            />
            <div>
              <h2 className={styles.tutorialTitle}>{t('canvas.tutorialTitle')}</h2>
              <p className={styles.welcomeBody} style={{ marginBlockStart: 6 }}>
                {t('canvas.tutorialBody', { count: TOUR_STEP_TITLES.length })}
              </p>
            </div>
          </div>
          <ol className={styles.tutorialSteps}>
            {TOUR_STEP_TITLES.map((key) => (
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
          <div
            style={{
              display: 'flex',
              alignItems: 'center',
              justifyContent: 'space-between',
              gap: 8,
            }}
          >
            <div style={{ display: 'flex', alignItems: 'center', gap: 6, fontWeight: 600 }}>
              <BookMarked size={15} aria-hidden="true" />
              <span>{t('bookshelf.title')}</span>
            </div>
            <QButton
              variant="ghost"
              size="xs"
              testId="welcome-shelf-manage"
              onClick={() => setBookshelfOpen(true)}
            >
              {t('bookshelf.manage')}
            </QButton>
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
