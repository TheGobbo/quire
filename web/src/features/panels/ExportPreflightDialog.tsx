import { TriangleAlert } from '@/ui/icons';
import { useI18n } from '@/i18n';
import { type InspectorTabId, useStudio } from '@/state/studioStore';
import { QBadge, QButton, QDialog } from '@/ui';
import styles from '@/components/studio.module.css';

/**
 * Preflight check shown before downloading Reading PDF or Imposed Sheets PDF
 * whenever Craft Inspector has open layout, image DPI, or binding warnings.
 */
export function ExportPreflightDialog() {
  const { t, tp } = useI18n();
  const {
    exportPreflight,
    diagnostics,
    imposedOutput,
    images,
    confirmExportPreflight,
    cancelExportPreflight,
    setInspectorTab,
    setInspectorOpen,
  } = useStudio();

  if (!exportPreflight) return null;

  const shortCount = diagnostics?.short_trailing_pages.length ?? 0;
  const widowCount = diagnostics?.widows_and_orphans.length ?? 0;
  const imageCount =
    diagnostics?.image_warnings.length ??
    images.filter((i) => i.severity !== 'ok' && i.placement !== 'hidden').length;
  const warnCount =
    (diagnostics?.warnings.length ?? 0) + (imposedOutput?.warnings.length ?? 0);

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
      size="sm"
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
        <div>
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
        </div>
      </div>
    </QDialog>
  );
}
