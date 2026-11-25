import { ChevronLeft, ChevronRight, Download, Layers, ZoomIn, ZoomOut } from '@/ui/icons';
import { useState } from 'react';
import { useI18n } from '@/i18n';
import { useStudio } from '@/state/studioStore';
import { QBadge, QButton } from '@/ui';
import styles from '@/components/studio.module.css';
import { PdfPageCanvas, usePdfDocument } from './PdfPageCanvas';

export function ImposedSheetView() {
  const { t } = useI18n();
  const {
    imposedOutput,
    compileState,
    activeSheetIndex,
    setActiveSheetIndex,
    imposeActiveVolume,
  } = useStudio();
  const [scale, setScale] = useState(0.9);
  const { doc, numPages } = usePdfDocument(imposedOutput?.pdfBytes ?? null);

  if (!doc || numPages === 0) {
    return (
      <div className={styles.canvasStage} data-testid="imposed-empty-stage">
        <div className={styles.banner} style={{ maxWidth: 640, width: '100%' }}>
          <span>{t('canvas.imposePrompt')}</span>
          <QButton
            variant="primary"
            size="sm"
            icon={<Layers size={14} />}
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

  const clampedIdx = Math.max(0, Math.min(numPages - 1, activeSheetIndex));
  const sheetNum = Math.floor(clampedIdx / 2) + 1;
  const totalSheets = Math.ceil(numPages / 2);
  const side = clampedIdx % 2 === 0 ? 'front' : 'back';

  return (
    <>
      <div
        className={styles.canvasToolbar}
        data-testid="imposed-toolbar"
        data-quire-sheet-index={sheetNum}
        data-quire-sheet-side={side}
      >
        <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
          <QButton
            variant="ghost"
            size="xs"
            icon={<ChevronLeft size={14} />}
            ariaLabel={t('canvas.prevSheet')}
            disabled={clampedIdx <= 0}
            testId="btn-prev-sheet"
            onClick={() => setActiveSheetIndex(Math.max(0, clampedIdx - 1))}
          />
          <span className="q-mono" style={{ fontSize: 'var(--q-text-xs)' }}>
            {t('canvas.sheetLabel', {
              sheet: sheetNum,
              total: totalSheets,
              side: side === 'front' ? t('canvas.sheetFront') : t('canvas.sheetBack'),
            })}
          </span>
          <QButton
            variant="ghost"
            size="xs"
            icon={<ChevronRight size={14} />}
            ariaLabel={t('canvas.nextSheet')}
            disabled={clampedIdx >= numPages - 1}
            testId="btn-next-sheet"
            onClick={() => setActiveSheetIndex(Math.min(numPages - 1, clampedIdx + 1))}
          />
          {imposedOutput?.scaleFactor !== undefined && imposedOutput.scaleFactor < 0.999 && (
            <QBadge tone="warn">Scale {(imposedOutput.scaleFactor * 100).toFixed(1)}%</QBadge>
          )}
        </div>

        <div style={{ display: 'flex', alignItems: 'center', gap: 6 }}>
          <QButton
            variant="ghost"
            size="xs"
            icon={<ZoomOut size={14} />}
            ariaLabel={t('canvas.zoomOut')}
            onClick={() => setScale((s) => Math.max(0.45, Number((s - 0.15).toFixed(2))))}
          />
          <span className="q-mono" style={{ fontSize: 'var(--q-text-xs)' }}>
            {Math.round(scale * 100)}%
          </span>
          <QButton
            variant="ghost"
            size="xs"
            icon={<ZoomIn size={14} />}
            ariaLabel={t('canvas.zoomIn')}
            onClick={() => setScale((s) => Math.min(2.0, Number((s + 0.15).toFixed(2))))}
          />
          <QButton
            variant="primary"
            size="xs"
            icon={<Download size={13} />}
            testId="btn-download-imposed-canvas"
            onClick={() => void imposeActiveVolume(true)}
          >
            {t('impose.downloadImposed')}
          </QButton>
        </div>
      </div>

      <div className={styles.canvasStage} data-testid="imposed-sheet-stage">
        {imposedOutput?.warnings && imposedOutput.warnings.length > 0 && (
          <div className={`${styles.banner} ${styles.bannerWarn}`} style={{ maxWidth: 740, width: '100%' }}>
            <span>{imposedOutput.warnings.join(' · ')}</span>
          </div>
        )}
        <div
          className={styles.sheetFrame}
          role="img"
          aria-label={`Imposed sheet ${sheetNum} of ${totalSheets} (${side === 'front' ? 'Front' : 'Back'})`}
          data-testid={`imposed-side-${clampedIdx + 1}`}
        >
          <PdfPageCanvas doc={doc} pageNumber={clampedIdx + 1} scale={scale} />
        </div>
      </div>
    </>
  );
}
