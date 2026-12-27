import { useId, useLayoutEffect, useRef, useState } from 'react';
import type { AcceptedWordsReport, ReplaceReport } from '@/client/types';
import { useI18n } from '@/i18n';
import { useStudioShallow, useStudioStoreApi } from '@/state/studioStore';
import { QButton, QInput, QPendingSpinner, QSegmentedControl } from '@/ui';
import { Search, X } from '@/ui/icons';
import { QFieldNote } from '@/ui/options/QOptionsFieldNote';
import {
  ProofingDraftsNote, ProofingReviewFrame, ProofingReviewList, type ProofingReviewBodyProps,
} from './ProofingReviewFrame';
import { useReviewList, useReviewRules, useRevealHit } from './proofingReviewHooks';
import { useWordDictionary, WordDictionaryPanel, WordReviewRules } from './WordReviewRules';
import { WordReviewRow } from './WordReviewRow';
import { WordReviewPreview } from './WordReviewPreview';
import { useAllowedWords } from './useAllowedWords';
import { useWordHistory } from './useWordHistory';
import { useWordGroups, wordGroupKey } from './useWordPages';
import styles from './ReviewWords.module.css';

/**
 * Clamps a string to at most `maxScalars` Unicode scalar values, matching Rust's
 * `str::chars().count()` without counting UTF-16 code units or splitting surrogate pairs.
 */
function clampUnicodeScalars(value: string, maxScalars: number): string {
  if (value.length <= maxScalars) return value;
  let count = 0;
  let end = 0;
  for (const ch of value) {
    if (count >= maxScalars) return value.slice(0, end);
    count += 1;
    end += ch.length;
  }
  return value;
}

