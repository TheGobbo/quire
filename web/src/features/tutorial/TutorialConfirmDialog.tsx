import { useI18n } from '@/i18n';
import { useStudioShallow } from '@/state/studioStore';
import { QButton, QDialog } from '@/ui';
import { GraduationCap } from '@/ui/icons';
import { matchesTutorialBook, onTutorialBook } from './progress';
import styles from './Tutorial.module.css';

/**
 * Asks before a fresh tutorial replaces a book. The copy names what goes: the earlier tutorial
 * copy alone (a restart), the open book, or both.
 */
export function TutorialConfirmDialog() {
  const { t } = useI18n();
  const { open, hasBook, native, earlierCopy, openIsTutorial, setTutorialConfirmOpen, startTutorial } =
    useStudioShallow((s) => {
      const earlierId = s.tutorialProgress?.bookId ?? '';
      const native = s.runtime?.capabilities.bookshelf ?? false;
      return {
        open: s.activeModal?.kind === 'tutorialConfirm',
        hasBook: s.structure !== null,
        native,
        earlierCopy: earlierId !== '' &&
          (!native || matchesTutorialBook(s.tutorialProgress, s.recoveredDraft?.id)),
        openIsTutorial: onTutorialBook(s),
        setTutorialConfirmOpen: s.setTutorialConfirmOpen,
        startTutorial: s.startTutorial,
      };
    });
  const restart = !hasBook || openIsTutorial;
  const title = restart ? 'bookshelf.tutorialRestartTitle' : 'tour.confirmTitle';
  const body = restart
    ? native ? 'bookshelf.tutorialRestartBodyNative' : 'bookshelf.tutorialRestartBody'
    : earlierCopy
      ? 'tour.confirmBodyReplace'
      : 'tour.confirmBody';
  return (
    <QDialog
      open={open}
      onOpenChange={setTutorialConfirmOpen}
      title={t(title)}
      size="sm"
      testId="tutorial-confirm-dialog"
      confirm
      footer={
        <>
          <QButton variant="secondary" onClick={() => setTutorialConfirmOpen(false)}>
            {t('common.cancel')}
          </QButton>
          <QButton
            variant="primary"
            icon={<GraduationCap />}
            testId="confirm-open-tutorial"
            onClick={() => void startTutorial()}
          >
            {t(restart ? 'bookshelf.tutorialRestart' : 'tour.confirmOpen')}
          </QButton>
        </>
      }
    >
      <p className={styles.confirmBody}>{t(body)}</p>
    </QDialog>
  );
}
