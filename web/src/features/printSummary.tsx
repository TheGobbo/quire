import { formatImpositionFormatName } from '@/client/humanizeError';
import { matchedSheetPresetId, SHEET_PRESETS } from '@/client/sheetPresets';
import type {
  BookDiagnostics,
  DuplexMode,
  FlipEdge,
  ImpositionFormat,
  ImpositionSpec,
  ImpositionSummary,
  LayoutSpec,
  ScalingMode,
  VolumeSettingsView,
} from '@/client/types';
import styles from '@/components/studio.module.css';
import type { I18nContextValue, MessageKey, Translate } from '@/i18n';
import type { ExportPreflightState } from '@/state/store/types';
import type { OptionsNote } from '@/ui';

type PrintLabels = Pick<I18nContextValue, 't' | 'tp' | 'formatNumber'>;

type FormatNumber = PrintLabels['formatNumber'];

type NumberLabels = Pick<PrintLabels, 't' | 'formatNumber'>;

/** Keep a fourth decimal for a saved shift that would otherwise display as zero. */
export function printMmPrecision(mm: number): number {
  return mm !== 0 && Math.round(Math.abs(mm) * 1000) === 0 ? 4 : 3;
}

/** The field tip retains the full saved value when a dimension only fits approximately. */
export function printMm(formatNumber: FormatNumber, mm: number, minDigits = 0): string {
  const precision = printMmPrecision(mm);
  const label = formatNumber(mm, precision, minDigits);
  if (Number(mm.toFixed(precision)) === mm) return label;
  const zero = formatNumber(0, precision, minDigits);
  if (formatNumber(Math.abs(mm), precision, minDigits) === zero) return `${mm < 0 ? '<' : '>'}${zero}`;
  return `≈${label}`;
}

/** Only the engine decides suppression. Keep short labels unless rounding hides the shortfall. */
export function trimClearanceLabels(
  formatNumber: FormatNumber,
  { trim_clearance_mm: gap, trim_min_margin_mm: required }: Pick<
    ImpositionSummary, 'trim_clearance_mm' | 'trim_min_margin_mm'
  >,
) {
  const min = formatNumber(required, 17, 1);
  const zero = formatNumber(0, 1, 1);
  const precision = printMmPrecision(gap);
  for (let digits = 1; digits <= precision; digits++) {
    const shown = formatNumber(gap, digits, 1);
    if (shown === formatNumber(required, digits, 1) || (gap > 0 && shown === zero)) continue;
    return { gap: shown, min };
  }
  const bound = gap > 0 && formatNumber(gap, precision, 1) === zero
    ? formatNumber(Math.min(required, 10 ** -precision), 17)
    : min;
  return { gap: `<${bound}`, min };
}

export function printSize(
  { t, formatNumber }: NumberLabels,
  paper: Pick<ImpositionSpec, 'sheet_width_mm' | 'sheet_height_mm'> | Pick<LayoutSpec, 'trim_width_mm' | 'trim_height_mm'>,
) {
  const [width, height] = 'sheet_width_mm' in paper
    ? [paper.sheet_width_mm, paper.sheet_height_mm]
    : [paper.trim_width_mm, paper.trim_height_mm];
  return t('pane.pdfSize', {
    w: printMm(formatNumber, width),
    h: printMm(formatNumber, height),
  }).replaceAll(' ', '\u00a0');
}

type PageSize = Pick<LayoutSpec, 'trim_width_mm' | 'trim_height_mm' | 'page_size'>;

/** The page size where the setting lives: a Fit page says it follows the paper and fold. */
function pageSizeLabel(i18n: NumberLabels, layout: PageSize) {
  const size = printSize(i18n, layout);
  return layout.page_size === 'fit_sheet' ? i18n.t('pagePaper.fitSize', { size }) : size;
}

/**
 * The tip on a Page & Paper command. No ribbon field shows the page size, so the tip names it.
 * Pass no layout for an imported PDF: its pages keep their own sizes, and the layout among its
 * settings is only the default one.
 */
export function pagePaperTip(i18n: NumberLabels, layout: PageSize | undefined) {
  const tip = i18n.t('tip.pagePaper');
  return layout ? `${tip} · ${pageSizeLabel(i18n, layout)}` : tip;
}

