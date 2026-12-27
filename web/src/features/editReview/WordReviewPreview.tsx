import { useState } from 'react';
import type { AcceptedWordsReport, ReplaceReport, ReplaceTextOptions, WordReviewGroup } from '@/client/types';
import { useI18n } from '@/i18n';
import { useStudioStoreApi } from '@/state/studioStore';
import { QButton, QPendingSpinner } from '@/ui';
import { ArrowRight, ChevronDown } from '@/ui/icons';
import { QMenu } from '@/ui/QMenu';
import { QSuggestionInput } from '@/ui/QSuggestionInput';
import { QFieldNote } from '@/ui/options/QOptionsFieldNote';
import { WordReplaceConfirmation } from './WordReplaceConfirmation';
import { matchPosition } from './editReviewModel';
import { ProofingPreview } from './ProofingPreview';
import type { ProofingReviewBodyProps } from './ProofingReviewFrame';
import type { useReviewList } from './proofingReviewHooks';
import { useWordOccurrences, wordGroupKey, wordHitKey, type WordScan } from './useWordPages';
import { useWordMarks, wordMatchOptions } from './useWordMarks';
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
  onHide: () => void;
  replacement: string;
  setCustom: (value: string) => void;
}

export function WordReviewPreview({
  group, index, scan, dictionaryId, version, slots, list, write, onHide, replacement, setCustom,
}: WordPreviewProps) {
  const { t, formatNumber } = useI18n();
  const store = useStudioStoreApi();
  const { dialog } = slots;
  const { page, paging, invalid } = useWordOccurrences(scan, dictionaryId, group, version, index);
  // Leave the last confirmed hit on paper and its stepper focused until the next page arrives.
  const [previous, setPrevious] = useState(index);
  const position = paging ? previous : index;
  const item = page?.items[position - page.offset];
  const applying = slots.applying || paging;
  const [view, setView] = useState<'now' | 'after'>(replacement ? 'after' : 'now');
  const direct = !!page && item?.change_ordinal != null && !invalid;
  const bulk = direct && (page.whole_word_replaceable || !!page.replacement_skip?.length);
  const [confirm, setConfirm] = useState<ReplaceTextOptions | null>(null);
  // The search spelling can be identical to the draft while individual hits differ in case.
  const drafted = direct && replacement.trim().length > 0;
  const changingOne = drafted && item.matched !== replacement;
  const changing = changingOne || (drafted && bulk && page.items.some((hit) => hit.matched !== replacement));
  // Another occurrence page may contain different casing. The full-scope dry run decides.
  const canCheckAll = bulk && (changing || (drafted && page.total > page.items.length));
  const markKey = item && wordHitKey(item);
  const { marks, samples } = useWordMarks(
    page, invalid ? undefined : item, markKey, version, changing ? replacement : undefined, scan.scope_node_ids,
  );

  if (invalid) return <QFieldNote className={styles.error} text={t('words.scanError')} />;
  if (!page || !item) return (
    <div className={styles.empty}><QPendingSpinner pending variant="inline" label={t('common.loading')} /></div>
  );
  const { word, total, suggestions } = page;
  const key = markKey ?? wordGroupKey(group) + ':' + position;
  const { node_id, block_index, change_ordinal } = item;
  const pick = (next: number) => {
    if (applying) return;
    setPrevious(index);
    store.getState().patchEditTool({ wordOccurrenceIndex: (next + total) % total });
    list.arrive();
  };
  const pickMark = (target: string) => {
    if (!direct) return;
    if (!page.whole_word_replaceable) {
      const slot = page.items.findIndex((hit) => hit.change_ordinal != null && wordHitKey(hit) === target);
      if (slot >= 0) pick(page.offset + slot);
      return;
    }
    const here = samples && matchPosition(samples, key);
    const there = samples && matchPosition(samples, target);
    if (here && there) pick(index + there - here);
  };
  const preview = (value: string) => {
    setCustom(value);
    setView('after');
  };
  const replace = (all: boolean) => {
    if (change_ordinal == null || !(all ? canCheckAll : changingOne)) return;
    const options = {
      ...wordMatchOptions, dryRun: false, scopeNodeIds: scan.scope_node_ids, find: word, replace: replacement,
      expectedStateVersion: version,
    };
    if (all) {
      setConfirm({ ...options, skip: page.replacement_skip });
    } else {
      const only = [{ node_id, block_index, ordinal: change_ordinal }];
      void write(() => store.getState().replaceText({ ...options, only }));
    }
  };
  const allLabel = t('words.replaceAll', { count: formatNumber(total, 0) });
  const actions = (
    <div className={styles.actions}>
      <div className={styles.decisionBar}>
        <div className={styles.replacement}>
          <strong dir="auto" data-q-user-text="" data-testid="word-selected" title={word}>{word}</strong>
          <ArrowRight size={14} aria-hidden="true" />
          <QSuggestionInput label={t('words.custom')} listLabel={t('words.suggestions')}
            showLabel={t('words.showSuggestions')} hideLabel={t('words.hideSuggestions')}
            suggestions={suggestions} value={replacement} onChange={preview} disabled={applying}
            testId="word-custom-replace" optionTestId="word-suggestion" />
        </div>
        {direct ? (
          <div className={styles.splitButton}>
            <QButton variant="primary" size="sm" testId="word-replace-one" tipAbove title={t('words.oneTip')}
              disabled={applying || !changingOne} onClick={() => replace(false)}>
              {t('words.replaceOne')}
            </QButton>
            {total > 1 && bulk && (
              <QMenu variant="primary" size="sm" icon={<ChevronDown size={14} />} testId="word-replace-menu"
                ariaLabel={allLabel} title={t('words.allTip')} disabled={applying || !canCheckAll}
                items={[{ value: 'all', label: allLabel, testId: 'word-replace-all' }]}
                onAction={() => replace(true)} />
            )}
          </div>
        ) : (
          <QButton variant="primary" size="sm" testId="word-open-find-replace" tipAbove disabled={applying}
            title={t('words.fixTip')} onClick={() => dialog.requestGuard(() =>
              store.getState().fixReviewWord(item.inspect_ordinal != null ? item.matched : word, replacement))}>
            {t('words.fix')}
          </QButton>
        )}
        <div className={styles.decisions}>
          {page.acceptable && (
            <QButton variant="secondary" size="sm" testId="word-allow" title={t('words.acceptTip')} tipAbove disabled={applying}
              onClick={() => write(() => store.getState().acceptWords([word], version))}>{t('words.accept')}</QButton>
          )}
          <QButton variant="ghost" size="sm" testId="word-hide" title={t('words.hideTip')} tipAbove
            disabled={applying} onClick={onHide}>{t('words.hide')}</QButton>
        </div>
      </div>
      {!direct && <p className={styles.note}>{t('words.inspect')}</p>}
      {direct && total > 1 && !bulk && <p className={styles.note}>{t('words.singleOnly')}</p>}
      {!markKey && (
        <p dir="auto" className={styles.context}>{item.before}<mark>{item.matched}</mark>{item.after}</p>
      )}
    </div>
  );
  return (
    <>
      <ProofingPreview dialog={dialog} visible version={version} pulseToken={list.pulseToken}
        hit={{ key, nodeId: node_id, blockIndex: block_index ?? null }}
        marks={marks} position={position + 1} total={total} pending={paging} busy={applying}
        resultView={changing ? { value: view, onChange: setView } : null}
        actionBar={actions} onPick={pickMark} onStep={(delta) => pick(index + delta)} />
      {confirm && (
        <WordReplaceConfirmation options={confirm} total={total} onCancel={() => setConfirm(null)}
          onApply={() => {
            setConfirm(null);
            void write(() => store.getState().replaceText(confirm));
          }} />
      )}
    </>
  );
}
