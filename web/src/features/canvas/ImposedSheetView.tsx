import { ChevronLeft, ChevronRight, MoveHorizontal, Play, X } from '@/ui/icons';
import { useCallback, useEffect, useRef, useState } from 'react';
import { formatPrintScalePercent, formatStructuredWarning } from '@/client/humanizeError';
import { FoldGuides } from '@/components/FoldGuides';
import { useImposeOptionsSpotlight, useRibbonSpotlight } from '@/features/ribbon/useRibbonSpotlight';
import { signatureOfSheet } from './signatureRuns';
import { printPass } from '@/features/printSummary';
import { useI18n } from '@/i18n';
import { useStudioShallow } from '@/state/studioStore';
import { QBadge, QButton, QPendingSpinner, QSheet, QSwitch, useDelayedPending, usePhoneLayout } from '@/ui';
import styles from '@/components/studio.module.css';
import {
  PX_PER_PT,
  STAGE_PAD,
  useElementSize,
  useFitZoom,
  usePageTurnKeys,
  fitScale,
} from './canvasHooks';
import {
  CanvasPill,
  GuidesToggle,
  PillDivider,
  PillMoreButton,
  PillMoreRow,
  usePillMoreSheet,
  ZoomControls,
} from './CanvasPill';
import { useCanvasGestures } from './useCanvasGestures';
import { useOversizeInfo, useSourceTurnSuggestion } from './OversizeGuidance';
import { PdfDocumentError, PdfPageCanvas, usePdfDocument, usePdfPageSize } from './PdfPageCanvas';
import { PdfPreviewNotice } from './PdfPreviewNotice';
import { sheetSidePages, sheetSidesLayout, SHEET_SIDE_GAP, stepSheet } from './sheetSides';
import { decodeOutputSide, encodeOutputSide } from './spreadMath';

const A4_LANDSCAPE_PT = { width: 841.89, height: 595.28 };

/**
 * Computes the output PDF page index for toggling the active sheet between front and back,
 * respecting duplex mode and manual-duplex back-pass ordering.
 */
export function toggleSheetBackIndex(
  sheetNum: number,
  currentSide: 'front' | 'back',
  totalSheets: number,
  numPages: number,
  duplexMode: 'duplex' | 'manual_duplex' | 'fronts_only' | 'backs_only',
  reverseManualBacks: boolean,
): number {
  return Math.min(
    numPages - 1,
    encodeOutputSide(
      sheetNum,
      currentSide === 'back' ? 'front' : 'back',
      totalSheets,
      duplexMode,
      reverseManualBacks,
    ),
  );
}

/**
 * Project generation whose book has been imposed at least once. The view never imposes on first
 * show; once a book has sheets, a later invalidation (page direction, undo) re-imposes on its own.
 * Module scope because the view unmounts whenever the canvas switches away from Sheets.
 */
let imposedProjectGen: number | null = null;

