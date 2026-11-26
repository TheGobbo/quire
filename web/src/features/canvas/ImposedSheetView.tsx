import { ChevronLeft, ChevronRight, Download, Layers, X } from '@/ui/icons';
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { humanizeWarningText } from '@/client/humanizeError';
import type { BlankPlacement, SignaturePlan } from '@/client/types';
import { useI18n } from '@/i18n';
import { useStudio } from '@/state/studioStore';
import { QBadge, QButton, QSegmentedControl, QSelect } from '@/ui';
import styles from '@/components/studio.module.css';
import { STAGE_PAD, fitScale, useElementSize, useFitZoom, usePageTurnKeys } from './canvasHooks';
import { CanvasPill, PillDivider, ZoomControls } from './CanvasPill';
import { useOversizeInfo } from './OversizeGuidance';
import { PdfPageCanvas, usePdfDocument, usePdfPageSize } from './PdfPageCanvas';
import { decodeOutputSide, encodeOutputSide } from './spreadMath';

const A4_LANDSCAPE_PT = { width: 841.89, height: 595.28 };

type SlotKind = 'flyleaf' | 'blank' | 'text';

interface SigSlot {
  kind: SlotKind;
  tip: string;
}

interface SigRow {
  sig: number;
  sheets: number;
  firstSheet: number;
  leftSlots: SigSlot[];
  rightSlots: SigSlot[];
}

function buildSigRows(plan: SignaturePlan): SigRow[] {
  const pps = plan.pages_per_sheet ?? 4;
  const frontFly = plan.front_flyleaf_pages ?? 0;
  const leadBlank = plan.leading_blank_pages ?? 0;
  const contentStart = frontFly + leadBlank;
  const contentEnd = contentStart + plan.logical_pages;
  const backFlyStart = plan.padded_pages - (plan.back_flyleaf_pages ?? 0);

  const classify = (globalIdx: number): SigSlot => {
    if (globalIdx < frontFly) return { kind: 'flyleaf', tip: 'Front flyleaf (blank)' };
    if (globalIdx >= backFlyStart) return { kind: 'flyleaf', tip: 'Back flyleaf (blank)' };
    if (globalIdx >= contentStart && globalIdx < contentEnd) {
      return { kind: 'text', tip: `Page ${globalIdx - contentStart + 1}` };
    }
    return { kind: 'blank', tip: 'Blank page (printer padding)' };
  };

  const rows: SigRow[] = [];
  let sheetOffset = 0;
  let pageOffset = 0;
  for (let i = 0; i < plan.sheets_per_sig.length; i++) {
    const sheets = plan.sheets_per_sig[i];
    const sigPages = sheets * pps;
    const half = sigPages / 2;
    const leftSlots: SigSlot[] = [];
    const rightSlots: SigSlot[] = [];
    for (let p = 0; p < sigPages; p++) {
      const slot = classify(pageOffset + p);
      if (p < half) leftSlots.push(slot);
      else rightSlots.push(slot);
    }
    rows.push({
      sig: i + 1,
      sheets,
      firstSheet: sheetOffset,
      leftSlots,
      rightSlots,
    });
    sheetOffset += sheets;
    pageOffset += sigPages;
  }
  return rows;
}

