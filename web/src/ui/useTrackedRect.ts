import { type RefObject, useEffect, useLayoutEffect, useRef, useState } from 'react';
import { clipRectToScrollAncestors } from './scroll';

export interface TrackedBox {
  top: number;
  left: number;
  width: number;
  height: number;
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
  'aria-selected',
  'aria-expanded',
];

/** Every field alike, including any a custom `measure` adds to the box. */
function sameBox(a: TrackedBox | null, b: TrackedBox | null): boolean {
  if (a === null || b === null) return a === b;
  const keys = Object.keys(a) as (keyof TrackedBox)[];
  return keys.length === Object.keys(b).length && keys.every((k) => a[k] === b[k]);
}

/** The padded box around `el`, cut to its scroll containers and clamped inside the viewport. */
function boxAround(el: Element): TrackedBox | null {
  const raw = el.getBoundingClientRect();
  if (raw.width <= 0 || raw.height <= 0) return null;
  const r = clipRectToScrollAncestors(el, raw);
  if (!r || r.width <= 0 || r.height <= 0) return null;
  const left = Math.max(EDGE, r.left - PAD);
  const top = Math.max(EDGE, r.top - PAD);
  const right = Math.min(window.innerWidth - EDGE, r.right + PAD);
  const bottom = Math.min(window.innerHeight - EDGE, r.bottom + PAD);
  if (right <= left || bottom <= top) return null;
  return {
    top: Math.round(top),
    left: Math.round(left),
    width: Math.round(right - left),
    height: Math.round(bottom - top),
  };
}

export interface TrackedRectOptions<B extends TrackedBox = TrackedBox> {
  /** Runs on every measure that found the target, before its box is read (scroll it here). */
  onResolve?: (el: Element) => void;
  /** Fit a custom outline in the same measurement as the reveal, before layout can move the target again. */
  measure?: (el: Element) => B | null;
  /** The overlay itself: mutations inside it never trigger a measure. */
  ignore?: RefObject<HTMLElement | null>;
}

/**
 * Follows the on-screen box of the element `resolve` returns, for an overlay that draws a ring
 * around it. It re-measures in one animation frame after a DOM mutation, a resize of the target or
 * the page, a scroll, or a finished transition, so a still page costs nothing. `key` restarts the
 * tracking and `null` stops it; `resolve` and `onResolve` may change on every render.
 */
export function useTrackedRect<B extends TrackedBox = TrackedBox>(
  key: string | null,
  resolve: () => Element | null,
  options: TrackedRectOptions<B> = {},
): B | null {
  const [tracked, setTracked] = useState<{ key: string; box: B | null } | null>(null);
  const resolveRef = useRef(resolve);
  const optionsRef = useRef(options);
  const scheduleRef = useRef<(() => void) | null>(null);
  const { ignore } = options;

  // A new resolver (new store state behind it) may point at another element: measure again.
  useLayoutEffect(() => {
    resolveRef.current = resolve;
    optionsRef.current = options;
    scheduleRef.current?.();
  });

  useEffect(() => {
    if (key === null) return;
    let frame = 0;
    let observed: Element | null = null;
    const targetObserver = new ResizeObserver(() => schedule());

    const measure = () => {
      frame = 0;
      const el = resolveRef.current();
      const changed = el !== observed;
      if (changed) {
        if (observed) targetObserver.unobserve(observed);
        if (el) targetObserver.observe(el);
        observed = el;
      }
      const { onResolve, measure } = optionsRef.current;
      if (el) onResolve?.(el);
      // Without `measure`, `B` is the default `TrackedBox`.
      const box = el ? (measure ? measure(el) : (boxAround(el) as B | null)) : null;
      setTracked((prev) => (!changed && prev?.key === key && sameBox(prev.box, box) ? prev : { key, box }));
    };
    const schedule = () => {
      if (frame === 0) frame = window.requestAnimationFrame(measure);
    };
    scheduleRef.current = schedule;

    const pageObserver = new ResizeObserver(() => schedule());
    pageObserver.observe(document.body);
    const mutationObserver = new MutationObserver((records) => {
      const own = ignore?.current;
      if (records.some((rec) => !own || !own.contains(rec.target))) schedule();
    });
    mutationObserver.observe(document.body, {
      childList: true,
      subtree: true,
      characterData: true,
      attributes: true,
      attributeFilter: WATCHED_ATTRIBUTES,
    });
    window.addEventListener('resize', schedule);
    window.addEventListener('scroll', schedule, true);
    document.addEventListener('transitionend', schedule, true);
    document.addEventListener('transitioncancel', schedule, true);
    document.addEventListener('animationend', schedule, true);
    schedule();

    return () => {
      scheduleRef.current = null;
      if (frame !== 0) window.cancelAnimationFrame(frame);
      targetObserver.disconnect();
      pageObserver.disconnect();
      mutationObserver.disconnect();
      window.removeEventListener('resize', schedule);
      window.removeEventListener('scroll', schedule, true);
      document.removeEventListener('transitionend', schedule, true);
      document.removeEventListener('transitioncancel', schedule, true);
      document.removeEventListener('animationend', schedule, true);
    };
  }, [key, ignore]);

  return key !== null && tracked?.key === key ? tracked.box : null;
}
