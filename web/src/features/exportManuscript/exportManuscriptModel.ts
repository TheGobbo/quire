import { formatStructuredWarning } from '@/client/humanizeError';
import type {
  ExportManuscriptFormat,
  ExportManuscriptInput,
  ExportScope,
  ManuscriptExportReport,
} from '@/client/types';
import type { I18nContextValue } from '@/i18n';

export const EXPORT_FORMATS: readonly ExportManuscriptFormat[] = [
  'epub',
  'docx',
  'markdown',
  'typst_bundle',
];

/**
 * Every choice in the Export dialog: the whole book as a `.quire` file, the Reading PDF, and the
 * manuscript formats the core exports. The first two are store actions, not `ExportManuscriptInput`.
 */
export type ExportChoice = 'quire' | 'reading_pdf' | ExportManuscriptFormat;

export const EXPORT_CHOICES: readonly ExportChoice[] = ['quire', 'reading_pdf', ...EXPORT_FORMATS];

export function isManuscriptFormat(choice: ExportChoice): choice is ExportManuscriptFormat {
  return choice !== 'quire' && choice !== 'reading_pdf';
}

/** An imported PDF has no typeset text: only the `.quire` file can be made from it. */
export function isChoiceAvailable(choice: ExportChoice, canTypeset: boolean): boolean {
  return canTypeset || choice === 'quire';
}

export interface ExportManuscriptFormState<F extends ExportChoice = ExportChoice> {
  format: F;
  scope: ExportScope;
  volumeId: number;
  includeExcluded: boolean;
  bundleImages: boolean;
  includeSystemFonts: boolean;
  includeHiddenImages: boolean;
  includeBookLayout: boolean;
}

export function resolveEffectiveScope(
  format: ExportManuscriptFormat,
  scope: ExportScope,
): ExportScope {
  return format === 'typst_bundle' ? 'volume' : scope;
}

export function buildExportPayload(
  state: ExportManuscriptFormState<ExportManuscriptFormat>,
  showSystemFontsOption = true,
): ExportManuscriptInput {
  const effectiveScope = resolveEffectiveScope(state.format, state.scope);
  const payload: ExportManuscriptInput = {
    format: state.format,
    scope: effectiveScope,
  };
  if (effectiveScope === 'volume') {
    payload.volume_id = state.volumeId;
  } else {
    payload.include_excluded = state.includeExcluded;
  }
  if (state.format === 'docx') {
    payload.include_book_layout = state.includeBookLayout;
  }
  if (state.format === 'markdown') {
    payload.bundle_images = state.bundleImages;
  }
  if (state.format === 'typst_bundle') {
    payload.include_system_fonts = showSystemFontsOption ? state.includeSystemFonts : false;
  } else {
    payload.include_hidden_images = state.includeHiddenImages;
  }
  return payload;
}

export function localizeExportReportLines(
  report: Pick<ManuscriptExportReport, 'structured_warnings'>,
  i18n: Pick<I18nContextValue, 't' | 'tp' | 'formatNumber'>,
): string[] {
  return report.structured_warnings.map((w) => formatStructuredWarning(w, i18n));
}

export function formatExportReportText(
  title: string,
  report: Pick<ManuscriptExportReport, 'format' | 'filename_ext' | 'warnings' | 'structured_warnings'>,
  i18n: Pick<I18nContextValue, 't' | 'tp' | 'formatNumber'>,
): string {
  const lines = localizeExportReportLines(report, i18n);
  const header = i18n.t('exportManuscript.reportCopyHeader', {
    title,
    format: report.format,
    ext: report.filename_ext,
  });
  return [header, ...lines.map((line) => `- ${line}`)].join('\n');
}
