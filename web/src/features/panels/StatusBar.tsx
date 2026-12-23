import { selectCurrentSheets } from '@/state/store/helpers';
import { Book, Checklist, ChevronUp, FileEdit } from '@/ui/icons';
import styles from './StatusBar.module.css';
import { useI18n } from '@/i18n';
import { useOversizeInfo } from '@/features/canvas/OversizeGuidance';
import { parseDraftKey } from '@/features/canvas/readingSync';
import { containsBlock } from '@/state/store/chapterWindow';
import { useStudioShallow } from '@/state/studioStore';
import { QButton, usePhoneLayout } from '@/ui';
import {
  activeImageWarnings,
  collectCountedEngineWarnings,
  statusWarningTally,
} from './inspectorWarnings';

export function StatusBar() {
  const i18n = useI18n();
  const { t, tp, formatNumber } = i18n;
  const {
    structure,
    isPdfProject,
    activeVolumeId,
    volumeSettings,
    diagnostics,
    chapterPreview,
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
    textDraftCount,
    hasUnloadedDraft,
    jumpToTextDraft,
  } = useStudioShallow((s) => {
    const draftKeys = Object.keys(s.textDrafts);
    const activeChapter = s.activeChapter;
    const hasUnloadedDraft = draftKeys.some((key) => {
      const target = parseDraftKey(key);
      return (
        !target ||
        !activeChapter ||
        target.nodeId !== activeChapter.node_id ||
        !containsBlock(activeChapter, target.blockIndex)
      );
    });
    return {
      structure: s.structure,
      isPdfProject: s.isPdfProject,
      activeVolumeId: s.activeVolumeId,
      volumeSettings: s.volumeSettings,
      diagnostics: s.diagnostics,
      chapterPreview: s.chapterPreview,
      imposedOutput: selectCurrentSheets(s),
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
      textDraftCount: draftKeys.length,
      hasUnloadedDraft,
      jumpToTextDraft: s.jumpToTextDraft,
    };
  });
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
  const imageWarnings = activeImageWarnings(
    diagnostics,
    images,
    volumeSettings?.artwork_diagnostics,
    isPdfProject,
    activeVolumeNodeIds,
  );
  const engineWarnCount = collectCountedEngineWarnings(
    { structure, volumeSettings, diagnostics, chapterPreview, imposedOutput, imageWarnings },
    i18n,
  ).length;
  const warningTally = statusWarningTally(engineWarnCount, imageWarnings.length, tp);
  const warningCount = warningTally.total;
  const showDraftsPill =
    Boolean(structure) &&
    !isPdfProject &&
    textDraftCount > 0 &&
    (canvasView !== 'edit' || hasUnloadedDraft);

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
    <div
      className={styles.statusBar}
      role="status"
      aria-live="polite"
      data-testid="status-bar"
    >
      {/* A phone sheet makes this inner wrapper inert, not the live region, which the tutorial card may own. */}
      <div className={styles.statusInert} data-q-sheet-inert-target="">
        <div
          className={styles.statusMetrics}
          data-testid="status-telemetry"
          {...telemetry}
        >
          {busyLabel ? (
            <span className={styles.statusBusy} data-testid="status-busy">
              <span className={styles.spinner} aria-hidden="true" />
              <span className={styles.statusBusyText}>{busyLabel}</span>
            </span>
          ) : (
            <span
              className={styles.statusState}
              data-tone={stateTone}
              data-testid="status-compile-badge"
              data-q-tip={stateTone === 'neutral' && structure ? estimateTip : undefined}
            >
              {stateLabel}
            </span>
          )}

          {structure && (
            <div className={styles.statusReadouts}>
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
                      onClick={() => setSignaturesDialogOpen(true, { view: 'map' })}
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
            </div>
          )}
        </div>

        {structure && diagnostics && !isPdfProject &&
          (shortEnds > 0 || widows > 0 || (!isPhone && warningCount === 0)) && (
          <span
            className={`${styles.statusFindings} ${shortEnds === 0 && widows === 0 && warningCount === 0 ? styles.statusSegClean : ''}`}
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
                    data-testid="status-short-ends"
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
                    data-testid="status-widows"
                    onClick={() => openInspector({ sections: ['widows'], reveal: 'widows' })}
                  >
                    {tp('status.widows', widows)}
                  </button>
                )}
              </>
            )}
          </span>
        )}

        <div className={styles.statusActions}>
          {showDraftsPill && (
            <QButton
              variant="ghost"
              size="xs"
              className={styles.statusDrafts}
              testId="status-text-drafts"
              ariaLabel={tp('status.textDrafts', textDraftCount)}
              title={t('status.textDraftsTip')}
              icon={<FileEdit aria-hidden="true" />}
              onClick={() => void jumpToTextDraft()}
            >
              {isPhone ? formatNumber(textDraftCount, 0) : tp('status.textDrafts', textDraftCount)}
            </QButton>
          )}
          {oversize && dismissedOversize === oversize.key && (
            <QButton
              variant="ghost"
              size="xs"
              className={styles.statusOversize}
              testId="status-oversize"
              ariaLabel={t('oversize.reopen')}
              title={t('oversize.reopen')}
              icon={<Book aria-hidden="true" />}
              onClick={() => setDismissedOversize(null)}
            >
              {!isPhone && t('oversize.reopen')}
            </QButton>
          )}
          {warningCount > 0 && (
            <QButton
              variant="ghost"
              size="xs"
              testId="status-warnings"
              title={warningTally.tip}
              onClick={() =>
                openInspector({ sections: warningTally.sections, reveal: warningTally.reveal })
              }
            >
              <span className={styles.statusWarnDot} aria-hidden="true" />
              {tp('status.warnings', warningCount)}
            </QButton>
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
              icon={<Checklist />}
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
      </div>
    </div>
  );
}
