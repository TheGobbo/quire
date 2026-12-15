import type { BookDiagnostics, ImpositionSpec, LayoutSpec, VolumeSettingsView } from '@/client/types';
import styles from '@/components/studio.module.css';
import type { I18nContextValue, Translate } from '@/i18n';
import type { ExportPreflightState } from '@/state/store/types';

type PrintLabels = Pick<I18nContextValue, 't' | 'tp' | 'formatNumber'>;

export function printSize({ t, formatNumber }: PrintLabels, paper: ImpositionSpec | LayoutSpec) {
  const [width, height] = 'sheet_width_mm' in paper
    ? [paper.sheet_width_mm, paper.sheet_height_mm]
    : [paper.trim_width_mm, paper.trim_height_mm];
  return t('pane.pdfSize', { w: formatNumber(width, 2), h: formatNumber(height, 2) }).replaceAll(' ', '\u00a0');
}

export function flipInstruction(t: Translate, imp: Pick<ImpositionSpec, 'flip_edge'>) {
  return t(imp.flip_edge === 'short_edge' ? 'print.flipShort' : 'print.flipLong');
}

export function printPass(t: Translate, mode?: ImpositionSpec['duplex_mode']) {
  switch (mode) {
    case 'manual_duplex': return t('impose.duplexManual');
    case 'fronts_only': return t('impose.duplexFronts');
    case 'backs_only': return t('impose.duplexBacks');
    default: return null;
  }
}

export function printMode(t: Translate, imp: Pick<ImpositionSpec, 'duplex_mode' | 'flip_edge'>) {
  return printPass(t, imp.duplex_mode) ?? flipInstruction(t, imp);
}

/** A single signature is a subset of the plan. Its warnings still cover the book. */
export function exportDetails(
  i18n: PrintLabels,
  { kind, delivery, imposed }: ExportPreflightState,
  diagnostics: Pick<BookDiagnostics, 'total_pages' | 'signature_plan'> | null,
  settings: VolumeSettingsView | null,
  volumeCount: number,
) {
  const { t, tp, formatNumber } = i18n;
  const volume = settings && volumeCount > 1
    ? t('status.volumeOf', { id: settings.volume_id, total: volumeCount })
    : null;
  if (kind === 'reading') {
    return [
      t('file.exportReadingPdf'),
      volume,
      diagnostics && t('status.pages', { pages: formatNumber(diagnostics.total_pages, 0) }),
      settings && printSize(i18n, settings.layout),
    ];
  }
  const plan = imposed?.output.plan ?? diagnostics?.signature_plan;
  const single = delivery?.type === 'signature';
  const sheets = single ? plan?.sheets_per_sig[delivery.signatureIndex - 1] : plan?.total_sheets;
  const target = single
    ? t('preflight.signature', { sig: delivery.signatureIndex })
    : delivery ? t('preflight.zip') : t('impose.downloadImposed');
  const imp = settings?.imposition;
  return [
    target,
    volume,
    sheets != null ? tp('sig.sheetCount', sheets) : null,
    imp && printSize(i18n, imp),
    imp && printMode(t, imp),
  ];
}

/** Keep dimensions, counts and printer instructions together when a narrow dialog wraps. */
export function PrintDetails({ items }: { items: (string | null | undefined)[] }) {
  return (
    <span className={styles.printDetails}>
      {items.map((item, i) => item && <span key={i}>{item} </span>)}
    </span>
  );
}
