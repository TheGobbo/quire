import { ChevronUp, FileEdit, Ruler, TriangleAlert } from '@/ui/icons';
import styles from './StatusBar.module.css';
import { useI18n } from '@/i18n';
import { useOversizeInfo } from '@/features/canvas/OversizeGuidance';
import { parseDraftKey } from '@/features/canvas/readingSync';
import { useStudioShallow } from '@/state/studioStore';
import { QBadge, QButton, usePhoneLayout } from '@/ui';
import { activeImageWarnings, collectEngineWarnings } from './inspectorWarnings';

export function StatusBar() {
  const i18n = useI18n();
  const { t, tp, formatNumber } = i18n;
  const {
    structure,
    isPdfProject,
    activeVolumeId,
    volumeSettings,
    diagnostics,
    imposedOutput,
    images,
    compileState,
    inspectorOpen,
    setInspectorOpen,
    openInspector,
    busyLabel,
    dismissedOversize,
    setDismissedOversize,
    setSignaturesDialogOpen,
    canvasView,
    activeChapter,
    textDrafts,
    jumpToTextDraft,
  } = useStudioShallow((s) => ({
    structure: s.structure,
    isPdfProject: s.isPdfProject,
    activeVolumeId: s.activeVolumeId,
    volumeSettings: s.volumeSettings,
    diagnostics: s.diagnostics,
    imposedOutput: s.imposedOutput,
    images: s.images,
    compileState: s.compileState,
    inspectorOpen: s.inspectorOpen,
    setInspectorOpen: s.setInspectorOpen,
    openInspector: s.openInspector,
    busyLabel: s.busyLabel,
    dismissedOversize: s.dismissedOversize,
    setDismissedOversize: s.setDismissedOversize,
    setSignaturesDialogOpen: s.setSignaturesDialogOpen,
    canvasView: s.canvasView,
    activeChapter: s.activeChapter,
    textDrafts: s.textDrafts,
    jumpToTextDraft: s.jumpToTextDraft,
  }));
  const oversize = useOversizeInfo();
  const isPhone = usePhoneLayout();

  const activeEstimate = structure?.volumes.find((v) => v.volume_id === activeVolumeId);
  const pages =
    diagnostics?.total_pages ??
    structure?.pdf_source?.page_count ??
    activeEstimate?.estimated_pages ??
    null;
  // diagnostics.signature_plan is kept in sync with every imposition patch (and replaced by the
  // exact plan after each impose), so it leads; the imposed plan and the estimate are fallbacks.
  const plan =
    diagnostics?.signature_plan ??
    imposedOutput?.plan ??
    activeEstimate?.estimated_signature_plan ??
    null;
  const sigCount = plan?.sheets_per_sig.length ?? 0;
  const sheetCount = plan?.total_sheets ?? 0;
  const blankCount = plan?.blank_pages ?? 0;
  const flyleafCount = plan
    ? ((plan.front_flyleaf_pages ?? 0) + (plan.back_flyleaf_pages ?? 0)) / 2
    : 0;
  // The core computes the spine: for the compiled plan at the current caliper once the book is
  // compiled, and as an estimate before that. The bar never recomputes it.
  const spineMm =
    volumeSettings?.compiled_spine_mm ??
    diagnostics?.estimated_spine_mm ??
    activeEstimate?.estimated_spine_mm ??
    null;
  // Before a compile, pages, signatures, sheets, blanks, and spine come from the core estimate.
  const isEstimated = !isPdfProject && !diagnostics;
  const estimateTip = isEstimated ? t('status.estimatedTip') : undefined;
  const showVolume = !isPdfProject && (structure?.volumes.length ?? 0) > 1;
  const shortEnds = isPdfProject ? 0 : (diagnostics?.short_trailing_pages.length ?? 0);
  const widows = isPdfProject ? 0 : (diagnostics?.widows_and_orphans.length ?? 0);
  const activeVolumeNodeIds = activeEstimate?.node_ids?.length
    ? new Set(activeEstimate.node_ids)
    : null;
  const imageWarnCount = activeImageWarnings(
    diagnostics,
    images,
    volumeSettings?.artwork_diagnostics,
    isPdfProject,
    activeVolumeNodeIds,
  ).length;
  const engineWarnCount = collectEngineWarnings(
    { structure, volumeSettings, diagnostics, imposedOutput },
    i18n,
  ).length;
  const warningCount = engineWarnCount + imageWarnCount;
  const warningTipParts: string[] = [];
  if (engineWarnCount > 0) warningTipParts.push(tp('status.layoutWarnings', engineWarnCount));
  if (imageWarnCount > 0) warningTipParts.push(tp('preflight.imageDpiBadge', imageWarnCount));
  const warningTip = warningTipParts.length > 0 ? warningTipParts.join(' · ') : undefined;
  const draftKeys = Object.keys(textDrafts);
  const textDraftCount = draftKeys.length;
  const activeChapterNodeId = activeChapter?.node_id ?? null;
  const hasDraftOutsideActiveChapter =
    activeChapterNodeId === null
      ? textDraftCount > 0
      : draftKeys.some((k) => parseDraftKey(k)?.nodeId !== activeChapterNodeId);
  const showDraftsPill =
    Boolean(structure) &&
    !isPdfProject &&
    textDraftCount > 0 &&
    (canvasView !== 'edit' || hasDraftOutsideActiveChapter);

  const stateLabel =
    compileState === 'compiling'
      ? t('status.compiling')
      : compileState === 'imposing'
        ? t('status.imposing')
        : compileState === 'error'
          ? t('status.error')
          : !structure
            ? t('status.noProject')
            : diagnostics
              ? isPdfProject
                ? t('status.pdfReady')
                : t('status.compiled')
              : t('status.preview');

  const stateTone =
    compileState === 'error'
      ? 'danger'
      : compileState === 'compiling' || compileState === 'imposing'
        ? 'warn'
        : diagnostics
          ? 'ok'
          : 'neutral';

  const telemetry: Record<`data-${string}`, string> = {
    'data-quire-status-volume': structure ? String(activeVolumeId) : '',
    'data-quire-status-volumes': structure ? String(structure.volumes.length) : '',
    'data-quire-status-pages': pages !== null ? String(pages) : '',
    'data-quire-status-sigs': plan ? String(sigCount) : '',
    'data-quire-status-sheets': plan ? String(sheetCount) : '',
    'data-quire-status-blanks': plan ? String(blankCount) : '',
    'data-quire-status-flyleaves': plan ? String(flyleafCount) : '',
    'data-quire-status-spine-mm': spineMm !== null ? spineMm.toFixed(1) : '',
  };

  return (
    <footer
      className={styles.statusBar}
      role="status"
      aria-live="polite"
      data-testid="status-bar"
    >
      <div
        className={styles.statusMetrics}
        data-testid="status-telemetry"
        data-q-sheet-inert-target=""
        {...telemetry}
      >
        {busyLabel ? (
          <span className={styles.statusBusy} data-testid="status-busy">
            <span className={styles.spinner} aria-hidden="true" />
            {busyLabel}
          </span>
        ) : (
          <QBadge tone={stateTone} testId="status-compile-badge">
            {stateLabel}
          </QBadge>
        )}

        {structure && (
          <>
            {isPdfProject && structure.pdf_source ? (
              <span className={styles.statusSeg} data-seg="source">
                {t('pane.pdfSize', {
                  w: formatNumber(structure.pdf_source.page_width_mm, 0),
                  h: formatNumber(structure.pdf_source.page_height_mm, 0),
                })}
              </span>
            ) : (
              showVolume && (
                <span className={styles.statusSeg} data-seg="volume">
                  {t('status.volumeOf', { id: activeVolumeId, total: structure.volumes.length })}
                </span>
              )
            )}
            {pages !== null && pages > 0 && (
              <span className={styles.statusSeg} data-seg="pages" data-q-tip={estimateTip}>
                {t(isEstimated ? 'status.pagesEst' : 'status.pages', {
                  pages: formatNumber(pages, 0),
                })}
              </span>
            )}
            {sigCount > 0 && (
              <span
                className={`${styles.statusSeg} ${styles.statusSegCompact}`}
                data-seg="sigs"
                data-q-tip={estimateTip}
              >
                {isPhone ? (
                  <span>{tp('status.sigs', sigCount)}</span>
                ) : (
                  <button
                    type="button"
                    className={`${styles.statusLink} ${styles.statusLinkOpen}`}
                    data-testid="status-open-signatures-map"
                    data-q-tip={t('sig.openMapTip')}
                    onClick={() => setSignaturesDialogOpen(true)}
                  >
                    {tp('status.sigs', sigCount)}
                  </button>
                )}
              </span>
            )}
            {sheetCount > 0 && (
              <span
                className={`${styles.statusSeg} ${styles.statusSegLow}`}
                data-seg="sheets"
                data-q-tip={estimateTip}
              >
                {tp('status.sheets', sheetCount)}
              </span>
            )}
            {blankCount > 0 && (
              <span
                className={`${styles.statusSeg} ${styles.statusSegLow}`}
                data-seg="blanks"
                data-q-tip={estimateTip}
              >
                {tp(isEstimated ? 'status.blanksEst' : 'status.blanks', blankCount)}
              </span>
            )}
            {flyleafCount > 0 && (
              <span className={`${styles.statusSeg} ${styles.statusSegLow}`} data-seg="flyleaves">
                {tp('status.flyleaves', flyleafCount)}
              </span>
            )}
            {spineMm !== null && spineMm > 0 && (
              <span
                className={`${styles.statusSeg} ${styles.statusSegMid}`}
                data-seg="spine"
                data-q-tip={estimateTip}
              >
                {t('status.spine', { mm: formatNumber(spineMm, 1) })}
              </span>
            )}
            {!isPhone && diagnostics && !isPdfProject && (shortEnds > 0 || widows > 0 || warningCount === 0) && (
              <span
                className={`${styles.statusSeg} ${shortEnds === 0 && widows === 0 && warningCount === 0 ? styles.statusSegClean : ''}`}
                data-seg="layout"
              >
                {shortEnds === 0 && widows === 0 && warningCount === 0 ? (
                  <span data-testid="status-layout-clean">{t('status.layoutClean')}</span>
                ) : (
                  <>
                    {shortEnds > 0 && (
                      <button
                        type="button"
                        className={`${styles.statusLink} ${styles.statusLinkWarn}`}
                        onClick={() => openInspector({ sections: ['trailing'], reveal: 'trailing' })}
                      >
                        {tp('status.shortEnds', shortEnds)}
                      </button>
                    )}
                    {shortEnds > 0 && widows > 0 && (
                      <span className={styles.statusSep} aria-hidden="true">
                        ·
                      </span>
                    )}
                    {widows > 0 && (
                      <button
                        type="button"
                        className={`${styles.statusLink} ${styles.statusLinkWarn}`}
                        onClick={() => openInspector({ sections: ['widows'], reveal: 'widows' })}
                      >
                        {tp('status.widows', widows)}
                      </button>
                    )}
                  </>
                )}
              </span>
            )}
          </>
        )}
      </div>

      <div className={styles.statusActions} data-q-sheet-inert-target="">
        {showDraftsPill && (
          <button
            type="button"
            className={styles.statusDrafts}
            data-testid="status-text-drafts"
            data-q-tip={t('status.textDraftsTip')}
            onClick={() => void jumpToTextDraft()}
          >
            <FileEdit size={13} aria-hidden="true" />
            {tp('status.textDrafts', textDraftCount)}
          </button>
        )}
        {oversize && dismissedOversize === oversize.key && (
          <button
            type="button"
            className={styles.statusWarnings}
            data-testid="status-oversize"
            onClick={() => setDismissedOversize(null)}
          >
            <TriangleAlert size={14} aria-hidden="true" />
            {t('oversize.reopen')}
          </button>
        )}
        {warningCount > 0 && (
          <button
            type="button"
            className={styles.statusWarnings}
            data-testid="status-warnings"
            data-q-tip={warningTip}
            onClick={() => {
              const sections: ('warnings' | 'images')[] = [];
              if (engineWarnCount > 0) sections.push('warnings');
              if (imageWarnCount > 0) sections.push('images');
              openInspector({
                sections,
                reveal: engineWarnCount > 0 ? 'warnings' : 'images',
              });
            }}
          >
            <TriangleAlert size={14} aria-hidden="true" />
            {tp('status.warnings', warningCount)}
          </button>
        )}
        {structure && (
          <QButton
            variant="ghost"
            size="xs"
            active={inspectorOpen}
            pressed={inspectorOpen}
            ariaLabel={t('status.inspectorToggle')}
            title={isPhone ? t('status.inspectorToggle') : t('tip.inspector')}
            testId="status-inspector-toggle"
            className={isPhone ? styles.statusInspectorPhoneBtn : undefined}
            icon={<Ruler size={isPhone ? 14 : 13} />}
            onClick={() => setInspectorOpen(!inspectorOpen)}
          >
            {isPhone ? (
              <ChevronUp size={13} aria-hidden="true" />
            ) : (
              t('status.inspectorToggle')
            )}
          </QButton>
        )}
      </div>
    </footer>
  );
}
