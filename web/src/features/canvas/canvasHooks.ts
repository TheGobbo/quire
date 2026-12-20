import { type FocusEvent, type RefObject, useCallback, useEffect, useState } from 'react';

/** CSS pixels per PDF point at 100% (96 dpi screen / 72 pt per inch). */
export const PX_PER_PT = 96 / 72;

export interface Size {
  width: number;
  height: number;
}

/**
 * Tracks the content-box size of an element with a ResizeObserver. Returns a callback ref so
 * elements that mount later (after async loading) are still observed. Floors fractional CSS
 * sizes so fit-to-stage layouts never overshoot high-DPR or zoomed viewports by half a pixel.
 */
export function useElementSize(): [(el: HTMLElement | null) => void, Size] {
  const [el, setEl] = useState<HTMLElement | null>(null);
  const [size, setSize] = useState<Size>({ width: 0, height: 0 });
  useEffect(() => {
    if (!el || typeof ResizeObserver === 'undefined') return;
    const observer = new ResizeObserver((entries) => {
      const box = entries[0]?.contentRect;
      if (!box) return;
      const next = { width: Math.floor(box.width), height: Math.floor(box.height) };
      setSize((prev) => (prev.width === next.width && prev.height === next.height ? prev : next));
    });
    observer.observe(el);
    return () => observer.disconnect();
  }, [el]);
  return [setEl, size];
}

/** Room around the page(s) on the canvas: the bottom keeps the floating canvas pill clear. */
export interface StagePad {
  top: number;
  inline: number;
  bottom: number;
}

export const STAGE_PAD: StagePad = { top: 16, inline: 24, bottom: 52 };
/** Tighter horizontal stage pad on narrow phone widths so single pages fill the screen. */
export const STAGE_PAD_COMPACT: StagePad = { top: 12, inline: 12, bottom: 52 };
/** Below this measured stage width, Spread view defaults to single-page (1-up) mode. */
export const SINGLE_PAGE_MAX_STAGE_WIDTH = 480;

/**
 * `spread`: the whole spread (or sheet) fits the stage. `width`: it fills the stage width and
 * scrolls vertically. `stepped`: a zoom step relative to the `spread` fit.
 */
export type FitMode = 'spread' | 'width' | 'stepped';

/**
 * Scale (CSS px per pt) that fits `content` inside `stage` minus `pad`, times `zoom`.
 * Rounded to 1% steps so tiny resizes do not re-render PDF canvases.
 */
export function fitScale(
  stage: Size,
  content: Size,
  pad: StagePad,
  zoom: number,
  mode: FitMode = 'spread',
): number {
  if (stage.width <= 0 || stage.height <= 0 || content.width <= 0 || content.height <= 0) {
    return 0;
  }
  const availW = Math.max(120, stage.width - pad.inline * 2);
  const availH = Math.max(120, stage.height - pad.top - pad.bottom);
  const fit =
    mode === 'width'
      ? availW / content.width
      : Math.min(availW / content.width, availH / content.height) * zoom;
  // Floor fit modes to 1% so rounded scales never exceed the stage width and block swipe turning.
  const rounded = mode === 'stepped' ? Math.round(fit * 100) / 100 : Math.floor(fit * 100) / 100;
  return Math.max(0.05, rounded);
}

export const ZOOM_STEPS = [0.5, 0.67, 0.8, 1, 1.25, 1.5, 2, 2.5, 3] as const;

/**
 * Next discrete zoom step upward. Uses the exact stored step in `spread`/`stepped` modes so
 * 1%-rounded `fitScale()` ratios never trap the user on the same step; in `width` mode, steps
 * cleanly away from the measured width-fit ratio.
 */
export function stepZoomIn(mode: FitMode, zoom: number, current?: number): number {
  const useMeasured = mode === 'width' && current !== undefined && Number.isFinite(current);
  const from = useMeasured ? current : zoom;
  const threshold = useMeasured ? from * 1.02 : from + 0.001;
  return ZOOM_STEPS.find((s) => s > threshold) ?? ZOOM_STEPS[ZOOM_STEPS.length - 1];
}

