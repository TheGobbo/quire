import { Maximize, More, MoveHorizontal, ZoomIn, ZoomOut } from '@/ui/icons';
import { type Dispatch, type ReactNode, type SetStateAction, useRef, useState } from 'react';
import { useI18n } from '@/i18n';
import { useStudioShallow } from '@/state/studioStore';
import { QButton, useHorizontalScrollEdges } from '@/ui';
import styles from '@/components/studio.module.css';
import type { FitZoomState } from './canvasHooks';

/**
 * Floating controls at the bottom centre of Text, Spread, Sheets and the Illustrations figure.
 * `attrs` carries the telemetry `data-quire-*` attributes.
 *
 * `side` stacks the controls at the start edge, for a figure too short to spare a bottom row.
 *
 * When `trailing` is provided (e.g. phone More button), the scrollable core stays inside
 * `.canvasPillTrack` so `trailing` remains pinned outside the scroll track.
 */
export function CanvasPill({
  testId,
  ariaLabel,
  attrs,
  trailing,
  side = false,
  children,
}: {
  testId: string;
  ariaLabel: string;
  side?: boolean;
  attrs?: Record<`data-${string}`, string | number>;
  trailing?: ReactNode;
  children: ReactNode;
}) {
  const trackRef = useRef<HTMLDivElement | null>(null);
  const { canScrollStart, canScrollEnd } = useHorizontalScrollEdges(trackRef);
  return (
    <div
      className={styles.canvasPill}
      role="group"
      aria-label={ariaLabel}
      data-testid={testId}
      data-q-toast-float=""
      data-side={side ? '' : undefined}
      {...attrs}
    >
      <div
        ref={trackRef}
        className={styles.canvasPillTrack}
        data-scroll-start={canScrollStart ? '' : undefined}
        data-scroll-end={canScrollEnd ? '' : undefined}
      >
        {children}
      </div>
      {trailing && <div className={styles.canvasPillTrailing}>{trailing}</div>}
    </div>
  );
}

export function PillDivider() {
  return <span className={styles.pillDivider} aria-hidden="true" />;
}

/** Manages the compact More sheet open state, auto-closing when another shell overlay blocks it. */
export function usePillMoreSheet(
  foldTools: boolean,
  ribbonSheetOpen: boolean,
  leftPaneOpen: boolean,
): [boolean, Dispatch<SetStateAction<boolean>>] {
  const blocked = !foldTools || ribbonSheetOpen || leftPaneOpen;
  const [openState, setOpen] = useState(false);
  const [prevBlocked, setPrevBlocked] = useState(blocked);
  if (prevBlocked !== blocked) {
    setPrevBlocked(blocked);
    if (blocked) setOpen(false);
  }
  return [openState && !blocked, setOpen];
}

export function pillMoreTrigger() {
  return document.querySelector<HTMLButtonElement>('[data-quire-pill-more] button');
}

/** Phone More trigger pinned outside the pill scroll track (`phone/spec.md` §2.10). */
export function PillMoreButton({
  open,
  hasContextDot = false,
  onClick,
}: {
  open: boolean;
  hasContextDot?: boolean;
  onClick: () => void;
}) {
  const { t } = useI18n();
  return (
    <span className={styles.pillMoreWrap} data-quire-pill-more="">
      <QButton
        variant="ghost"
        size="xs"
        icon={<More size={15} />}
        ariaLabel={t('common.more')}
        title={t('common.more')}
        active={open}
        ariaExpanded={open}
        ariaControls={open ? 'pill-more-sheet' : undefined}
        testId="btn-pill-more"
        onClick={onClick}
      />
      {hasContextDot && (
        <span
          className={styles.pillMoreDot}
          data-testid="pill-more-dot"
          aria-hidden="true"
        />
      )}
    </span>
  );
}

/** 48px labelled action row inside the phone More sheet (`phone/spec.md` §2.10). */
export function PillMoreRow({
  icon,
  label,
  tip,
  accent = false,
  active = false,
  testId,
  onClick,
}: {
  icon: ReactNode;
  label: string;
  tip?: string;
  accent?: boolean;
  active?: boolean;
  testId?: string;
  onClick: () => void;
}) {
  return (
    <button
      type="button"
      className={`${styles.pillMoreRow} ${accent ? styles.pillMoreRowAccent : ''} ${active ? styles.pillMoreRowActive : ''}`}
      data-testid={testId}
      data-q-tip={tip || undefined}
      onClick={onClick}
    >
      <span className={styles.pillMoreRowIcon} aria-hidden="true">
        {icon}
      </span>
      <span className={styles.pillMoreRowLabel}>{label}</span>
    </button>
  );
}

/** The Printed marks section uses a local toggle so inspecting the ink never hides canvas guides. */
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
      title={t('canvas.guidesTip')}
      active={showPrintGuides}
      pressed={showPrintGuides}
      testId="toggle-print-guides"
      onClick={() => setShowPrintGuides(!showPrintGuides)}
    >
      {t('canvas.guides')}
    </QButton>
  );
}

/**
 * Zoom out / readout / zoom in, then the fit buttons. `shown` is the zoom the readout names
 * (1 = 100%) and `relative` the zoom relative to the fit (zoom steps continue from it). Both are
 * viewport zoom: they never change what prints.
 */
export function ZoomControls({
  zoomState,
  shown,
  relative,
  fitLabel,
  fitWidth = false,
}: {
  zoomState: FitZoomState;
  shown: number;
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
        {shown > 0 ? `${Math.round(shown * 100)}%` : '–'}
      </span>
      <QButton
        variant="ghost"
        size="xs"
        icon={<ZoomIn />}
        ariaLabel={t('canvas.zoomIn')}
        title={t('canvas.zoomIn')}
        disabled={!zoomState.canZoomIn(relative)}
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
