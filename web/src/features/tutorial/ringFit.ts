import { type RefObject, useEffect, useRef } from 'react';
import { clipRectToScrollAncestors, isInScrollport, type TrackedBox, visibleScrollport } from '@/ui';

/** The ring's line width: `--q-border-w-strong`. */
const LINE = 2;

type Side = 'top' | 'right' | 'bottom' | 'left';
type Edges = Record<Side, number>;

/** A line drawn outside this side would leave the window. */
function atScreenEdge(raw: DOMRect, side: Side): boolean {
  if (side === 'top') return raw.top < LINE + 1;
  if (side === 'left') return raw.left < LINE + 1;
  if (side === 'bottom') return window.innerHeight - raw.bottom < LINE + 1;
  return window.innerWidth - raw.right < LINE + 1;
}

/**
 * A line drawn outside this side would cross something else: the side is cut by a scroller (the
 * target runs on out of its panel), or just past it lies a neighbour, another panel or nothing.
 */
function crowded(target: Element, raw: DOMRect, shown: Edges, side: Side): boolean {
  if (shown[side] !== raw[side]) return true;
  const horizontal = side === 'top' || side === 'bottom';
  for (const out of [1, LINE + 0.5]) {
    for (const t of [0.2, 0.5, 0.8]) {
      const x = horizontal ? raw.left + raw.width * t : side === 'left' ? raw.left - out : raw.right + out;
      const y = horizontal ? (side === 'top' ? raw.top - out : raw.bottom + out) : raw.top + raw.height * t;
      const hit = document.elementFromPoint(x, y);
      if (!hit) return true;
      if (hit !== target && !hit.contains(target) && !target.contains(hit)) return true;
    }
  }
  return false;
}

/**
 * The ring's box, which is the outer edge of its line: the line hugs the target from outside,
 * moving both edges of an axis inside together when either would cross a neighbour,
 * panel or the window. This keeps the frame centred on controls at the end of a row.
 */
export function fitRing(target: Element): TrackedBox | null {
  const raw = target.getBoundingClientRect();
  const clipped = clipRectToScrollAncestors(target, raw);
  if (!clipped) return null;
  const shown: Edges = { top: clipped.top, right: clipped.right, bottom: clipped.bottom, left: clipped.left };
  const clear = (side: Side) => !atScreenEdge(raw, side) && !crowded(target, raw, shown, side);
  const dx = clear('left') && clear('right') ? LINE : 0;
  const dy = clear('top') && clear('bottom') ? LINE : 0;
  const left = Math.round(Math.max(0, shown.left - dx));
  const top = Math.round(Math.max(0, shown.top - dy));
  const right = Math.round(Math.min(window.innerWidth, shown.right + dx));
  const bottom = Math.round(Math.min(window.innerHeight, shown.bottom + dy));
  if (right <= left || bottom <= top) return null;
  return { top, left, width: right - left, height: bottom - top };
}

/** All of `target` shows inside its scrollports and nothing covers its centre, so a press lands on it. */
export function reachable(target: Element): boolean {
  if (!isInScrollport(target)) return false;
  const r = target.getBoundingClientRect();
  const hit = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
  return !!hit && (hit === target || target.contains(hit));
}

/**
 * The ring's `clip-path`, relative to its `box`: its halo and ping may spread past the box but
 * never past the scrollports of `target`, so they never paint over a neighbouring bar or panel.
 */
export function ringClip(target: Element, box: TrackedBox): string {
  const port = visibleScrollport(target);
  if (!port) return '';
  const top = port.top - box.top;
  const right = box.left + box.width - port.right;
  const bottom = box.top + box.height - port.bottom;
  const left = port.left - box.left;
  return `inset(${top}px ${right}px ${bottom}px ${left}px)`;
}

/** How long the ring waits for the learner, with no input, before it pings again. */
export const RING_REPEAT_MS = 3000;

/**
 * Pings the ring again every `RING_REPEAT_MS` while its row waits: wheel, touch, a press or a
 * key starts the wait over, and a press on the target ends the repeats while the ring stays on
 * that target. A row can move the ring to another target under the same `key` (search's input,
 * then the command found), which pings again. A new row is a new ring (`key`). Reduced motion
 * repeats nothing. Each repeat flips `data-ping-cycle` between 1 and 2, which restarts the ping's
 * animation.
 */
export function useRingRepeat(
  ringRef: RefObject<HTMLElement | null>,
  targetRef: RefObject<Element | null>,
  key: string | null,
  shown: boolean,
  locate = 0,
) {
  const lastRequest = useRef(locate);
  useEffect(() => {
    const el = ringRef.current;
    const replay = lastRequest.current !== locate;
    lastRequest.current = locate;
    if (!el || key === null || !shown) return;
    if (window.matchMedia('(prefers-reduced-motion: reduce)').matches) return;
    let last = performance.now();
    const ping = () => {
      el.dataset.pingCycle = el.dataset.pingCycle === '1' ? '2' : '1';
      last = performance.now();
    };
    if (replay) ping();
    let pressed: Element | null = null;
    const input = (event: Event) => {
      last = performance.now();
      const target = targetRef.current;
      if (event.type === 'pointerdown' && target && event.target instanceof Node && target.contains(event.target)) {
        pressed = target;
      }
    };
    const events = ['wheel', 'touchstart', 'pointerdown', 'keydown'] as const;
    for (const type of events) window.addEventListener(type, input, { capture: true, passive: true });
    const timer = window.setInterval(() => {
      if ((pressed && pressed === targetRef.current) || performance.now() - last < RING_REPEAT_MS) return;
      ping();
    }, 250);
    return () => {
      window.clearInterval(timer);
      for (const type of events) window.removeEventListener(type, input, { capture: true });
    };
  }, [ringRef, targetRef, key, shown, locate]);
}
