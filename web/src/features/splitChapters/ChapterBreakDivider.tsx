import type { ChapterBreakCandidate } from '@/client/types';
import { useI18n } from '@/i18n';
import { Scissors } from '@/ui/icons';
import { UNAVAILABLE_REASONS } from './splitChaptersModel';
import styles from './SplitChapters.module.css';

export function ChapterBreakDivider({
  candidate,
  checked,
  active,
  onToggle,
}: {
  candidate: ChapterBreakCandidate;
  checked: boolean;
  active: boolean;
  onToggle?: () => void;
}) {
  const { t } = useI18n();
  const title = candidate.title.trim();
  const cue = candidate.unavailable
    ? t(UNAVAILABLE_REASONS[candidate.unavailable])
    : !checked
      ? t('chapterSplit.dividerSkipped')
      : candidate.retitles_opening
        ? t('chapterSplit.cue.renames')
        : t('chapterSplit.dividerNew');
  return (
    <button
      type="button"
      aria-pressed={checked}
      disabled={!onToggle}
      onClick={onToggle}
      className={`${styles.msChapterBreak} ${checked ? styles.msChapterBreakOn : ''} ${
        active ? styles.msChapterBreakActive : ''
      }`}
      data-checked={checked}
      data-testid={`chapter-break-${candidate.node_id}-${candidate.block_index}`}
    >
      <Scissors size={12} aria-hidden="true" />
      <span className={styles.msChapterBreakCue}>{cue}</span>
      <span className={styles.msChapterBreakSep} aria-hidden="true">·</span>
      <span
        className={`${styles.msChapterBreakTitle} ${title ? '' : styles.msChapterBreakUntitled}`}
        data-q-user-text={title ? '' : undefined}
      >
        {title || t('chapterSplit.untitled')}
      </span>
    </button>
  );
}
