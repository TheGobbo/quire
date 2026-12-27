import type { WordReviewGroup } from '@/client/types';
import { useI18n } from '@/i18n';
import { QBadge } from '@/ui';
import styles from './ReviewWords.module.css';

const reasons = {
  mixed_digit: 'words.mixed',
  broken_hyphen: 'words.hyphen',
  unknown_word: 'words.missing',
  source_marker: 'words.marker',
} as const;

export function WordReason({ group }: { group: WordReviewGroup }) {
  const { t } = useI18n();
  return <QBadge tone={group.category === 'artifact' ? 'warn' : 'neutral'}>{t(reasons[group.reason])}</QBadge>;
}

export function WordReviewRow({ group, selected, onSelect }: {
  group: WordReviewGroup;
  selected: boolean;
  onSelect: () => void;
}) {
  const { tp, formatNumber } = useI18n();
  const suggestion = group.suggestions[0];
  return (
    <div role="listitem">
      <button type="button" className={styles.group} data-testid={`word-group-${group.reason}`}
        aria-current={selected} onClick={onSelect} data-q-tip={group.word}>
        <strong dir="auto" data-q-user-text="">{group.word}</strong>
        {suggestion && <span className={styles.cue}>→ <bdi>{suggestion}</bdi></span>}
        <WordReason group={group} />
        <QBadge ariaLabel={tp('words.count', group.count)}>{formatNumber(group.count, 0)}</QBadge>
      </button>
    </div>
  );
}
