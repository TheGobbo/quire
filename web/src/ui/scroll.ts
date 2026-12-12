import { type RefObject, useEffect, useLayoutEffect, useRef } from 'react';

export interface ScrollRectLike {
  top: number;
  left: number;
  right: number;
  bottom: number;
  width: number;
  height: number;
}

function isScrollOverflow(value: string): boolean {
  return value === 'auto' || value === 'scroll';
}

function isClipOverflow(value: string): boolean {
  return value === 'auto' || value === 'scroll' || value === 'hidden' || value === 'clip';
}

function findScrollAncestor(target: Element, axis: 'y' | 'x'): HTMLElement | null {
  let cur: HTMLElement | null = target.parentElement;
  while (cur && cur !== document.body && cur !== document.documentElement) {
    const style = window.getComputedStyle(cur);
    if (axis === 'y') {
      if (isScrollOverflow(style.overflowY) && cur.scrollHeight > cur.clientHeight + 1) {
        return cur;
      }
    } else if (isScrollOverflow(style.overflowX) && cur.scrollWidth > cur.clientWidth + 1) {
      return cur;
    }
    cur = cur.parentElement;
  }
  return null;
}

/** True when an ancestor establishes a containing block for `position: fixed` descendants. */
export function isFixedContainingBlock(style: CSSStyleDeclaration): boolean {
  if (style.transform !== 'none' || style.filter !== 'none' || style.perspective !== 'none') {
    return true;
  }
  if (style.backdropFilter && style.backdropFilter !== 'none') return true;
  const contain = style.contain;
  return (
    contain.includes('paint') ||
    contain.includes('layout') ||
    contain === 'strict' ||
    contain === 'content'
  );
}

/**
 * Intersects `rect` with every ancestor that clips overflow so overlay beacons never paint
 * outside a scroll track or on top of pinned sibling controls, stopping at viewport-anchored
 * `position: fixed` boundaries unless a further ancestor creates a fixed containing block.
 */
export function clipRectToScrollAncestors(
  el: Element,
  rect: ScrollRectLike,
): ScrollRectLike | null {
  let top = rect.top;
  let left = rect.left;
  let right = rect.right;
  let bottom = rect.bottom;
  let fixedPending = window.getComputedStyle(el).position === 'fixed';

  for (
    let cur = el.parentElement;
    cur && cur !== document.body && cur !== document.documentElement;
    cur = cur.parentElement
  ) {
    const style = window.getComputedStyle(cur);
    if (fixedPending) {
      if (!isFixedContainingBlock(style)) continue;
      fixedPending = false;
    }
    const clipX = isClipOverflow(style.overflowX);
    const clipY = isClipOverflow(style.overflowY);
    if (clipX || clipY) {
      const cRect = cur.getBoundingClientRect();
      if (clipX) {
        left = Math.max(left, cRect.left);
        right = Math.min(right, cRect.right);
      }
      if (clipY) {
        top = Math.max(top, cRect.top);
        bottom = Math.min(bottom, cRect.bottom);
      }
      if (right <= left + 1 || bottom <= top + 1) return null;
    }
    if (style.position === 'fixed') {
      fixedPending = true;
    }
  }

  return { top, left, right, bottom, width: right - left, height: bottom - top };
}

/**
 * Scrolls `target` into view inside its nearest explicitly scrollable ancestor (`auto` / `scroll`)
 * without ever scrolling `overflow: hidden` / `overflow: clip` shell containers or the viewport.
 */
