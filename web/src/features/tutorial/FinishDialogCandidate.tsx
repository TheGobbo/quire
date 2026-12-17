import { useEffect, useRef, useState } from 'react';
import { useI18n } from '@/i18n';
import { QButton, QDialog } from '@/ui';
import { Fleuron } from '@/ui/icons';
import { STEPS } from './steps';
import { useTutorial } from './TutorialRuntime';
import styles from './Tutorial.module.css';

/**
 * Candidate for the open `tutorial-finish` decision on the dev polish board. Delete it with the
 * topic. With `data-polish-tutorial-finish="b"`, arriving at the finish card from the last step
 * also opens a centred dialog with the card's title, result and actions. Closing it leaves the
 * card in the guide.
 */
export function FinishDialogCandidate() {
  const { t } = useI18n();
  const { active, index, state, actions } = useTutorial();
  const finish = active && index === STEPS.length;
  const [shown, setShown] = useState({ finish, open: false });
  if (shown.finish !== finish) {
    const pick = document.documentElement.getAttribute('data-polish-tutorial-finish');
    setShown({ finish, open: finish && pick === 'b' });
  }
  // The guide offers the bookshelf only once no dialog is open, so the shelf waits for this one to close.
  const toShelf = useRef(false);
  const { bookshelf } = actions;
  useEffect(() => {
    if (!toShelf.current || !bookshelf) return;
    toShelf.current = false;
    bookshelf();
  }, [bookshelf]);
  return (
    <QDialog
      open={shown.open}
      onOpenChange={(open) => setShown((s) => ({ ...s, open }))}
      title={t('tutorial.finish.title')}
      size="sm"
      testId="tutorial-finish-dialog"
      footer={({ requestCloseAnd }) => (
        <>
          <QButton variant="ghost" onClick={() => requestCloseAnd(actions.done)}>
            {t('tutorial.finish.explore')}
          </QButton>
          <QButton
            variant="primary"
            onClick={() => requestCloseAnd(() => {
              toShelf.current = true;
            })}
          >
            {t('tutorial.finish.shelf')}
          </QButton>
        </>
      )}
    >
      <div className={styles.finish}>
        <Fleuron size={28} strokeWidth={1.5} className={styles.fleuron} />
        {state.exported && <p className={styles.text}>{t('tutorial.finish.pdf')}</p>}
      </div>
    </QDialog>
  );
}
