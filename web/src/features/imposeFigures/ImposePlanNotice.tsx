import {
  formatStructuredWarningAtPage,
  isInformationalWarning,
  toStructuredList,
} from '@/client/humanizeError';
import type { StructuredWarning, VolumeSettingsView } from '@/client/types';
import { isSheetImpositionOnlyWarning } from '@/features/panels/inspectorWarnings';
import { useI18n } from '@/i18n';
import styles from './ImposePlanNotice.module.css';

/**
 * The warnings about the printed book that an imposition dialog shows while it is open: the saved
 * ones, with the live preview's own sheet warnings in place of the saved sheet warnings.
 */
export function imposePlanWarnings(
  volumeSettings: Pick<VolumeSettingsView, 'structured_warnings' | 'warnings'> | null,
  liveWarnings: readonly StructuredWarning[] | undefined,
): StructuredWarning[] {
  const saved = toStructuredList(volumeSettings?.structured_warnings, volumeSettings?.warnings);
  const warnings = liveWarnings
    ? [...saved.filter((w) => !isSheetImpositionOnlyWarning(w)), ...liveWarnings.filter(isSheetImpositionOnlyWarning)]
    : saved;
  // Printer & duplex holds the printer check itself: the banner would repeat it on every section.
  return warnings.filter((w) => !isInformationalWarning(w) && w.code !== 'printer_not_checked');
}

/**
 * True while a page range is checked against the word-count estimate of a book not yet typeset,
 * so the pages it names may still move.
 */
export function pageRangeEstimated(warnings: readonly StructuredWarning[], compiled: boolean): boolean {
  return !compiled && warnings.some((w) => w.code === 'page_range_applied' || w.code === 'page_range_invalid');
}

/** The plan warnings under an imposition dialog's settings, each with its page. */
export function ImposePlanNotice({
  warnings,
  estimatedRange,
  testId,
}: {
  warnings: readonly StructuredWarning[];
  estimatedRange: boolean;
  testId: string;
}) {
  const i18n = useI18n();
  if (warnings.length === 0) return null;
  return (
    <div role="status" className={styles.banner} data-testid={testId}>
      {estimatedRange && <span>{i18n.t('bookOpt.previewEstimatedTip')}</span>}
      {warnings.map((w, idx) => (
        <span key={idx}>{formatStructuredWarningAtPage(w, i18n)}</span>
      ))}
    </div>
  );
}
