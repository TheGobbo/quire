import { useEffect, useMemo, useRef, useState, type DragEvent } from 'react';
import { formatImpositionFormatName, formatStructuredWarning } from '@/client/humanizeError';
import type {
  ExportPresetArgs,
  PresetInspection,
  PresetApplied,
  PresetKeptSettings,
  VolumeEstimate,
} from '@/client/types';
import { copyTextToClipboard } from '@/ui/clipboard';
import { useI18n, type I18nContextValue } from '@/i18n';
import { printMode } from '@/features/printSummary';
import { cutText } from '@/features/bookOptions/bookOptionsModel';
import { SOURCE_ROTATION_LABELS } from '@/features/imposeOptions/imposeOptionsModel';
import {
  QBadge,
  QButton,
  QInput,
  QSectionHeading,
  QSegmentedControl,
  QSelect,
  QSwitch,
} from '@/ui';
import { Check, Copy, TriangleAlert, Upload } from '@/ui/icons';
import styles from './Preset.module.css';

export const PRESET_ACCEPT = '.json,.quire-preset.json,application/json';

export type PresetDialogMode = 'export' | 'apply';
export type PresetApplyScope = 'all' | 'volume';

export interface PresetExportFormState {
  name: string;
  description: string;
  volumeId: number;
  includeDirection: boolean;
}

export interface PresetApplyFormState {
  filename: string;
  scope: PresetApplyScope;
  volumeId: number;
  applyDirection: boolean;
}

export type PresetParseResult =
  | { ok: true; rawJson: string; inspection: PresetInspection }
  | { ok: false; message: string };

export function buildExportPresetArgs(state: PresetExportFormState): ExportPresetArgs {
  const name = state.name.trim();
  const description = state.description.trim();
  return {
    volume_id: state.volumeId,
    name: name.length > 0 ? name : null,
    description: description.length > 0 ? description : null,
    include_direction: state.includeDirection,
  };
}

export function buildApplyPresetOptions(
  state: PresetApplyFormState,
  multiVolume: boolean,
  hasDirection: boolean,
): { volumeId: number | null; applyDirection: boolean } {
  return {
    volumeId: multiVolume && state.scope === 'volume' ? state.volumeId : null,
    applyDirection: hasDirection && state.applyDirection,
  };
}

export function localizePresetReportLines(
  report: Pick<PresetApplied, 'structured_warnings'>,
  i18n: Pick<I18nContextValue, 't' | 'tp' | 'formatNumber'>,
): string[] {
  return report.structured_warnings.map((w) => formatStructuredWarning(w, i18n));
}

export function formatPresetReportText(
  report: Pick<PresetApplied, 'preset_name' | 'warnings' | 'structured_warnings'>,
  i18n: Pick<I18nContextValue, 't' | 'tp' | 'formatNumber'>,
): string {
  const lines = localizePresetReportLines(report, i18n);
  const header = i18n.t('preset.reportCopyHeader', { name: report.preset_name });
  return [header, ...lines.map((line) => `- ${line}`)].join('\n');
}

/** The books the current target covers that keep settings of their own over the preset. */
export function keptForTarget(
  kept: readonly PresetKeptSettings[],
  volumeId: number | null,
): readonly PresetKeptSettings[] {
  return volumeId === null ? kept : kept.filter((book) => book.volume_id === volumeId);
}

/** Longest schedule or page range shown whole; the rest stays in Impose & Sewing Options. */
const KEPT_VALUE_CHARS = 48;

/** What one book keeps, named the way Impose & Sewing Options and Book Pages name it. */
export function keptFacts(
  book: PresetKeptSettings,
  { t, formatNumber }: Pick<I18nContextValue, 't' | 'formatNumber'>,
): string[] {
  const facts: string[] = [];
  if (book.custom_signatures) {
    const sheets = book.custom_signatures.map((n) => formatNumber(n, 0)).join(', ');
    facts.push(`${t('impose.customSigs')}: ${cutText(sheets, KEPT_VALUE_CHARS)}`);
  }
  if (book.page_range) {
    facts.push(`${t('impose.pageRange')}: ${cutText(book.page_range, KEPT_VALUE_CHARS)}`);
  }
  if (book.source_rotation) {
    facts.push(`${t('impose.sourceRotation')}: ${t(SOURCE_ROTATION_LABELS[book.source_rotation])}`);
  }
  if (book.artwork_framing) facts.push(t('preset.keptFraming'));
  return facts;
}

