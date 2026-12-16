import { useState } from 'react';
import { useI18n } from '@/i18n';
import { useStudioShallow } from '@/state/studioStore';
import { QButton, QDialog } from '@/ui';
import styles from './StudioLanding.module.css';

/** Confirms the removal of the tutorial's working copy and progress. The copy names what goes. */
export function TutorialRemovalDialog() {
  const { t } = useI18n();
  const { open, native, setTutorialRemoveOpen, removeTutorial } = useStudioShallow((s) => ({
    open: s.activeModal?.kind === 'tutorialRemove',
    native: s.runtime?.capabilities.bookshelf ?? false,
    setTutorialRemoveOpen: s.setTutorialRemoveOpen,
    removeTutorial: s.removeTutorial,
  }));
  const [removing, setRemoving] = useState(false);
  const remove = async () => {
    setRemoving(true);
    try {
      if (await removeTutorial()) setTutorialRemoveOpen(false);
    } finally {
      setRemoving(false);
    }
  };
  return (
    <QDialog
      open={open}
      onOpenChange={setTutorialRemoveOpen}
      title={t('bookshelf.tutorialRemoveTitle')}
      size="sm"
      testId="tutorial-remove-dialog"
      confirm
      dismissDisabled={removing}
      footer={
        <>
          <QButton variant="secondary" dialogDismiss disabled={removing} onClick={() => setTutorialRemoveOpen(false)}>
            {t('common.cancel')}
          </QButton>
          <QButton variant="danger" disabled={removing} testId="confirm-remove-tutorial" onClick={() => void remove()}>
            {t('bookshelf.tutorialRemove')}
          </QButton>
        </>
      }
    >
      <p className={styles.removeBody}>
        {t(native ? 'bookshelf.tutorialRemoveBodyNative' : 'bookshelf.tutorialRemoveBody')}
      </p>
    </QDialog>
  );
}
