import { ChevronLeft, ChevronRight, Layers } from '@/ui/icons';
import { useCallback } from 'react';
import { useI18n } from '@/i18n';
import { useStudio } from '@/state/studioStore';
import { QBadge, QButton, QSegmentedControl } from '@/ui';
import styles from '@/components/studio.module.css';
import { STAGE_PAD, fitScale, useElementSize, useFitZoom, usePageTurnKeys } from './canvasHooks';
import { CanvasPill, PillDivider, ZoomControls } from './CanvasPill';
import { PdfPageCanvas, usePdfDocument, usePdfPageSize } from './PdfPageCanvas';

const A4_LANDSCAPE_PT = { width: 841.89, height: 595.28 };

export function ImposedSheetView() {
  const { t } = useI18n();
  const {
    imposedOutput,
    diagnostics,
    compileState,
    activeSheetIndex,
    setActiveSheetIndex,
    imposeActiveVolume,
  } = useStudio();
  const zoomState = useFitZoom();
  const [stageRef, stage] = useElementSize();
  const { doc, numPages } = usePdfDocument(imposedOutput?.pdfBytes ?? null);
  const sheetSize = usePdfPageSize(doc) ?? A4_LANDSCAPE_PT;
  const scale = fitScale(stage, sheetSize, STAGE_PAD, zoomState.zoom, zoomState.mode);
  const clampedIdx = Math.max(0, Math.min(numPages - 1, activeSheetIndex));
  const goPrev = useCallback(
    () => setActiveSheetIndex(Math.max(0, clampedIdx - 1)),
    [clampedIdx, setActiveSheetIndex],
  );
  const goNext = useCallback(
    () => setActiveSheetIndex(Math.min(numPages - 1, clampedIdx + 1)),
    [clampedIdx, numPages, setActiveSheetIndex],
  );
  usePageTurnKeys(Boolean(doc) && numPages > 0, 'ltr', goPrev, goNext);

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

  const sheetNum = Math.floor(clampedIdx / 2) + 1;
  const totalSheets = Math.ceil(numPages / 2);
  const side = clampedIdx % 2 === 0 ? 'front' : 'back';
  // Which folded signature this sheet belongs to (sheets are numbered across the whole volume).
  const sheetsPerSig = diagnostics?.signature_plan.sheets_per_sig ?? [];
  let signature = 0;
  for (let i = 0, seen = 0; i < sheetsPerSig.length; i++) {
    seen += sheetsPerSig[i];
    if (sheetNum <= seen) {
      signature = i + 1;
      break;
    }
  }

  return (
    <>
      {imposedOutput?.warnings && imposedOutput.warnings.length > 0 && (
        <div
          className={`${styles.banner} ${styles.bannerWarn} ${styles.inlineBanner}`}
          data-testid="imposed-warnings-banner"
        >
          <span>{imposedOutput.warnings.join(' · ')}</span>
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
            {signature > 0
              ? t('canvas.sheetInSig', { sig: signature, sheet: sheetNum, total: totalSheets })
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
          <QSegmentedControl<'front' | 'back'>
            ariaLabel={t('canvas.sheetSide')}
            value={side}
            testId="sheet-side-switch"
            onChange={(next) =>
              setActiveSheetIndex(
                Math.min(numPages - 1, (sheetNum - 1) * 2 + (next === 'back' ? 1 : 0)),
              )
            }
            options={[
              { value: 'front', label: t('canvas.sheetFront'), testId: 'sheet-side-front' },
              { value: 'back', label: t('canvas.sheetBack'), testId: 'sheet-side-back' },
            ]}
          />
          {imposedOutput?.scaleFactor !== undefined && imposedOutput.scaleFactor < 0.999 && (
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
