import { TriangleAlert } from '@/ui/icons';
import { formatStructuredWarning } from '@/client/humanizeError';
import { useI18n } from '@/i18n';
import { selectTextDraftCount } from '@/state/store/helpers';
import { type InspectorTabId, useStudioShallow } from '@/state/studioStore';
import { QBadge, QButton, QDialog } from '@/ui';
import styles from '@/components/studio.module.css';
import {
  activeImageWarnings,
  dpiSeverityLabel,
  exportPreflightEngineWarnings,
  imageRoleLabel,
} from './inspectorWarnings';

/**
 * Preflight check shown before downloading Reading PDF or Imposed Sheets PDF
 * whenever Craft Inspector has open layout, image DPI, or (for Imposed PDF) binding warnings,
 * or Text view has unsaved drafts the PDF will leave out.
 */
export function ExportPreflightDialog() {
  const i18n = useI18n();
  const { t, tp } = i18n;
  const {
    exportPreflight,
    structure,
    activeVolumeId,
    volumeSettings,
    diagnostics,
    imposedOutput,
    images,
    isPdfProject,
    textDraftCount,
    confirmExportPreflight,
    cancelExportPreflight,
    openInspector,
  } = useStudioShallow((s) => ({
    exportPreflight: s.exportPreflight,
    structure: s.structure,
    activeVolumeId: s.activeVolumeId,
    volumeSettings: s.volumeSettings,
    diagnostics: s.diagnostics,
    imposedOutput: s.imposedOutput,
    images: s.images,
    isPdfProject: s.isPdfProject,
    textDraftCount: selectTextDraftCount(s),
    confirmExportPreflight: s.confirmExportPreflight,
    cancelExportPreflight: s.cancelExportPreflight,
    openInspector: s.openInspector,
  }));

  if (!exportPreflight) return null;

  const shortItems = diagnostics?.short_trailing_pages ?? [];
  const widowItems = diagnostics?.widows_and_orphans ?? [];
  const activeVol = structure?.volumes.find((v) => v.volume_id === activeVolumeId);
  const volumeNodeIds = activeVol?.node_ids?.length ? new Set(activeVol.node_ids) : null;
  const imageItems = activeImageWarnings(
    diagnostics,
    images,
    volumeSettings?.artwork_diagnostics,
    isPdfProject,
    volumeNodeIds,
  );
  const engineWarnings = exportPreflightEngineWarnings(
    exportPreflight.kind,
    { diagnostics, volumeSettings, imposedOutput },
    i18n,
  );

  const shortCount = shortItems.length;
  const widowCount = widowItems.length;
  const imageCount = imageItems.length;
  const warnCount = engineWarnings.length;

  const summaryItems: string[] = [];
  for (const w of engineWarnings) summaryItems.push(formatStructuredWarning(w, i18n));
  for (const img of imageItems) {
    const severity = dpiSeverityLabel(img.severity, t);
    const dpi =
      img.effective_dpi != null
        ? `${t('images.dpiValue', { dpi: Math.floor(img.effective_dpi) })} (${severity})`
        : severity;
    const name = img.asset_id.split('/').pop() ?? img.asset_id;
    const role = imageRoleLabel(img.role, t);
    summaryItems.push(t('common.colonPair', { a: role ? `${role} (${name})` : name, b: dpi }));
  }
  for (const s of shortItems) {
    summaryItems.push(tp('preflight.shortItem', s.trailing_lines, { title: s.title, page: s.page }));
  }
  for (const w of widowItems) {
    const kind = w.kind === 'orphan' ? t('inspector.breakOrphan') : t('inspector.breakWidow');
    summaryItems.push(t('preflight.breakItem', { kind, page: w.page }));
  }

  const shownItems = summaryItems.slice(0, 5);
  const overflowCount = summaryItems.length - shownItems.length;

  const listedSections: InspectorTabId[] = [];
  if (warnCount > 0) listedSections.push('warnings');
  if (imageCount > 0) listedSections.push('images');
  if (shortCount > 0) listedSections.push('trailing');
  if (widowCount > 0) listedSections.push('widows');
  const firstTab: InspectorTabId = listedSections[0] ?? 'warnings';
  // Open drafts alone also open the preflight; then Craft Inspector has nothing to show.
  const hasCraftNotes = summaryItems.length > 0;
  const draftsOnly = !hasCraftNotes && textDraftCount > 0;

  return (
    <QDialog
      open
      onOpenChange={(open) => {
        if (!open) cancelExportPreflight();
      }}
      title={t(draftsOnly ? 'preflight.titleDraftsOnly' : 'preflight.title')}
      size="md"
      testId="export-preflight-dialog"
      confirm
      footer={
        <>
          {hasCraftNotes && (
            <QButton
              variant="secondary"
              size="sm"
              testId="preflight-inspect"
              onClick={() => {
                cancelExportPreflight();
                openInspector({
                  sections: listedSections.length > 0 ? listedSections : [firstTab],
                  reveal: firstTab,
                });
              }}
            >
              {t('preflight.inspect')}
            </QButton>
          )}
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
          {hasCraftNotes && <p className={styles.preflightLead}>{t('preflight.body')}</p>}
          {hasCraftNotes && (
            <div className={styles.bookOptChips} style={{ marginBlockStart: 8 }}>
              {warnCount > 0 && <QBadge tone="warn">{tp('status.layoutWarnings', warnCount)}</QBadge>}
              {imageCount > 0 && <QBadge tone="warn">{tp('preflight.imageDpiBadge', imageCount)}</QBadge>}
              {shortCount > 0 && <QBadge tone="warn">{tp('status.shortEnds', shortCount)}</QBadge>}
              {widowCount > 0 && <QBadge tone="warn">{tp('status.widows', widowCount)}</QBadge>}
            </div>
          )}
          {shownItems.length > 0 && (
            <ul className={styles.preflightList}>
              {shownItems.map((line, i) => (
                <li key={i}>{line}</li>
              ))}
              {overflowCount > 0 && (
                <li className={styles.preflightMore}>{t('preflight.moreInInspector', { count: overflowCount })}</li>
              )}
            </ul>
          )}
          {textDraftCount > 0 && (
            <p
              role="note"
              data-testid="export-preflight-drafts-note"
              className={`${styles.optHint} ${styles.optHintWarn}`}
            >
              {tp('edit.unsavedDraftsExcluded', textDraftCount)}
            </p>
          )}
        </div>
      </div>
    </QDialog>
  );
}
