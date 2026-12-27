import { useState } from 'react';
import type { AcceptedWordsReport, ReplaceReport, WordReviewGroup } from '@/client/types';
import { useI18n } from '@/i18n';
import { useStudioStoreApi } from '@/state/studioStore';
import { QButton, QInput, QPendingSpinner } from '@/ui';
import { QFieldNote } from '@/ui/options/QOptionsFieldNote';
import { matchPosition } from './editReviewModel';
import { ProofingPreview } from './ProofingPreview';
import type { ProofingReviewBodyProps } from './ProofingReviewFrame';
import type { useReviewList } from './proofingReviewHooks';
import { useWordOccurrences, wordGroupKey, wordHitKey, type WordScan } from './useWordPages';
import { useWordMarks, wordMatchOptions } from './useWordMarks';
import { WordReason } from './WordReviewRow';
import styles from './ReviewWords.module.css';

interface WordPreviewProps {
  group: WordReviewGroup;
  scan: WordScan;
  dictionaryId: string | null;
  version: number;
  index: number;
  slots: ProofingReviewBodyProps<'words'>['slots'];
  list: ReturnType<typeof useReviewList>;
  write: (action: () => Promise<AcceptedWordsReport | ReplaceReport | null>) => Promise<void>;
  custom?: string;
  setCustom: (value: string) => void;
}

export function WordReviewPreview({
  group, index, scan, dictionaryId, version, slots, list, write, custom, setCustom,
}: WordPreviewProps) {
  const { t, tp, formatNumber } = useI18n();
  const store = useStudioStoreApi();
  const { dialog } = slots;
  const { page, paging, invalid } = useWordOccurrences(scan, dictionaryId, group, version, index);
  // Leave the last confirmed hit on paper and its stepper focused until the next page arrives.
  const [previous, setPrevious] = useState(index);
  const position = paging ? previous : index;
  const item = page?.items[position - page.offset];
  const applying = slots.applying || paging;
  const [view, setView] = useState<'now' | 'after'>('now');
  const direct = !!page?.whole_word_replaceable && !invalid;
  const replacement = custom ?? (direct ? page?.suggestions[0] ?? '' : '');
  const changing = direct && replacement.length > 0 && replacement !== page?.word;
  const changingOne = changing && !!item && item.matched !== replacement;
  const key = item && (direct ? wordHitKey(item) : wordGroupKey(group) + ':' + position);
  const { marks, samples } = useWordMarks(
    direct ? item?.node_id : undefined,
    key,
    version,
    page?.word ?? '',
    changing ? replacement : undefined,
    scan.scope_node_ids,
    !!page?.has_shared_caption,
  );

  if (invalid) return <QFieldNote className={styles.error} text={t('words.scanError')} />;
  if (!page || !item || !key) return (
    <div className={styles.empty}><QPendingSpinner pending variant="inline" label={t('common.loading')} /></div>
  );
  const { word, total, suggestions } = page;
  const { node_id, block_index, change_ordinal } = item;
  const pick = (next: number) => {
    if (applying) return;
    setPrevious(index);
    store.getState().patchEditTool({ wordOccurrenceIndex: (next + total) % total });
    list.arrive();
  };
  const pickMark = (target: string) => {
    const here = samples && matchPosition(samples, key);
    const there = samples && matchPosition(samples, target);
    if (here && there) pick(index + there - here);
  };
  const preview = (value: string) => {
    setCustom(value);
    setView('after');
  };
  const replace = (all: boolean) => {
    if ((!all && !changingOne) || (all && !changing) || (!all && change_ordinal == null)) return;
    const only = !all && change_ordinal != null ? [{ node_id, block_index, ordinal: change_ordinal }] : undefined;
    return write(() => store.getState().replaceText({
      ...wordMatchOptions, dryRun: false, scopeNodeIds: scan.scope_node_ids, find: word, replace: replacement,
      expectedStateVersion: version, only,
    }));
  };
  const hide = () => {
    const { patchEditTool, editTool } = store.getState();
    patchEditTool({ wordSkips: [...editTool.wordSkips, wordGroupKey(group)] });
  };
  return (
    <>
      <div className={styles.actions}>
        <div className={styles.row}>
          <strong dir="auto" data-q-user-text="" data-testid="word-selected">{word}</strong>
          <WordReason group={group} />
          <span className={styles.note}>{tp('words.count', total)}</span>
          <div className={styles.decisions}>
            {page.acceptable && (
              <QButton variant="secondary" size="xs" testId="word-allow" title={t('words.acceptTip')} tipAbove disabled={applying}
                onClick={() => write(() => store.getState().acceptWords([word], version))}>{t('words.accept')}</QButton>
            )}
            <QButton variant="ghost" size="xs" testId="word-hide" title={t('words.hideTip')} tipAbove
              disabled={applying} onClick={hide}>{t('words.hide')}</QButton>
          </div>
        </div>
        <div className={styles.replaceRow}>
          <QInput className={styles.custom} ariaLabel={t('words.custom')} placeholder={t('words.custom')}
            value={replacement} onChange={preview} testId="word-custom-replace" disabled={applying} />
          {direct ? (
            <>
              <QButton variant="primary" size="xs" testId="word-replace-one" tipAbove title={t('words.oneTip')}
                disabled={applying || !changingOne || change_ordinal == null} onClick={() => replace(false)}>
                {t('words.replaceOne')}
              </QButton>
              {total > 1 && (
                <QButton variant="secondary" size="xs" testId="word-replace-all" tipAbove title={t('words.allTip')}
                  disabled={applying || !changing} onClick={() => replace(true)}>
                  {t('words.replaceAll', { count: formatNumber(total, 0) })}
                </QButton>
              )}
            </>
          ) : (
            <QButton variant="primary" size="xs" testId="word-open-find-replace" tipAbove disabled={applying}
              title={t('words.fixTip')} onClick={() => dialog.requestGuard(() =>
                store.getState().fixReviewWord(word, replacement || suggestions[0] || '', false))}>
              {t('words.fix')}
            </QButton>
          )}
        </div>
        {suggestions.length > 0 && (
          <div className={styles.suggestions} role="group" aria-label={t('words.suggestions')}>
            <span className={styles.suggestionsLabel}>{t('words.suggestions')}</span>
            {suggestions.map((suggestion) => (
              <QButton key={suggestion} size="xs" variant="secondary" testId="word-suggestion" tipAbove disabled={applying}
                title={t(direct ? 'words.suggestionTip' : 'words.useInFindTip', { word: suggestion })}
                active={suggestion === replacement} pressed={suggestion === replacement}
                onClick={() => preview(suggestion)}><bdi>{suggestion}</bdi></QButton>
            ))}
          </div>
        )}
        {!direct && (
          <>
            <p className={styles.note}>{t('words.inspect')}</p>
            <p dir="auto" className={styles.context}>{item.before}<mark>{item.matched}</mark>{item.after}</p>
          </>
        )}
      </div>
      <ProofingPreview dialog={dialog} visible version={version} pulseToken={list.pulseToken}
        hit={{ key, nodeId: node_id, blockIndex: block_index ?? null }}
        marks={marks} position={position + 1} total={total} pending={paging} busy={applying}
        resultView={changing ? { value: view, onChange: setView } : null}
        onPick={pickMark} onStep={(delta) => pick(index + delta)} />
    </>
  );
}