const MARGIN_FIELDS = ['margin_inner_mm', 'margin_outer_mm', 'margin_top_mm', 'margin_bottom_mm'] as const;

/**
 * What a paper or fold change did to a Fit page, for a status toast: its new size, the fold and
 * paper that gave it, and whether the margins moved with it. Null when the page kept its size.
 */
export function fitPageNotice(
  i18n: NumberLabels,
  before: Pick<VolumeSettingsView, 'layout'>,
  after: Pick<VolumeSettingsView, 'layout' | 'imposition'>,
): string | null {
  const { layout } = after;
  if (
    layout.page_size !== 'fit_sheet' ||
    (layout.trim_width_mm === before.layout.trim_width_mm && layout.trim_height_mm === before.layout.trim_height_mm)
  ) {
    return null;
  }
  const page = i18n.t('toast.fitPage', {
    size: printSize(i18n, layout),
    fold: formatImpositionFormatName(after.imposition.format, i18n.t),
    paper: sheetAndFold(i18n, after.imposition).sheet,
  });
  return MARGIN_FIELDS.some((k) => layout[k] !== before.layout[k]) ? `${page} ${i18n.t('toast.fitMargins')}` : page;
}

export function flipInstruction(t: Translate, imp: Pick<ImpositionSpec, 'flip_edge'>) {
  return t(imp.flip_edge === 'short_edge' ? 'print.flipShort' : 'print.flipLong');
}

/** The printer passes, named alike on the Print ribbon and in Impose Options. */
export const DUPLEX_MODES = [
  { value: 'duplex', label: 'impose.duplexAuto' },
  { value: 'manual_duplex', label: 'impose.duplexManual' },
  { value: 'fronts_only', label: 'impose.duplexFronts' },
  { value: 'backs_only', label: 'impose.duplexBacks' },
] as const satisfies readonly { value: DuplexMode; label: MessageKey }[];

/** The edges a duplex printer turns the sheet on, named alike on the ribbon and in Impose Options. */
export const FLIP_EDGES = [
  { value: 'short_edge', label: 'impose.flipShort' },
  { value: 'long_edge', label: 'impose.flipLong' },
] as const satisfies readonly { value: FlipEdge; label: MessageKey }[];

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
export function exportFileLine(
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
    const pages = diagnostics && t('status.pages', { pages: formatNumber(diagnostics.total_pages, 0) });
    return [t('file.exportReadingPdf'), volume, pages].filter(Boolean).join(', ');
  }
  const plan = imposed?.output.plan ?? diagnostics?.signature_plan;
  const single = delivery?.type === 'signature';
  const sheets = single ? plan?.sheets_per_sig[delivery.signatureIndex - 1] : plan?.total_sheets;
  const target = single
    ? t('preflight.signature', { sig: delivery.signatureIndex })
    : delivery ? t('preflight.zip') : t('impose.downloadImposed');
  return [target, volume, sheets != null ? tp('sig.sheetCount', sheets) : null].filter(Boolean).join(', ');
}

/** The sides the printer prints, as the user chose them. */
export function printSides(t: Translate, imp: Pick<ImpositionSpec, 'duplex_mode' | 'flip_edge'>) {
  const short = imp.flip_edge === 'short_edge';
  switch (imp.duplex_mode) {
    case 'fronts_only': return t('impose.duplexFronts');
    case 'backs_only': return t('impose.duplexBacks');
    case 'manual_duplex': return t(short ? 'preflight.sidesManualShort' : 'preflight.sidesManualLong');
    default: return t(short ? 'preflight.sidesShort' : 'preflight.sidesLong');
  }
}

/** A known sheet names its size and turn; a custom one shows only its measurements. */
export function printPaper(i18n: PrintLabels, imp: ImpositionSpec) {
  const size = printSize(i18n, imp);
  const preset = SHEET_PRESETS.find((p) => p.id === matchedSheetPresetId(imp));
  if (!preset) return size;
  const landscape = imp.sheet_width_mm > imp.sheet_height_mm;
  return i18n.t(landscape ? 'preflight.paperLandscape' : 'preflight.paperPortrait', { name: preset.name, size });
}