export default function ReviewWordsBody({ tool, slots }: ProofingReviewBodyProps<'words'>) {
  const { t, tp, formatNumber } = useI18n();
  const store = useStudioStoreApi();
  const { applying, setApplying, dialog, compact } = slots;
  const { projectGen, version, maxFilterChars, editTool, patch } = useStudioShallow((s) => ({
    projectGen: s.projectGen,
    version: s.structure?.state_version,
    maxFilterChars: s.structure?.bounds.edit.max_word_filter_chars
      ?? s.volumeSettings?.bounds.edit.max_word_filter_chars,
    editTool: s.editTool,
    patch: s.patchEditTool,
  }));
  const { wordFilter, wordSkips } = editTool;
  const rules = useReviewRules();
  const filterId = useId();
  const filterRef = useRef<HTMLInputElement>(null);
  const filterButton = useRef<HTMLSpanElement>(null);
  const [filterOpen, setFilterOpen] = useState(Boolean(wordFilter));
  useLayoutEffect(() => {
    if (filterOpen) filterRef.current?.focus();
  }, [filterOpen]);
  const dictionary = useWordDictionary();
  const [pass, rescan] = useState(0);
  const { scan, group, position, rows, report, reviewCount, invalid, pending, loadMore, select } =
    useWordGroups(dictionary.dictionaryId, dictionary.reading, pass, applying);
  const list = useReviewList(null);
  const allowed = useAllowedWords(wordFilter.trim(), pass);
  const { history, hide, showHidden } = useWordHistory();
  useRevealHit(list, allowed.view === 'flagged' && group ? rows.indexOf(group) : -1);

  const writing = useRef(false);
  async function write(action: () => Promise<AcceptedWordsReport | ReplaceReport | null>) {
    const before = store.getState();
    if (writing.current || before.projectGen !== projectGen || before.editTool !== editTool ||
      version === undefined || before.structure?.state_version !== version) return;
    writing.current = true;
    setApplying(true);
    try {
      const result = await action();
      const now = store.getState();
      if (now.projectGen !== projectGen || now.activeModal !== before.activeModal || now.editTool !== editTool) return;
      // A refreshed list owns the next selection. A lost reply may already have refreshed
      // the book, so re-read an unchanged revision without ever replaying the write.
      if (!result || result.state_version !== now.structure?.state_version || result.state_version === version) {
        if (now.structure?.state_version === version) rescan((n) => n + 1);
      }
    } finally {
      writing.current = false;
      setApplying(false);
    }
  }

  const restoreAllowed = async (word: string) => {
    const targetVersion = allowed.report?.state_version;
    if (targetVersion === undefined) return;
    await write(() => store.getState().removeAcceptedWords([word], targetVersion));
  };

  const key = group && wordGroupKey(group);
  // Disabling or removing a decision button can strand focus on BODY. Keep the next
  // shortcut inside Proofing without taking focus from a field or nested confirmation.
  useLayoutEffect(() => {
    if (!applying && document.activeElement === document.body) {
      filterButton.current?.closest<HTMLElement>('[role="dialog"]')?.focus({ preventScroll: true });
    }
  }, [applying, key]);
  const [custom, setCustom] = useState(editTool.returnToWords?.draft);
  const { setPreview } = list;
  useLayoutEffect(() => {
    const origin = editTool.returnToWords;
    if (!origin) return;
    if (origin.draft.version === version && origin.draft.key === editTool.wordSelectedKey) setPreview(true);
    patch({ returnToWords: undefined });
  }, [editTool.returnToWords, editTool.wordSelectedKey, version, setPreview, patch]);
  const updateFilter = (next: string) => {
    if (maxFilterChars === undefined) return;
    const bounded = clampUnicodeScalars(next, maxFilterChars);
    if (wordFilter.trim() && !bounded.trim()) allowed.retryOnClear();
    patch({ wordFilter: bounded, wordGroupIndex: 0 });
  };
  const closeFilter = () => {
    if (wordFilter) updateFilter('');
    setFilterOpen(false);
    filterButton.current?.querySelector('button')?.focus();
  };
  const empty = !scan ? t('edit.tip.pickChapterFirst') : invalid ? t('words.scanError')
    : report && !report.has_more ? t('words.empty') : <QPendingSpinner pending variant="inline" label={t('common.loading')} />;
  const scanSummary = report && [
    tp('words.groups', report.total_groups, { count: formatNumber(report.total_groups, 0) }),
    tp('words.hits', report.total_occurrences, { count: formatNumber(report.total_occurrences, 0) }),
    tp('words.scannedTip', report.total_words_scanned, { count: formatNumber(report.total_words_scanned, 0) }),
  ].join(' · ');
  const allowedEmpty = allowed.error ? t('words.scanError')
    : !allowed.report ? <QPendingSpinner pending variant="inline" label={t('common.loading')} />
    : t(allowed.count > 0 ? 'words.allowedNoMatch' : 'words.allowedEmpty');
  return (
    <ProofingReviewFrame
      slots={slots}
      tool={tool}
      scopeNote={<ProofingDraftsNote dialog={dialog} />}
      rules={<WordReviewRules dictionary={dictionary} slots={slots} />}
      rulesSummary={dictionary.summary}
      {...rules}
      dictionary={{ label: dictionary.label, content: <WordDictionaryPanel dictionary={dictionary} slots={slots} /> }}
      showingPreview={list.preview}
      setPreview={list.setPreview}
      refreshing={pending}
      onRescan={() => rescan((n) => n + 1)}
      onHistory={history}
      primaryAction={null}
      preview={group && key && report && scan && (!compact || list.preview) ? (
        <WordReviewPreview key={key} group={group} index={position} version={report.state_version}
          dictionaryId={dictionary.dictionaryId} scan={scan} slots={slots} list={list} write={write}
          onHide={() => hide(key, group.word, report.state_version)}
          replacement={custom?.key === key && custom.version === report.state_version ? custom.value : ''}
          setCustom={(value) => setCustom({ key, value, version: report.state_version })} />
      ) : <div className={styles.empty}>{empty}</div>}
    >
      <div className={styles.listToolbar}>
        <div className={styles.listBar}>
          <QSegmentedControl
            value={allowed.view}
            onChange={allowed.setView}
            ariaLabel={t('words.listViewAria')}
            options={[
              {
                value: 'flagged', testId: 'word-list-flagged',
                label: reviewCount === undefined ? t('words.tabFlagged')
                  : t('words.tabFlaggedCount', { count: formatNumber(reviewCount, 0) }),
                title: scanSummary,
              },
              {
                value: 'allowed',
                label: t('words.accepted', { count: formatNumber(allowed.count, 0) }),
                title: t('words.allowedTip'),
                testId: 'accepted-words',
              },
            ]}
          />
          <span ref={filterButton}>
            <QButton size="sm" variant="ghost" icon={filterOpen ? <X /> : <Search />}
              ariaLabel={t(filterOpen ? 'words.closeFilter' : 'words.filter')}
              title={t(filterOpen ? 'words.closeFilter' : 'words.filter')}
              testId="word-toggle-filter" ariaExpanded={filterOpen} ariaControls={filterOpen ? filterId : undefined}
              onClick={filterOpen ? closeFilter : () => setFilterOpen(true)} />
          </span>
        </div>
        {filterOpen && (
          <QInput id={filterId} inputRef={filterRef} type="search" ariaLabel={t('words.filter')}
            placeholder={t('words.filter')} testId="word-filter" disabled={maxFilterChars === undefined}
            value={wordFilter} onChange={updateFilter} onKeyDown={(event) => {
              if (event.key !== 'Escape' || event.nativeEvent.isComposing) return;
              event.preventDefault();
              event.stopPropagation();
              closeFilter();
            }} />
        )}
        {allowed.view === 'flagged' && report && (report.skipped_code_blocks > 0 || wordSkips.length > 0) && (
          <div className={styles.listBar}>
            {report.skipped_code_blocks > 0 && (
              <span className={styles.note} role="status">{tp('words.code', report.skipped_code_blocks)}</span>
            )}
            {wordSkips.length > 0 && (
              <QButton size="xs" variant="ghost" title={t('words.resetTip')} testId="word-show-hidden"
                onClick={showHidden}>
                {t('words.reset', { count: formatNumber(wordSkips.length, 0) })}
              </QButton>
            )}
          </div>
        )}
        {allowed.view === 'flagged' && allowed.error && (
          <QFieldNote className={styles.error} text={t('words.scanError')} />
        )}
      </div>
      {allowed.view === 'flagged' ? (
        <>
          <ProofingReviewList
            key="flagged"
            listRef={list.listRef}
            rows={rows}
            rowHeight={40}
            role="list"
            ariaLabel={t('words.title')}
            testId="word-groups"
            itemKey={wordGroupKey}
            empty={empty}
            renderRow={(row) => (
              <WordReviewRow group={row} selected={row === group} onSelect={() => {
                if (row !== group) setCustom(undefined);
                select(row);
                list.arrive();
              }} />
            )}
          />
          {report?.has_more && (
            <QButton size="xs" variant="ghost" busy={pending} onClick={loadMore} title={t('words.moreTip')}
              testId="word-load-more">{t('words.more')}</QButton>
          )}
        </>
      ) : (
        <ProofingReviewList
          key="allowed"
          listRef={list.listRef}
          rows={allowed.report?.words ?? []}
          rowHeight={40}
          role="list"
          ariaLabel={t('words.accepted', { count: formatNumber(allowed.count, 0) })}
          testId="word-allowed-list"
          itemKey={(word) => word}
          empty={allowedEmpty}
          renderRow={(word) => (
            <div className={styles.allowedRow} role="listitem">
              <bdi className={styles.allowedWord}>{word}</bdi>
              <QButton size="xs" variant="secondary" disabled={applying} title={t('words.restoreTip')}
                ariaLabel={t('words.restoreWordAria', { word })}
                onClick={() => void restoreAllowed(word)}>
                {t('edit.restore')}
              </QButton>
            </div>
          )}
        />
      )}
    </ProofingReviewFrame>
  );
}
