import { useI18n } from '@/i18n';
import { useStudioShallow } from '@/state/studioStore';
import { QButton } from '@/ui';
import { GraduationCap } from '@/ui/icons';
import { onTutorialBook } from './progress';

/**
 * Top-bar toggle: closes the open tutorial, or reopens it at its saved step while the tutorial
 * book is the open book.
 */
export function TutorialToggle() {
  const { t } = useI18n();
  const { tutorialStep, resumeStep, setTutorialStep } = useStudioShallow((s) => {
    const progress = s.tutorialProgress;
    return {
      tutorialStep: s.tutorialStep,
      resumeStep: progress?.status === 'active' && onTutorialBook(s) ? progress.step - 1 : null,
      setTutorialStep: s.setTutorialStep,
    };
  });
  const open = tutorialStep !== null;
  if (!open && resumeStep === null) return null;
  return (
    <QButton
      variant="ghost"
      size="xs"
      icon={<GraduationCap size={14} />}
      ariaLabel={t('file.tutorialBook')}
      title={t('file.tutorialBook')}
      pressed={open}
      active={open}
      testId="btn-tutorial"
      onClick={() => setTutorialStep(open ? null : resumeStep)}
    />
  );
}