export function scrollElementIntoContainer(
  target: Element,
  opts: {
    block?: 'center' | 'start' | 'nearest';
    inline?: 'center' | 'start' | 'nearest';
    behavior?: ScrollBehavior;
    container?: HTMLElement | null;
  } = {},
): void {
  const { block = 'nearest', inline, behavior = 'auto' } = opts;

  const yContainer = opts.container ?? findScrollAncestor(target, 'y');
  if (yContainer && yContainer.scrollHeight > yContainer.clientHeight + 1) {
    const cRect = yContainer.getBoundingClientRect();
    const tRect = target.getBoundingClientRect();
    const cs = window.getComputedStyle(yContainer);
    let padTop = Math.max(12, Number.parseFloat(cs.scrollPaddingTop) || 0);
    const padBottom = Math.max(12, Number.parseFloat(cs.scrollPaddingBottom) || 0);
    const stickyHeader = yContainer.querySelector<HTMLElement>('[data-sticky-header]');
    if (stickyHeader) {
      const stickyCs = window.getComputedStyle(stickyHeader);
      if (stickyCs.position === 'sticky') {
        const hRect = stickyHeader.getBoundingClientRect();
        if (hRect.height > 0) {
          const stickyTop = Number.parseFloat(stickyCs.top) || 0;
          const stuckBottom = Math.max(0, stickyTop + hRect.height);
          const liveBottom = hRect.top <= cRect.top + 24 ? hRect.bottom - cRect.top : 0;
          padTop = Math.max(padTop, stuckBottom + 12, liveBottom + 12);
        }
      }
    }
    const relTop = tRect.top - cRect.top + yContainer.scrollTop;
    const relBottom = relTop + tRect.height;

    let nextTop: number | null = null;
    if (block === 'center') {
      const availH = Math.max(1, yContainer.clientHeight - padTop - padBottom);
      nextTop = relTop - padTop - Math.max(0, availH - tRect.height) / 2;
    } else if (block === 'start') {
      nextTop = relTop - padTop;
    } else {
      const viewTop = yContainer.scrollTop + padTop;
      const viewBottom = yContainer.scrollTop + yContainer.clientHeight - padBottom;
      if (relTop < viewTop) {
        nextTop = relTop - padTop;
      } else if (relBottom > viewBottom) {
        nextTop = Math.min(relTop - padTop, relBottom - yContainer.clientHeight + padBottom);
      }
    }

    if (nextTop !== null) {
      const maxScroll = Math.max(0, yContainer.scrollHeight - yContainer.clientHeight);
      yContainer.scrollTo({
        top: Math.max(0, Math.min(maxScroll, Math.round(nextTop))),
        behavior,
      });
    }
  }

  if (inline !== undefined) {
    const xContainer = opts.container ?? findScrollAncestor(target, 'x');
    if (xContainer && xContainer.scrollWidth > xContainer.clientWidth + 1) {
      const cRect = xContainer.getBoundingClientRect();
      const tRect = target.getBoundingClientRect();
      const pad = Math.min(24, Math.floor(cRect.width / 6));
      let dx = 0;

      if (inline === 'center') {
        dx = tRect.left + tRect.width / 2 - (cRect.left + cRect.width / 2);
      } else if (inline === 'start') {
        const rtl = window.getComputedStyle(xContainer).direction === 'rtl';
        dx = rtl ? tRect.right - (cRect.right - pad) : tRect.left - (cRect.left + pad);
      } else if (tRect.left < cRect.left + pad) {
        dx = tRect.left - (cRect.left + pad);
      } else if (tRect.right > cRect.right - pad) {
        dx = tRect.right - (cRect.right - pad);
      }

      if (Math.abs(dx) > 1) {
        xContainer.scrollBy({ left: Math.round(dx), behavior });
      }
    }
  }
}

/** Scrolls the referenced element into its scroller when `shown` flips from false to true. */
export function useRevealScroll<T extends HTMLElement>(shown: boolean): RefObject<T | null> {
  const ref = useRef<T | null>(null);
  const wasShown = useRef(shown);
  useEffect(() => {
    if (shown && !wasShown.current && ref.current) {
      scrollElementIntoContainer(ref.current, { behavior: 'smooth' });
    }
    wasShown.current = shown;
  }, [shown]);
  return ref;
}

const WHEEL_NOTCH_PX = 80;
const WHEEL_IDLE_NOTCH_MIN_PX = 16;
const WHEEL_LINE_PX = 34;
const WHEEL_IDLE_RESET_MS = 240;
const WHEEL_REST_MS = 350;

export type CtrlWheelEventLike = Pick<
  WheelEvent,
  'ctrlKey' | 'metaKey' | 'altKey' | 'shiftKey' | 'deltaX' | 'deltaY'
> & { deltaMode?: number };

/**
 * Returns `-1` for a vertical Ctrl+wheel up notch, `1` for down, or `0` when the gesture should
 * not step a field (missing Ctrl, extra Meta/Alt/Shift modifier, horizontal-dominant, or zero delta).
 */