export function ImposedSheetView({ sewingSide }: { sewingSide?: number | null }) {
  const i18n = useI18n();
  const { t, formatNumber } = i18n;
  const isPhone = usePhoneLayout();
  const showRibbonControl = useRibbonSpotlight();
  const showImposeControl = useImposeOptionsSpotlight();
  const {
    structure,
    isPdfProject,
    ribbonTab,
    ribbonSheetOpen,
    leftPaneOpen,
    volumeSettings,
    imposedOutput,
    retained,
    impositionPending,
    diagnostics,
    compileState,
    activeSheetIndex,
    setActiveSheetIndex,
    imposeActiveVolume,
    imposeOptionsOpen,
    signaturesDialogOpen,
    showPrintGuides,
    setShowPrintGuides,
    projectGen,
    updateImposition,
    lowMemory,
  } = useStudioShallow((s) => ({
    structure: s.structure,
    isPdfProject: s.isPdfProject,
    ribbonTab: s.ribbonTab,
    ribbonSheetOpen: s.ribbonSheetOpen,
    leftPaneOpen: s.leftPaneOpen,
    volumeSettings: s.volumeSettings,
    imposedOutput: s.imposedOutput,
    retained: !!s.imposedOutput && (s.impositionPending || s.reimposeOwed),
    impositionPending: s.impositionPending,
    diagnostics: s.diagnostics,
    compileState: s.compileState,
    activeSheetIndex: s.activeSheetIndex,
    setActiveSheetIndex: s.setActiveSheetIndex,
    imposeActiveVolume: s.imposeActiveVolume,
    imposeOptionsOpen: s.activeModal?.kind === 'imposeOptions',
    signaturesDialogOpen: s.activeModal?.kind === 'signatures',
    showPrintGuides: s.showPrintGuides,
    setShowPrintGuides: s.setShowPrintGuides,
    projectGen: s.projectGen,
    updateImposition: s.updateImposition,
    lowMemory: s.memoryProfile === 'low_memory',
  }));
  const [stageRef, stage] = useElementSize();
  // Fold word tools (Guides + Zoom) into More on phones and narrow desktop stages (e.g. 760px
  // with LeftPane or 1024px with TutorialRail) so the canvas bar never clips or overflows.
  const foldTools = isPhone || (stage.width > 0 && stage.width < 560);
  const [moreOpen, setMoreOpen] = usePillMoreSheet(foldTools, ribbonSheetOpen, isPhone && leftPaneOpen);
  const oversize = useOversizeInfo() !== null;
  // A PDF whose pages would print larger turned 90°: this view's scale banner carries the action.
  const refreshing = impositionPending || compileState === 'imposing' || compileState === 'compiling';
  const updating = useDelayedPending(retained);
  const showPrevious = updating || (retained && compileState === 'error');
  const suggestion = useSourceTurnSuggestion();
  const turn = retained ? null : suggestion;
  const reimposeRequested = useRef(false);
  const [dismissedScaleKey, setDismissedScaleKey] = useState<string | null>(null);
  const zoomState = useFitZoom();
  const scrollStageRef = useRef<HTMLDivElement | null>(null);
  const { doc, numPages, error: pdfError, skippedImagePages, missingResource, reload } =
    usePdfDocument(imposedOutput?.pdfBytes ?? null);
  const sheetSize = usePdfPageSize(doc) ?? A4_LANDSCAPE_PT;
  const clampedIdx = Math.max(0, Math.min(numPages - 1, activeSheetIndex));
  const plan = imposedOutput?.plan ?? diagnostics?.signature_plan ?? null;
  const imp = imposedOutput?.imposition ?? volumeSettings?.imposition;
  const duplexMode = imp?.duplex_mode ?? 'duplex';
  const reverseManualBacks = imp?.reverse_manual_backs ?? true;
  const totalSheets = plan?.total_sheets ?? Math.max(1, Math.ceil(numPages / 2));
  const { arrangement, scale } = sheetSidesLayout({
    stage,
    sheet: sheetSize,
    pad: STAGE_PAD,
    mode: zoomState.mode,
    zoom: zoomState.zoom,
    phone: isPhone,
    lowMemory,
    duplexMode,
  });
  // Front and back together whenever showing both costs neither side any scale.
  const sheetSides = sheetSidePages(clampedIdx, totalSheets, numPages, duplexMode, reverseManualBacks);
  const pair = arrangement === 'single' ? null : sheetSides;

  // First show waits for the explicit Impose Sheets action. After the book has sheets once,
  // losing them (an invalidating setting, undo) re-imposes without asking again.
  useEffect(() => {
    if (imposedOutput) {
      imposedProjectGen = projectGen;
      reimposeRequested.current = false;
      return;
    }
    if (
      !reimposeRequested.current &&
      imposedProjectGen === projectGen &&
      !imposeOptionsOpen &&
      !signaturesDialogOpen &&
      structure &&
      !oversize &&
      (ribbonTab === 'impose' || isPdfProject) &&
      compileState !== 'imposing' &&
      compileState !== 'compiling' &&
      compileState !== 'error'
    ) {
      reimposeRequested.current = true;
      void imposeActiveVolume();
    }
  }, [
    imposedOutput,
    projectGen,
    imposeOptionsOpen,
    signaturesDialogOpen,
    structure,
    oversize,
    ribbonTab,
    isPdfProject,
    compileState,
    imposeActiveVolume,
  ]);

  // With both sides shown, a turn moves a whole sheet; otherwise it moves one PDF page.
  const prevIdx = pair
    ? stepSheet(clampedIdx, -1, totalSheets, numPages, duplexMode, reverseManualBacks)
    : clampedIdx > 0
      ? clampedIdx - 1
      : null;
  const nextIdx = pair
    ? stepSheet(clampedIdx, 1, totalSheets, numPages, duplexMode, reverseManualBacks)
    : clampedIdx < numPages - 1
      ? clampedIdx + 1
      : null;
  const goPrev = useCallback(() => {
    if (prevIdx !== null) setActiveSheetIndex(prevIdx);
  }, [prevIdx, setActiveSheetIndex]);
  const goNext = useCallback(() => {
    if (nextIdx !== null) setActiveSheetIndex(nextIdx);
  }, [nextIdx, setActiveSheetIndex]);
  usePageTurnKeys(Boolean(doc) && numPages > 0, 'ltr', goPrev, goNext);
  const base = fitScale(stage, sheetSize, STAGE_PAD, 1);
  const relative = base > 0 ? scale / base : 1;
  useCanvasGestures(scrollStageRef, {
    zoom: zoomState,
    relative,
    ready: Boolean(doc) && numPages > 0,
    onZoomPage: pair ? setActiveSheetIndex : undefined,
    enabled: Boolean(doc) && numPages > 1,
    dir: 'ltr',
    onPrev: goPrev,
    onNext: goNext,
  });

  if (pdfError) {
    return <PdfDocumentError error={pdfError} reload={reload} testId="imposed-pdf-error" />;
  }

  if (imposedOutput && !doc) {
    return (
      <div className={styles.bootLoadingStage} ref={stageRef} aria-busy="true">
        <QPendingSpinner pending label={t('common.loading')} />
      </div>
    );
  }

  if (!doc || numPages === 0) {
    return (
      <div className={styles.canvasStage} data-testid="imposed-empty-stage">
        <div className={styles.emptyCard} data-q-empty-card="">
          <h2 className={styles.emptyCardTitle}>{t('canvas.imposeTitle')}</h2>
          <p className={styles.emptyCardBody}>
            {printPass(t, duplexMode) ?? t('canvas.imposePrompt')}
          </p>
          <QButton
            variant="primary"
            size="md"
            icon={<Play />}
            busy={compileState === 'imposing'}
            disabled={compileState === 'compiling'}
            testId="btn-impose-from-canvas"
            onClick={() => void imposeActiveVolume()}
          >
            {t('impose.imposeAndView')}
          </QButton>
        </div>
      </div>
    );
  }

  const verticalFoldFracs = imposedOutput?.imposition_summary.vertical_fold_fracs ?? [0.5];
  const horizontalFoldFracs = imposedOutput?.imposition_summary.horizontal_fold_fracs ?? [];
  const { sheetNum, side } = decodeOutputSide(
    clampedIdx,
    totalSheets,
    duplexMode,
    reverseManualBacks,
  );
  const activeSig = signatureOfSheet(plan, sheetNum);

  // Non-scaling warnings (such as omitted trim marks on full-bleed sheets) live in Craft Inspector.
  // Only an active page shrink-to-fit warning appears as a dismissible bar here with a direct fix link.
  const isScaled =
    (imp?.scaling_mode ?? 'original') === 'original' &&
    imposedOutput?.scaleFactor !== undefined &&
    imposedOutput.scaleFactor < 0.999;
  const scaleWarnings = isScaled
    ? (imposedOutput?.structured_warnings ?? []).filter((w) => w.code === 'pages_scaled_down')
    : [];
  const scaleKey = [...scaleWarnings.map((w) => w.message), turn?.key ?? ''].join('|');
  const showScaleBanner =
    (scaleWarnings.length > 0 || turn !== null) && dismissedScaleKey !== scaleKey;
  const scaleText = [
    scaleWarnings.map((w) => formatStructuredWarning(w, i18n)).join(' · '),
    turn ? t('oversize.turnSummary', { pct: Math.round(Math.min(1, turn.turnedScale) * 100) }) : '',
  ]
    .filter(Boolean)
    .join(' ');
  const canSwitchSide = duplexMode === 'duplex' || duplexMode === 'manual_duplex';
  // The back shows as printed, the way the PDF holds it, never turned upright.
  const sheetFaces: { side: 'front' | 'back'; idx: number }[] = sheetSides
    ? [
        { side: 'front', idx: sheetSides.front },
        { side: 'back', idx: sheetSides.back },
      ]
    : [{ side, idx: clampedIdx }];
  const shownSides = pair ? sheetFaces : [{ side, idx: clampedIdx }];
  // Scope the notice to the physical sheet. Its own height can change whether
  // both sides fit, so tying it to the arrangement would make the stage flicker.
  const skippedSides = sheetFaces
    .filter(({ idx }) => skippedImagePages?.has(idx + 1))
    .map((face) => t(face.side === 'front' ? 'canvas.sheetFront' : 'canvas.sheetBack'));

  return (
    <>
      <PdfPreviewNotice locations={skippedSides} missingResource={missingResource} />
      {showPrevious && (
        <div
          className={`${styles.banner} ${styles.bannerWarn} ${styles.inlineBanner}`}
          role="status"
          data-testid="previous-sheets"
        >
          <span>{t('canvas.previousSheets')}</span>
          {!refreshing && (
            <QButton size="xs" variant="secondary" onClick={() => void imposeActiveVolume()}>
              {t('impose.imposeAndView')}
            </QButton>
          )}
        </div>
      )}
      {!showPrevious && showScaleBanner && (
        <div
          className={`${styles.banner} ${styles.bannerWarn} ${styles.inlineBanner}`}
          data-testid="imposed-warnings-banner"
        >
          <span>{scaleText}</span>
          <div className={styles.ribbonRow}>
            {turn && (
              <QButton
                variant="secondary"
                size="xs"
                testId="btn-rotate-source-pages"
                onClick={() => void updateImposition({ source_rotation: 'cw90' })}
              >
                {t('oversize.turnPages')}
              </QButton>
            )}
            <QButton
              variant="secondary"
              size="xs"
              onClick={() => {
                if (isPdfProject) {
                  showImposeControl(
                    '[data-testid="select-scaling-mode"]',
                    t('inspector.beaconScalingMode'),
                  );
                } else {
                  showRibbonControl(
                    'typeset',
                    '[data-testid="select-trim-preset"]',
                    t('inspector.beaconAdjustTrim'),
                  );
                }
              }}
            >
              {isPdfProject ? t('warn.fixImpose') : t('warn.fixTrim')}
            </QButton>
            <QButton
              variant="ghost"
              size="xs"
              icon={<X size={13} />}
              ariaLabel={t('oversize.dismiss')}
              onClick={() => setDismissedScaleKey(scaleKey)}
            />
          </div>
        </div>
      )}

      <div className={styles.stageMeasure} ref={stageRef}>
        <div
          className={styles.spreadStage}
          ref={scrollStageRef}
          data-testid="imposed-sheet-stage"
          aria-busy={retained && refreshing || undefined}
        >
          {scale > 0 && (
            <div
              className={styles.sheetBook}
              data-arrangement={pair ? arrangement : 'single'}
              style={pair ? { gap: SHEET_SIDE_GAP } : undefined}
            >
              {shownSides.map(({ side: shownSide, idx }) => (
                <div
                  key={pair ? shownSide : 'single'}
                  className={styles.sheetFrame}
                  role="group"
                  aria-label={t('canvas.imposedSheetAria', {
                    sheet: sheetNum,
                    total: totalSheets,
                    side:
                      shownSide === 'front' ? t('impose.preview.front') : t('impose.preview.back'),
                  })}
                  data-canvas-page={idx}
                  data-testid={`imposed-side-${idx + 1}`}
                  style={{
                    width: Math.floor(sheetSize.width * scale),
                    height: Math.floor(sheetSize.height * scale),
                  }}
                >
                  {pair && (
                    <span className={styles.sheetSideLabel} aria-hidden="true">
                      {shownSide === 'front' ? t('canvas.sheetFront') : t('canvas.sheetBack')}
                    </span>
                  )}
                  <PdfPageCanvas
                    doc={doc}
                    reload={reload}
                    pageNumber={idx + 1}
                    scale={scale}
                    intent="print"
                    fill
                  />
                  {/* On the example face the dashed fold would cover the printed sewing marks. */}
                  {showPrintGuides && idx !== sewingSide && (
                    <FoldGuides
                      testId="sheet-fold-guides"
                      vertical={verticalFoldFracs}
                      horizontal={horizontalFoldFracs.map((f) => 1 - f)}
                    />
                  )}
                </div>
              ))}
            </div>
          )}
        </div>
        <CanvasPill
          testId="imposed-toolbar"
          ariaLabel={t('canvas.pillLabel')}
          attrs={{
            'data-quire-sheet-index': sheetNum,
            'data-quire-sheet-side': side,
            'data-quire-sheet-sides': pair ? 'both' : 'one',
          }}
          trailing={
            foldTools ? (
              <>
                <PillDivider />
                <PillMoreButton open={moreOpen} onClick={() => setMoreOpen((v) => !v)} />
              </>
            ) : undefined
          }
        >
          <QButton
            variant="ghost"
            size="xs"
            icon={<ChevronLeft />}
            ariaLabel={t('canvas.prevSheet')}
            title={t('canvas.prevSheet')}
            disabled={prevIdx === null}
            testId="btn-prev-sheet"
            onClick={goPrev}
          />
          {(() => {
            const fullSheetLabel =
              activeSig > 0
                ? t('canvas.sheetInSig', { sig: activeSig, sheet: sheetNum, total: totalSheets })
                : t('canvas.sheetOf', { sheet: sheetNum, total: totalSheets });
            const shortSheetLabel = t('canvas.pageShort', {
              pages: String(sheetNum),
              total: String(totalSheets),
            });
            return (
              <span
                className={styles.pageIndicator}
                aria-label={foldTools ? fullSheetLabel : undefined}
                data-q-tip={foldTools ? fullSheetLabel : undefined}
              >
                {foldTools ? shortSheetLabel : fullSheetLabel}
              </span>
            );
          })()}
          <QButton
            variant="ghost"
            size="xs"
            icon={<ChevronRight />}
            ariaLabel={t('canvas.nextSheet')}
            title={t('canvas.nextSheet')}
            disabled={nextIdx === null}
            testId="btn-next-sheet"
            onClick={goNext}
          />
          {/* Both sides on screen: the Back toggle would have nothing to switch. */}
          {!pair && (
            <>
              <PillDivider />
              {canSwitchSide ? (
                <QButton
                  variant="ghost"
                  size="xs"
                  active={side === 'back'}
                  pressed={side === 'back'}
                  title={t('canvas.sheetSide')}
                  testId="sheet-side-switch"
                  onClick={() =>
                    setActiveSheetIndex(
                      toggleSheetBackIndex(
                        sheetNum,
                        side,
                        totalSheets,
                        numPages,
                        duplexMode,
                        reverseManualBacks,
                      ),
                    )
                  }
                >
                  {t('canvas.sheetBack')}
                </QButton>
              ) : (
                <QBadge tone="neutral">{printPass(t, duplexMode)}</QBadge>
              )}
              {!foldTools && duplexMode === 'manual_duplex' && (
                <QBadge tone="neutral">
                  {side === 'front' ? t('canvas.passFronts') : t('canvas.passBacks')}
                </QBadge>
              )}
            </>
          )}
          {!foldTools && isScaled && imposedOutput?.scaleFactor !== undefined && (
            <>
              {pair && <PillDivider />}
              <QBadge tone="warn">
                {t('canvas.scaleBadge', { pct: formatPrintScalePercent(imposedOutput.scaleFactor * 100, formatNumber) })}
              </QBadge>
            </>
          )}
          {!foldTools && (
            <>
              <PillDivider />
              <GuidesToggle />
              <PillDivider />
              <ZoomControls
                zoomState={zoomState}
                shown={scale / PX_PER_PT}
                relative={relative}
                fitWidth
                fitLabel={t('canvas.zoomFitSheet')}
              />
            </>
          )}
        </CanvasPill>
        {foldTools && (
          <QSheet
            open={moreOpen}
            onOpenChange={setMoreOpen}
            size="auto"
            id="pill-more-sheet"
            testId="pill-more-sheet"
            title={t('canvas.pillLabel')}
            closeAriaLabel={t('common.close')}
            returnFocusTo={() => document.querySelector<HTMLElement>('[data-testid="btn-pill-more"]')}
          >
            <div className={styles.pillMoreList}>
              <PillMoreRow
                icon={<MoveHorizontal size={16} />}
                label={t('canvas.zoomFitWidth')}
                active={zoomState.mode === 'width'}
                testId="btn-zoom-width"
                onClick={() => {
                  zoomState.zoomWidth();
                  setMoreOpen(false);
                }}
              />
              <div className={styles.pillMoreZoomRow} data-testid="pill-more-zoom-row">
                <ZoomControls
                  zoomState={zoomState}
                  shown={scale / PX_PER_PT}
                  relative={relative}
                  fitLabel={t('canvas.zoomFitSheet')}
                />
              </div>
              <div className={styles.pillMoreSwitchRow}>
                <QSwitch
                  label={t('canvas.guides')}
                  title={t('canvas.guidesTip')}
                  checked={showPrintGuides}
                  testId="toggle-print-guides"
                  onChange={setShowPrintGuides}
                />
              </div>
            </div>
          </QSheet>
        )}
      </div>
    </>
  );
}