/** Next discrete zoom step downward (mirror of {@link stepZoomIn}). */
export function stepZoomOut(mode: FitMode, zoom: number, current?: number): number {
  const useMeasured = mode === 'width' && current !== undefined && Number.isFinite(current);
  const from = useMeasured ? current : zoom;
  const threshold = useMeasured ? from * 0.98 : from - 0.001;
  return [...ZOOM_STEPS].reverse().find((s) => s < threshold) ?? ZOOM_STEPS[0];
}

export interface StageView {
  /** Viewport centre as a fraction of the scrolled content. */
  cx: number;
  cy: number;
  overflowing: boolean;
}

export function stageView(el: HTMLElement): StageView {
  return {
    cx: (el.scrollLeft + el.clientWidth / 2) / Math.max(1, el.scrollWidth),
    cy: (el.scrollTop + el.clientHeight / 2) / Math.max(1, el.scrollHeight),
    overflowing: el.scrollWidth > el.clientWidth + 1 || el.scrollHeight > el.clientHeight + 1,
  };
}

/** Puts a point of the scrolled content, by default its middle, at the centre of the viewport. */
export function centerStageView(el: HTMLElement, { cx, cy } = { cx: 0.5, cy: 0.5 }): void {
  el.scrollLeft = Math.round(cx * el.scrollWidth - el.clientWidth / 2);
  el.scrollTop = Math.round(cy * el.scrollHeight - el.clientHeight / 2);
}

/** Canvas zoom state: a fit mode plus a zoom step relative to "fit spread" (1 = Fit). */
export function useFitZoom() {
  const [state, setState] = useState<{ mode: FitMode; zoom: number }>({
    mode: 'spread',
    zoom: 1,
  });
  // `current` is the zoom on screen relative to the spread fit (used only when leaving `width` mode).
  const zoomIn = useCallback((current?: number) => {
    setState((prev) => ({
      mode: 'stepped',
      zoom: stepZoomIn(prev.mode, prev.zoom, current),
    }));
  }, []);
  const zoomOut = useCallback((current?: number) => {
    setState((prev) => ({
      mode: 'stepped',
      zoom: stepZoomOut(prev.mode, prev.zoom, current),
    }));
  }, []);
  const zoomFit = useCallback(() => {
    setState({ mode: 'spread', zoom: 1 });
  }, []);
  const zoomWidth = useCallback(() => {
    setState({ mode: 'width', zoom: 1 });
  }, []);
  return {
    mode: state.mode,
    zoom: state.zoom,
    zoomIn,
    zoomOut,
    zoomFit,
    zoomWidth,
    canZoomIn: (relative: number) =>
      (state.mode === 'width' ? relative : state.zoom) < ZOOM_STEPS[ZOOM_STEPS.length - 1],
    canZoomOut: state.mode === 'width' || state.zoom > ZOOM_STEPS[0],
  };
}

export type FitZoomState = ReturnType<typeof useFitZoom>;

/** Targets where arrow keys edit text, adjust a numeric/range value, or navigate the book tree. */
const ARROW_OWNERS =
  'input, textarea, select, [contenteditable=""], [contenteditable="true"], [role="slider"], [role="spinbutton"], [role="treeitem"], [data-testid^="tree-vol-divider-"]';

// Record how focus arrived before the first arrow can change :focus-visible. The shell stays
// mounted as a tab or view change swaps the canvas, and clicking a focused item need not refocus it.
const keyboardComposites = new WeakSet<Element>();
export const pageTurnFocus = {
  onFocusCapture({ target }: FocusEvent) {
    if (target.matches(':is([role="tab"], [role="radio"]):focus-visible')) {
      keyboardComposites.add(target);
    } else {
      keyboardComposites.delete(target);
    }
  },
  onPointerDownCapture() {
    if (document.activeElement) keyboardComposites.delete(document.activeElement);
  },
};

/** Open overlays whose own arrow navigation should win while visible. */
const OPEN_OVERLAY_SELECTOR = '[role="dialog"], [role="alertdialog"], [data-q-modal-shortcuts], [role="listbox"], [role="menu"]';

/**
 * Returns true only when an overlay matching `OPEN_OVERLAY_SELECTOR` is actually visible on screen.
 * Select components keep a closed `[role="listbox"]` mounted in the DOM; checking layout visibility
 * ensures arrow / PageUp / PageDown sheet navigation stays active after closing any dropdown.
 * A dialog that holds `stage` does not cover it, and neither does a list beside it in that dialog:
 * popups are mounted outside the dialog.
 */