const FOLDS = {
  folio: 'preflight.foldFolio',
  quarto: 'preflight.foldQuarto',
  octavo: 'preflight.foldOctavo',
  sextodecimo: 'preflight.foldSextodecimo',
} as const satisfies Record<ImpositionFormat, string>;

export function printFold(t: Translate, imp: Pick<ImpositionSpec, 'format'>) {
  return t(FOLDS[imp.format]);
}

/** A printer offset with its sign, as the calibration sheet reads it. Zero has none. */
function signedMm(formatNumber: FormatNumber, mm: number) {
  // A shift that rounds to nothing reads as 0, not as a signed "more than zero".
  if (Number(Math.abs(mm).toFixed(printMmPrecision(mm))) === 0) return formatNumber(0, 0);
  return `${mm > 0 ? '+' : '\u2212'}${printMm(formatNumber, Math.abs(mm), 1)}`;
}

/** The four printer offsets on one line, X before Y, named as Impose Options names them. */
export function printPrinter(
  { t, formatNumber }: NumberLabels,
  imp: Pick<ImpositionSpec, 'print_offset_x_mm' | 'print_offset_y_mm' | 'back_offset_x_mm' | 'back_offset_y_mm'>,
) {
  const pair = (x: number, y: number) => `${signedMm(formatNumber, x)} / ${signedMm(formatNumber, y)}`;
  const summary = t('preflight.printerSummary', {
    middle: pair(imp.print_offset_x_mm, imp.print_offset_y_mm),
    back: pair(imp.back_offset_x_mm, imp.back_offset_y_mm),
  });
  // Each reading stays whole on a narrow screen: the line may wrap only at the ` · `.
  return summary.split(' · ').map((part) => part.replaceAll(' ', '\u00a0')).join(' · ');
}

/**
 * How pages land on the sheet at the core's placement scale. `percent` is null when they keep
 * their size; it rounds down, so a page shrunk by any amount never reads as 100%. `shrunk` marks
 * pages too big for their cell with scaling left at Original.
 */
export function pageFit(scale: number, mode: ScalingMode): { percent: number | null; shrunk: boolean } {
  const percent = Math.floor(scale * 100);
  if (scale >= 1 && percent === 100) return { percent: null, shrunk: false };
  return { percent, shrunk: mode === 'original' && scale < 1 };
}

/** The fold as a reader says it of a sheet: "folded once", which fits inside the fit sentence. */
const FOLDED = {
  folio: 'impose.foldedFolio',
  quarto: 'impose.foldedQuarto',
  octavo: 'impose.foldedOctavo',
  sextodecimo: 'impose.foldedSextodecimo',
} as const satisfies Record<ImpositionFormat, string>;

/** The sheet and its fold as the fit sentences name them: "A4" and "folded once". */
export function sheetAndFold(
  i18n: NumberLabels,
  imp: Pick<ImpositionSpec, 'sheet_width_mm' | 'sheet_height_mm' | 'format'>,
): { sheet: string; fold: string } {
  const preset = SHEET_PRESETS.find((p) => p.id === matchedSheetPresetId(imp));
  return { sheet: preset?.name ?? printSize(i18n, imp), fold: i18n.t(FOLDED[imp.format]) };
}

/** One sentence on how the book's pages land on this sheet and fold, as the sheets will print. */
export function pageFitLine(
  i18n: NumberLabels,
  imp: Pick<ImpositionSpec, 'sheet_width_mm' | 'sheet_height_mm' | 'format' | 'scaling_mode'>,
  summary: Pick<ImpositionSummary, 'page_scale'>,
): OptionsNote {
  const { sheet, fold } = sheetAndFold(i18n, imp);
  const { percent, shrunk } = pageFit(summary.page_scale, imp.scaling_mode);
  return {
    text: percent === null
      ? i18n.t('impose.pagesFit', { sheet, fold })
      : i18n.t('impose.pagesScaled', { sheet, fold, scale: i18n.formatNumber(percent, 0) }),
    tone: shrunk ? 'warn' : 'muted',
    testId: 'page-fit-line',
  };
}

/** Keep dimensions, counts and printer instructions together when a narrow dialog wraps. */
export function PrintDetails({ items }: { items: (string | null | undefined)[] }) {
  return (
    <span className={styles.printDetails}>
      {items.map((item, i) => item && <span key={i}>{item} </span>)}
    </span>
  );
}
