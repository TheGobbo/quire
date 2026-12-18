import { type RefObject, useEffect, useLayoutEffect, useRef, useState } from 'react';
import { clipRectToScrollAncestors } from './scroll';

export interface TrackedBox {
  top: number;
  left: number;
  width: number;
  height: number;
}

export interface TrackedMeasurement {
  element: Element;
  box: TrackedBox | null;
}

/** Gap between the tracked control and the box drawn around it. */
const PAD = 4;
/** The box stays this far inside the viewport, so a control flush with an edge keeps a whole outline. */
const EDGE = 2;

const WATCHED_ATTRIBUTES = [
  'open',
  'hidden',
  'style',
  'class',
  'data-state',
  'data-open',
  'data-place',
  'aria-selected',
  'aria-expanded',
];

const NO_MEASUREMENTS: readonly TrackedMeasurement[] = [];

function sameBox(a: TrackedBox | null, b: TrackedBox | null): boolean {
  return a === null
    ? b === null
    : b !== null && a.top === b.top && a.left === b.left && a.width === b.width && a.height === b.height;
}

function sameMeasurements(a: readonly TrackedMeasurement[], b: readonly TrackedMeasurement[]): boolean {
  return a.length === b.length && a.every((item, i) => item.element === b[i].element && sameBox(item.box, b[i].box));
}

/** The padded box around `el`, cut to its scroll containers and clamped inside the viewport. */
export function boxAround(el: Element, pad = PAD, edge = EDGE): TrackedBox | null {
  const raw = el.getBoundingClientRect();
  if (raw.width <= 0 || raw.height <= 0) return null;
  const r = clipRectToScrollAncestors(el, raw);
  if (!r || r.width <= 0 || r.height <= 0) return null;
  const left = Math.max(edge, r.left - pad);
  const top = Math.max(edge, r.top - pad);
  const right = Math.min(window.innerWidth - edge, r.right + pad);
  const bottom = Math.min(window.innerHeight - edge, r.bottom + pad);
  if (right <= left || bottom <= top) return null;
  return {
    top: Math.round(top),
    left: Math.round(left),
    width: Math.round(right - left),
    height: Math.round(bottom - top),
  };
}

export type TrackedIgnore = RefObject<HTMLElement | null> | ((target: Node) => boolean);

function isIgnored(ignore: TrackedIgnore | undefined, target: Node): boolean {
  if (!ignore) return false;
  if (typeof ignore === 'function') return ignore(target);
  const own = ignore.current;
  return own !== null && own.contains(target);
}

/**
 * Shared rAF-batched DOM observer loop. When `trackLayout` is true, observes target and body
 * resizes, attribute/characterData mutations, scroll, resize, and transition/animation endings.
 * When false, observes only `childList` mutations so waiting for elements to mount stays cheap.
 * `syncTargets` tracks the resolved element set locally to the effect (cleared on key change or
 * cleanup) and returns whether the resolved element set changed.
 */
function useDomTracker(
  key: string | null,
  trackLayout: boolean,
  ignore: TrackedIgnore | undefined,
  onFrame: (syncTargets: (targets: readonly Element[]) => boolean) => void,
) {
  const frameFnRef = useRef(onFrame);
  const ignoreRef = useRef(ignore);
  const scheduleRef = useRef<(() => void) | null>(null);

  useLayoutEffect(() => {
    frameFnRef.current = onFrame;
    ignoreRef.current = ignore;
    scheduleRef.current?.();
  });

  useEffect(() => {
    if (key === null) return;
    let frame = 0;
    const observed = new Set<Element>();
    const targetObserver = trackLayout ? new ResizeObserver(() => schedule()) : null;

    const syncTargets = (targets: readonly Element[]): boolean => {
      const next = new Set(targets);
      let changed = next.size !== observed.size;
      for (const el of observed) {
        if (!next.has(el)) {
          changed = true;
          targetObserver?.unobserve(el);
          observed.delete(el);
        }
      }
      for (const el of next) {
        if (!observed.has(el)) {
          changed = true;
          targetObserver?.observe(el);
          observed.add(el);
        }
      }
      return changed;
    };

    const run = () => {
      frame = 0;
      frameFnRef.current(syncTargets);
    };
    const schedule = () => {
      if (frame === 0) frame = window.requestAnimationFrame(run);
    };
    scheduleRef.current = schedule;

    const pageObserver = trackLayout ? new ResizeObserver(() => schedule()) : null;
    pageObserver?.observe(document.body);
    const mutationObserver = new MutationObserver((records) => {
      if (records.some((rec) => !isIgnored(ignoreRef.current, rec.target))) schedule();
    });
    mutationObserver.observe(
      document.body,
      trackLayout
        ? {
            childList: true,
            subtree: true,
            characterData: true,
            attributes: true,
            attributeFilter: WATCHED_ATTRIBUTES,
          }
        : {
            childList: true,
            subtree: true,
          },
    );
    if (trackLayout) {
      window.addEventListener('resize', schedule);
      window.addEventListener('scroll', schedule, true);
      document.addEventListener('transitionend', schedule, true);
      document.addEventListener('transitioncancel', schedule, true);
      document.addEventListener('animationend', schedule, true);
    }
    schedule();

    return () => {
      scheduleRef.current = null;
      if (frame !== 0) window.cancelAnimationFrame(frame);
      observed.clear();
      targetObserver?.disconnect();
      pageObserver?.disconnect();
      mutationObserver.disconnect();
      if (trackLayout) {
        window.removeEventListener('resize', schedule);
        window.removeEventListener('scroll', schedule, true);
        document.removeEventListener('transitionend', schedule, true);
        document.removeEventListener('transitioncancel', schedule, true);
        document.removeEventListener('animationend', schedule, true);
      }
    };
  }, [key, trackLayout]);
}

