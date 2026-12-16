import { type CSSProperties, useEffect, useState } from 'react';
import { scheduleRevokeObjectUrl } from '@/features/useAssetObjectUrl';
import { useI18n } from '@/i18n';
import { TUTORIAL_BOOK_COVER_URL, useStudioSelector, useStudioShallow } from '@/state/studioStore';
import type { TutorialProgress } from '@/features/tutorial/progress';
import { QButton, QFilename, type filenameEdges } from '@/ui';
import { ArrowRight, BookMarked, RotateCcw } from '@/ui/icons';
import { entryFact, joinMeta } from './entryMeta';
import type { GridBook } from './landingModel';
import styles from './StudioLanding.module.css';
import { TitleLeaf } from './TitleLeaf';
import { TutorialRemoval } from './TutorialRemoval';

/** Read only visible covers. A missing or unreadable cover leaves the title in place. */
function SavedCover({ entry }: { entry: GridBook['entry'] }) {
  const client = useStudioSelector((s) => s.client);
  const [src, setSrc] = useState<string | null>(null);
  useEffect(() => {
    if (entry.sourceKind === 'pdf' || !client?.getBookshelfCover) return;
    const controller = new AbortController();
    let url: string | undefined;
    void client.getBookshelfCover(entry.id, controller.signal, entry.bookKey).then((bytes) => {
      if (controller.signal.aborted || !bytes?.byteLength) return;
      url = URL.createObjectURL(new Blob([bytes as BlobPart], { type: 'image/png' }));
      setSrc(url);
    }).catch(() => {
      // A thumbnail failure must not block opening the saved book.
    });
    return () => {
      controller.abort();
      if (url) scheduleRevokeObjectUrl(url);
    };
  }, [client, entry.id, entry.sourceKind, entry.bookKey]);
  return src ? (
    <img className={styles.savedCover} src={src} alt="" onError={() => setSrc(null)} />
  ) : (
    <TitleLeaf entry={entry} />
  );
}

/** One book on the shelf: cover frame, then a two-line foot whose title button covers the card. */
export function BookCard({ book, labels }: { book: GridBook; labels: ReturnType<typeof filenameEdges> }) {
  const { t, formatNumber, formatAge } = useI18n();
  const openFromBookshelf = useStudioShallow((s) => s.openFromBookshelf);
  const { entry } = book;
  const elsewhere = entry.lockState === 'other_tab';
  const meta = elsewhere
    ? t('bookshelf.openInAnotherTab')
    : joinMeta([entryFact(entry, t, formatNumber), formatAge(entry.savedAtUnix)]);
  return (
    <div className={`${styles.card} ${styles.bookCard}`} data-shelf-cell="">
      <div className={styles.cover} data-shelf-cover="">
        {book.cover === 'tutorial' ? (
          <img src={TUTORIAL_BOOK_COVER_URL} alt="" width={450} height={574} />
        ) : (
          <SavedCover key={`${entry.bookKey ?? entry.id}:${entry.savedAtUnix}:${entry.sizeBytes}`} entry={entry} />
        )}
      </div>
      <div className={styles.foot}>
        <div className={styles.line}>
          <button
            type="button"
            className={`${styles.stretch} ${styles.bookTitle}`}
            data-q-tip-from-label=""
            data-q-user-text=""
            data-testid={`welcome-shelf-open-${entry.id}`}
            onClick={() => void openFromBookshelf(entry.id, { asCopy: elsewhere, bookKey: entry.bookKey })}
          >
            <QFilename name={entry.title} fixed edges={labels} />
          </button>
        </div>
        <p className={`${styles.meta} ${elsewhere ? styles.metaWarn : ''}`}>{meta}</p>
      </div>
    </div>
  );
}

/** The tutorial in progress: same geometry as a book, with a progress hairline and Continue. */
export function TutorialCard({ progress }: { progress: TutorialProgress }) {
  const { t } = useI18n();
  const { resumeTutorial, setTutorialConfirmOpen } = useStudioShallow((s) => ({
    resumeTutorial: s.resumeTutorial,
    setTutorialConfirmOpen: s.setTutorialConfirmOpen,
  }));
  const fraction = Math.min(1, Math.max(0, progress.step / progress.total));
  return (
    <div
      className={`${styles.card} ${styles.bookCard}`}
      data-shelf-cell=""
      data-testid="welcome-tutorial-card"
    >
      <div className={styles.cover} data-shelf-cover="">
        <img src={TUTORIAL_BOOK_COVER_URL} alt={t('canvas.tutorialBookTitle')} width={450} height={574} />
        <span
          className={styles.progress}
          style={{ '--landing-progress': fraction } as CSSProperties}
          aria-hidden="true"
        />
      </div>
      <div className={styles.foot}>
        <div className={styles.line}>
          <span className={styles.bookTitle}>{t('bookshelf.tutorialTitle')}</span>
          <QButton
            variant="ghost"
            size="xs"
            icon={<RotateCcw size={16} />}
            className={styles.cardAction}
            ariaLabel={t('bookshelf.tutorialRestart')}
            title={t('bookshelf.tutorialRestart')}
            testId="welcome-tutorial-restart"
            onClick={() => setTutorialConfirmOpen(true)}
          />
          <TutorialRemoval />
        </div>
        <div className={styles.line2}>
          <p className={styles.meta}>
            {t('bookshelf.tutorialStep', { step: progress.step, total: progress.total })}
          </p>
          <button
            type="button"
            className={`${styles.stretch} ${styles.continue}`}
            aria-label={t('bookshelf.tutorialContinueAria')}
            data-testid="welcome-tutorial-resume"
            onClick={() => void resumeTutorial()}
          >
            {t('bookshelf.tutorialContinue')}
            <ArrowRight size={16} />
          </button>
        </div>
      </div>
    </div>
  );
}

/** The `+N` cell that opens the full shelf when the grid cannot show every book. */
export function ViewAllCell({ hidden, total }: { hidden: number; total: number }) {
  const { t, formatNumber } = useI18n();
  const setBookshelfOpen = useStudioShallow((s) => s.setBookshelfOpen);
  return (
    <button
      type="button"
      className={styles.moreCell}
      data-shelf-cell=""
      data-testid="welcome-shelf-view-all"
      onClick={() => setBookshelfOpen(true)}
    >
      <strong>{`+${formatNumber(hidden, 0)}`}</strong>
      <span>{t('canvas.shelfViewAll', { count: formatNumber(total, 0) })}</span>
    </button>
  );
}

/** The browser shelf at capacity: focusable for its tip, inert on click and Enter. */
export function ShelfFullCell({ max }: { max: number }) {
  const { t } = useI18n();
  return (
    <button
      type="button"
      className={styles.fullCell}
      aria-disabled="true"
      data-shelf-cell=""
      data-testid="welcome-shelf-full"
      title={t('canvas.shelfFullTip', { max })}
    >
      <span className={styles.fullBadge} aria-hidden="true">
        <BookMarked size={20} />
      </span>
      <span className={styles.fullTitle}>{t('canvas.shelfFullTitle')}</span>
    </button>
  );
}
