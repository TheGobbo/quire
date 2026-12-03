import { Maximize, MoveHorizontal, Ruler, ZoomIn, ZoomOut } from '@/ui/icons';
import { type ReactNode, useRef } from 'react';
import { useI18n } from '@/i18n';
import { useStudioShallow } from '@/state/studioStore';
import { QButton, useHorizontalScrollEdges } from '@/ui';
import styles from '@/components/studio.module.css';
import { type FitZoomState, PX_PER_PT } from './canvasHooks';

/**
 * Floating control pill at the bottom centre of the canvas: the only page / zoom controls of the
 * Spread and Sheets views. `attrs` carries the telemetry `data-quire-*` attributes.
 * `data-q-canvas-pill` marks it for the guided tour (`TOUR_KEEP_CLEAR`).
 */
export function CanvasPill({
  testId,
  ariaLabel,
  attrs,
  children,
}: {
  testId: string;
  ariaLabel: string;
  attrs?: Record<`data-${string}`, string | number>;
  children: ReactNode;
}) {
  const pillRef = useRef<HTMLDivElement | null>(null);
  const { canScrollStart, canScrollEnd } = useHorizontalScrollEdges(pillRef);
  return (
    <div
      ref={pillRef}
      className={styles.canvasPill}
      role="group"
      aria-label={ariaLabel}
      data-testid={testId}
      data-q-canvas-pill=""
      data-scroll-start={canScrollStart ? '' : undefined}
      data-scroll-end={canScrollEnd ? '' : undefined}
      {...attrs}
    >
      {children}
    </div>
  );
}

export function PillDivider() {
  return <span className={styles.pillDivider} aria-hidden="true" />;
}

/**
 * Shows or hides the non-printing guides (`.npGuide`, `.npGuideLine`) on the Sheets canvas and in
 * the Impose options preview; persisted by the store.
 */
export function GuidesToggle() {
  const { t } = useI18n();
  const { showPrintGuides, setShowPrintGuides } = useStudioShallow((s) => ({
    showPrintGuides: s.showPrintGuides,
    setShowPrintGuides: s.setShowPrintGuides,
  }));
  return (
    <QButton
      variant="ghost"
      size="xs"
      icon={<Ruler />}
      ariaLabel={t('canvas.guides')}
      title={t('canvas.guidesTip')}
      active={showPrintGuides}
      pressed={showPrintGuides}
      testId="toggle-print-guides"
      onClick={() => setShowPrintGuides(!showPrintGuides)}
    >
      <span className={styles.pillBtnLabel}>{t('canvas.guides')}</span>
    </QButton>
  );
}

/**
 * Zoom out / readout / zoom in, then the fit buttons. `scale` is CSS px per pt on screen and
 * `relative` the same zoom relative to the whole-spread fit (zoom steps continue from it).
 */
export function ZoomControls({
  zoomState,
  scale,
  relative,
  fitLabel,
  fitWidth = false,
}: {
  zoomState: FitZoomState;
  scale: number;
  relative: number;
  fitLabel: string;
  fitWidth?: boolean;
}) {
  const { t } = useI18n();
  return (
    <>
      <QButton
        variant="ghost"
        size="xs"
        icon={<ZoomOut />}
        ariaLabel={t('canvas.zoomOut')}
        title={t('canvas.zoomOut')}
        disabled={!zoomState.canZoomOut}
        testId="btn-zoom-out"
        onClick={() => zoomState.zoomOut(relative)}
      />
      <span className={styles.zoomReadout} data-testid="zoom-readout">
        {scale > 0 ? `${Math.round((scale / PX_PER_PT) * 100)}%` : '–'}
      </span>
      <QButton
        variant="ghost"
        size="xs"
        icon={<ZoomIn />}
        ariaLabel={t('canvas.zoomIn')}
        title={t('canvas.zoomIn')}
        disabled={!zoomState.canZoomIn}
        testId="btn-zoom-in"
        onClick={() => zoomState.zoomIn(relative)}
      />
      <QButton
        variant="ghost"
        size="xs"
        icon={<Maximize />}
        ariaLabel={fitLabel}
        title={fitLabel}
        active={zoomState.mode === 'spread'}
        pressed={zoomState.mode === 'spread'}
        testId="btn-zoom-fit"
        onClick={zoomState.zoomFit}
      />
      {fitWidth && (
        <QButton
          variant="ghost"
          size="xs"
          icon={<MoveHorizontal />}
          ariaLabel={t('canvas.zoomFitWidth')}
          title={t('canvas.zoomFitWidth')}
          active={zoomState.mode === 'width'}
          pressed={zoomState.mode === 'width'}
          testId="btn-zoom-width"
          onClick={zoomState.zoomWidth}
        />
      )}
    </>
  );
}
