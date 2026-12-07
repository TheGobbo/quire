import { useEffect, useMemo, useRef, useState, type KeyboardEvent } from 'react';
import { formatStructuredWarning, humanizeWarningText } from '@/client/humanizeError';
import type {
  ExportManuscriptFormat,
  ExportManuscriptInput,
  ExportScope,
  ManuscriptExportReport,
  VolumeEstimate,
} from '@/client/types';
import { useI18n, type I18nContextValue } from '@/i18n';
import {
  QBadge,
  QButton,
  QSectionHeading,
  QSegmentedControl,
  QSelect,
  QSwitch,
} from '@/ui';
import { BookOpen, Check, Code2, Copy, FileEdit, FileText, TriangleAlert } from '@/ui/icons';
import styles from './ExportManuscript.module.css';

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
  report: Pick<ManuscriptExportReport, 'warnings' | 'structured_warnings'>,
  i18n: Pick<I18nContextValue, 't' | 'tp' | 'formatNumber'>,
): string[] {
  if (report.structured_warnings.length > 0) {
    return report.structured_warnings.map((w) => formatStructuredWarning(w, i18n));
  }
  return report.warnings.map((w) => humanizeWarningText(w, i18n.t));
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

export interface ExportManuscriptBodyProps {
  bookTitle: string;
  volumes: readonly VolumeEstimate[];
  excludedCount: number;
  textDraftCount: number;
  state: ExportManuscriptFormState;
  onChange: (next: ExportManuscriptFormState) => void;
  lastReport: ManuscriptExportReport | null;
  showSystemFontsOption?: boolean;
  onCopyFailed?: () => void;
  disabled?: boolean;
}

export function ExportManuscriptBody({
  bookTitle,
  volumes,
  excludedCount,
  textDraftCount,
  state,
  onChange,
  lastReport,
  showSystemFontsOption = true,
  onCopyFailed,
  disabled = false,
}: ExportManuscriptBodyProps) {
  const i18n = useI18n();
  const { t, tp, formatNumber } = i18n;
  const [copiedForReport, setCopiedForReport] = useState<ManuscriptExportReport | null>(null);
  const copiedTimerRef = useRef<number | null>(null);
  const copied = lastReport !== null && copiedForReport === lastReport;

  useEffect(() => {
    return () => {
      if (copiedTimerRef.current !== null) {
        window.clearTimeout(copiedTimerRef.current);
        copiedTimerRef.current = null;
      }
    };
  }, [lastReport]);

  const isTypst = state.format === 'typst_bundle';
  const hasOptions = !isTypst || showSystemFontsOption;
  const effectiveScope = resolveEffectiveScope(state.format, state.scope);
  const multiVolume = volumes.length > 1;

  const formatCards = useMemo(
    () => [
      {
        id: 'epub' as const,
        label: t('exportManuscript.format.epub.label'),
        ext: '.epub',
        desc: t('exportManuscript.format.epub.desc'),
        icon: <BookOpen size={16} className={styles.formatIcon} />,
      },
      {
        id: 'docx' as const,
        label: t('exportManuscript.format.docx.label'),
        ext: '.docx',
        desc: t('exportManuscript.format.docx.desc'),
        icon: <FileText size={16} className={styles.formatIcon} />,
      },
      {
        id: 'markdown' as const,
        label: t('exportManuscript.format.markdown.label'),
        ext: state.bundleImages ? '.md / .zip' : '.md',
        desc: t('exportManuscript.format.markdown.desc'),
        icon: <FileEdit size={16} className={styles.formatIcon} />,
      },
      {
        id: 'typst_bundle' as const,
        label: t('exportManuscript.format.typst.label'),
        ext: '.zip',
        desc: t('exportManuscript.format.typst.desc'),
        icon: <Code2 size={16} className={styles.formatIcon} />,
      },
    ],
    [t, state.bundleImages],
  );

  const volumeOptions = useMemo(
    () =>
      volumes.map((v) => ({
        value: String(v.volume_id),
        label: v.subtitle?.trim() ? `${v.title} (${v.subtitle})` : v.title,
      })),
    [volumes],
  );

  const scopeOptions = useMemo(
    () => [
      {
        value: 'work' as const,
        label: t('exportManuscript.scope.work'),
        testId: 'export-scope-work',
      },
      {
        value: 'volume' as const,
        label: multiVolume
          ? t('exportManuscript.scope.volume')
          : t('exportManuscript.scope.activeVolume'),
        testId: 'export-scope-volume',
      },
    ],
    [t, multiVolume],
  );

  const transparencyKey =
    state.format === 'epub'
      ? 'exportManuscript.note.epub'
      : state.format === 'docx'
        ? 'exportManuscript.note.docx'
        : state.format === 'markdown'
          ? 'exportManuscript.note.markdown'
          : 'exportManuscript.note.typst';

  const reportLines = useMemo(
    () => (lastReport ? localizeExportReportLines(lastReport, i18n) : []),
    [lastReport, i18n],
  );

  const handleCardKeyDown = (idx: number, e: KeyboardEvent<HTMLButtonElement>) => {
    if (disabled) return;
    let nextIdx: number | null = null;
    if (e.key === 'ArrowRight' || e.key === 'ArrowDown') {
      nextIdx = (idx + 1) % EXPORT_FORMATS.length;
    } else if (e.key === 'ArrowLeft' || e.key === 'ArrowUp') {
      nextIdx = (idx - 1 + EXPORT_FORMATS.length) % EXPORT_FORMATS.length;
    }
    if (nextIdx !== null) {
      e.preventDefault();
      const nextFmt = EXPORT_FORMATS[nextIdx]!;
      onChange({ ...state, format: nextFmt });
      const btn = document.querySelector<HTMLButtonElement>(
        `[data-testid="export-format-${nextFmt}"]`,
      );
      btn?.focus();
    }
  };

  const handleCopyReport = async () => {
    if (!lastReport || reportLines.length === 0) return;
    const reportRef = lastReport;
    const text = formatExportReportText(bookTitle, reportRef, i18n);
    const ok = await copyTextToClipboard(text);
    if (!ok) {
      setCopiedForReport(null);
      onCopyFailed?.();
      return;
    }
    setCopiedForReport(reportRef);
    if (copiedTimerRef.current !== null) {
      window.clearTimeout(copiedTimerRef.current);
    }
    copiedTimerRef.current = window.setTimeout(() => {
      setCopiedForReport(null);
      copiedTimerRef.current = null;
    }, 1800);
  };

  return (
    <div className={styles.body} data-testid="export-manuscript-body">
      <div className={styles.section}>
        <QSectionHeading>{t('exportManuscript.formatHeading')}</QSectionHeading>
        <div
          className={styles.formatGrid}
          role="radiogroup"
          aria-label={t('exportManuscript.formatHeading')}
        >
          {formatCards.map((card, idx) => {
            const selected = state.format === card.id;
            return (
              <button
                key={card.id}
                type="button"
                role="radio"
                aria-checked={selected}
                tabIndex={selected ? 0 : -1}
                disabled={disabled}
                data-testid={`export-format-${card.id}`}
                className={
                  selected
                    ? `${styles.formatCard} ${styles.formatCardSelected}`
                    : styles.formatCard
                }
                onClick={() => onChange({ ...state, format: card.id })}
                onKeyDown={(e) => handleCardKeyDown(idx, e)}
              >
                <div className={styles.formatHeader}>
                  <span className={styles.formatTitleRow}>
                    {card.icon}
                    <span>{card.label}</span>
                  </span>
                  <QBadge tone={selected ? 'accent' : 'neutral'}>{card.ext}</QBadge>
                </div>
                <p className={styles.formatDesc}>{card.desc}</p>
              </button>
            );
          })}
        </div>
      </div>

      <div className={styles.section}>
        <QSectionHeading>{t('exportManuscript.scopeHeading')}</QSectionHeading>
        {isTypst ? (
          <>
            <p className={styles.hint} data-testid="export-scope-typst-note">
              {t('exportManuscript.scopeTypstSingleVolume')}
            </p>
            {multiVolume && (
              <div className={styles.scopeVolume}>
                <QSelect
                  label={t('exportManuscript.volumeLabel')}
                  value={String(state.volumeId)}
                  options={volumeOptions}
                  disabled={disabled}
                  testId="export-volume-select"
                  onChange={(val) => onChange({ ...state, volumeId: Number(val) })}
                />
              </div>
            )}
          </>
        ) : (
          <div className={styles.scopeRow}>
            <QSegmentedControl
              value={state.scope}
              options={scopeOptions}
              ariaLabel={t('exportManuscript.scopeHeading')}
              disabled={disabled}
              testId="export-scope-control"
              onChange={(scope) => onChange({ ...state, scope })}
            />
            {effectiveScope === 'volume' && multiVolume && (
              <div className={styles.scopeVolume}>
                <QSelect
                  label={t('exportManuscript.volumeLabel')}
                  value={String(state.volumeId)}
                  options={volumeOptions}
                  disabled={disabled}
                  testId="export-volume-select"
                  onChange={(val) => onChange({ ...state, volumeId: Number(val) })}
                />
              </div>
            )}
          </div>
        )}
      </div>

      {hasOptions && (
        <div className={styles.section}>
          <QSectionHeading>{t('exportManuscript.optionsHeading')}</QSectionHeading>
          <div className={styles.optionsList}>
            {!isTypst && effectiveScope === 'work' && (
              <div className={styles.optionItem}>
                <QSwitch
                  label={
                    excludedCount > 0
                      ? tp('exportManuscript.includeExcludedCount', excludedCount, {
                          count: formatNumber(excludedCount, 0),
                        })
                      : t('exportManuscript.includeExcluded')
                  }
                  checked={state.includeExcluded}
                  disabled={disabled}
                  testId="export-opt-include-excluded"
                  onChange={(includeExcluded) => onChange({ ...state, includeExcluded })}
                />
              </div>
            )}
            {!isTypst && (
              <div className={styles.optionItem}>
                <QSwitch
                  label={t('exportManuscript.includeHiddenImages')}
                  checked={state.includeHiddenImages}
                  disabled={disabled}
                  testId="export-opt-include-hidden"
                  onChange={(includeHiddenImages) => onChange({ ...state, includeHiddenImages })}
                />
              </div>
            )}
            {state.format === 'markdown' && (
              <div className={styles.optionItem}>
                <QSwitch
                  label={t('exportManuscript.bundleImages')}
                  checked={state.bundleImages}
                  disabled={disabled}
                  testId="export-opt-bundle-images"
                  onChange={(bundleImages) => onChange({ ...state, bundleImages })}
                />
              </div>
            )}
            {isTypst && showSystemFontsOption && (
              <div className={styles.optionItem}>
                <QSwitch
                  label={t('exportManuscript.includeSystemFonts')}
                  checked={state.includeSystemFonts}
                  disabled={disabled}
                  testId="export-opt-system-fonts"
                  onChange={(includeSystemFonts) => onChange({ ...state, includeSystemFonts })}
                />
                <p className={styles.hint}>{t('exportManuscript.includeSystemFontsHint')}</p>
              </div>
            )}
          </div>
        </div>
      )}

      <p className={styles.transparencyNote} data-testid="export-manuscript-note">
        {t(transparencyKey)}
      </p>

      {textDraftCount > 0 && (
        <p className={styles.draftNotice} role="status" data-testid="export-manuscript-drafts-note">
          {tp('edit.unsavedDraftsExcluded', textDraftCount)}
        </p>
      )}

      {lastReport && reportLines.length > 0 && (
        <div
          className={styles.reportCard}
          role="status"
          data-testid="export-manuscript-report"
        >
          <div className={styles.reportHeader}>
            <span className={styles.reportTitle}>
              <TriangleAlert size={15} />
              <span>
                {tp('exportManuscript.reportTitle', reportLines.length, {
                  count: formatNumber(reportLines.length, 0),
                })}
              </span>
            </span>
            <QButton
              variant="secondary"
              size="xs"
              icon={copied ? <Check size={13} /> : <Copy size={13} />}
              testId="export-manuscript-copy-report"
              onClick={() => void handleCopyReport()}
            >
              {copied ? t('exportManuscript.reportCopied') : t('exportManuscript.copyReport')}
            </QButton>
          </div>
          <ul className={styles.reportList}>
            {reportLines.map((line, i) => (
              <li key={i}>{line}</li>
            ))}
          </ul>
        </div>
      )}
    </div>
  );
}