export interface TrackedBaseOptions {
  /** Custom box measurement for each resolved element; defaults to `boxAround`. */
  measure?: (el: Element) => TrackedBox | null;
  /** Mutations inside this ref or matching this predicate never trigger a re-measure. */
  ignore?: TrackedIgnore;
  /**
   * When true (default), tracks layout changes via ResizeObserver, attribute/characterData
   * mutations, scroll, resize, and transition/animation endings. Set false to observe only
   * `childList` mutations while waiting for elements to mount.
   */
  trackLayout?: boolean;
}

export interface TrackedRectOptions extends TrackedBaseOptions {
  /** Runs on every measure that found the target, before its box is read (scroll it here). */
  onResolve?: (el: Element) => void;
}

/**
 * Follows the on-screen box of the element `resolve` returns, for an overlay that draws a ring
 * around it. It re-measures in one animation frame after a DOM mutation, a resize of the target or
 * the page, a scroll, or a finished transition, so a still page costs nothing. `key` restarts the
 * tracking and `null` stops it; `resolve` and `onResolve` may change on every render.
 */
export function useTrackedRect(
  key: string | null,
  resolve: () => Element | null,
  options: TrackedRectOptions = {},
): TrackedBox | null {
  const [tracked, setTracked] = useState<{ key: string; box: TrackedBox | null } | null>(null);
  if (tracked !== null && tracked.key !== key) setTracked(null);
  const trackLayout = options.trackLayout ?? true;

  useDomTracker(key, trackLayout, options.ignore, (syncTargets) => {
    const el = resolve();
    const changed = syncTargets(el ? [el] : []);
    if (el) options.onResolve?.(el);
    const fit = options.measure ?? boxAround;
    const box = el ? fit(el) : null;
    if (key !== null) {
      setTracked((prev) => (!changed && prev?.key === key && sameBox(prev.box, box) ? prev : { key, box }));
    }
  });

  return key !== null && tracked?.key === key ? tracked.box : null;
}

export interface TrackedRectsOptions extends TrackedBaseOptions {
  /** Called on each measurement frame with one `{ element, box }` entry per resolved element. */
  onMeasure?: (entries: readonly TrackedMeasurement[]) => void;
}

/**
 * Tracks the on-screen boxes of several elements returned by `resolve`, returning one
 * `{ element, box }` pair per resolved element and sharing the same observer lifecycle as
 * `useTrackedRect`.
 */
export function useTrackedRects(
  key: string | null,
  resolve: () => readonly Element[],
  options: TrackedRectsOptions = {},
): readonly TrackedMeasurement[] {
  const [tracked, setTracked] = useState<{ key: string; entries: readonly TrackedMeasurement[] } | null>(null);
  if (tracked !== null && tracked.key !== key) setTracked(null);
  const trackLayout = options.trackLayout ?? true;

  useDomTracker(key, trackLayout, options.ignore, (syncTargets) => {
    const elements = resolve();
    const changed = syncTargets(elements);
    const fit = options.measure ?? boxAround;
    const entries: TrackedMeasurement[] = elements.map((element) => ({ element, box: fit(element) }));
    options.onMeasure?.(entries);
    if (key !== null) {
      setTracked((prev) => (!changed && prev?.key === key && sameMeasurements(prev.entries, entries) ? prev : { key, entries }));
    }
  });

  return key !== null && tracked?.key === key ? tracked.entries : NO_MEASUREMENTS;
}
