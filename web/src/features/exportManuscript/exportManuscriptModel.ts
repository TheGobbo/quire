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

export interface ExportManuscriptFormState {
  format: ExportManuscriptFormat;
  scope: ExportScope;
  volumeId: number;
  includeExcluded: boolean;
  bundleImages: boolean;
  includeSystemFonts: boolean;
  includeHiddenImages: boolean;
}

export function resolveEffectiveScope(
  format: ExportManuscriptFormat,
  scope: ExportScope,
): ExportScope {
  return format === 'typst_bundle' ? 'volume' : scope;
}

export function buildExportPayload(
  state: ExportManuscriptFormState,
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

export async function copyTextToClipboard(text: string): Promise<boolean> {
  const writeText = globalThis.navigator?.clipboard?.writeText;
  if (typeof writeText === 'function') {
    try {
      await writeText.call(globalThis.navigator.clipboard, text);
      return true;
    } catch {
      // Fall through to execCommand fallback for plain-HTTP local server contexts.
    }
  }
  if (typeof document === 'undefined' || !document.body) return false;
  const ta = document.createElement('textarea');
  ta.value = text;
  ta.setAttribute('readonly', '');
  ta.style.position = 'fixed';
  ta.style.opacity = '0';
  ta.style.pointerEvents = 'none';
  document.body.appendChild(ta);
  try {
    ta.focus();
    ta.select();
    return typeof document.execCommand === 'function' && document.execCommand('copy');
  } catch {
    return false;
  } finally {
    ta.remove();
  }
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
