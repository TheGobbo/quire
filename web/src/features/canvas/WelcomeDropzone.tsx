import {
  ArrowLeft,
  BookMarked,
  BookOpen,
  ChevronDown,
  ChevronUp,
  FileText,
  FolderOpen,
  GraduationCap,
  Upload,
} from '@/ui/icons';
import { useId, useRef, useState } from 'react';
import { landingHrefFor, useI18n } from '@/i18n';
import { MANUSCRIPT_ACCEPT } from '@/state/store/helpers';
import { TUTORIAL_BOOK_COVER_URL, useStudioShallow } from '@/state/studioStore';
import { TOUR_STEP_TITLES } from '@/features/panels/GuidedTour';
import { QButton } from '@/ui';
import styles from '@/components/studio.module.css';

export function WelcomeDropzone() {
  const { t, formatDate, locale } = useI18n();
  const {
    runtime,
    recoveredDraft,
    recoveredDrafts,
    bookshelf,
    importDroppedFile,
    importDroppedFiles,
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
    recoveredDrafts: s.recoveredDrafts,
    bookshelf: s.bookshelf,
    importDroppedFile: s.importDroppedFile,
    importDroppedFiles: s.importDroppedFiles,
    loadArchive: s.loadArchive,
    restoreDraft: s.restoreDraft,
    discardDraft: s.discardDraft,
    openFromBookshelf: s.openFromBookshelf,
    setBookshelfOpen: s.setBookshelfOpen,
    requestTutorial: s.requestTutorial,
    busyLabel: s.busyLabel,
  }));
  const draftsToShow =
    recoveredDrafts.length > 0 ? recoveredDrafts : recoveredDraft ? [recoveredDraft] : [];
  const [dragging, setDragging] = useState(false);
  const [formatGuideOpen, setFormatGuideOpen] = useState(false);
  const formatGuideId = useId();
  const epubInputRef = useRef<HTMLInputElement | null>(null);
  const pdfInputRef = useRef<HTMLInputElement | null>(null);
  const archiveInputRef = useRef<HTMLInputElement | null>(null);

  const handleDropFile = (file: File | undefined) => {
    if (!file) return;
    void importDroppedFile(file);
  };

  const handleDropFiles = (files: FileList | null) => {
    if (!files || files.length === 0) return;
    void importDroppedFiles(files);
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
      {draftsToShow.map((draft, idx) => (
        <div
          key={draft.id}
          className={`${styles.banner} ${styles.bannerAccent}`}
          data-testid={idx === 0 ? 'draft-recovery-banner' : `draft-recovery-banner-${idx}`}
        >
          <span>
            {t(draft.afterOom ? 'canvas.draftFoundAfterOom' : 'canvas.draftFound', {
              title: draft.title,
              date: formatDate(draft.savedAtUnix),
            })}
          </span>
          <div style={{ display: 'flex', gap: 6, flexShrink: 0 }}>
            <QButton
              variant="primary"
              size="xs"
              testId={idx === 0 ? 'btn-restore-draft' : `btn-restore-draft-${idx}`}
              onClick={() => void restoreDraft(draft.id)}
            >
              {t('canvas.restoreDraft')}
            </QButton>
            <QButton
              variant="ghost"
              size="xs"
              testId={idx === 0 ? 'btn-discard-draft' : `btn-discard-draft-${idx}`}
              onClick={() => void discardDraft(draft.id)}
            >
              {t('canvas.discardDraft')}
            </QButton>
          </div>
        </div>
      ))}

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
            handleDropFiles(e.dataTransfer.files);
          }}
        >
          <header className={styles.welcomeHeader}>
            <h1 className={styles.welcomeTitle}>{t('canvas.welcomeTitle')}</h1>
            <p className={styles.welcomeBody}>{t('canvas.welcomeBody')}</p>
          </header>

          <div className={styles.welcomeDoors}>
            <section className={styles.welcomeDoorCard} data-testid="welcome-door-manuscript">
              <div className={styles.welcomeDoorMain}>
                <div className={styles.welcomeDoorHead}>
                  <span className={styles.welcomeDoorIcon} aria-hidden="true">
                    <BookOpen size={17} strokeWidth={1.8} />
                  </span>
                  <h2 className={styles.welcomeDoorTitle}>{t('canvas.doorManuscriptTitle')}</h2>
                </div>
                <p className={styles.welcomeDoorBody}>{t('canvas.doorManuscriptBody')}</p>
              </div>
              <QButton
                variant="primary"
                size="md"
                icon={<Upload size={15} />}
                testId="welcome-import-manuscript"
                ariaLabel={t('canvas.chooseEpubAria')}
                className={styles.welcomeDoorCta}
                onClick={() => epubInputRef.current?.click()}
              >
                {t('file.importEpub')}
              </QButton>
            </section>

            <section className={styles.welcomeDoorCard} data-testid="welcome-door-pdf">
              <div className={styles.welcomeDoorMain}>
                <div className={styles.welcomeDoorHead}>
                  <span className={styles.welcomeDoorIcon} aria-hidden="true">
                    <FileText size={17} strokeWidth={1.8} />
                  </span>
                  <h2 className={styles.welcomeDoorTitle}>{t('canvas.doorPdfTitle')}</h2>
                </div>
                <p className={styles.welcomeDoorBody}>{t('canvas.doorPdfBody')}</p>
              </div>
              <QButton
                variant="secondary"
                size="md"
                icon={<FileText size={15} />}
                testId="welcome-import-pdf"
                ariaLabel={t('canvas.choosePdfAria')}
                className={styles.welcomeDoorCta}
                onClick={() => pdfInputRef.current?.click()}
              >
                {t('canvas.doorPdfCta')}
              </QButton>
            </section>
          </div>

          <div className={styles.welcomeSecondaryRow}>
            <QButton
              variant="secondary"
              size="sm"
              icon={<FolderOpen size={14} />}
              testId="welcome-open-archive"
              ariaLabel={t('canvas.openArchiveAria')}
              onClick={() => archiveInputRef.current?.click()}
            >
              {t('file.openArchive')}
            </QButton>
            <QButton
              variant="ghost"
              size="sm"
              icon={formatGuideOpen ? <ChevronUp size={14} /> : <ChevronDown size={14} />}
              ariaExpanded={formatGuideOpen}
              ariaControls={formatGuideId}
              testId="welcome-format-guide-toggle"
              onClick={() => setFormatGuideOpen((open) => !open)}
            >
              {t('canvas.formatGuideToggle')}
            </QButton>
          </div>

          {formatGuideOpen && (
            <dl
              id={formatGuideId}
              className={styles.formatGuidePanel}
              data-testid="welcome-format-guide"
            >
              <div className={styles.formatGuideRow}>
                <dt className={styles.formatGuideExt}>.epub</dt>
                <dd className={styles.formatGuideDesc}>{t('canvas.formatGuideEpub')}</dd>
              </div>
              <div className={styles.formatGuideRow}>
                <dt className={styles.formatGuideExt}>.docx</dt>
                <dd className={styles.formatGuideDesc}>{t('canvas.formatGuideDocx')}</dd>
              </div>
              <div className={styles.formatGuideRow}>
                <dt className={styles.formatGuideExt}>.md</dt>
                <dd className={styles.formatGuideDesc}>{t('canvas.formatGuideMd')}</dd>
              </div>
              <div className={styles.formatGuideRow}>
                <dt className={styles.formatGuideExt}>.txt</dt>
                <dd className={styles.formatGuideDesc}>{t('canvas.formatGuideTxt')}</dd>
              </div>
              <div className={styles.formatGuideRow}>
                <dt className={styles.formatGuideExt}>.html</dt>
                <dd className={styles.formatGuideDesc}>{t('canvas.formatGuideHtml')}</dd>
              </div>
            </dl>
          )}

          <input
            ref={epubInputRef}
            type="file"
            accept={MANUSCRIPT_ACCEPT}
            multiple
            tabIndex={-1}
            aria-label={t('file.importEpub')}
            className="q-sr-only"
            data-testid="input-import-epub"
            onChange={(e) => {
              handleDropFiles(e.target.files);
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
