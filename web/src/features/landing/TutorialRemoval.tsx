import { useI18n } from '@/i18n';
import { useStudioShallow } from '@/state/studioStore';
import { QButton } from '@/ui';
import { Trash2 } from '@/ui/icons';
import styles from './StudioLanding.module.css';

/**
 * Asks to remove the tutorial in progress: an icon on the landing card, or the labelled Cancel of
 * the guide's intro. Both triggers use the same confirmation in the app shell.
 */
export function TutorialRemoval({ intro = false }: { intro?: boolean }) {
  const { t } = useI18n();
  const { active, busy, setTutorialRemoveOpen } = useStudioShallow((s) => ({
    active: s.tutorialProgress?.status === 'active',
    busy: s.openingProject || s.structuralBusy,
    setTutorialRemoveOpen: s.setTutorialRemoveOpen,
  }));
  if (!active) return null;
  if (intro) {
    return (
      <QButton
        variant="ghost"
        size="sm"
        disabled={busy}
        testId="tutorial-cancel"
        onClick={() => setTutorialRemoveOpen(true)}
      >
        {t('bookshelf.tutorialCancel')}
      </QButton>
    );
  }
  return (
    <QButton
      variant="ghost"
      size="xs"
      icon={<Trash2 size={16} />}
      className={styles.cardAction}
      ariaLabel={t('bookshelf.tutorialRemove')}
      title={t('bookshelf.tutorialRemove')}
      disabled={busy}
      testId="welcome-tutorial-remove"
      onClick={() => setTutorialRemoveOpen(true)}
    />
  );
}
