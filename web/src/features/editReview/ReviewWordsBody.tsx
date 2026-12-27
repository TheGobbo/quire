import { useEffect, useRef, useState } from 'react';
import type { AcceptedWordsReport, ReplaceReport } from '@/client/types';
import { useI18n } from '@/i18n';
import { useStudioShallow, useStudioStoreApi } from '@/state/studioStore';
import { QButton, QInput, QPendingSpinner } from '@/ui';
import { ChevronDown, ChevronRight } from '@/ui/icons';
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

export default function ReviewWordsBody({ tool, slots }: ProofingReviewBodyProps<'words'>) {
  const { t, tp, formatNumber } = useI18n();
  const store = useStudioStoreApi();
  const { applying, setApplying, dialog, compact } = slots;
  const { projectGen, version, editTool, patch, accepted, refreshAccepted } = useStudioShallow((s) => ({
    projectGen: s.projectGen, version: s.structure?.state_version, editTool: s.editTool, patch: s.patchEditTool,
    accepted: s.acceptedWords, refreshAccepted: s.refreshAcceptedWords,
  }));
  const { wordFilter, wordSkips, wordRulesOpen } = editTool;
  const dictionary = useWordDictionary();
  const [pass, rescan] = useState(0);
  const { scan, group, position, rows, report, invalid, pending, loadMore, select } =
    useWordGroups(dictionary.dictionaryId, dictionary.reading, pass, applying);
  const list = useReviewList(null);
  useRevealHit(list, group ? rows.indexOf(group) : -1);
  const [open, setOpen] = useState(false);
  const [failedRead, setFailedRead] = useState(false);
  const acceptedWords = accepted && accepted.state_version === version ? accepted : null;
  useEffect(() => {
    let current = true;
    if (!acceptedWords) void refreshAccepted().then((ok) => {
      if (current) setFailedRead(!ok);
    }).catch(() => { if (current) setFailedRead(true); });
    return () => { current = false; };
  }, [acceptedWords, refreshAccepted, version, projectGen, pass]);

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

  const key = group && wordGroupKey(group);
  const [custom, setCustom] = useState<{ key: string; value: string }>();
  const empty = !scan ? t('edit.tip.pickChapterFirst') : invalid ? t('words.scanError')
    : report && !report.has_more ? t('words.empty') : <QPendingSpinner pending variant="inline" label={t('common.loading')} />;
  return (
    <ProofingReviewFrame
      slots={slots}
      tool={tool}
      intro={<p className={styles.intro}>{t('words.expectation')}</p>}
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
      <div className={styles.filters}>
        <QInput type="search" ariaLabel={t('words.filter')} placeholder={t('words.filter')} testId="word-filter"
          value={wordFilter} onChange={(wordFilter) => patch({ wordFilter, wordGroupIndex: 0 })} />
        {report && (
          <div className={styles.note} role="status">
            {t('words.summary', {
              scanned: formatNumber(report.total_words_scanned, 0), groups: formatNumber(report.total_groups, 0),
              hits: formatNumber(report.total_occurrences, 0),
            })}
            {report.skipped_code_blocks > 0 && ' · ' + tp('words.code', report.skipped_code_blocks)}
          </div>
        )}
        <div className={styles.row}>
          {acceptedWords && (
            <QButton size="xs" variant="ghost" ariaExpanded={open} title={t('words.allowedTip')}
              icon={open ? <ChevronDown size={14} /> : <ChevronRight size={14} />}
              onClick={() => setOpen(!open)} testId="accepted-words">
              {t('words.accepted', { count: formatNumber(acceptedWords.total, 0) })}
            </QButton>
          )}
          {wordSkips.length > 0 && (
            <QButton size="xs" variant="ghost" title={t('words.resetTip')} testId="word-show-hidden"
              onClick={() => patch({ wordSkips: [] })}>
              {t('words.reset', { count: formatNumber(wordSkips.length, 0) })}
            </QButton>
          )}
        </div>
        {open && acceptedWords && acceptedWords.total > 0 && (
          <div className={styles.allowed}>
            {acceptedWords.words.map((word) => (
              <div key={word} className={styles.row}>
                <bdi>{word}</bdi>
                <QButton size="xs" variant="secondary" disabled={applying} title={t('words.restoreTip')}
                  onClick={() => write(() => store.getState().removeAcceptedWords([word], acceptedWords.state_version))}>
                  {t('edit.restore')}
                </QButton>
              </div>
            ))}
          </div>
        )}
        <QFieldNote className={styles.error} text={failedRead && !acceptedWords ? t('words.scanError') : null} />
      </div>
      <ProofingReviewList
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
    </ProofingReviewFrame>
  );
}
