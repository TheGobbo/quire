import { useEffect, useMemo, useRef, useState, type DragEvent } from 'react';
import { formatStructuredWarning } from '@/client/humanizeError';
import type {
  ExportPresetArgs,
  ImpositionFormat,
  PresetApplied,
  VolumeEstimate,
} from '@/client/types';
import { copyTextToClipboard } from '@/features/exportManuscript/exportManuscriptModel';
import { useI18n, type I18nContextValue } from '@/i18n';
import { DEFAULT_IMPORT_BOUNDS } from '@/state/store/helpers';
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

export const MAX_PRESET_JSON_BYTES = DEFAULT_IMPORT_BOUNDS.max_preset_json_bytes;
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
  rawJson: string;
  scope: PresetApplyScope;
  volumeId: number;
  applyDirection: boolean;
}

export interface ParsedPresetSummary {
  schemaVersion: number;
  name: string;
  description: string | null;
  trimWidthMm: number | null;
  trimHeightMm: number | null;
  fontFamily: string | null;
  fontSizePt: number | null;
  imposeFormat: ImpositionFormat | null;
  sheetsPerSignature: number | null;
  sheetWidthMm: number | null;
  sheetHeightMm: number | null;
  hasDirection: boolean;
  textDirection: string | null;
  pageDirection: string | null;
}

export type PresetParseResult =
  | { ok: true; summary: ParsedPresetSummary }
  | { ok: false; reason: 'too_large' | 'invalid_json' | 'missing_version' };

function readFiniteNumber(obj: Record<string, unknown> | null, key: string): number | null {
  if (!obj) return null;
  const v = obj[key];
  return typeof v === 'number' && Number.isFinite(v) ? v : null;
}

function readString(obj: Record<string, unknown> | null, key: string): string | null {
  if (!obj) return null;
  const v = obj[key];
  return typeof v === 'string' && v.trim().length > 0 ? v.trim() : null;
}

function asRecord(v: unknown): Record<string, unknown> | null {
  return v !== null && typeof v === 'object' && !Array.isArray(v)
    ? (v as Record<string, unknown>)
    : null;
}

const KNOWN_IMPOSE_FORMATS: ReadonlySet<string> = new Set([
  'folio',
  'quarto',
  'octavo',
  'sextodecimo',
]);

/**
 * Parses a `.quire-preset.json` string for lightweight UI summary display while keeping
 * `quire-core` authoritative for full validation and forward-compatible deserialization.
 */
