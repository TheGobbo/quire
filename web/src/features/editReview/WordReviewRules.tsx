import { matchDictionaryForLanguage } from '@/client/dictionaryCatalog';
import { useDictionaries } from '@/features/useDictionaries';
import { useI18n } from '@/i18n';
import { languageName } from '@/i18n/languageName';
import { useStudioShallow, useStudioStoreApi } from '@/state/studioStore';
import { QButton, QCheckbox, QSelect } from '@/ui';
import { Download } from '@/ui/icons';
import { QFieldNote } from '@/ui/options/QOptionsFieldNote';
import type { ProofingReviewBodyProps } from './ProofingReviewFrame';
import styles from './ReviewWords.module.css';

export function useWordDictionary() {
  const { t, tp } = useI18n();
  const library = useDictionaries();
  const { language, chosen, checks } = useStudioShallow((s) => ({
    language: s.volumeSettings?.layout.language ?? s.structure?.language ??
      s.structure?.detected_language ?? s.volumeSettings?.language?.typeset,
    chosen: s.editTool.wordDictionaryId, checks: s.editTool.wordChecks,
  }));
  const match = matchDictionaryForLanguage(language, library.installed, library.catalog ?? []);
  const selected = chosen === undefined ? match.installed : library.installed.find((d) => d.id === chosen);
  const count = [checks.include_artifacts, checks.include_source_markers, selected && checks.include_unknown_words]
    .filter(Boolean).length;
  const summary = selected ? selected.name + ' · ' + tp('words.checks', count)
    : count === 2 ? t('words.scanOnly') : count === 0 ? tp('words.checks', 0)
      : t(checks.include_artifacts ? 'words.artifacts' : 'words.markers');
  return { ...library, language, checks, starter: match.starter, dictionaryId: selected?.id ?? null, summary };
}

export function WordReviewRules({ dictionary, slots }: {
  dictionary: ReturnType<typeof useWordDictionary>;
  slots: ProofingReviewBodyProps<'words'>['slots'];
}) {
  const { t, locale } = useI18n();
  const store = useStudioStoreApi();
  const { dialog, applying } = slots;
  const {
    installed, language, dictionaryId, starter, checks, reading, pending, download, failure, readError, offline,
  } = dictionary;
  const choose = (wordDictionaryId: string) =>
    store.getState().patchEditTool({ wordDictionaryId, wordGroupIndex: 0 });
  const options = () => dialog.requestCloseAnd(() => {
    const s = store.getState();
    s.setRibbonTab('design');
    s.setBookOptionsOpen(true);
    s.pulseSpotlight('[data-field="language"]', t('bookOpt.language'));
  });
  const manage = () => dialog.requestCloseAnd(() =>
    store.getState().setAssetsOpen(true, { initialTab: 'dictionaries', returnToProofing: true }));
  const toggle = (key: keyof typeof checks, value: boolean) =>
    store.getState().patchEditTool({ wordChecks: { ...checks, [key]: value }, wordGroupIndex: 0 });
  return (
    <div className={styles.rules} data-q-slot="word-rules">
      <div className={styles.row}>
        <span>{t('bookOpt.language')}</span>
        <QButton variant="secondary" size="xs" disabled={applying} onClick={options} testId="word-language"
          title={t('words.languageTip')}>
          {language ? languageName(language, locale) : t('words.unset')}
        </QButton>
      </div>
      <QSelect label={t('words.dictionary')} testId="word-dictionary" value={dictionaryId ?? ''}
        disabled={applying || reading || !!pending} onChange={choose}
        options={[{ value: '', label: t('words.none') }, ...installed.map((d) => ({ value: d.id, label: d.name }))]} />
      <div className={styles.row}>
        {starter && !reading && (
          <QButton variant="secondary" size="xs" icon={<Download size={14} />} testId="word-download"
            title={t('words.downloadTip')} disabled={applying} busy={!!pending} onClick={async () => {
              const result = await download(starter);
              if (result) choose(result.dictionary.id);
            }}>
            {t('words.download', { name: starter.name })}
          </QButton>
        )}
        <QButton variant="ghost" size="xs" disabled={applying || !!pending} title={t('words.manageTip')}
          testId="word-manage" onClick={manage}>{t('words.manage')}</QButton>
      </div>
      <QFieldNote className={styles.error} text={failure?.message ?? readError} />
      {offline && <p className={styles.note}>{t('dict.offline')}</p>}
      <div className={styles.row}>
        <QCheckbox label={t('words.artifacts')} checked={checks.include_artifacts} disabled={applying}
          onChange={(value) => toggle('include_artifacts', value)} />
        <QCheckbox label={t('words.markers')} checked={checks.include_source_markers} disabled={applying}
          onChange={(value) => toggle('include_source_markers', value)} />
        <QCheckbox label={t('words.unknown')} disabled={applying || !dictionaryId}
          checked={!!dictionaryId && checks.include_unknown_words}
          onChange={(value) => toggle('include_unknown_words', value)} />
      </div>
      {!dictionaryId && <p className={styles.note}>{t('words.needDictionary')}</p>}
      <p className={styles.note}>{t('words.expectation')}</p>
    </div>
  );
}
