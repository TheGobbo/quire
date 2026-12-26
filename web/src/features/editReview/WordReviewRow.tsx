import { useMemo, useState } from 'react';
import type { ListWordOccurrencesArgs, WordOccurrenceItem, WordReviewGroup, WordReviewSample } from '@/client/types';
import { useI18n } from '@/i18n';
import { useStudioSelector, useStudioStoreApi } from '@/state/studioStore';
import { QBadge, QButton, type QDialogActions, QPendingSpinner } from '@/ui';
import { ChevronDown, ChevronRight } from '@/ui/icons';
import { useWordPages } from './useWordPages';
import styles from './ReviewWords.module.css';

const reasons = {
  mixed_digit: 'words.mixed',
  broken_hyphen: 'words.hyphen',
  unknown_word: 'words.missing',
  source_marker: 'words.marker',
} as const;

export function wordGroupKey(group: WordReviewGroup) {
  return group.reason + ':' + group.key;
}

function Context({ sample }: { sample: WordReviewSample }) {
  return (
    <div className={styles.context}>
      <span dir="auto">{sample.chapter_title}</span>
      <p dir="auto">{sample.before}<mark>{sample.matched}</mark>{sample.after}</p>
    </div>
  );
}

interface RowProps {
  group: WordReviewGroup;
  scan: Omit<ListWordOccurrencesArgs, 'key' | 'reason'>;
  dictionaryId: string | null;
  version: number;
  dialog: QDialogActions;
  applying: boolean;
  accept: (word: string) => void;
}

function Occurrences({ group, scan, dictionaryId, version, dialog, applying }: RowProps) {
  const { t } = useI18n();
  const store = useStudioStoreApi();
  const client = useStudioSelector((s) => s.client);
  const query = useMemo(() => client && ({
    client, dictionaryId, version, args: { ...scan, key: group.key, reason: group.reason },
  }), [client, dictionaryId, version, scan, group]);
  const { result, pending, error, loadMore } = useWordPages(query,
    (q, offset) => q.client.listWordOccurrences({ ...q.args, offset, limit: 10 }, q.dictionaryId),
    (page) => page.items,
  );
  const jump = ({ node_id, block_index }: WordOccurrenceItem) => {
    const { projectGen } = store.getState();
    dialog.requestCloseAnd(() => {
      const s = store.getState();
      if (s.projectGen !== projectGen || s.structure?.state_version !== version) return;
      if (block_index == null) void s.selectNode(node_id, true);
      else void s.jumpToBlock(node_id, block_index);
    });
  };
  if (error || (result && result.page.state_version !== version)) {
    return <p role="alert" className={styles.error}>{t('words.scanError')}</p>;
  }
  return (
    <div className={styles.occurrences}>
      {!group.whole_word_replaceable && <p className={styles.note}>{t('words.inspect')}</p>}
      {result?.items.map((item, index) => (
        <div className={styles.row} key={index}>
          <Context sample={item} />
          <QButton size="xs" variant="secondary" disabled={applying} onClick={() => jump(item)}>
            {t('words.jump')}
          </QButton>
        </div>
      ))}
      {result?.page.has_more && <QButton size="sm" variant="secondary" busy={pending} onClick={loadMore}>{t('words.more')}</QButton>}
      <QPendingSpinner pending={pending && !result} variant="inline" label={t('common.loading')} />
    </div>
  );
}

export function WordReviewRow(props: RowProps) {
  const { group, accept, applying, dialog } = props;
  const { t, tp } = useI18n();
  const store = useStudioStoreApi();
  const [expanded, setExpanded] = useState(false);
  const fix = (replacement: string) => {
    if (!group.whole_word_replaceable) return setExpanded(true);
    dialog.requestGuard(() => store.getState().fixReviewWord(group.word, replacement));
  };
  const skip = () => {
    const { patchEditTool, editTool } = store.getState();
    patchEditTool({ wordSkips: [...editTool.wordSkips, wordGroupKey(group)] });
  };
  return (
    <article className={styles.group} data-testid={`word-group-${group.reason}`}>
      <div className={styles.row}>
        <strong dir="auto">{group.word}</strong>
        <QBadge tone={group.category === 'artifact' ? 'warn' : 'neutral'}>{t(reasons[group.reason])}</QBadge>
        <span className={styles.count}>{tp('words.count', group.count)}</span>
      </div>
      <Context sample={group.sample} />
      {group.suggestions.length > 0 && (
        <div className={styles.row}>
          <span className={styles.note}>{t('words.suggestions')}</span>
          {group.suggestions.map((suggestion) =>
            !group.whole_word_replaceable && expanded ? (
              <QBadge key={suggestion} tone="neutral">{suggestion}</QBadge>
            ) : (
              <QButton key={suggestion} size="xs" variant="secondary" disabled={applying}
                testId="word-suggestion" onClick={() => fix(suggestion)}>{suggestion}</QButton>
            ),
          )}
        </div>
      )}
      <div className={styles.row}>
        {group.acceptable && (
          <QButton variant="secondary" size="xs" disabled={applying} onClick={() => accept(group.word)}>
            {t('words.accept')}
          </QButton>
        )}
        {group.whole_word_replaceable && (
          <QButton variant="secondary" size="xs" disabled={applying} onClick={() => fix(group.suggestions[0] ?? '')}>
            {t('words.fix')}
          </QButton>
        )}
        <QButton variant="ghost" size="xs" disabled={applying} onClick={skip}>{t('edit.skip')}</QButton>
        <QButton size="xs" variant="ghost" ariaExpanded={expanded}
          icon={expanded ? <ChevronDown size={14} /> : <ChevronRight size={14} />}
          onClick={() => setExpanded(!expanded)}>
          {expanded ? t('words.hide') : t('words.show')}
        </QButton>
      </div>
      {expanded && <Occurrences {...props} />}
    </article>
  );
}
