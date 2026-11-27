import { ChevronLeft, ChevronRight, Download, Layers, Package, X } from '@/ui/icons';
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { humanizeWarningText } from '@/client/humanizeError';
import type { BlankPlacement, SignaturePlan } from '@/client/types';
import { useI18n } from '@/i18n';
import { useStudio } from '@/state/studioStore';
import { QBadge, QButton, QDialog, QNumberInput, QSegmentedControl, QSelect, QSwitch } from '@/ui';
import styles from '@/components/studio.module.css';
import { STAGE_PAD, fitScale, useElementSize, useFitZoom, usePageTurnKeys } from './canvasHooks';
import { CanvasPill, PillDivider, ZoomControls } from './CanvasPill';
import { useOversizeInfo } from './OversizeGuidance';
import { PdfPageCanvas, usePdfDocument, usePdfPageSize } from './PdfPageCanvas';
import {
  decodeOutputSide,
  encodeOutputSide,
  formatPageRuns,
  resolveSelectedPages,
} from './spreadMath';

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
  pageLabel: string;
  leftSlots: SigSlot[];
  rightSlots: SigSlot[];
}

function buildSigRows(plan: SignaturePlan, sourcePages?: number[]): SigRow[] {
  const pps = plan.pages_per_sheet ?? 4;
  const frontFly = plan.front_flyleaf_pages ?? 0;
  const leadBlank = plan.leading_blank_pages ?? 0;
  const contentStart = frontFly + leadBlank;
  const contentEnd = contentStart + plan.logical_pages;
  const backFlyStart = plan.padded_pages - (plan.back_flyleaf_pages ?? 0);

  const labelForLogical = (oneBasedPos: number): number =>
    sourcePages && oneBasedPos >= 1 && oneBasedPos <= sourcePages.length
      ? sourcePages[oneBasedPos - 1]
      : oneBasedPos;

  const classify = (globalIdx: number): SigSlot => {
    if (globalIdx < frontFly) return { kind: 'flyleaf', tip: 'Front flyleaf (blank)' };
    if (globalIdx >= backFlyStart) return { kind: 'flyleaf', tip: 'Back flyleaf (blank)' };
    if (globalIdx >= contentStart && globalIdx < contentEnd) {
      return { kind: 'text', tip: `Page ${labelForLogical(globalIdx - contentStart + 1)}` };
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
    const sigSourcePages: number[] = [];
    for (let p = 0; p < sigPages; p++) {
      const globalIdx = pageOffset + p;
      const slot = classify(globalIdx);
      if (slot.kind === 'text') {
        sigSourcePages.push(labelForLogical(globalIdx - contentStart + 1));
      }
      if (p < half) leftSlots.push(slot);
      else rightSlots.push(slot);
    }
    const pageLabel =
      sigSourcePages.length > 0 ? formatPageRuns(sigSourcePages) : 'Blanks / Flyleaves';
    rows.push({
      sig: i + 1,
      sheets,
      firstSheet: sheetOffset,
      pageLabel,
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
    ribbonTab,
    volumeSettings,
    imposedOutput,
    diagnostics,
    compileState,
    activeSheetIndex,
    setActiveSheetIndex,
    imposeActiveVolume,
    downloadSignaturePdf,
    downloadAllSignaturesZip,
    updateImposition,
    setRibbonTab,
    imposeOptionsOpen,
    setImposeOptionsOpen,
    signaturesDialogOpen,
    setSignaturesDialogOpen,
    pulseSpotlight,
  } = useStudio();
  const oversize = useOversizeInfo() !== null;
  const autoRequested = useRef(false);
  const [dismissedScaleKey, setDismissedScaleKey] = useState<string | null>(null);
  const [zipExporting, setZipExporting] = useState(false);
  const zoomState = useFitZoom();
  const [stageRef, stage] = useElementSize();
  const { doc, numPages, error: pdfError } = usePdfDocument(imposedOutput?.pdfBytes ?? null);
  const sheetSize = usePdfPageSize(doc) ?? A4_LANDSCAPE_PT;
  const scale = fitScale(stage, sheetSize, STAGE_PAD, zoomState.zoom, zoomState.mode);
  const clampedIdx = Math.max(0, Math.min(numPages - 1, activeSheetIndex));

  const handleDownloadAllZip = useCallback(async () => {
    if (zipExporting) return;
    setZipExporting(true);
    try {
      await downloadAllSignaturesZip();
    } finally {
      setZipExporting(false);
    }
  }, [zipExporting, downloadAllSignaturesZip]);

  // Entering Sheets view on Impose with a ready book imposes automatically without an extra click,
  // unless an options workspace modal is currently open in front of the canvas.
  useEffect(() => {
    if (imposedOutput) {
      autoRequested.current = false;
      return;
    }
    if (
      !autoRequested.current &&
      !imposeOptionsOpen &&
      structure &&
      !oversize &&
      (ribbonTab === 'impose' || isPdfProject) &&
      compileState !== 'imposing' &&
      compileState !== 'compiling' &&
      compileState !== 'error'
    ) {
      autoRequested.current = true;
      void imposeActiveVolume(false);
    }
  }, [
    imposedOutput,
    imposeOptionsOpen,
    structure,
    oversize,
    ribbonTab,
    isPdfProject,
    compileState,
    imposeActiveVolume,
  ]);

  const goPrev = useCallback(
    () => setActiveSheetIndex(Math.max(0, clampedIdx - 1)),
    [clampedIdx, setActiveSheetIndex],
  );
  const goNext = useCallback(
    () => setActiveSheetIndex(Math.min(numPages - 1, clampedIdx + 1)),
    [clampedIdx, numPages, setActiveSheetIndex],
  );
  usePageTurnKeys(Boolean(doc) && numPages > 0, 'ltr', goPrev, goNext);

  const activeVolEst = structure?.volumes.find(
    (v) => v.volume_id === (volumeSettings?.volume_id ?? 1),
  );
  const plan = signaturesDialogOpen
    ? (diagnostics?.signature_plan ??
      activeVolEst?.estimated_signature_plan ??
      imposedOutput?.plan ??
      null)
    : (imposedOutput?.plan ?? diagnostics?.signature_plan ?? null);
  const totalSourcePages =
    diagnostics?.total_pages ?? structure?.pdf_source?.page_count ?? plan?.logical_pages ?? 0;
  const sourcePages = useMemo(
    () =>
      totalSourcePages > 0
        ? resolveSelectedPages(volumeSettings?.imposition?.page_range, totalSourcePages)
        : undefined,
    [volumeSettings?.imposition?.page_range, totalSourcePages],
  );
  const sigRows = useMemo(() => (plan ? buildSigRows(plan, sourcePages) : []), [plan, sourcePages]);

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
              <span className={styles.sigLegendItem}>
                {totalSheets} {totalSheets === 1 ? 'sheet' : 'sheets'}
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
              {sigRows.length > 2 && activeSig > 0 && (
                <button
                  type="button"
                  className={styles.sigDownloadBtn}
                  aria-label={t('sig.downloadSingle', { sig: activeSig })}
                  data-q-tip={t('sig.downloadSingle', { sig: activeSig })}
                  data-testid={`sig-download-${activeSig}`}
                  disabled={compileState === 'imposing' || compileState === 'compiling'}
                  onClick={() => void downloadSignaturePdf(activeSig)}
                >
                  <Download size={12} aria-hidden="true" />
                </button>
              )}
              {sigRows.length > 1 && (
                <QButton
                  variant="ghost"
                  size="xs"
                  icon={<Package size={12} />}
                  title={t('sig.downloadAllZipTip')}
                  disabled={zipExporting || compileState === 'imposing' || compileState === 'compiling'}
                  testId="btn-download-all-sigs-zip-bar"
                  onClick={() => void handleDownloadAllZip()}
                >
                  {zipExporting ? t('busy.allSignaturesZip') : t('sig.downloadAllZipShort')}
                </QButton>
              )}
              <QButton
                variant="secondary"
                size="xs"
                icon={<Layers size={12} />}
                testId="btn-open-signatures-dialog"
                onClick={() => setSignaturesDialogOpen(true)}
              >
                {t('sig.openDialog', { count: sigRows.length })}
              </QButton>
            </div>
          </div>

          {sigRows.length <= 2 && (
            <div className={styles.sigMapRows} role="list" aria-label={t('sig.mapLabel')}>
              {sigRows.map((row) => (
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

      {plan && (
        <QDialog
          open={signaturesDialogOpen}
          onOpenChange={setSignaturesDialogOpen}
          title={t('sig.dialogTitle', { count: sigRows.length, sheets: totalSheets })}
          size="xl"
          testId="signatures-dialog"
          footer={
            <div className={styles.dialogFooterSpread}>
              <QButton
                variant="secondary"
                size="sm"
                icon={<Package size={13} />}
                disabled={zipExporting || compileState === 'imposing' || compileState === 'compiling'}
                testId="btn-download-all-sigs-zip"
                onClick={() => void handleDownloadAllZip()}
              >
                {zipExporting
                  ? t('busy.allSignaturesZip')
                  : t('sig.downloadAllZip', { count: sigRows.length })}
              </QButton>
              <QButton variant="primary" size="sm" onClick={() => setSignaturesDialogOpen(false)}>
                {t('common.close')}
              </QButton>
            </div>
          }
        >
          <div className={styles.sigDialogLayout}>
            <div className={styles.sigDialogToolbar}>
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
              </div>

              {imp && (
                <div className={styles.formRow}>
                  <QSwitch
                    label="Uniform signatures"
                    title="Pad the final signature with blank sheets so every signature has the exact same sheet count (e.g. 30 × 4 instead of 29 × 4 + 1 × 3)."
                    checked={Boolean(imp.uniform_signatures)}
                    disabled={Boolean(imp.custom_signatures?.length)}
                    testId="sig-dialog-uniform-sigs"
                    onChange={(uniform_signatures) => void updateImposition({ uniform_signatures })}
                  />
                  <QSwitch
                    label={t('impose.balanceSigs')}
                    title="Distribute leftover sheets across the final signatures instead of leaving a thin stub."
                    checked={imp.balance_signatures ?? true}
                    disabled={Boolean(imp.custom_signatures?.length) || Boolean(imp.uniform_signatures)}
                    testId="sig-dialog-balance-sigs"
                    onChange={(balance_signatures) => void updateImposition({ balance_signatures })}
                  />
                  <QSelect<BlankPlacement>
                    compact
                    ariaLabel="Signatures dialog blank placement"
                    title={t('tip.blankPlacement')}
                    value={imp.blank_placement ?? 'all_at_back'}
                    minWidth={142}
                    options={[
                      { value: 'all_at_back', label: t('impose.blanksBack') },
                      { value: 'more_in_back', label: t('impose.blanksMoreBack') },
                      { value: 'split', label: t('impose.blanksSplit') },
                      { value: 'more_in_front', label: t('impose.blanksMoreFront') },
                      { value: 'all_at_front', label: t('impose.blanksFront') },
                    ]}
                    onChange={(blank_placement) => void updateImposition({ blank_placement })}
                  />
                  <QNumberInput
                    ariaLabel={t('impose.frontFlyleaves')}
                    title={t('tip.frontFlyleaves')}
                    value={imp.front_flyleaves ?? 0}
                    min={0}
                    max={8}
                    step={1}
                    unit="front"
                    width={36}
                    onChange={(front_flyleaves) => void updateImposition({ front_flyleaves })}
                  />
                  <QNumberInput
                    ariaLabel={t('impose.backFlyleaves')}
                    title={t('tip.backFlyleaves')}
                    value={imp.back_flyleaves ?? 0}
                    min={0}
                    max={8}
                    step={1}
                    unit="back"
                    width={36}
                    onChange={(back_flyleaves) => void updateImposition({ back_flyleaves })}
                  />
                </div>
              )}
            </div>

            <div className={styles.sigDialogList} role="list" aria-label={t('sig.mapLabel')}>
              {sigRows.map((row) => (
                <div
                  key={row.sig}
                  role="listitem"
                  className={`${styles.sigDialogRow} ${row.sig === activeSig ? styles.sigDialogRowActive : ''}`}
                  data-testid={`sig-dialog-row-${row.sig}`}
                >
                  <div className={styles.sigDialogRowMain}>
                    <QBadge tone={row.sig === activeSig ? 'accent' : 'neutral'}>
                      Sig {row.sig}
                    </QBadge>
                    <span className={styles.sigMapSheets}>{row.pageLabel}</span>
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
                  </div>

                  <div className={styles.sigDialogRowActions}>
                    <QButton
                      variant="ghost"
                      size="xs"
                      testId={`sig-dialog-jump-${row.sig}`}
                      onClick={() => {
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
                        );
                        setSignaturesDialogOpen(false);
                      }}
                    >
                      {t('sig.jumpToSheet')}
                    </QButton>
                    <QButton
                      variant="secondary"
                      size="xs"
                      icon={<Download size={12} />}
                      disabled={compileState === 'imposing' || compileState === 'compiling'}
                      testId={`sig-dialog-download-${row.sig}`}
                      onClick={() => void downloadSignaturePdf(row.sig)}
                    >
                      PDF
                    </QButton>
                  </div>
                </div>
              ))}
            </div>
          </div>
        </QDialog>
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
