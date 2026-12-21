import { proofingToolOf } from '@/state/store/helpers';
import { useI18n } from '@/i18n';
import { useStudioShallow } from '@/state/studioStore';
import { QButton } from '@/ui';
import { Scissors } from '@/ui/icons';
import styles from './SplitChaptersHint.module.css';

/**
 * Offers Split Chapters while the core finds the book worth splitting
 * (`single_chapter_split_hint`, which also means the book can typeset) and the tool is not open
 * already. `onOpen` runs the opening itself, for a host that has to close first; it gets the
 * action that opens the tool.
 */
export function SplitChaptersHint({
  testId,
  className,
  onOpen,
}: {
  testId: string;
  className?: string;
  onOpen?: (open: () => void) => void;
}) {
  const { t } = useI18n();
  const { hint, openSplitChapters } = useStudioShallow((s) => ({
    hint: s.structure?.single_chapter_split_hint === true && proofingToolOf(s) !== 'chapters',
    openSplitChapters: s.openSplitChapters,
  }));
  if (!hint) return null;
  return (
    <p className={`${styles.hint} ${className ?? ''}`} data-testid={testId}>
      <span>{t('tip.splitChaptersHint')}</span>
      <QButton
        variant="secondary"
        size="xs"
        icon={<Scissors size={13} />}
        testId={`${testId}-open`}
        onClick={() => (onOpen ? onOpen(openSplitChapters) : openSplitChapters())}
      >
        {t('chapterSplit.title')}
      </QButton>
    </p>
  );
}
