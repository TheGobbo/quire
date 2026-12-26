import { useEffect, useMemo, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import { matchDictionaryForLanguage } from '@/client/dictionaryCatalog';
import type { SegmentScanOptions } from '@/client/types';
import { useDictionaries } from '@/features/useDictionaries';
import { useI18n } from '@/i18n';
import { languageName } from '@/i18n/languageName';
import { useStudioShallow, useStudioStoreApi } from '@/state/studioStore';
import { QButton, QCheckbox, QInput, QPendingSpinner, QSelect } from '@/ui';
import { ChevronDown, ChevronRight, Download } from '@/ui/icons';
import { QFieldNote } from '@/ui/options/QOptionsFieldNote';
import { EditScope, useEditScopeIds } from './EditScope';
import {
  ProofingDraftsNote, ProofingRescanButton, type ProofingReviewBodyProps, useProofingKeys,
} from './ProofingReviewFrame';
import { wordGroupKey, WordReviewRow } from './WordReviewRow';
import { useWordPages } from './useWordPages';
import styles from './ReviewWords.module.css';

export default function ReviewWordsBody({ tool, slots }: ProofingReviewBodyProps<'words'>) {
  const { t, tp, locale, formatNumber } = useI18n();
  const store = useStudioStoreApi();
  const { header, footer, mobileSwitcher, applying, setApplying, dialog } = slots;
  const body = useProofingKeys(tool, slots);
  const {
    client, projectGen, language, version, skips, accepted, refreshAccepted, rescanToken,
  } = useStudioShallow((s) => ({
    client: s.client, projectGen: s.projectGen, version: s.structure?.state_version,
    language: s.volumeSettings?.layout.language ?? s.structure?.language ??
      s.structure?.detected_language ?? s.volumeSettings?.language?.typeset,
    skips: s.editTool.wordSkips, rescanToken: s.editTool.rescanToken,
    accepted: s.acceptedWords, refreshAccepted: s.refreshAcceptedWords,
  }));
  const {
    installed: packs, catalog, reading, pending: installing, failure, readError, offline, download,
  } = useDictionaries();
  const [chosen, choose] = useState<string>();
  const { dictionaryId, starter } = useMemo(() => {
    const match = matchDictionaryForLanguage(language, packs, catalog ?? []);
    const selected = chosen === undefined ? match.installed : packs.find((d) => d.id === chosen);
    return { dictionaryId: selected?.id ?? null, starter: match.starter };
  }, [language, packs, catalog, chosen]);
  const [checks, setChecks] = useState<SegmentScanOptions>({
    include_artifacts: true, include_source_markers: true, include_unknown_words: true,
  });
  const [filter, setFilter] = useState('');
  const [pass, rescan] = useState(0);
  const scope = useEditScopeIds();
  const scan = useMemo(() => scope === null ? null : ({
    ...checks, include_unknown_words: !!dictionaryId && checks.include_unknown_words, scope_node_ids: scope,
  }), [scope, checks, dictionaryId]);
  const query = useMemo(
    () =>
      client && scan && !reading
        ? { client, scan, dictionaryId, filter, version, pass, rescanToken, projectGen }
        : null,
    [client, scan, reading, dictionaryId, filter, version, pass, rescanToken, projectGen],
  );
  const { result, pending, error, loadMore } = useWordPages(query,
    (q, offset) => q.client.reviewWords({ ...q.scan, filter: q.filter, offset, limit: 20 }, q.dictionaryId),
    (page) => page.groups, filter ? 180 : 0,
  );
  const report = result?.page;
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
  async function change(word: string, restore = false) {
    const s = store.getState();
    if (writing.current || s.projectGen !== projectGen || version === undefined) return;
    writing.current = true;
    setApplying(true);
    try {
      const result = await (restore ? s.removeAcceptedWords : s.acceptWords)([word], version);
      if (!result && store.getState().projectGen === projectGen) rescan((n) => n + 1);
    } finally {
      writing.current = false;
      setApplying(false);
    }
  }
  const options = () => dialog.requestCloseAnd(() => {
    const s = store.getState();
    s.setRibbonTab('design');
    s.setBookOptionsOpen(true);
    s.pulseSpotlight('[data-field="language"]', t('bookOpt.language'));
  });
  const manage = () => dialog.requestCloseAnd(() =>
    store.getState().setAssetsOpen(true, { initialTab: 'dictionaries', returnToProofing: true }));
  const skipped = new Set(skips);
  const rows = result?.items.filter((g) => !skipped.has(wordGroupKey(g)));
  const invalid = error || (report && report.state_version !== version);

  return (
    <>
      {header && createPortal(
        <ProofingRescanButton tool={tool} refreshing={pending} onRescan={() => rescan((n) => n + 1)} />, header,
      )}
      {footer && createPortal(
        <QButton variant="secondary" size="sm" dialogDismiss disabled={applying}
          testId="btn-edit-review-close" onClick={dialog.requestClose}>{t('common.close')}</QButton>, footer,
      )}
      <div ref={body} className={styles.body}>
        {mobileSwitcher}
        <div className={styles.columns}>
          <div className={styles.controls}>
            <p className={styles.intro}>{t('words.expectation')}</p>
            <div className={styles.row}>
              <span>{t('bookOpt.language')}</span>
              <QButton variant="secondary" size="xs" disabled={applying} onClick={options} testId="word-language">
                {language ? languageName(language, locale) : t('words.unset')}
              </QButton>
            </div>
            <QSelect label={t('words.dictionary')} testId="word-dictionary" value={dictionaryId ?? ''}
              disabled={reading || !!installing} onChange={choose}
              options={[{ value: '', label: t('words.none') }, ...packs.map((d) =>
                ({ value: d.id, label: d.name }))]} />
            <div className={styles.row}>
              {starter && !reading && (
                <QButton variant="secondary" size="sm" icon={<Download size={14} />} testId="word-download"
                  busy={!!installing} onClick={async () => {
                    const result = await download(starter);
                    if (result) choose(result.dictionary.id);
                  }}>
                  {t('words.download', { name: starter.name })}
                </QButton>
              )}
              <QButton variant="ghost" size="sm" disabled={applying || !!installing}
                testId="word-manage" onClick={manage}>{t('words.manage')}</QButton>
            </div>
            <QFieldNote className={styles.error} text={failure?.message ?? readError} />
            {offline && <p className={styles.note}>{t('dict.offline')}</p>}
            <div className={styles.checks}>
              <QCheckbox label={t('words.artifacts')} checked={checks.include_artifacts}
                onChange={(include_artifacts) => setChecks({ ...checks, include_artifacts })} />
              <QCheckbox label={t('words.markers')} checked={checks.include_source_markers}
                onChange={(include_source_markers) => setChecks({ ...checks, include_source_markers })} />
              <QCheckbox label={t('words.unknown')} disabled={!dictionaryId}
                checked={!!dictionaryId && checks.include_unknown_words}
                onChange={(include_unknown_words) => setChecks({ ...checks, include_unknown_words })} />
              {!dictionaryId && <p className={styles.note}>{t('words.needDictionary')}</p>}
            </div>
            <EditScope />
            <ProofingDraftsNote dialog={dialog} />
            <QInput type="search" ariaLabel={t('words.filter')} placeholder={t('words.filter')}
              value={filter} onChange={setFilter} testId="word-filter" />
            {acceptedWords && (
              <div>
                <QButton size="sm" variant="ghost" ariaExpanded={open}
                  icon={open ? <ChevronDown size={14} /> : <ChevronRight size={14} />}
                  onClick={() => setOpen(!open)} testId="accepted-words">
                  {t('words.accepted', { count: formatNumber(acceptedWords.total, 0) })}
                </QButton>
                {open && acceptedWords.words.map((word) => (
                  <div key={word} className={styles.row}>
                    <bdi>{word}</bdi>
                    <QButton size="xs" variant="secondary" disabled={applying} onClick={() => void change(word, true)}>
                      {t('edit.restore')}
                    </QButton>
                  </div>
                ))}
              </div>
            )}
            <QFieldNote className={styles.error} text={failedRead && !acceptedWords ? t('words.scanError') : null} />
          </div>
          <section className={styles.results} aria-label={t('words.title')}>
            <QFieldNote className={styles.error} text={invalid ? t('words.scanError') : null} />
            {!scan ? <p className={styles.note}>{t('edit.tip.pickChapterFirst')}</p>
              : !invalid && report && rows && (
                <>
                  <div className={styles.summary} role="status">
                    <span>{t('words.summary', {
                      scanned: formatNumber(report.total_words_scanned, 0), groups: formatNumber(report.total_groups, 0),
                      hits: formatNumber(report.total_occurrences, 0),
                    })}</span>
                    {report.skipped_code_blocks > 0 && <span>{tp('words.code', report.skipped_code_blocks)}</span>}
                    {skips.length > 0 && (
                      <QButton size="xs" variant="ghost" onClick={() => store.getState().patchEditTool({ wordSkips: [] })}>
                        {t('words.reset', { count: skips.length })}
                      </QButton>
                    )}
                  </div>
                  {!rows.length && !report.has_more && <p className={styles.note}>{t('words.empty')}</p>}
                  {rows.map((group) => (
                    <WordReviewRow key={wordGroupKey(group)} group={group} scan={scan}
                      version={report.state_version} dictionaryId={dictionaryId} applying={applying}
                      dialog={dialog} accept={(word) => void change(word)} />
                  ))}
                  {report.has_more && (
                    <QButton size="sm" variant="secondary" busy={pending} onClick={loadMore}>{t('words.more')}</QButton>
                  )}
                </>
              )}
            <QPendingSpinner pending={pending && !report} variant="inline" label={t('common.loading')} />
          </section>
        </div>
      </div>
    </>
  );
}