export function parsePresetPreview(
  rawJson: string,
  maxBytes: number = DEFAULT_IMPORT_BOUNDS.max_preset_json_bytes,
): PresetParseResult {
  const bytes = new TextEncoder().encode(rawJson).byteLength;
  if (bytes > maxBytes) {
    return { ok: false, reason: 'too_large' };
  }
  let parsed: unknown;
  try {
    parsed = JSON.parse(rawJson);
  } catch {
    return { ok: false, reason: 'invalid_json' };
  }
  const root = asRecord(parsed);
  if (!root) {
    return { ok: false, reason: 'invalid_json' };
  }
  const version = root.schema_version;
  if (typeof version !== 'number' || !Number.isInteger(version) || version < 1) {
    return { ok: false, reason: 'missing_version' };
  }

  const layout = asRecord(root.layout);
  const imposition = asRecord(root.imposition);
  const direction = asRecord(root.direction);
  const rawFormat = readString(imposition, 'format');
  const imposeFormat =
    rawFormat && KNOWN_IMPOSE_FORMATS.has(rawFormat) ? (rawFormat as ImpositionFormat) : null;

  return {
    ok: true,
    summary: {
      schemaVersion: version,
      name: readString(root, 'name') ?? '',
      description: readString(root, 'description'),
      trimWidthMm: readFiniteNumber(layout, 'trim_width_mm'),
      trimHeightMm: readFiniteNumber(layout, 'trim_height_mm'),
      fontFamily: readString(layout, 'font_family'),
      fontSizePt: readFiniteNumber(layout, 'font_size_pt'),
      imposeFormat,
      sheetsPerSignature: readFiniteNumber(imposition, 'sheets_per_signature'),
      sheetWidthMm: readFiniteNumber(imposition, 'sheet_width_mm'),
      sheetHeightMm: readFiniteNumber(imposition, 'sheet_height_mm'),
      hasDirection: direction !== null,
      textDirection: readString(direction, 'text_direction'),
      pageDirection: readString(direction, 'page_direction'),
    },
  };
}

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

  const summary = parsedPreset && parsedPreset.ok ? parsedPreset.summary : null;
  const parseErrorKey =
    parsedPreset && !parsedPreset.ok
      ? parsedPreset.reason === 'too_large'
        ? 'preset.errorTooLarge'
        : parsedPreset.reason === 'missing_version'
          ? 'preset.errorMissingVersion'
          : 'preset.errorInvalidJson'
      : null;

  const formatImposeName = (fmt: ImpositionFormat): string => {
    switch (fmt) {
      case 'folio':
        return t('impose.formatFolioShort');
      case 'quarto':
        return t('impose.formatQuartoShort');
      case 'octavo':
        return t('impose.formatOctavoShort');
      case 'sextodecimo':
        return t('impose.formatSextodecimoShort');
    }
  };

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
              <p className={styles.dropzoneSub}>{t('preset.dropzoneHint')}</p>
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

            {parseErrorKey && (
              <p className={styles.errorBanner} role="alert" data-testid="preset-apply-error">
                {t(parseErrorKey)}
              </p>
            )}

            {summary && (
              <div className={styles.summaryCard} data-testid="preset-apply-summary">
                <div className={styles.summaryHeader}>
                  <div className={styles.summaryTitleRow}>
                    <span className={styles.summaryName}>
                      {summary.name || applyState.filename}
                    </span>
                    <QBadge tone={summary.schemaVersion > 1 ? 'warn' : 'neutral'}>
                      {t('preset.schemaBadge', { version: formatNumber(summary.schemaVersion, 0) })}
                    </QBadge>
                  </div>
                </div>
                {summary.description && <p className={styles.summaryDesc}>{summary.description}</p>}
                <div className={styles.summaryFacts}>
                  {summary.trimWidthMm !== null && summary.trimHeightMm !== null && (
                    <QBadge tone="neutral">
                      {t('preset.factTrim', {
                        w: formatNumber(summary.trimWidthMm, 1),
                        h: formatNumber(summary.trimHeightMm, 1),
                      })}
                    </QBadge>
                  )}
                  {summary.fontFamily && (
                    <QBadge tone="neutral">
                      {summary.fontSizePt !== null
                        ? t('preset.factFontSized', {
                            font: summary.fontFamily,
                            size: formatNumber(summary.fontSizePt, 1),
                          })
                        : summary.fontFamily}
                    </QBadge>
                  )}
                  {summary.imposeFormat && (
                    <QBadge tone="neutral">
                      {summary.sheetsPerSignature !== null
                        ? t('preset.factImpose', {
                            format: formatImposeName(summary.imposeFormat),
                            sheets: formatNumber(summary.sheetsPerSignature, 0),
                          })
                        : formatImposeName(summary.imposeFormat)}
                    </QBadge>
                  )}
                  {summary.sheetWidthMm !== null && summary.sheetHeightMm !== null && (
                    <QBadge tone="neutral">
                      {t('preset.factSheet', {
                        w: formatNumber(summary.sheetWidthMm, 1),
                        h: formatNumber(summary.sheetHeightMm, 1),
                      })}
                    </QBadge>
                  )}
                  {summary.hasDirection && (
                    <QBadge tone="accent">
                      {t('preset.factDirection', {
                        dir: (summary.pageDirection ?? summary.textDirection ?? '').toUpperCase(),
                      })}
                    </QBadge>
                  )}
                </div>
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
                  label={t('preset.applyDirection')}
                  checked={Boolean(summary?.hasDirection && applyState.applyDirection)}
                  disabled={disabled || !summary?.hasDirection}
                  testId="preset-apply-direction"
                  onChange={(applyDirection) => onApplyChange({ ...applyState, applyDirection })}
                />
                <p className={styles.hint}>
                  {summary && !summary.hasDirection
                    ? t('preset.applyDirectionNoneInFile')
                    : t('preset.applyDirectionHint')}
                </p>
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
