import { matchDictionaryForLanguage } from '@/client/dictionaryCatalog';
import { useDictionaries } from '@/features/useDictionaries';
import { useI18n } from '@/i18n';
import { languageName } from '@/i18n/languageName';
import { wordReviewLanguage } from '@/state/store/wordReviewSlice';
import { useStudioShallow, useStudioStoreApi } from '@/state/studioStore';
import { QButton, QCheckbox, QPendingSpinner } from '@/ui';
import { Check, Download, RefreshCw } from '@/ui/icons';
import { QFieldNote } from '@/ui/options/QOptionsFieldNote';
import type { ProofingReviewBodyProps } from './ProofingReviewFrame';
import styles from './ReviewWords.module.css';

export function useWordDictionary() {
  const { t, formatNumber } = useI18n();
  const library = useDictionaries();
  const { language, chosen, checks } = useStudioShallow((s) => ({
    language: wordReviewLanguage(s),
    chosen: s.editTool.wordDictionaryId, checks: s.editTool.wordChecks,
  }));
  const match = matchDictionaryForLanguage(language, library.installed, library.catalog ?? []);
  const selected = chosen === undefined ? match.installed : library.installed.find((d) => d.id === chosen);
  const active = checks.include_unknown_words ? selected : undefined;
  const count = [checks.include_artifacts, checks.include_source_markers, active].filter(Boolean).length;
  return {
    ...library, language, checks, starter: match.starter, selected, dictionaryId: active?.id ?? null,
    summary: formatNumber(count, 0),
    label: active?.name ?? t(library.installed.length ? 'words.spellingOff' : 'words.addSpelling'),
  };
}

interface WordSettingsProps {
  dictionary: ReturnType<typeof useWordDictionary>;
  slots: ProofingReviewBodyProps<'words'>['slots'];
}

export function WordReviewRules({ dictionary, slots }: WordSettingsProps) {
  const { t } = useI18n();
  const store = useStudioStoreApi();
  const { checks, selected, installed, pending } = dictionary;
  const toggle = (key: keyof typeof checks, value: boolean) =>
    store.getState().patchEditTool({ wordChecks: { ...checks, [key]: value } });
  return (
    <div className={styles.rules} data-q-slot="word-rules">
      <QCheckbox label={t('words.artifacts')} checked={checks.include_artifacts} disabled={slots.applying}
        onChange={(value) => toggle('include_artifacts', value)} />
      <QCheckbox label={t('words.markers')} checked={checks.include_source_markers} disabled={slots.applying}
        onChange={(value) => toggle('include_source_markers', value)} />
      {installed.length > 0 && (
        <QCheckbox label={t('words.unknown')} disabled={slots.applying || !selected || !!pending}
          checked={!!selected && checks.include_unknown_words}
          onChange={(value) => toggle('include_unknown_words', value)} />
      )}
      {!selected && <p className={styles.note}>{t('words.needDictionary')}</p>}
      <p className={styles.note}>{t('words.expectation')}</p>
    </div>
  );
}

export function WordDictionaryPanel({ dictionary, slots }: WordSettingsProps) {
  const { t, locale } = useI18n();
  const store = useStudioStoreApi();
  const {
    language, installed, dictionaryId, starter, reading, pending, download, failure, readError, offline, retry, catalog,
  } = dictionary;
  const changeLanguage = () => slots.dialog.requestCloseAnd(() => {
    const s = store.getState();
    s.setRibbonTab('design');
    s.setBookOptionsOpen(true, { returnToProofing: true });
    s.pulseSpotlight('[data-field="language"]', t('bookOpt.language'));
  });
  const choose = (wordDictionaryId: string) => {
    const { editTool, patchEditTool } = store.getState();
    patchEditTool({
      wordDictionaryId,
      wordChecks: { ...editTool.wordChecks, include_unknown_words: true },
    });
  };
  const manage = () => slots.dialog.requestCloseAnd(() =>
    store.getState().setAssetsOpen(true, { initialTab: 'dictionaries', returnToProofing: true }));
  const busy = slots.applying || reading || !!pending;
  return (
    <div className={styles.rules} data-q-slot="word-dictionaries">
      <div className={`${styles.dictionaryRow} ${styles.languageRow}`}>
        <span>{t('words.bookLanguage')}</span>
        {language && <bdi>{languageName(language, locale)}</bdi>}
        <QButton variant="secondary" size="xs" disabled={slots.applying || !!pending} onClick={changeLanguage}
          testId="word-language" title={t('words.languageTip')} ariaLabel={t('words.languageTip')}>
          {t(language ? 'common.change' : 'words.unset')}
        </QButton>
      </div>
      <QPendingSpinner pending={reading || (!catalog && !offline)} variant="inline" label={t('common.loading')} />
      {installed.map(({ id, name }) => (
        <div className={styles.dictionaryRow} key={id} data-testid={'word-dictionary-' + id}>
          <bdi data-q-user-text="">{name}</bdi>
          {id === dictionaryId ? (
            <span role="status" className={styles.selected}><Check size={14} />{t('words.selectedDictionary')}</span>
          ) : (
            <QButton variant="secondary" size="xs" disabled={busy} onClick={() => choose(id)}
              ariaLabel={t('common.colonPair', { a: t('words.useDictionary'), b: name })}>
              {t('words.useDictionary')}
            </QButton>
          )}
        </div>
      ))}
      {starter && !reading && (
        <QButton variant="secondary" size="xs" icon={failure ? <RefreshCw size={14} /> : <Download size={14} />}
          testId="word-download" title={t('words.downloadTip')} disabled={busy} busy={pending === starter.id}
          onClick={async () => {
            const result = await download(starter);
            if (result) choose(result.dictionary.id);
          }}>
          {failure ? t('common.colonPair', { a: t('words.retryDownload'), b: starter.name })
            : t('words.download', { name: starter.name })}
        </QButton>
      )}
      <QFieldNote className={styles.error} text={failure?.message ?? readError} />
      {offline && <p role="status" className={styles.note}>{t('dict.offline')}</p>}
      {(offline || readError) && (
        <QButton size="xs" icon={<RefreshCw size={14} />} disabled={busy} onClick={retry}>
          {t('words.retryDownload')}
        </QButton>
      )}
      <QButton variant="ghost" size="xs" disabled={slots.applying || !!pending} title={t('words.manageTip')}
        testId="word-manage" onClick={manage}>{t('words.manage')}</QButton>
    </div>
  );
}
