import { useEffect, useState } from 'react';
import type { AcceptedWordsReport, ReplaceReport, ReplaceTextOptions, WordReviewGroup } from '@/client/types';
import { useI18n } from '@/i18n';
import { useStudioShallow, useStudioStoreApi } from '@/state/studioStore';
import { QButton, QDialog, QPendingSpinner, useSingleFlightDryRun } from '@/ui';
import { ArrowRight, ChevronDown } from '@/ui/icons';
import { QMenu } from '@/ui/QMenu';
import { QSuggestionInput } from '@/ui/QSuggestionInput';
import { QFieldNote } from '@/ui/options/QOptionsFieldNote';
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
  replacement: string;
  setCustom: (value: string) => void;
}

export function WordReviewPreview({
  group, index, scan, dictionaryId, version, slots, list, write, replacement, setCustom,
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
  const [view, setView] = useState<'now' | 'after'>('now');
  const direct = !!page?.whole_word_replaceable && !invalid;
  const [confirm, setConfirm] = useState<ReplaceTextOptions | null>(null);
  // The search spelling can be identical to the draft while individual hits differ in case.
  const drafted = direct && replacement.trim().length > 0;
  const changingOne = drafted && !!item && item.matched !== replacement;
  const changing = drafted && page.items.some((hit) => hit.matched !== replacement);
  // Another occurrence page may contain different casing. The full-scope dry run decides.
  const canCheckAll = changing || (drafted && page.total > page.items.length);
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
    if (all ? !canCheckAll : !changingOne || change_ordinal == null) return;
    const options = {
      ...wordMatchOptions, dryRun: false, scopeNodeIds: scan.scope_node_ids, find: word, replace: replacement,
      expectedStateVersion: version,
    };
    if (all) {
      setConfirm(options);
    } else if (change_ordinal != null) {
      const only = [{ node_id, block_index, ordinal: change_ordinal }];
      void write(() => store.getState().replaceText({ ...options, only }));
    }
  };
  const hide = () => {
    const { patchEditTool, editTool } = store.getState();
    patchEditTool({ wordSkips: [...editTool.wordSkips, wordGroupKey(group)] });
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
              disabled={applying || !changingOne || change_ordinal == null} onClick={() => replace(false)}>
              {t('words.replaceOne')}
            </QButton>
            {total > 1 && (
              <QMenu variant="primary" size="sm" icon={<ChevronDown size={14} />} testId="word-replace-menu"
                ariaLabel={allLabel} title={t('words.allTip')} disabled={applying || !canCheckAll}
                items={[{ value: 'all', label: allLabel, testId: 'word-replace-all' }]}
                onAction={() => replace(true)} />
            )}
          </div>
        ) : (
          <QButton variant="primary" size="sm" testId="word-open-find-replace" tipAbove disabled={applying}
            title={t('words.fixTip')} onClick={() => dialog.requestGuard(() =>
              store.getState().fixReviewWord(word, replacement, false))}>
            {t('words.fix')}
          </QButton>
        )}
        <div className={styles.decisions}>
          {page.acceptable && (
            <QButton variant="secondary" size="sm" testId="word-allow" title={t('words.acceptTip')} tipAbove disabled={applying}
              onClick={() => write(() => store.getState().acceptWords([word], version))}>{t('words.accept')}</QButton>
          )}
          <QButton variant="ghost" size="sm" testId="word-hide" title={t('words.hideTip')} tipAbove
            disabled={applying} onClick={hide}>{t('words.hide')}</QButton>
        </div>
      </div>
      {!direct && (
        <>
          <p className={styles.note}>{t('words.inspect')}</p>
          <p dir="auto" className={styles.context}>{item.before}<mark>{item.matched}</mark>{item.after}</p>
        </>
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
        <ReplaceAllConfirmation options={confirm} total={total} onCancel={() => setConfirm(null)}
          onApply={() => {
            setConfirm(null);
            void write(() => store.getState().replaceText(confirm));
          }} />
      )}
    </>
  );
}

/** A case-insensitive match can already have the requested spelling. Count actual edits in scope. */
function ReplaceAllConfirmation({ options, total, onCancel, onApply }: {
  options: ReplaceTextOptions;
  total: number;
  onCancel: () => void;
  onApply: () => void;
}) {
  const { t, tp, formatNumber } = useI18n();
  const { projectGen, scope, bookId, replaceText } = useStudioShallow((s) => ({
    projectGen: s.projectGen, scope: s.editTool.scope, bookId: s.activeVolumeId, replaceText: s.replaceText,
  }));
  const { data, run, error } = useSingleFlightDryRun({
    generation: projectGen,
    execute: async (request: ReplaceTextOptions) => ({
      report: await replaceText({ ...request, dryRun: true, samples: { offset: 0, limit: 0 } }),
    }),
  });
  useEffect(() => { run(options); }, [options, run]);
  const report = data?.report;
  const valid = report && report.state_version === options.expectedStateVersion && report.matches === total;
  const scopeName = scope === 'book' ? t('edit.scopeBook', { id: bookId })
    : t(scope === 'chapter' ? 'edit.scopeCurrentChapter' : 'edit.scopeManuscript');
  const count = formatNumber(total, 0);
  const title = t('words.replaceAllConfirmTitle', { count });
  return (
    <QDialog open confirm size="sm" title={title} onOpenChange={(open) => { if (!open) onCancel(); }}
      testId="word-replace-confirm" footer={<>
        <QButton dialogDismiss onClick={onCancel} testId="word-cancel-all">{t('common.cancel')}</QButton>
        <QButton variant="primary" agentConfirm={title} testId="word-confirm-all"
          disabled={!valid || !report.replacements} onClick={onApply}>
          {valid ? tp('edit.applyChangesCount', report.replacements) : t('common.apply')}
        </QButton>
      </>}>
      <p className={styles.confirmText}>
        {t('words.replaceAllConfirmBody', { word: options.find, replacement: options.replace ?? '' })}
      </p>
      <p>{t('common.colonPair', { a: t('edit.scope'), b: scopeName })}</p>
      {error || (data && !valid) ? <QFieldNote className={styles.error} text={t('words.scanError')} />
        : <QPendingSpinner pending={!data} variant="inline" label={t('common.loading')} />}
    </QDialog>
  );
}