export function ctrlWheelDirection(e: CtrlWheelEventLike): -1 | 0 | 1 {
  if (!e.ctrlKey || e.metaKey || e.altKey || e.shiftKey) return 0;
  return verticalWheelDirection(e);
}

/**
 * Returns `-1` for a vertical wheel up notch with no modifier, `1` for down, or `0` for any
 * modifier, a horizontal-dominant gesture or a zero delta.
 */
export function plainWheelDirection(e: CtrlWheelEventLike): -1 | 0 | 1 {
  if (e.ctrlKey || e.metaKey || e.altKey || e.shiftKey) return 0;
  return verticalWheelDirection(e);
}

function verticalWheelDirection(e: CtrlWheelEventLike): -1 | 0 | 1 {
  if (e.deltaY === 0 || Math.abs(e.deltaX) > Math.abs(e.deltaY)) return 0;
  return e.deltaY < 0 ? -1 : 1;
}

/** Normalizes a wheel event's `deltaY` into approximate CSS pixels across pixel/line/page modes. */
export function normalizeWheelDeltaY(
  e: Pick<WheelEvent, 'deltaY'> & { deltaMode?: number },
  thresholdPx = WHEEL_NOTCH_PX,
): number {
  if (e.deltaMode === 1) return e.deltaY * WHEEL_LINE_PX;
  if (e.deltaMode === 2) return e.deltaY * thresholdPx;
  return e.deltaY;
}

/**
 * Accumulates fine/trackpad wheel deltas into discrete notches while stepping immediately on:
 * - any single discrete notch `>= thresholdPx` (e.g. 120px at 100% zoom, 96px at 125% zoom, 3 lines), or
 * - the first notch `>= idleNotchMinPx` after an idle gap (covering 200% zoom and small macOS clicks),
 * while holding tiny trackpad pinch ticks (`1..8px`) until accumulated past `thresholdPx`.
 * `direction` decides which gestures count; by default only Ctrl+wheel does.
 */
export function createWheelNotchAccumulator(
  thresholdPx = WHEEL_NOTCH_PX,
  resetIdleMs = WHEEL_IDLE_RESET_MS,
  idleNotchMinPx = WHEEL_IDLE_NOTCH_MIN_PX,
  direction: (e: CtrlWheelEventLike) => -1 | 0 | 1 = ctrlWheelDirection,
) {
  let acc = 0;
  let lastTs = -Infinity;

  return {
    push(e: CtrlWheelEventLike, now = performance.now()): -1 | 0 | 1 {
      const dir = direction(e);
      if (dir === 0) return 0;
      const px = normalizeWheelDeltaY(e, thresholdPx);
      const absPx = Math.abs(px);
      const afterIdle = now - lastTs > resetIdleMs;
      if (absPx >= thresholdPx || (afterIdle && absPx >= idleNotchMinPx)) {
        acc = 0;
        lastTs = now;
        return dir;
      }
      if (afterIdle || (acc !== 0 && Math.sign(acc) !== dir)) {
        acc = 0;
      }
      lastTs = now;
      acc += px;
      if (Math.abs(acc) >= thresholdPx) {
        const step: -1 | 1 = acc < 0 ? -1 : 1;
        acc -= step * thresholdPx;
        return step;
      }
      return 0;
    },
  };
}

/**
 * Intercepts vertical Ctrl+wheel notches only while the pointer is over `el` and `enabled` is true,
 * suppressing browser page zoom on the field and invoking `onStep(-1 | 1, event)` once per notch.
 */
export function useCtrlWheelStep(
  el: HTMLElement | null,
  enabled: boolean,
  onStep: (direction: -1 | 1, event: WheelEvent) => void,
): void {
  const onStepRef = useRef(onStep);
  useLayoutEffect(() => {
    onStepRef.current = onStep;
  }, [onStep]);

  useEffect(() => {
    if (!el || !enabled) return;
    const accumulator = createWheelNotchAccumulator();
    const onWheel = (e: WheelEvent) => {
      if (ctrlWheelDirection(e) === 0) return;
      e.preventDefault();
      const step = accumulator.push(e, performance.now());
      if (step !== 0) onStepRef.current(step, e);
    };
    el.addEventListener('wheel', onWheel, { passive: false });
    return () => el.removeEventListener('wheel', onWheel);
  }, [el, enabled]);
}