export interface PresetBodyProps {
  mode: PresetDialogMode;
  onModeChange: (mode: PresetDialogMode) => void;
  canTypeset: boolean;
  volumes: readonly VolumeEstimate[];
  exportState: PresetExportFormState;
  onExportChange: (next: PresetExportFormState) => void;
  applyState: PresetApplyFormState;
  onApplyChange: (next: PresetApplyFormState) => void;
  parsedPreset: PresetParseResult | null;
  onLoadFile: (file: File) => void;
  lastApplied: PresetApplied | null;
  onCopyFailed?: () => void;
  disabled?: boolean;
}

export function PresetBody({
  mode,
  onModeChange,
  canTypeset,
  volumes,
  exportState,
  onExportChange,
  applyState,
  onApplyChange,
  parsedPreset,
  onLoadFile,
  lastApplied,
  onCopyFailed,
  disabled = false,
}: PresetBodyProps) {
  const i18n = useI18n();
  const { t, tp, formatNumber } = i18n;
  // Show the full saved dimensions before Apply. Signed zero means no offset.
  const mm = (value: number) =>
    value === 0 ? formatNumber(0) : value.toLocaleString(i18n.locale, { maximumSignificantDigits: 17 });
  const fileInputRef = useRef<HTMLInputElement | null>(null);
  const [dragOver, setDragOver] = useState(false);
  const [copiedForReport, setCopiedForReport] = useState<PresetApplied | null>(null);
  const copiedTimerRef = useRef<number | null>(null);
  const copied = lastApplied !== null && copiedForReport === lastApplied;

  useEffect(() => {
    return () => {
      if (copiedTimerRef.current !== null) {
        window.clearTimeout(copiedTimerRef.current);
        copiedTimerRef.current = null;
      }
    };
  }, [lastApplied]);

  const multiVolume = volumes.length > 1;

  const modeOptions = useMemo(
    () => [
      { value: 'export' as const, label: t('preset.tab.export'), testId: 'preset-tab-export' },
      { value: 'apply' as const, label: t('preset.tab.apply'), testId: 'preset-tab-apply' },
    ],
    [t],
  );

  const volumeOptions = useMemo(
    () =>
      volumes.map((v) => ({
        value: String(v.volume_id),
        label: v.subtitle?.trim() ? `${v.title} (${v.subtitle})` : v.title,
      })),
    [volumes],
  );

  const applyScopeOptions = useMemo(
    () => [
      { value: 'all' as const, label: t('preset.applyScopeAll'), testId: 'preset-apply-scope-all' },
      {
        value: 'volume' as const,
        label: t('preset.applyScopeVolume'),
        testId: 'preset-apply-scope-volume',
      },
    ],
    [t],
  );

  const reportLines = useMemo(
    () => (lastApplied ? localizePresetReportLines(lastApplied, i18n) : []),
    [lastApplied, i18n],
  );

  const handleDrop = (e: DragEvent<HTMLDivElement>) => {
    e.preventDefault();
    e.stopPropagation();
    setDragOver(false);
    if (disabled) return;
    const file = e.dataTransfer.files?.[0];
    if (file) onLoadFile(file);
  };

  const handleDragOver = (e: DragEvent<HTMLDivElement>) => {
    e.preventDefault();
    e.stopPropagation();
    if (!disabled) setDragOver(true);
  };

  const handleDragLeave = (e: DragEvent<HTMLDivElement>) => {
    e.stopPropagation();
    setDragOver(false);
  };

  const handleCopyReport = async () => {
    if (!lastApplied || reportLines.length === 0) return;
    const ref = lastApplied;
    const text = formatPresetReportText(ref, i18n);
    const ok = await copyTextToClipboard(text);
    if (!ok) {
      setCopiedForReport(null);
      onCopyFailed?.();
      return;
    }
    setCopiedForReport(ref);
    if (copiedTimerRef.current !== null) {
      window.clearTimeout(copiedTimerRef.current);
    }
    copiedTimerRef.current = window.setTimeout(() => {
      setCopiedForReport(null);
      copiedTimerRef.current = null;
    }, 1800);
  };

  const inspection = parsedPreset?.ok ? parsedPreset.inspection : null;
  const summary = inspection?.preset;
  const checking = Boolean(applyState.filename && !parsedPreset);
  const targetVolumeId = multiVolume && applyState.scope === 'volume' ? applyState.volumeId : null;
  const kept = lastApplied?.kept ?? keptForTarget(inspection?.kept ?? [], targetVolumeId);
  const targetCount = targetVolumeId === null ? volumes.length : 1;
  // The preset's sheet count prints nowhere when every target book has its own schedule.
  const countPrints = kept.filter((book) => book.custom_signatures).length < targetCount;

  return (
    <div className={styles.body} data-testid="preset-body">
      <QSegmentedControl
        value={mode}
        options={modeOptions}
        ariaLabel={t('preset.modeAria')}
        disabled={disabled}
        testId="preset-mode-control"
        onChange={onModeChange}
      />

      {mode === 'export' ? (
        <>
          <div className={styles.section}>
            <QSectionHeading>{t('preset.exportDetailsHeading')}</QSectionHeading>
            <div className={styles.fieldGrid}>
              <QInput
                label={t('preset.exportNameLabel')}
                placeholder={t('preset.exportNamePlaceholder')}
                value={exportState.name}
                disabled={disabled}
                testId="preset-export-name"
                onChange={(name) => onExportChange({ ...exportState, name })}
              />
              <QInput
                label={t('preset.exportDescLabel')}
                placeholder={t('preset.exportDescPlaceholder')}
                value={exportState.description}
                disabled={disabled}
                testId="preset-export-description"
                onChange={(description) => onExportChange({ ...exportState, description })}
              />
              {multiVolume && (
                <QSelect
                  label={t('preset.sourceVolumeLabel')}
                  value={String(exportState.volumeId)}
                  options={volumeOptions}
                  disabled={disabled}
                  userText
                  testId="preset-export-volume"
                  onChange={(val) => onExportChange({ ...exportState, volumeId: Number(val) })}
                />
              )}
            </div>
          </div>

          <div className={styles.section}>
            <QSectionHeading>{t('preset.optionsHeading')}</QSectionHeading>
            <div className={styles.optionsList}>
              <div className={styles.optionItem}>
                <QSwitch
                  label={t('preset.includeDirection')}
                  checked={exportState.includeDirection}
                  disabled={disabled}
                  testId="preset-export-include-direction"
                  onChange={(includeDirection) =>
                    onExportChange({ ...exportState, includeDirection })
                  }
                />
                <p className={styles.hint}>{t('preset.includeDirectionHint')}</p>
              </div>
            </div>
          </div>

          <p className={styles.transparencyNote} data-testid="preset-export-note">
            {t('preset.exportNote')}
          </p>
        </>
      ) : (
        <>
          {!canTypeset && (
            <div className={styles.pdfNotice} role="status" data-testid="preset-pdf-notice">
              <TriangleAlert size={15} className={styles.pdfNoticeIcon} />
              <span>{t('preset.pdfNotice')}</span>
            </div>
          )}

          <div className={styles.section}>
            <QSectionHeading>{t('preset.applyFileHeading')}</QSectionHeading>
            <input
              ref={fileInputRef}
              type="file"
              accept={PRESET_ACCEPT}
              disabled={disabled}
              tabIndex={-1}
              aria-label={t('preset.chooseFile')}
              className="q-sr-only"
              data-testid="preset-apply-input"
              onChange={(e) => {
                const f = e.target.files?.[0];
                if (f) onLoadFile(f);
                e.target.value = '';
              }}
            />
            <div
              className={dragOver ? `${styles.dropzone} ${styles.dropzoneActive}` : styles.dropzone}
              data-testid="preset-apply-dropzone"
              onDragOver={handleDragOver}
              onDragLeave={handleDragLeave}
              onDrop={handleDrop}
            >
              <p className={styles.dropzoneTitle}>
                {applyState.filename ? applyState.filename : t('preset.dropzoneTitle')}
              </p>
              <p className={styles.dropzoneSub} role="status">
                {checking ? t('common.loading') : summary ? t('preset.replaceHint') : t('preset.dropzoneHint')}
              </p>
              <QButton
                variant="secondary"
                size="xs"
                icon={<Upload size={13} />}
                disabled={disabled}
                testId="preset-apply-pick"
                onClick={() => fileInputRef.current?.click()}
              >
                {applyState.filename ? t('preset.chooseAnother') : t('preset.chooseFile')}
              </QButton>
            </div>

            {parsedPreset && !parsedPreset.ok && (
              <p className={styles.errorBanner} role="alert" data-testid="preset-apply-error">
                {parsedPreset.message}
              </p>
            )}

            {summary && inspection && (
              <div className={styles.summaryCard} data-testid="preset-apply-summary">
                <div className={styles.summaryHeader}>
                  <div className={styles.summaryTitleRow}>
                    <span className={styles.summaryName}>
                      {summary.name || applyState.filename}
                    </span>
                    <QBadge tone={inspection.structured_warnings.length ? 'warn' : 'neutral'}>
                      {t('preset.schemaBadge', { version: formatNumber(summary.schema_version, 0) })}
                    </QBadge>
                  </div>
                </div>
                {summary.description && <p className={styles.summaryDesc}>{summary.description}</p>}
                <div className={styles.summaryFacts}>
                  {canTypeset && (
                    <>
                      <QBadge tone="neutral">
                        {t(summary.layout.page_size === 'fit_sheet' ? 'preset.factTrimFit' : 'preset.factTrim', {
                          w: mm(summary.layout.trim_width_mm),
                          h: mm(summary.layout.trim_height_mm),
                        })}
                      </QBadge>
                      <QBadge tone="neutral">
                        {t('preset.factFontSized', {
                          font: summary.layout.font_family,
                          size: formatNumber(summary.layout.font_size_pt, 2),
                        })}
                      </QBadge>
                    </>
                  )}
                  <QBadge tone="neutral">
                    {countPrints
                      ? t('preset.factImpose', {
                          format: formatImpositionFormatName(summary.imposition.format, t),
                          sheets: formatNumber(summary.imposition.sheets_per_signature, 0),
                        })
                      : formatImpositionFormatName(summary.imposition.format, t)}
                  </QBadge>
                  <QBadge tone="neutral">
                    {t('preset.factSheet', {
                      w: mm(summary.imposition.sheet_width_mm),
                      h: mm(summary.imposition.sheet_height_mm),
                    })}
                  </QBadge>
                  {summary.imposition.duplex_mode === 'duplex' && (
                    <QBadge>{t('impose.duplexAuto')}</QBadge>
                  )}
                  <QBadge>{printMode(t, summary.imposition)}</QBadge>
                  <QBadge>
                    {t('impose.caliper')} {mm(summary.paper_caliper_mm)} {t('unit.mm')}
                  </QBadge>
                  <QBadge>
                    {t('impose.printOffsetX')} {mm(summary.imposition.print_offset_x_mm)} {t('unit.mm')}
                  </QBadge>
                  <QBadge>
                    {t('impose.printOffsetY')} {mm(summary.imposition.print_offset_y_mm)} {t('unit.mm')}
                  </QBadge>
                  <QBadge>
                    {t('impose.offsetX')} {mm(summary.imposition.back_offset_x_mm)} {t('unit.mm')}
                  </QBadge>
                  <QBadge>
                    {t('impose.offsetY')} {mm(summary.imposition.back_offset_y_mm)} {t('unit.mm')}
                  </QBadge>
                  {summary.direction && (
                    <>
                      {canTypeset && (
                        <QBadge tone="accent">
                          {t('typeset.textDirection')} {summary.direction.text_direction.toUpperCase()}
                        </QBadge>
                      )}
                      <QBadge tone="accent">
                        {t('typeset.direction')} {summary.direction.page_direction.toUpperCase()}
                      </QBadge>
                    </>
                  )}
                </div>
                {kept.length > 0 && (
                  <div className={styles.kept} role="status" data-testid="preset-kept">
                    <span className={styles.keptTitle}>{t('preset.keptHeading')}</span>
                    <ul className={styles.reportList}>
                      {kept.map((book) => (
                        <li key={book.volume_id} data-testid={`preset-kept-${book.volume_id}`}>
                          {multiVolume && (
                            <strong>
                              {volumeOptions.find((v) => v.value === String(book.volume_id))?.label}:{' '}
                            </strong>
                          )}
                          {keptFacts(book, i18n).join(' · ')}
                        </li>
                      ))}
                    </ul>
                  </div>
                )}
                {!lastApplied && inspection.structured_warnings.length > 0 && (
                  <div className={styles.reportCard} role="status">
                    <ul className={styles.reportList}>
                      {localizePresetReportLines(inspection, i18n).map((line, idx) => (
                        <li key={idx}>{line}</li>
                      ))}
                    </ul>
                  </div>
                )}
              </div>
            )}
          </div>

          {multiVolume && (
            <div className={styles.section}>
              <QSectionHeading>{t('preset.targetScopeHeading')}</QSectionHeading>
              <div className={styles.scopeRow}>
                <QSegmentedControl
                  value={applyState.scope}
                  options={applyScopeOptions}
                  ariaLabel={t('preset.targetScopeHeading')}
                  disabled={disabled}
                  testId="preset-apply-scope"
                  onChange={(scope) => onApplyChange({ ...applyState, scope })}
                />
                {applyState.scope === 'volume' && (
                  <div className={styles.scopeVolume}>
                    <QSelect
                      label={t('preset.targetVolumeLabel')}
                      value={String(applyState.volumeId)}
                      options={volumeOptions}
                      disabled={disabled}
                      userText
                      testId="preset-apply-volume"
                      onChange={(val) => onApplyChange({ ...applyState, volumeId: Number(val) })}
                    />
                  </div>
                )}
              </div>
            </div>
          )}

          <div className={styles.section}>
            <QSectionHeading>{t('preset.optionsHeading')}</QSectionHeading>
            <div className={styles.optionsList}>
              <div className={styles.optionItem}>
                <QSwitch
                  label={canTypeset ? t('preset.applyDirection') : t('preset.applyBindingDirection')}
                  checked={Boolean(summary?.direction && applyState.applyDirection)}
                  disabled={disabled || !summary?.direction}
                  testId="preset-apply-direction"
                  onChange={(applyDirection) => onApplyChange({ ...applyState, applyDirection })}
                />
                {summary && !summary.direction && (
                  <p className={styles.hint}>{t('preset.applyDirectionNoneInFile')}</p>
                )}
              </div>
            </div>
          </div>

          {lastApplied && reportLines.length > 0 && (
            <div className={styles.reportCard} role="status" data-testid="preset-apply-report">
              <div className={styles.reportHeader}>
                <span className={styles.reportTitle}>
                  <TriangleAlert size={15} />
                  <span>
                    {tp('preset.reportTitle', reportLines.length, {
                      count: formatNumber(reportLines.length, 0),
                    })}
                  </span>
                </span>
                <QButton
                  variant="secondary"
                  size="xs"
                  icon={copied ? <Check size={13} /> : <Copy size={13} />}
                  testId="preset-apply-copy-report"
                  onClick={() => void handleCopyReport()}
                >
                  {copied ? t('preset.reportCopied') : t('preset.copyReport')}
                </QButton>
              </div>
              <ul className={styles.reportList}>
                {reportLines.map((line, idx) => (
                  <li key={idx}>{line}</li>
                ))}
              </ul>
            </div>
          )}
        </>
      )}
    </div>
  );
}
