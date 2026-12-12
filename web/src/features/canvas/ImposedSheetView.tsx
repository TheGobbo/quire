import { ChevronLeft, ChevronRight, MoveHorizontal, Play, X } from '@/ui/icons';
import { useCallback, useEffect, useRef, useState } from 'react';
import { formatStructuredWarning } from '@/client/humanizeError';
import { signatureOfSheet } from '@/features/panels/SignaturesMapDialog';
import { useI18n } from '@/i18n';
import { useStudioShallow } from '@/state/studioStore';
import { QBadge, QButton, QSheet, QSwitch, usePhoneLayout } from '@/ui';
import styles from '@/components/studio.module.css';
import {
  STAGE_PAD,
  useElementSize,
  useFitZoom,
  usePageTurnKeys,
  useSwipeTurn,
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
import { useOversizeInfo, useSourceTurnSuggestion } from './OversizeGuidance';
import { PdfPageCanvas, usePdfDocument, usePdfPageSize } from './PdfPageCanvas';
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

export function ImposedSheetView() {
  const i18n = useI18n();
  const { t, formatNumber } = i18n;
  const isPhone = usePhoneLayout();
  const {
    structure,
    isPdfProject,
    ribbonTab,
    ribbonSheetOpen,
    leftPaneOpen,
    volumeSettings,
    imposedOutput,
    diagnostics,
    compileState,
    activeSheetIndex,
    setActiveSheetIndex,
    imposeActiveVolume,
    setRibbonTab,
    imposeOptionsOpen,
    setImposeOptionsOpen,
    signaturesDialogOpen,
    showPrintGuides,
    setShowPrintGuides,
    projectGen,
    pulseSpotlight,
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
    diagnostics: s.diagnostics,
    compileState: s.compileState,
    activeSheetIndex: s.activeSheetIndex,
    setActiveSheetIndex: s.setActiveSheetIndex,
    imposeActiveVolume: s.imposeActiveVolume,
    setRibbonTab: s.setRibbonTab,
    imposeOptionsOpen: s.activeModal?.kind === 'imposeOptions',
    setImposeOptionsOpen: s.setImposeOptionsOpen,
    signaturesDialogOpen: s.activeModal?.kind === 'signatures',
    showPrintGuides: s.showPrintGuides,
    setShowPrintGuides: s.setShowPrintGuides,
    projectGen: s.projectGen,
    pulseSpotlight: s.pulseSpotlight,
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
  const turn = useSourceTurnSuggestion();
  const reimposeRequested = useRef(false);
  const [dismissedScaleKey, setDismissedScaleKey] = useState<string | null>(null);
  const zoomState = useFitZoom();
  const scrollStageRef = useRef<HTMLDivElement | null>(null);
  const { doc, numPages, error: pdfError } = usePdfDocument(imposedOutput?.pdfBytes ?? null);
  const sheetSize = usePdfPageSize(doc) ?? A4_LANDSCAPE_PT;
  const clampedIdx = Math.max(0, Math.min(numPages - 1, activeSheetIndex));
  const plan = imposedOutput?.plan ?? diagnostics?.signature_plan ?? null;
  const imp = volumeSettings?.imposition;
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
  const pair =
    arrangement === 'single'
      ? null
      : sheetSidePages(clampedIdx, totalSheets, numPages, duplexMode, reverseManualBacks);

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
      void imposeActiveVolume(false);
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
  useSwipeTurn(scrollStageRef, {
    enabled: Boolean(doc) && numPages > 1,
    dir: 'ltr',
    onPrev: goPrev,
    onNext: goNext,
  });

  if (pdfError) {
    return (
      <div className={styles.canvasStage} data-testid="imposed-pdf-error">
        <div className={styles.emptyCard} data-q-empty-card="">
          <h2 className={styles.emptyCardTitle}>{t('canvas.pdfViewerFailed')}</h2>
          <p className={styles.emptyCardBody}>{pdfError}</p>
        </div>
      </div>
    );
  }

  if (!doc || numPages === 0) {
    return (
      <div className={styles.canvasStage} data-testid="imposed-empty-stage">
        <div className={styles.emptyCard} data-q-empty-card="">
          <h2 className={styles.emptyCardTitle}>{t('canvas.imposeTitle')}</h2>
          <p className={styles.emptyCardBody}>{t('canvas.imposePrompt')}</p>
          <QButton
            variant="primary"
            size="md"
            icon={<Play />}
            busy={compileState === 'imposing'}
            disabled={compileState === 'compiling'}
            testId="btn-impose-from-canvas"
            onClick={() => void imposeActiveVolume(false)}
          >
            {t('impose.imposeAndView')}
          </QButton>
        </div>
      </div>
    );
  }

  const verticalFoldFracs = volumeSettings?.imposition_summary?.vertical_fold_fracs ?? [0.5];
  const horizontalFoldFracs = volumeSettings?.imposition_summary?.horizontal_fold_fracs ?? [];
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
  const shownSides: { side: 'front' | 'back'; idx: number }[] = pair
    ? [
        { side: 'front', idx: pair.front },
        { side: 'back', idx: pair.back },
      ]
    : [{ side, idx: clampedIdx }];

  return (
    <>
      {showScaleBanner && (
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
                  setRibbonTab('impose');
                  setImposeOptionsOpen(true);
                  window.setTimeout(
                    () =>
                      pulseSpotlight(
                        '[data-testid="select-scaling-mode"]',
                        t('inspector.beaconScalingMode'),
                      ),
                    120,
                  );
                } else {
                  setRibbonTab('typeset');
                  window.setTimeout(
                    () =>
                      pulseSpotlight(
                        '[data-testid="select-trim-preset"]',
                        t('inspector.beaconAdjustTrim'),
                      ),
                    60,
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
                  role="img"
                  aria-label={t('canvas.imposedSheetAria', {
                    sheet: sheetNum,
                    total: totalSheets,
                    side:
                      shownSide === 'front' ? t('impose.preview.front') : t('impose.preview.back'),
                  })}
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
                  <PdfPageCanvas doc={doc} pageNumber={idx + 1} scale={scale} fill />
                  {showPrintGuides && (
                    // Keyed on the fold positions so the guides march again when they move.
                    <FoldGuides
                      key={`${verticalFoldFracs.join()}|${horizontalFoldFracs.join()}`}
                      vertical={verticalFoldFracs}
                      horizontal={horizontalFoldFracs}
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
                aria-label={isPhone ? fullSheetLabel : undefined}
                data-q-tip={isPhone ? fullSheetLabel : undefined}
              >
                {isPhone ? shortSheetLabel : fullSheetLabel}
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
                <QBadge tone="neutral">
                  {duplexMode === 'fronts_only' ? t('impose.duplexFronts') : t('impose.duplexBacks')}
                </QBadge>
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
                {t('canvas.scaleBadge', { pct: formatNumber(imposedOutput.scaleFactor * 100, 1, 1) })}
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
                scale={scale}
                relative={zoomState.zoom}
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
                  scale={scale}
                  relative={zoomState.zoom}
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

/**
 * Non-printing fold lines over one side of the sheet. The folds sit symmetrically, so the same
 * lines are true on the back as printed.
 */
function FoldGuides({ vertical, horizontal }: { vertical: number[]; horizontal: number[] }) {
  return (
    <svg
      className={styles.foldGuides}
      data-testid="sheet-fold-guides"
      aria-hidden="true"
    >
      {vertical.map((f) => (
        <line
          key={`v-${f}`}
          className={styles.npGuide}
          x1={`${f * 100}%`}
          y1="0"
          x2={`${f * 100}%`}
          y2="100%"
        />
      ))}
      {horizontal.map((f) => (
        <line
          key={`h-${f}`}
          className={styles.npGuide}
          x1="0"
          y1={`${(1 - f) * 100}%`}
          x2="100%"
          y2={`${(1 - f) * 100}%`}
        />
      ))}
    </svg>
  );
}