/**
 * Whether a plain wheel over a field should step it. The field takes the wheel only once the
 * pointer itself has moved onto or within it and then stayed still for `restMs`, with no wheel
 * and no scroll since. A wheel before then is a scroll, and so is everything after it until the
 * pointer moves again: rolling on after a sheet bottoms out, touchpad inertia, or a pause to read
 * after a scroll brought a field under a still pointer never change a value in passing.
 */
export function createWheelRest(restMs = WHEEL_REST_MS) {
  // When the pointer last moved on the field, or null while no rest is under way.
  let since: number | null = null;
  const restsAt = (now: number) => since !== null && now - since >= restMs;
  return {
    restMs,
    /** The pointer itself moved onto or within the field: a rest begins. */
    moved(now: number) {
      since = now;
    },
    /** The pointer left the field, or a scroll moved the field under it: no rest until it moves. */
    clear() {
      since = null;
    },
    restsAt,
    /** A plain wheel over the field. True when it steps; otherwise it scrolls and ends the rest. */
    wheel(now: number): boolean {
      if (restsAt(now)) return true;
      since = null;
      return false;
    },
  };
}

/** Set on the field while a plain wheel would step it, for the cue that says so. */
export const WHEEL_ARMED_ATTRIBUTE = 'data-wheel-armed';

/**
 * Steps a field with the plain wheel once the mouse has rested on `el` (see `createWheelRest`),
 * marking `el` with `data-wheel-armed` while it would. Until then the wheel scrolls the page as
 * usual, so scrolling past or over a field never changes it. Ctrl+wheel is left to
 * `useCtrlWheelStep`.
 */
export function useRestingWheelStep(
  el: HTMLElement | null,
  enabled: boolean,
  onStep: (direction: -1 | 1, event: WheelEvent) => void,
): void {
  const onStepRef = useRef(onStep);
  useLayoutEffect(() => {
    onStepRef.current = onStep;
  }, [onStep]);

  useEffect(() => {
    if (!el || !enabled) return;
    const rest = createWheelRest();
    const accumulator = createWheelNotchAccumulator(
      WHEEL_NOTCH_PX,
      WHEEL_IDLE_RESET_MS,
      WHEEL_IDLE_NOTCH_MIN_PX,
      plainWheelDirection,
    );
    let armTimer = 0;
    const disarm = () => {
      window.clearTimeout(armTimer);
      el.removeAttribute(WHEEL_ARMED_ATTRIBUTE);
    };
    const startRest = () => {
      disarm();
      armTimer = window.setTimeout(() => el.setAttribute(WHEEL_ARMED_ATTRIBUTE, ''), rest.restMs);
    };
    // Only a real mouse move starts a rest: touch has no wheel, and the hover update a browser
    // makes after a scroll moves nothing.
    const onMove = (e: PointerEvent) => {
      if (e.pointerType !== 'mouse' || (e.movementX === 0 && e.movementY === 0)) return;
      rest.moved(performance.now());
      startRest();
    };
    const stopRest = () => {
      rest.clear();
      disarm();
    };
    // Only a scroll of the page or of a container holding the field moves it under the pointer.
    const onScroll = (e: Event) => {
      const target = e.target;
      if (target === document || (target instanceof Node && target.contains(el))) stopRest();
    };
    const onWheel = (e: WheelEvent) => {
      if (plainWheelDirection(e) === 0) return;
      if (!rest.wheel(performance.now())) {
        disarm();
        return;
      }
      e.preventDefault();
      const step = accumulator.push(e, performance.now());
      if (step !== 0) onStepRef.current(step, e);
    };
    el.addEventListener('pointermove', onMove);
    el.addEventListener('pointerleave', stopRest);
    el.addEventListener('wheel', onWheel, { passive: false });
    document.addEventListener('scroll', onScroll, true);
    return () => {
      disarm();
      el.removeEventListener('pointermove', onMove);
      el.removeEventListener('pointerleave', stopRest);
      el.removeEventListener('wheel', onWheel);
      document.removeEventListener('scroll', onScroll, true);
    };
  }, [el, enabled]);
}
