import { type RefObject, useEffect, useLayoutEffect, useState } from 'react';
import { clipRectToScrollAncestors, type TrackedBox } from '@/ui';

/** The ring's line width: `--q-border-w-strong`. */
const LINE = 2;

type Side = 'top' | 'right' | 'bottom' | 'left';
const SIDES: readonly Side[] = ['top', 'right', 'bottom', 'left'];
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
 * and moves just inside the target's edge on any side where outside would cross a neighbour,
 * leave the target's panel or leave the window. Null when nothing of the target is shown.
 */
export function fitRing(target: Element): TrackedBox | null {
  const raw = target.getBoundingClientRect();
  const clipped = clipRectToScrollAncestors(target, raw) ?? raw;
  const shown: Edges = { top: clipped.top, right: clipped.right, bottom: clipped.bottom, left: clipped.left };
  const edge: Edges = { ...shown };
  for (const side of SIDES) {
    if (atScreenEdge(raw, side) || crowded(target, raw, shown, side)) continue;
    edge[side] += side === 'top' || side === 'left' ? -LINE : LINE;
  }
  const left = Math.round(Math.max(0, edge.left));
  const top = Math.round(Math.max(0, edge.top));
  const right = Math.round(Math.min(window.innerWidth, edge.right));
  const bottom = Math.round(Math.min(window.innerHeight, edge.bottom));
  if (right <= left || bottom <= top) return null;
  return { top, left, width: right - left, height: bottom - top };
}

function sameBox(a: TrackedBox | null, b: TrackedBox | null): boolean {
  if (a === null || b === null) return a === b;
  return a.top === b.top && a.left === b.left && a.width === b.width && a.height === b.height;
}

/** A fitted ring box and the ring `key` it was measured for. */
export interface FittedRing {
  box: TrackedBox;
  key: string | null;
}

/**
 * The fitted box for the ring around `targetRef`, measured again whenever the tracked `box`
 * changes (the target moved, resized or changed). It carries the `key` it was measured for. On
 * the commit where `key` changes, before the new target is measured, it is still the previous
 * target's fitted box under the previous key; the measure lands in the same frame, before paint.
 * So a glide to a new target starts only once that target's fitted box is known, and it ends on
 * that box. Null while there is no target, and before the first target is measured.
 */
export function useRingFit(
  box: TrackedBox | null,
  key: string | null,
  targetRef: RefObject<Element | null>,
): FittedRing | null {
  const [fitted, setFitted] = useState<FittedRing | null>(null);
  useLayoutEffect(() => {
    const next = box && targetRef.current ? fitRing(targetRef.current) : null;
    setFitted((prev) =>
      next === null ? null : prev && prev.key === key && sameBox(prev.box, next) ? prev : { box: next, key },
    );
  }, [box, key, targetRef]);
  return box ? fitted : null;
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
) {
  useEffect(() => {
    const el = ringRef.current;
    if (!el || key === null || !shown) return;
    if (window.matchMedia('(prefers-reduced-motion: reduce)').matches) return;
    let last = performance.now();
    let cycle = 0;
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
      cycle = cycle === 1 ? 2 : 1;
      el.dataset.pingCycle = String(cycle);
      last = performance.now();
    }, 250);
    return () => {
      window.clearInterval(timer);
      for (const type of events) window.removeEventListener(type, input, { capture: true });
      delete el.dataset.pingCycle;
    };
  }, [ringRef, targetRef, key, shown]);
}
