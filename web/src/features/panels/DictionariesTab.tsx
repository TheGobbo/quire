import { useRef, useState } from 'react';
import { formatByteSize } from '@/client/humanizeError';
import styles from '@/components/studio.module.css';
import { useDictionaries } from '@/features/useDictionaries';
import { useI18n } from '@/i18n';
import { useStudioShallow } from '@/state/studioStore';
import { QBadge, QButton, QPendingSpinner, QSectionHeading, QSelect } from '@/ui';
import { Download, Trash2, Upload } from '@/ui/icons';
import { QFieldNote } from '@/ui/options/QOptionsFieldNote';
import local from './AssetsDialog.module.css';

interface Variants {
  file: File;
  stems: string[];
  selected: string;
}

export default function DictionariesTab() {
  const { t, formatNumber } = useI18n();
  const { installed, catalog, offline, pending, reading, readError, failure, perform, download } = useDictionaries();
  const { installArchive, installPair, remove } = useStudioShallow((s) => ({
    installArchive: s.installDictionaryArchive, installPair: s.installDictionaryPair, remove: s.removeDictionary,
  }));
  const input = useRef<HTMLInputElement>(null);
  const [variants, setVariants] = useState<Variants | null>(null);
  const [badFiles, setBadFiles] = useState(false);
  const size = (bytes: number) => formatByteSize(bytes, t, formatNumber);
  const busy = reading || pending !== null;
  const errorFor = (key: string) => failure?.key === key ? failure.message : null;

  async function archive(file: File, preferredStem?: string) {
    const result = await perform('upload', async (current) => {
      const bytes = new Uint8Array(await file.arrayBuffer());
      return current() ? installArchive({ bytes, preferredStem }) : null;
    });
    if (!result) return;
    const stems = result.available_stems;
    const slug = (s: string) => s.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '');
    const leafSlug = (s: string) => slug(s.split('/').pop() ?? s);
    const langSlug = result.dictionary.language ? slug(result.dictionary.language) : null;
    const matchedStem = preferredStem ??
      stems.find((s) => s.toLowerCase() === result.dictionary.id || slug(s) === result.dictionary.id) ??
      stems.find((s) => leafSlug(s) === result.dictionary.id || (langSlug && (leafSlug(s) === langSlug || leafSlug(s).startsWith(langSlug + '-')))) ??
      stems[0];
    setVariants(stems.length > 1 ? { file, stems, selected: matchedStem } : null);
  }

  async function upload(files: File[]) {
    if (!files.length) return;
    setBadFiles(false);
    setVariants(null);
    if (files.length === 1 && /\.(zip|oxt)$/i.test(files[0].name)) return archive(files[0]);
    const aff = files.find((f) => /\.aff$/i.test(f.name));
    const dic = files.find((f) => /\.dic$/i.test(f.name));
    if (files.length !== 2 || !aff || !dic) {
      setBadFiles(true);
      return;
    }
    const name = dic.name.slice(0, -4);
    const result = await perform('upload', async (current) => {
      const [a, d] = await Promise.all([aff.arrayBuffer(), dic.arrayBuffer()]);
      return current() ? installPair({ id: '', name, affBytes: new Uint8Array(a), dicBytes: new Uint8Array(d) }) : null;
    });
    if (result) setVariants(null);
  }

  return (
    <div className={local.library}>
      <section className={styles.assetSection}>
        <QSectionHeading ruled>{t('dict.installedTitle')}</QSectionHeading>
        <QFieldNote className={local.dictionaryError} text={readError} />
        <QPendingSpinner pending={reading} variant="inline" label={t('common.loading')} />
        {!reading && !readError && !installed.length && <div className={styles.optHint}>{t('dict.none')}</div>}
        {installed.map((entry) => (
          <div className={local.dictionary} key={entry.id} data-testid={`installed-dictionary-${entry.id}`}>
            <div className={local.dictionaryInfo}>
              <strong>{entry.name}</strong>
              {entry.language && <QBadge>{entry.language}</QBadge>}
              <div>{[
                size(entry.aff_bytes + entry.dic_bytes),
                !/^utf-?8$/i.test(entry.encoding) && t('dict.encoding', { encoding: entry.encoding }),
                entry.source, entry.license,
              ].filter(Boolean).join(' · ')}</div>
            </div>
            <QButton variant="secondary" size="sm" icon={<Trash2 size={14} />}
              disabled={busy} busy={pending === 'remove:' + entry.id}
              onClick={() => void perform('remove:' + entry.id, () => remove(entry.id))}>
              {t('common.remove')}
            </QButton>
            <QFieldNote className={local.dictionaryError} text={errorFor('remove:' + entry.id)} />
          </div>
        ))}
      </section>
      <section className={styles.assetSection}>
        <QSectionHeading ruled>{t('dict.starters')}</QSectionHeading>
        {offline && <div role="status" className={styles.optHint}>{t('dict.offline')}</div>}
        <QPendingSpinner pending={!offline && !catalog} variant="inline" label={t('common.loading')} />
        {catalog?.map((entry) => (
          <div className={local.dictionary} key={entry.id} data-testid={`starter-dictionary-${entry.id}`}>
            <div className={local.dictionaryInfo}>
              <strong>{entry.name}</strong><QBadge>{entry.language}</QBadge>
              <div>{size(entry.bytes)} · {entry.source} · {entry.license}</div>
            </div>
            {installed.some((d) => d.id === entry.id) ? <QBadge tone="ok">{t('dict.installed')}</QBadge> : (
              <QButton variant="secondary" size="sm" icon={<Download size={14} />}
                disabled={busy} busy={pending === entry.id} onClick={() => void download(entry)}>
                {t('common.download')}
              </QButton>
            )}
            <QFieldNote className={local.dictionaryError} text={errorFor(entry.id)} />
          </div>
        ))}
      </section>
      <section className={styles.assetSection}>
        <QSectionHeading ruled>{t('dict.custom')}</QSectionHeading>
        <div className={styles.optHint}>{t('dict.formats')}</div>
        <div className={local.uploadRow}>
          <input type="file" ref={input} hidden multiple accept=".oxt,.zip,.aff,.dic" data-testid="dictionary-files"
            onChange={(e) => {
              const files = Array.from(e.currentTarget.files ?? []);
              e.currentTarget.value = '';
              void upload(files);
            }} />
          <QButton size="sm" variant="secondary" icon={<Upload size={14} />} disabled={busy}
            testId="upload-dictionary" busy={pending === 'upload'} onClick={() => input.current?.click()}>
            {t('dict.upload')}
          </QButton>
          {variants && (
            <>
              <QSelect label={t('dict.variant')} value={variants.selected} disabled={busy} testId="dictionary-variant"
                options={variants.stems.map((value) => ({ value, label: value }))}
                onChange={(selected) => setVariants({ ...variants, selected })} />
              <QButton size="sm" variant="secondary" disabled={busy} onClick={() => void archive(variants.file, variants.selected)}>
                {t('dict.installVariant')}
              </QButton>
            </>
          )}
        </div>
        <QFieldNote className={local.dictionaryError} text={badFiles ? t('dict.badFiles') : errorFor('upload')} />
      </section>
    </div>
  );
}
