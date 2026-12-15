import { formatStructuredWarningAtPage } from '@/client/humanizeError';
import { exportDetails, PrintDetails } from '@/features/printSummary';
import { useI18n } from '@/i18n';
import { selectCurrentSheets, selectTextDraftCount } from '@/state/store/helpers';
import { type InspectorTabId, useStudioShallow } from '@/state/studioStore';
import { QBadge, QButton, QDialog } from '@/ui';
import styles from '@/components/studio.module.css';
import {
  activeImageWarnings,
  dpiSeverityLabel,
  exportPreflightEngineWarnings,
  blocksPrint,
  imageRoleLabel,
  imageWarningHint,
  isOversizedImage,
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
    selectedNodeId,
    volumeSettings,
    diagnostics,
    imposedOutput,
    images,
    isPdfProject,
    textDraftCount,
    confirmExportPreflight,
    cancelExportPreflight,
    setSignaturesDialogOpen,
    openInspector,
  } = useStudioShallow((s) => ({
    exportPreflight: s.exportPreflight,
    structure: s.structure,
    activeVolumeId: s.activeVolumeId,
    selectedNodeId: s.selectedNodeId,
    volumeSettings: s.volumeSettings,
    diagnostics: s.diagnostics,
    imposedOutput: selectCurrentSheets(s),
    images: s.images,
    isPdfProject: s.isPdfProject,
    textDraftCount: selectTextDraftCount(s),
    confirmExportPreflight: s.confirmExportPreflight,
    cancelExportPreflight: s.cancelExportPreflight,
    setSignaturesDialogOpen: s.setSignaturesDialogOpen,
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
    { diagnostics, volumeSettings, imposedOutput, selection: { structure, selectedNodeId } },
    i18n,
    exportPreflight.delivery,
  );

  const shortCount = shortItems.length;
  const widowCount = widowItems.length;
  const imageCount = imageItems.length;
  const warnCount = engineWarnings.length;

  const count = warnCount + imageCount + shortCount + widowCount;
  const limit = 5;
  const oversized = imageItems.filter(isOversizedImage);
  const blocker = engineWarnings.find((w) => blocksPrint(w, exportPreflight.delivery));
  const blocked = oversized.length > 0 || !!blocker;
  const shownItems = oversized.slice(0, limit).map((img) => t('common.colonPair', {
    a: img.export_name || img.asset_id.split('/').pop() || img.asset_id,
    b: imageWarningHint(img, t) ?? t('images.statusTooLarge'),
  }));
  for (const w of engineWarnings.slice(0, limit - shownItems.length)) {
    shownItems.push(formatStructuredWarningAtPage(w, i18n));
  }
  for (const img of imageItems.filter((i) => !isOversizedImage(i)).slice(0, limit - shownItems.length)) {
    const severity = dpiSeverityLabel(img.severity, t);
    const dpi =
      img.effective_dpi != null
        ? `${t('images.dpiValue', { dpi: Math.floor(img.effective_dpi) })} (${severity})`
        : severity;
    const name = img.asset_id.split('/').pop() ?? img.asset_id;
    const role = imageRoleLabel(img.role, t);
    shownItems.push(t('common.colonPair', { a: role ? `${role} (${name})` : name, b: dpi }));
  }
  for (const s of shortItems.slice(0, limit - shownItems.length)) {
    shownItems.push(tp('preflight.shortItem', s.trailing_lines, { title: s.title, page: s.page }));
  }
  for (const w of widowItems.slice(0, limit - shownItems.length)) {
    const kind = w.kind === 'orphan' ? t('inspector.breakOrphan') : t('inspector.breakWidow');
    shownItems.push(t('preflight.breakItem', { kind, page: w.page }));
  }

  const overflowCount = count - shownItems.length;

  const listedSections: InspectorTabId[] = [];
  if (warnCount > 0) listedSections.push('warnings');
  if (imageCount > 0) listedSections.push('images');
  if (shortCount > 0) listedSections.push('trailing');
  if (widowCount > 0) listedSections.push('widows');
  const firstTab: InspectorTabId = oversized.length ? 'images' : listedSections[0] ?? 'warnings';
  // Open drafts alone also open the preflight; then Craft Inspector has nothing to show.
  const hasCraftNotes = count > 0;
  const draftsOnly = !hasCraftNotes && textDraftCount > 0;
  const title = oversized.length
    ? 'preflight.titleOversized'
    : blocker?.code === 'text_outside_trim' ? 'preflight.titleClipped'
    : blocker ? 'preflight.titleHidden'
    : draftsOnly ? 'preflight.titleDraftsOnly' : 'preflight.title';

  return (
    <QDialog
      open
      onOpenChange={(open) => {
        if (!open) cancelExportPreflight();
      }}
      title={t(title)}
      description={
        <PrintDetails
          items={exportDetails(i18n, exportPreflight, diagnostics, volumeSettings, structure?.volumes.length ?? 0)}
        />
      }
      size="md"
      testId="export-preflight-dialog"
      confirm
      footer={
        <>
          {hasCraftNotes && (
            <QButton
              variant={blocked ? 'primary' : 'secondary'}
              size="sm"
              testId="preflight-inspect"
              onClick={() => {
                cancelExportPreflight();
                if (exportPreflight.delivery) {
                  setSignaturesDialogOpen(false, { returnToImposeOptions: false });
                }
                openInspector({
                  sections: listedSections,
                  reveal: firstTab,
                });
              }}
            >
              {t('preflight.inspect')}
            </QButton>
          )}
          {!blocked && (
            <QButton
              variant="primary"
              size="sm"
              testId="preflight-download-anyway"
              onClick={() => void confirmExportPreflight()}
            >
              {t('preflight.downloadAnyway')}
            </QButton>
          )}
        </>
      }
    >
      {textDraftCount > 0 && (
        <p
          role="note"
          data-testid="export-preflight-drafts-note"
          className={`${styles.optHint} ${styles.optHintWarn}`}
        >
          {tp('edit.unsavedDraftsExcluded', textDraftCount)}
        </p>
      )}
      {hasCraftNotes && (
        <>
          <div className={styles.preflightSummary}>
            {exportPreflight.delivery?.type === 'signature' && (
              <span className={styles.optLabel}>{t('preflight.bookScope')}</span>
            )}
            {warnCount > 0 && <QBadge tone="warn">{tp('status.layoutWarnings', warnCount)}</QBadge>}
            {imageCount > 0 && <QBadge tone="warn">{tp(oversized.length ? 'images.warningCount' : 'preflight.imageDpiBadge', imageCount)}</QBadge>}
            {shortCount > 0 && <QBadge>{tp('status.shortEnds', shortCount)}</QBadge>}
            {widowCount > 0 && <QBadge>{tp('status.widows', widowCount)}</QBadge>}
          </div>
          <ul className={styles.preflightList}>
            {shownItems.map((line, i) => (
              <li key={i}>{line}</li>
            ))}
          </ul>
          {overflowCount > 0 && (
            <p className={styles.preflightMore}>{t('preflight.moreInInspector', { count: overflowCount })}</p>
          )}
        </>
      )}
    </QDialog>
  );
}
