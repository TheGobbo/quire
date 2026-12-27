import { useEffect, useRef, useState } from 'react';
import type { AcceptedWordsReport, ReplaceReport } from '@/client/types';
import { useI18n } from '@/i18n';
import { useStudioShallow, useStudioStoreApi } from '@/state/studioStore';
import { QButton, QInput, QPendingSpinner, QSegmentedControl } from '@/ui';
import { QFieldNote } from '@/ui/options/QOptionsFieldNote';
import {
  ProofingDraftsNote, ProofingReviewFrame, ProofingReviewList, type ProofingReviewBodyProps,
} from './ProofingReviewFrame';
import { useReviewList, useRevealHit } from './proofingReviewHooks';
import { useWordDictionary, WordReviewRules } from './WordReviewRules';
import { WordReviewRow } from './WordReviewRow';
import { WordReviewPreview } from './WordReviewPreview';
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
  const { projectGen, version, maxFilterChars, editTool, patch, accepted, refreshAccepted } = useStudioShallow((s) => ({
    projectGen: s.projectGen,
    version: s.structure?.state_version,
    maxFilterChars: s.structure?.bounds.edit.max_word_filter_chars
      ?? s.volumeSettings?.bounds.edit.max_word_filter_chars,
    editTool: s.editTool,
    patch: s.patchEditTool,
    accepted: s.acceptedWords,
    refreshAccepted: s.refreshAcceptedWords,
  }));
  const { wordFilter, wordSkips, wordRulesOpen } = editTool;
  const dictionary = useWordDictionary();
  const [pass, rescan] = useState(0);
  const { scan, group, position, rows, report, invalid, pending, loadMore, select } =
    useWordGroups(dictionary.dictionaryId, dictionary.reading, pass, applying);
  const list = useReviewList(null);
  const [listView, setListView] = useState<'flagged' | 'allowed'>('flagged');
  useRevealHit(list, listView === 'flagged' && group ? rows.indexOf(group) : -1);
  const [failedReadKey, setFailedReadKey] = useState<string | null>(null);
  const [clearRetry, setClearRetry] = useState(0);
  const [filterEpoch, setFilterEpoch] = useState(0);
  const acceptedWords = accepted && accepted.state_version === version ? accepted : null;
  const prevAllowedTotal = useRef<number | null>(null);
  const filterSeq = useRef(0);
  const [filteredReport, setFilteredReport] = useState<{
    key: string; version: number; words: string[]; total: number; error: boolean;
  } | null>(null);
  // Track the book-level accepted total per revision independently of any active filter query
  // so clearing a successful filtered query after an earlier failed unfiltered read never drops
  // the tab badge back to 0.
  const [confirmedTotal, setConfirmedTotal] = useState<{
    gen: number; version: number; total: number;
  } | null>(null);
  const trimmedFilter = wordFilter.trim();
  const readKey = `${projectGen}:${version ?? ''}:${pass}:${clearRetry}`;
  const filterRequestKey = `${projectGen}:${version ?? ''}:${pass}:${filterEpoch}:${trimmedFilter}`;
  const failedRead = failedReadKey === readKey;
  useEffect(() => {
    prevAllowedTotal.current = null;
  }, [projectGen]);
  useEffect(() => {
    let current = true;
    if (!acceptedWords) void refreshAccepted().then((ok) => {
      if (current) setFailedReadKey(ok ? null : readKey);
    }).catch(() => { if (current) setFailedReadKey(readKey); });
    return () => { current = false; };
  }, [acceptedWords, refreshAccepted, readKey]);

  // Delegate non-empty Allowed filtering to core (`listAcceptedWords(filter)`) so both lists
  // share the exact same canonicalization (soft hyphens, curly apostrophes, Unicode NFC).
  useEffect(() => {
    if (listView !== 'allowed' || !trimmedFilter || version === undefined) return;
    const client = store.getState().client;
    if (!client) return;
    const seq = ++filterSeq.current;
    const keyForReq = filterRequestKey;
    let active = true;
    void client.listAcceptedWords(trimmedFilter).then((res) => {
      if (!active || seq !== filterSeq.current) return;
      const now = store.getState();
      if (now.projectGen !== projectGen) return;
      const known = now.structure?.state_version;
      if (known !== undefined && res.state_version > known) {
        void now.reconcileWordReviewVersion(res.state_version);
        return;
      }
      if (known !== res.state_version) return;
      setConfirmedTotal({ gen: projectGen, version: res.state_version, total: res.total });
      setFilteredReport({
        key: keyForReq,
        version: res.state_version,
        words: res.words,
        total: res.total,
        error: false,
      });
    }).catch(() => {
      if (active && seq === filterSeq.current) {
        setFilteredReport({ key: keyForReq, version, words: [], total: 0, error: true });
      }
    });
    return () => { active = false; };
  }, [listView, trimmedFilter, version, projectGen, filterRequestKey, store, acceptedWords]);

  const matchingFilter = filteredReport?.key === filterRequestKey ? filteredReport : null;
  const revisionTotal = confirmedTotal?.gen === projectGen && confirmedTotal.version === version
    ? confirmedTotal.total : null;
  const confirmedAllowedTotal = acceptedWords?.total ?? revisionTotal;
  useEffect(() => {
    if (confirmedAllowedTotal === null) return;
    if (listView === 'allowed' && prevAllowedTotal.current !== null && prevAllowedTotal.current > 0 && confirmedAllowedTotal === 0) {
      setListView('flagged');
    }
    prevAllowedTotal.current = confirmedAllowedTotal;
  }, [confirmedAllowedTotal, listView]);
  const filterReady = !trimmedFilter || (matchingFilter !== null && !matchingFilter.error);
  const failedFilter = matchingFilter?.error === true;
  const filteredAllowed = !trimmedFilter
    ? (acceptedWords?.words ?? [])
    : filterReady ? matchingFilter!.words : [];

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
    const targetVersion = acceptedWords?.state_version ?? (matchingFilter && !matchingFilter.error ? matchingFilter.version : undefined);
    if (targetVersion === undefined) return;
    await write(() => store.getState().removeAcceptedWords([word], targetVersion));
  };

  const key = group && wordGroupKey(group);
  const [custom, setCustom] = useState<{ key: string; value: string }>();
  const empty = !scan ? t('edit.tip.pickChapterFirst') : invalid ? t('words.scanError')
    : report && !report.has_more ? t('words.empty') : <QPendingSpinner pending variant="inline" label={t('common.loading')} />;
  const allowedCount = confirmedAllowedTotal ?? 0;
  const allowedEmpty = trimmedFilter
    ? !filterReady
      ? failedFilter ? t('words.scanError') : <QPendingSpinner pending variant="inline" label={t('common.loading')} />
      : allowedCount > 0 ? t('words.allowedNoMatch') : t('words.allowedEmpty')
    : !acceptedWords
      ? failedRead ? t('words.scanError') : <QPendingSpinner pending variant="inline" label={t('common.loading')} />
      : t('words.allowedEmpty');
  return (
    <ProofingReviewFrame
      slots={slots}
      tool={tool}
      scopeNote={<ProofingDraftsNote dialog={dialog} />}
      rules={<WordReviewRules dictionary={dictionary} slots={slots} />}
      rulesSummary={dictionary.summary}
      rulesOpen={wordRulesOpen ?? !compact}
      setRulesOpen={(wordRulesOpen) => patch({ wordRulesOpen })}
      showingPreview={list.preview}
      setPreview={list.setPreview}
      refreshing={pending}
      onRescan={() => rescan((n) => n + 1)}
      primaryAction={null}
      preview={group && key && report && scan && (!compact || list.preview) ? (
        <WordReviewPreview key={key} group={group} index={position} version={report.state_version}
          dictionaryId={dictionary.dictionaryId} scan={scan} slots={slots} list={list} write={write}
          custom={custom?.key === key ? custom.value : undefined}
          setCustom={(value) => setCustom({ key, value })} />
      ) : <div className={styles.empty}>{empty}</div>}
    >
      <div className={styles.listToolbar}>
        <div className={styles.listBar}>
          <QSegmentedControl
            value={listView}
            onChange={(next) => {
              if (next === 'allowed' && listView !== 'allowed') setFilterEpoch((n) => n + 1);
              setListView(next);
            }}
            ariaLabel={t('words.listViewAria')}
            options={[
              { value: 'flagged', label: t('words.tabFlagged'), testId: 'word-list-flagged' },
              {
                value: 'allowed',
                label: t('words.accepted', { count: formatNumber(allowedCount, 0) }),
                title: t('words.allowedTip'),
                testId: 'accepted-words',
              },
            ]}
          />
          {listView === 'flagged' && wordSkips.length > 0 && (
            <QButton size="xs" variant="ghost" title={t('words.resetTip')} testId="word-show-hidden"
              onClick={() => patch({ wordSkips: [] })}>
              {t('words.reset', { count: formatNumber(wordSkips.length, 0) })}
            </QButton>
          )}
        </div>
        <QInput type="search" ariaLabel={t('words.filter')} placeholder={t('words.filter')} testId="word-filter"
          disabled={maxFilterChars === undefined}
          value={wordFilter}
          onChange={(next) => {
            if (maxFilterChars === undefined) return;
            const bounded = clampUnicodeScalars(next, maxFilterChars);
            if (trimmedFilter.length > 0 && bounded.trim().length === 0 && !acceptedWords) {
              setClearRetry((n) => n + 1);
            }
            if (bounded.trim() !== trimmedFilter) {
              setFilterEpoch((n) => n + 1);
            }
            patch({ wordFilter: bounded, wordGroupIndex: 0 });
          }} />
        {listView === 'flagged' && report && (
          <div className={styles.note} role="status" title={tp('words.scannedTip', report.total_words_scanned, { count: formatNumber(report.total_words_scanned, 0) })}>
            {tp('words.groups', report.total_groups, { count: formatNumber(report.total_groups, 0) })}
            {' · '}
            {tp('words.hits', report.total_occurrences, { count: formatNumber(report.total_occurrences, 0) })}
            {report.skipped_code_blocks > 0 && ' · ' + tp('words.code', report.skipped_code_blocks)}
          </div>
        )}
        <QFieldNote
          className={styles.error}
          text={
            failedRead && !acceptedWords && !(listView === 'allowed' && trimmedFilter && matchingFilter && !matchingFilter.error)
              ? t('words.scanError')
              : null
          }
        />
      </div>
      {listView === 'flagged' ? (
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
              <WordReviewRow group={row} selected={row === group} onSelect={() => { select(row); list.arrive(); }} />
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
          rows={filteredAllowed}
          rowHeight={40}
          role="list"
          ariaLabel={t('words.accepted', { count: formatNumber(allowedCount, 0) })}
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