export function hasVisibleOverlay(stage?: Element): boolean {
  const nodes = document.querySelectorAll(OPEN_OVERLAY_SELECTOR);
  const host = stage?.closest('[role="dialog"], [role="alertdialog"]');
  for (const el of nodes) {
    if (stage && el.contains(stage)) continue;
    if (host?.contains(el)) continue;
    if (el.getAttribute('aria-hidden') === 'true' || el.hasAttribute('hidden')) continue;
    const style = window.getComputedStyle(el);
    if (style.display === 'none' || style.visibility === 'hidden' || style.opacity === '0') {
      continue;
    }
    const rect = el.getBoundingClientRect();
    if (rect.width > 0 && rect.height > 0) return true;
  }
  return false;
}

/**
 * Binds ArrowLeft / ArrowRight (plus PageUp / PageDown) to page turning while `enabled`.
 * Listens in the capture phase so clicking a ribbon button, switch, or tab beforehand never
 * hijacks arrow keys away from leafing through pages.
 * Physical direction: in a right-bound (RTL) book the next page lies to the left.
 */
export function usePageTurnKeys(
  enabled: boolean,
  dir: 'ltr' | 'rtl',
  onPrev: (repeat?: boolean) => void,
  onNext: (repeat?: boolean) => void,
) {
  useEffect(() => {
    if (!enabled) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.defaultPrevented || e.altKey || e.ctrlKey || e.metaKey) return;
      if (
        e.key !== 'ArrowRight' &&
        e.key !== 'ArrowLeft' &&
        e.key !== 'PageDown' &&
        e.key !== 'PageUp'
      ) {
        return;
      }
      const target = e.target as Element | null;
      if (target?.closest?.(ARROW_OWNERS)) return;
      if (target && keyboardComposites.has(target) && e.key.startsWith('Arrow')) return;
      if (hasVisibleOverlay()) return;
      let action: ((repeat?: boolean) => void) | null = null;
      if (e.key === 'PageDown') action = onNext;
      else if (e.key === 'PageUp') action = onPrev;
      else if (e.key === 'ArrowRight') action = dir === 'rtl' ? onPrev : onNext;
      else if (e.key === 'ArrowLeft') action = dir === 'rtl' ? onNext : onPrev;
      if (action) {
        e.preventDefault();
        e.stopPropagation();
        action(e.repeat);
      }
    };
    window.addEventListener('keydown', onKeyDown, true);
    return () => window.removeEventListener('keydown', onKeyDown, true);
  }, [enabled, dir, onPrev, onNext]);
}

/** Minimum horizontal distance (px) and direction ratio required for a swipe page turn. */
const SWIPE_MIN_PX = 48;
const SWIPE_DIRECTION_RATIO = 1.5;
const SWIPE_MAX_DURATION_MS = 800;

/**
 * Classifies a completed touch gesture into a page turn direction, or `null` for taps,
 * vertical scrolls, slow drags, and diagonal gestures.
 */
export function classifySwipeTurn(
  dx: number,
  dy: number,
  dtMs: number,
  dir: 'ltr' | 'rtl',
): 'next' | 'prev' | null {
  if (dtMs > SWIPE_MAX_DURATION_MS) return null;
  if (Math.abs(dx) < SWIPE_MIN_PX) return null;
  if (Math.abs(dx) <= Math.abs(dy) * SWIPE_DIRECTION_RATIO) return null;
  const swipedLeft = dx < 0;
  if (dir === 'rtl') return swipedLeft ? 'prev' : 'next';
  return swipedLeft ? 'next' : 'prev';
}

const SWIPE_IGNORE_SELECTOR = 'button, a, input, textarea, select, [role="slider"]';

/**
 * Binds horizontal touch swipes on a canvas stage to page/sheet turning when the stage is not
 * horizontally panned (zoomed in). Multi-touch pinch gestures cancel cleanly.
 */