export function ImposedSheetView() {
  const { t } = useI18n();
  const {
    structure,
    isPdfProject,
    volumeSettings,
    imposedOutput,
    diagnostics,
    compileState,
    activeSheetIndex,
    setActiveSheetIndex,
    imposeActiveVolume,
    downloadSignaturePdf,
    updateImposition,
    setRibbonTab,
    setImposeOptionsOpen,
    pulseSpotlight,
  } = useStudio();
  const oversize = useOversizeInfo() !== null;
  const autoRequested = useRef(false);
  const [dismissedScaleKey, setDismissedScaleKey] = useState<string | null>(null);
  const [mapCollapsed, setMapCollapsed] = useState(false);
  const [mapExpanded, setMapExpanded] = useState(false);
  const zoomState = useFitZoom();
  const [stageRef, stage] = useElementSize();
  const { doc, numPages, error: pdfError } = usePdfDocument(imposedOutput?.pdfBytes ?? null);
  const sheetSize = usePdfPageSize(doc) ?? A4_LANDSCAPE_PT;
  const scale = fitScale(stage, sheetSize, STAGE_PAD, zoomState.zoom, zoomState.mode);
  const clampedIdx = Math.max(0, Math.min(numPages - 1, activeSheetIndex));

  // Entering Sheets view with a ready book imposes automatically so there is no extra prompt click.
  useEffect(() => {
    if (imposedOutput) {
      autoRequested.current = false;
      return;
    }
    if (
      !autoRequested.current &&
      structure &&
      !oversize &&
      compileState !== 'imposing' &&
      compileState !== 'compiling' &&
      compileState !== 'error'
    ) {
      autoRequested.current = true;
      void imposeActiveVolume(false);
    }
  }, [imposedOutput, structure, oversize, compileState, imposeActiveVolume]);

  const goPrev = useCallback(
    () => setActiveSheetIndex(Math.max(0, clampedIdx - 1)),
    [clampedIdx, setActiveSheetIndex],
  );
  const goNext = useCallback(
    () => setActiveSheetIndex(Math.min(numPages - 1, clampedIdx + 1)),
    [clampedIdx, numPages, setActiveSheetIndex],
  );
  usePageTurnKeys(Boolean(doc) && numPages > 0, 'ltr', goPrev, goNext);

  const plan = imposedOutput?.plan ?? diagnostics?.signature_plan ?? null;
  const sigRows = useMemo(() => (plan ? buildSigRows(plan) : []), [plan]);

  if (pdfError) {
    return (
      <div className={styles.canvasStage} data-testid="imposed-pdf-error">
        <div className={styles.emptyCard}>
          <h2 className={styles.emptyCardTitle}>{t('canvas.pdfViewerFailed')}</h2>
          <p className={styles.emptyCardBody}>{pdfError}</p>
        </div>
      </div>
    );
  }

  if (!doc || numPages === 0) {
    return (
      <div className={styles.canvasStage} data-testid="imposed-empty-stage">
        <div className={styles.emptyCard}>
          <span className={styles.emptyCardIcon}>
            <Layers aria-hidden="true" />
          </span>
          <h2 className={styles.emptyCardTitle}>{t('canvas.imposeTitle')}</h2>
          <p className={styles.emptyCardBody}>{t('canvas.imposePrompt')}</p>
          <QButton
            variant="primary"
            size="md"
            icon={<Layers />}
            disabled={compileState === 'imposing' || compileState === 'compiling'}
            testId="btn-impose-from-canvas"
            onClick={() => void imposeActiveVolume(false)}
          >
            {t('impose.imposeAndView')}
          </QButton>
        </div>
      </div>
    );
  }

  const imp = volumeSettings?.imposition;
  const format = imp?.format ?? 'folio';
  const duplexMode = imp?.duplex_mode ?? 'duplex';
  const reverseManualBacks = imp?.reverse_manual_backs ?? true;
  const totalSheets = plan?.total_sheets ?? Math.max(1, Math.ceil(numPages / 2));
  const { sheetNum, side } = decodeOutputSide(
    clampedIdx,
    totalSheets,
    duplexMode,
    reverseManualBacks,
  );
  const activeSig =
    sigRows.find((r) => sheetNum > r.firstSheet && sheetNum <= r.firstSheet + r.sheets)?.sig ?? 0;

  // Non-scaling warnings (such as omitted trim marks on full-bleed sheets) live in Craft Inspector.
  // Only an active page shrink-to-fit warning appears as a dismissible bar here with a direct fix link.
  const isScaled =
    (imp?.scaling_mode ?? 'original') === 'original' &&
    imposedOutput?.scaleFactor !== undefined &&
    imposedOutput.scaleFactor < 0.999;
  const scaleWarnings = isScaled
    ? (imposedOutput?.warnings ?? []).filter((w) => /scale|exceed/i.test(w))
    : [];
  const scaleKey = scaleWarnings.join('|');
  const showScaleBanner = scaleWarnings.length > 0 && dismissedScaleKey !== scaleKey;
  const oddLeadingBlank = ((plan?.leading_blank_pages ?? 0) % 2) === 1;
  const canSwitchSide = duplexMode === 'duplex' || duplexMode === 'manual_duplex';

  return (
    <>
      {showScaleBanner && (
        <div
          className={`${styles.banner} ${styles.bannerWarn} ${styles.inlineBanner}`}
          data-testid="imposed-warnings-banner"
        >
          <span>{scaleWarnings.map(humanizeWarningText).join(' · ')}</span>
          <div className={styles.ribbonRow}>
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
                        'Adjust scaling or sheet size',
                      ),
                    120,
                  );
                } else {
                  setRibbonTab('typeset');
                  window.setTimeout(
                    () => pulseSpotlight('[data-testid="select-trim-preset"]', 'Adjust trim size'),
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

      {plan && (
        <div className={styles.sigMapPanel} data-testid="signature-plan-strip">
          <div className={styles.sigMapHead}>
            <div className={styles.sigLegend} aria-label={t('sig.mapLabel')}>
              <span className={styles.sigLegendItem}>
                <span className={`${styles.sigSq} ${styles.sigSqText}`} aria-hidden="true" />
                {t('sig.legendText')} ({plan.logical_pages})
              </span>
              <span className={styles.sigLegendItem}>
                <span className={`${styles.sigSq} ${styles.sigSqBlank}`} aria-hidden="true" />
                {t('sig.legendBlank')} ({plan.blank_pages})
              </span>
              <span className={styles.sigLegendItem}>
                <span className={`${styles.sigSq} ${styles.sigSqFlyleaf}`} aria-hidden="true" />
                {t('sig.legendFlyleaf')} (
                {(plan.front_flyleaf_pages ?? 0) + (plan.back_flyleaf_pages ?? 0)})
              </span>
              {format !== 'folio' && (
                <QBadge tone="accent">
                  {format === 'quarto' ? 'Quarto · 8 pp/sh' : 'Octavo · 16 pp/sh'}
                </QBadge>
              )}
              {oddLeadingBlank && (
                <QBadge tone="warn">Front blank shifts p. 1 to verso</QBadge>
              )}
            </div>

            <div className={styles.ribbonRow}>
              {imp && (
                <QSelect<BlankPlacement>
                  compact
                  ariaLabel="Signature map blank pages"
                  title={t('tip.blankPlacement')}
                  value={imp.blank_placement ?? 'all_at_back'}
                  testId="sig-map-blank-placement"
                  minWidth={132}
                  options={[
                    { value: 'all_at_back', label: t('impose.blanksBack') },
                    { value: 'more_in_back', label: t('impose.blanksMoreBack') },
                    { value: 'split', label: t('impose.blanksSplit') },
                    { value: 'more_in_front', label: t('impose.blanksMoreFront') },
                    { value: 'all_at_front', label: t('impose.blanksFront') },
                  ]}
                  onChange={(blank_placement) => void updateImposition({ blank_placement })}
                />
              )}
              {sigRows.length > 2 && !mapCollapsed && (
                <QButton
                  variant="ghost"
                  size="xs"
                  testId="sig-map-expand-toggle"
                  onClick={() => setMapExpanded((v) => !v)}
                >
                  {mapExpanded ? 'Current sig' : `All ${sigRows.length} sigs`}
                </QButton>
              )}
              <QButton
                variant="ghost"
                size="xs"
                onClick={() => setMapCollapsed((c) => !c)}
              >
                {mapCollapsed ? t('sig.showMap') : t('sig.hideMap')}
              </QButton>
            </div>
          </div>

          {!mapCollapsed && (
            <div className={styles.sigMapRows} role="list" aria-label={t('sig.mapLabel')}>
              {(sigRows.length > 2 && !mapExpanded
                ? sigRows.filter((r) => r.sig === (activeSig || 1))
                : sigRows
              ).map((row) => (
                <div key={row.sig} className={styles.sigMapRowWrap} role="listitem">
                  <button
                    type="button"
                    className={`${styles.sigMapRow} ${row.sig === activeSig ? styles.sigMapRowActive : ''}`}
                    data-testid={`sig-pill-${row.sig}`}
                    data-q-tip={`Jump to Signature ${row.sig} (${row.sheets} ${row.sheets === 1 ? 'sheet' : 'sheets'})`}
                    onClick={() =>
                      setActiveSheetIndex(
                        Math.min(
                          numPages - 1,
                          encodeOutputSide(
                            row.firstSheet + 1,
                            duplexMode === 'backs_only' ? 'back' : 'front',
                            totalSheets,
                            duplexMode,
                            reverseManualBacks,
                          ),
                        ),
                      )
                    }
                  >
                    <span className={styles.sigMapNum}>{row.sig}</span>
                    <span className={styles.sigMapHalf}>
                      {row.leftSlots.map((slot, i) => (
                        <span
                          key={i}
                          title={slot.tip}
                          className={`${styles.sigSq} ${
                            slot.kind === 'flyleaf'
                              ? styles.sigSqFlyleaf
                              : slot.kind === 'blank'
                                ? styles.sigSqBlank
                                : styles.sigSqText
                          }`}
                        />
                      ))}
                    </span>
                    <span className={styles.sigMapFold} aria-hidden="true" />
                    <span className={styles.sigMapHalf}>
                      {row.rightSlots.map((slot, i) => (
                        <span
                          key={i}
                          title={slot.tip}
                          className={`${styles.sigSq} ${
                            slot.kind === 'flyleaf'
                              ? styles.sigSqFlyleaf
                              : slot.kind === 'blank'
                                ? styles.sigSqBlank
                                : styles.sigSqText
                          }`}
                        />
                      ))}
                    </span>
                    <span className={styles.sigMapSheets}>
                      {row.sheets} {row.sheets === 1 ? 'sheet' : 'sheets'}
                    </span>
                  </button>
                  <button
                    type="button"
                    className={styles.sigDownloadBtn}
                    aria-label={t('sig.downloadSingle', { sig: row.sig })}
                    data-q-tip={t('sig.downloadSingle', { sig: row.sig })}
                    data-testid={`sig-download-${row.sig}`}
                    disabled={compileState === 'imposing' || compileState === 'compiling'}
                    onClick={() => void downloadSignaturePdf(row.sig)}
                  >
                    <Download size={12} aria-hidden="true" />
                  </button>
                </div>
              ))}
            </div>
          )}
        </div>
      )}

      <div className={styles.stageMeasure} ref={stageRef}>
        <div className={styles.spreadStage} data-testid="imposed-sheet-stage">
          {scale > 0 && (
            <div className={styles.sheetBook}>
              <div
                className={styles.sheetFrame}
                role="img"
                aria-label={`Imposed sheet ${sheetNum} of ${totalSheets} (${side === 'front' ? 'Front' : 'Back'})`}
                data-testid={`imposed-side-${clampedIdx + 1}`}
                style={{
                  width: Math.round(sheetSize.width * scale),
                  height: Math.round(sheetSize.height * scale),
                }}
              >
                <PdfPageCanvas doc={doc} pageNumber={clampedIdx + 1} scale={scale} fill />
                <span className={styles.foldGuide} aria-hidden="true">
                  <span>{t('canvas.foldHere')}</span>
                </span>
                {format !== 'folio' && (
                  <span className={styles.foldGuideHoriz} aria-hidden="true" />
                )}
                {format === 'octavo' && (
                  <>
                    <span className={styles.foldGuideQuarterL} aria-hidden="true" />
                    <span className={styles.foldGuideQuarterR} aria-hidden="true" />
                  </>
                )}
              </div>
            </div>
          )}
        </div>
        <CanvasPill
          testId="imposed-toolbar"
          ariaLabel={t('canvas.pillLabel')}
          attrs={{ 'data-quire-sheet-index': sheetNum, 'data-quire-sheet-side': side }}
        >
          <QButton
            variant="ghost"
            size="xs"
            icon={<ChevronLeft />}
            ariaLabel={t('canvas.prevSheet')}
            title={t('canvas.prevSheet')}
            disabled={clampedIdx <= 0}
            testId="btn-prev-sheet"
            onClick={goPrev}
          />
          <span className={styles.pageIndicator}>
            {activeSig > 0
              ? t('canvas.sheetInSig', { sig: activeSig, sheet: sheetNum, total: totalSheets })
              : t('canvas.sheetOf', { sheet: sheetNum, total: totalSheets })}
          </span>
          <QButton
            variant="ghost"
            size="xs"
            icon={<ChevronRight />}
            ariaLabel={t('canvas.nextSheet')}
            title={t('canvas.nextSheet')}
            disabled={clampedIdx >= numPages - 1}
            testId="btn-next-sheet"
            onClick={goNext}
          />
          {canSwitchSide ? (
            <QSegmentedControl<'front' | 'back'>
              ariaLabel={t('canvas.sheetSide')}
              value={side}
              testId="sheet-side-switch"
              onChange={(next) =>
                setActiveSheetIndex(
                  Math.min(
                    numPages - 1,
                    encodeOutputSide(sheetNum, next, totalSheets, duplexMode, reverseManualBacks),
                  ),
                )
              }
              options={[
                { value: 'front', label: t('canvas.sheetFront'), testId: 'sheet-side-front' },
                { value: 'back', label: t('canvas.sheetBack'), testId: 'sheet-side-back' },
              ]}
            />
          ) : (
            <QBadge tone="neutral">
              {duplexMode === 'fronts_only' ? t('impose.duplexFronts') : t('impose.duplexBacks')}
            </QBadge>
          )}
          {duplexMode === 'manual_duplex' && (
            <QBadge tone="neutral">
              {side === 'front' ? 'Pass 1 · Fronts' : 'Pass 2 · Backs'}
            </QBadge>
          )}
          {isScaled && imposedOutput?.scaleFactor !== undefined && (
            <QBadge tone="warn">Scale {(imposedOutput.scaleFactor * 100).toFixed(1)}%</QBadge>
          )}
          <PillDivider />
          <ZoomControls
            zoomState={zoomState}
            scale={scale}
            relative={zoomState.zoom}
            fitLabel={t('canvas.zoomFitSheet')}
          />
        </CanvasPill>
      </div>
    </>
  );
}
