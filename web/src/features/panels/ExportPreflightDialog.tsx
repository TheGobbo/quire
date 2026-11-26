import { TriangleAlert } from '@/ui/icons';
import { useI18n } from '@/i18n';
import { type InspectorTabId, useStudio } from '@/state/studioStore';
import { QBadge, QButton, QDialog } from '@/ui';
import styles from '@/components/studio.module.css';

function humanizeNote(raw: string): string {
  if (/trim_marks is enabled/i.test(raw)) {
    return 'Corner trim marks omitted — pages fill the sheet cell with no trim margin.';
  }
  const m =
    /(?:source pages|trim size) \(([^)]+)\) exceed ([^(]+?)\s*\(([^)]+)\)(?:.*?scaled down to ([\d.]+%))?/i.exec(
      raw,
    );
  if (m) {
    const [, pageDim, cellName, cellDim, pct] = m;
    const cleanCell = cellName.replace(/^the configured\s+/i, '').trim();
    return pct
      ? `Pages (${pageDim}) exceed ${cleanCell} (${cellDim}) and were scaled down to ${pct}.`
      : `Pages (${pageDim}) exceed ${cleanCell} (${cellDim}) and will be scaled down unless Scaling is set to Fit.`;
  }
  const cleaned = raw.replace(/\bwidth_percent\b/g, 'Width %').trim();
  return cleaned.charAt(0).toUpperCase() + cleaned.slice(1);
}

/**
 * Preflight check shown before downloading Reading PDF or Imposed Sheets PDF
 * whenever Craft Inspector has open layout, image DPI, or (for Imposed PDF) binding warnings.
 */
export function ExportPreflightDialog() {
  const { t, tp } = useI18n();
  const {
    exportPreflight,
    volumeSettings,
    diagnostics,
    imposedOutput,
    images,
    confirmExportPreflight,
    cancelExportPreflight,
    setInspectorTab,
    setInspectorOpen,
  } = useStudio();

  if (!exportPreflight) return null;

  const isImposed = exportPreflight.kind === 'imposed';
  const shortItems = diagnostics?.short_trailing_pages ?? [];
  const widowItems = diagnostics?.widows_and_orphans ?? [];
  const imageItems =
    diagnostics?.image_warnings ??
    images.filter((i) => i.severity !== 'ok' && i.placement !== 'hidden');
  const rawWarnings = Array.from(
    new Set([
      ...(diagnostics?.warnings ?? []),
      ...(isImposed ? (volumeSettings?.warnings ?? []) : []),
      ...(isImposed ? (imposedOutput?.warnings ?? []) : []),
    ]),
  );

  const shortCount = shortItems.length;
  const widowCount = widowItems.length;
  const imageCount = imageItems.length;
  const warnCount = rawWarnings.length;

  const summaryItems: string[] = [];
  for (const w of rawWarnings) summaryItems.push(humanizeNote(w));
  for (const img of imageItems) {
    const dpi = img.effective_dpi ? `${Math.floor(img.effective_dpi)} DPI` : img.severity;
    const name = img.asset_id.split('/').pop() ?? img.asset_id;
    summaryItems.push(`${name}: ${dpi}`);
  }
  for (const s of shortItems) {
    summaryItems.push(`${s.title} ends with ${s.trailing_lines} line(s) on p. ${s.page}`);
  }
  for (const w of widowItems) {
    summaryItems.push(`${w.kind} on p. ${w.page}`);
  }

  const shownItems = summaryItems.slice(0, 5);
  const overflowCount = summaryItems.length - shownItems.length;

  const firstTab: InspectorTabId =
    warnCount > 0
      ? 'warnings'
      : imageCount > 0
        ? 'images'
        : shortCount > 0
          ? 'trailing'
          : 'widows';

  return (
    <QDialog
      open
      onOpenChange={(open) => {
        if (!open) cancelExportPreflight();
      }}
      title={t('preflight.title')}
      size="md"
      testId="export-preflight-dialog"
      footer={
        <>
          <QButton
            variant="secondary"
            size="sm"
            testId="preflight-inspect"
            onClick={() => {
              cancelExportPreflight();
              setInspectorTab(firstTab);
              setInspectorOpen(true);
            }}
          >
            {t('preflight.inspect')}
          </QButton>
          <QButton
            variant="primary"
            size="sm"
            testId="preflight-download-anyway"
            onClick={() => void confirmExportPreflight()}
          >
            {t('preflight.downloadAnyway')}
          </QButton>
        </>
      }
    >
      <div className={styles.preflightBody}>
        <span className={styles.guidanceIcon} aria-hidden="true">
          <TriangleAlert />
        </span>
        <div style={{ flex: 1, minWidth: 0 }}>
          <p className={styles.preflightLead}>{t('preflight.body')}</p>
          <div className={styles.bookOptChips} style={{ marginBlockStart: 8 }}>
            {warnCount > 0 && <QBadge tone="warn">{tp('status.warnings', warnCount)}</QBadge>}
            {imageCount > 0 && (
              <QBadge tone="warn">
                {imageCount} {t('images.dpiLow')}
              </QBadge>
            )}
            {shortCount > 0 && <QBadge tone="warn">{tp('status.shortEnds', shortCount)}</QBadge>}
            {widowCount > 0 && <QBadge tone="warn">{tp('status.widows', widowCount)}</QBadge>}
          </div>
          {shownItems.length > 0 && (
            <ul className={styles.preflightList}>
              {shownItems.map((line, i) => (
                <li key={i}>{line}</li>
              ))}
              {overflowCount > 0 && (
                <li className={styles.preflightMore}>+{overflowCount} more in Craft Inspector</li>
              )}
            </ul>
          )}
        </div>
      </div>
    </QDialog>
  );
}
