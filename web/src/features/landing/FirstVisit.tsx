import { useI18n } from '@/i18n';
import { TUTORIAL_BOOK_COVER_URL, TUTORIAL_MINUTES, TUTORIAL_STEP_COUNT, useStudioShallow } from '@/state/studioStore';
import { QButton } from '@/ui';
import { ArrowRight } from '@/ui/icons';
import { ImportHero } from './ImportCards';
import styles from './StudioLanding.module.css';

/** The first-visit pair: Import and the tutorial's Start card, equal height, Import first. */
export function FirstVisit({ onPick, dragActive }: { onPick: () => void; dragActive: boolean }) {
  const { t } = useI18n();
  const { busyLabel, requestTutorial } = useStudioShallow((s) => ({
    busyLabel: s.busyLabel,
    requestTutorial: s.requestTutorial,
  }));
  return (
    <div className={styles.intro}>
      <ImportHero onPick={onPick} dragActive={dragActive} />
      <section
        className={`${styles.card} ${styles.startCard}`}
        data-testid="welcome-tutorial-card"
        data-first-visit-card=""
      >
        <div className={`${styles.cover} ${styles.startCover}`} data-shelf-cover="">
          <img
            src={TUTORIAL_BOOK_COVER_URL}
            alt={t('canvas.tutorialBookTitle')}
            width={450}
            height={574}
          />
        </div>
        <div className={`${styles.foot} ${styles.startFoot}`}>
          <span className={styles.bookTitle}>{t('bookshelf.tutorialTitle')}</span>
          <p className={styles.meta}>
            {t('bookshelf.tutorialMeta', { steps: TUTORIAL_STEP_COUNT, min: TUTORIAL_MINUTES })}
          </p>
        </div>
        <QButton
          variant="primary"
          size="md"
          className={styles.startButton}
          disabled={Boolean(busyLabel)}
          testId="welcome-tutorial-book"
          onClick={requestTutorial}
        >
          {t('bookshelf.tutorialStart')}
          <ArrowRight size={16} />
        </QButton>
      </section>
    </div>
  );
}
