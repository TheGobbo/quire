import { useCallback, useEffect, useState } from 'react';

/** CSS pixels per PDF point at 100% (96 dpi screen / 72 pt per inch). */
export const PX_PER_PT = 96 / 72;

export interface Size {
  width: number;
  height: number;
}

/**
 * Tracks the content-box size of an element with a ResizeObserver. Returns a callback ref so
 * elements that mount later (after async loading) are still observed.
 */
export function useElementSize(): [(el: HTMLElement | null) => void, Size] {
  const [el, setEl] = useState<HTMLElement | null>(null);
  const [size, setSize] = useState<Size>({ width: 0, height: 0 });
  useEffect(() => {
    if (!el || typeof ResizeObserver === 'undefined') return;
    const observer = new ResizeObserver((entries) => {
      const box = entries[0]?.contentRect;
      if (!box) return;
      const next = { width: Math.round(box.width), height: Math.round(box.height) };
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
  return Math.max(0.05, Math.round(fit * 100) / 100);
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
    canZoomIn: state.mode === 'width' || state.zoom < ZOOM_STEPS[ZOOM_STEPS.length - 1],
    canZoomOut: state.mode === 'width' || state.zoom > ZOOM_STEPS[0],
  };
}

export type FitZoomState = ReturnType<typeof useFitZoom>;

/** Targets where arrow keys actively edit text or adjust a numeric/range value. */
const ARROW_OWNERS =
  'input, textarea, select, [contenteditable=""], [contenteditable="true"], [role="slider"], [role="spinbutton"]';

/** Open overlays whose own arrow navigation should win while visible. */
const OPEN_OVERLAY_SELECTOR = '[role="dialog"], [role="listbox"], [role="menu"]';

/**
 * Returns true only when an overlay matching `OPEN_OVERLAY_SELECTOR` is actually visible on screen.
 * Select components keep a closed `[role="listbox"]` mounted in the DOM; checking layout visibility
 * ensures arrow / PageUp / PageDown sheet navigation stays active after closing any dropdown.
 */
function hasVisibleOverlay(): boolean {
  const nodes = document.querySelectorAll(OPEN_OVERLAY_SELECTOR);
  for (const el of nodes) {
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
  onPrev: () => void,
  onNext: () => void,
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
      if (hasVisibleOverlay()) return;
      let action: (() => void) | null = null;
      if (e.key === 'PageDown') action = onNext;
      else if (e.key === 'PageUp') action = onPrev;
      else if (e.key === 'ArrowRight') action = dir === 'rtl' ? onPrev : onNext;
      else if (e.key === 'ArrowLeft') action = dir === 'rtl' ? onNext : onPrev;
      if (action) {
        e.preventDefault();
        e.stopPropagation();
        action();
      }
    };
    window.addEventListener('keydown', onKeyDown, true);
    return () => window.removeEventListener('keydown', onKeyDown, true);
  }, [enabled, dir, onPrev, onNext]);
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