export function useSwipeTurn(
  stageRef: RefObject<HTMLElement | null>,
  opts: {
    enabled: boolean;
    ready?: boolean;
    dir: 'ltr' | 'rtl';
    onPrev: () => void;
    onNext: () => void;
  },
): void {
  const { enabled, ready = true, dir, onPrev, onNext } = opts;
  useEffect(() => {
    const el = stageRef.current;
    if (!el || !ready) return;

    const syncSwipeAttr = () => {
      const canPanX = el.scrollWidth > el.clientWidth + 2;
      el.toggleAttribute('data-can-pan', canPanX || el.scrollHeight > el.clientHeight + 2);
      if (enabled && !canPanX) {
        el.dataset.swipeTurn = 'true';
      } else {
        delete el.dataset.swipeTurn;
      }
    };
    syncSwipeAttr();

    const ro = new ResizeObserver(syncSwipeAttr);
    const observeChildren = () => {
      ro.disconnect();
      ro.observe(el);
      for (const child of el.children) ro.observe(child);
      syncSwipeAttr();
    };
    observeChildren();
    const mo = new MutationObserver(observeChildren);
    mo.observe(el, { childList: true });

    if (!enabled) {
      return () => {
        mo.disconnect();
        ro.disconnect();
        delete el.dataset.canPan;
        delete el.dataset.swipeTurn;
      };
    }

    const activePointers = new Set<number>();
    let tracking: { id: number; startX: number; startY: number; startAt: number } | null = null;
    let multiTouch = false;

    const onPointerDown = (e: PointerEvent) => {
      if (e.pointerType !== 'touch') return;
      activePointers.add(e.pointerId);
      if (activePointers.size > 1) {
        multiTouch = true;
        tracking = null;
        return;
      }
      if (el.scrollWidth > el.clientWidth + 2 || hasVisibleOverlay(el)) return;
      const target = e.target as Element | null;
      if (target?.closest?.(SWIPE_IGNORE_SELECTOR)) return;
      multiTouch = false;
      tracking = { id: e.pointerId, startX: e.clientX, startY: e.clientY, startAt: performance.now() };
    };

    const onPointerUp = (e: PointerEvent) => {
      if (e.pointerType !== 'touch') return;
      activePointers.delete(e.pointerId);
      if (multiTouch) {
        if (activePointers.size === 0) multiTouch = false;
        tracking = null;
        return;
      }
      if (!tracking || tracking.id !== e.pointerId) return;
      const dx = e.clientX - tracking.startX;
      const dy = e.clientY - tracking.startY;
      const dt = performance.now() - tracking.startAt;
      tracking = null;
      if (el.scrollWidth > el.clientWidth + 2 || hasVisibleOverlay(el)) return;
      const turn = classifySwipeTurn(dx, dy, dt, dir);
      if (turn === 'next') onNext();
      else if (turn === 'prev') onPrev();
    };

    const onPointerCancel = (e: PointerEvent) => {
      if (e.pointerType !== 'touch') return;
      activePointers.delete(e.pointerId);
      if (tracking?.id === e.pointerId) tracking = null;
      if (activePointers.size === 0) multiTouch = false;
    };

    el.addEventListener('pointerdown', onPointerDown, { passive: true });
    el.addEventListener('pointerup', onPointerUp, { passive: true });
    el.addEventListener('pointercancel', onPointerCancel, { passive: true });
    return () => {
      mo.disconnect();
      ro.disconnect();
      delete el.dataset.canPan;
      delete el.dataset.swipeTurn;
      el.removeEventListener('pointerdown', onPointerDown);
      el.removeEventListener('pointerup', onPointerUp);
      el.removeEventListener('pointercancel', onPointerCancel);
    };
  }, [stageRef, enabled, ready, dir, onPrev, onNext]);
}

/** Reads `viewBox` (or width/height in pt) from a Typst SVG page; null if unparseable. */
export function svgPageSize(svg: string | undefined): Size | null {
  if (!svg) return null;
  const head = svg.slice(0, 600);
  const vb = /viewBox="\s*[-\d.]+[\s,]+[-\d.]+[\s,]+([\d.]+)[\s,]+([\d.]+)\s*"/.exec(head);
  if (vb) return { width: Number(vb[1]), height: Number(vb[2]) };
  const w = /\bwidth="([\d.]+)(pt)?"/.exec(head);
  const h = /\bheight="([\d.]+)(pt)?"/.exec(head);
  if (w && h) return { width: Number(w[1]), height: Number(h[1]) };
  return null;
}
