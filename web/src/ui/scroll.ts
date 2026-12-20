import { type RefObject, useCallback, useEffect, useLayoutEffect, useRef } from 'react';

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
 * Inner visible span of a clipping ancestor along one axis, excluding borders and layout-taking
 * scrollbar gutters (both LTR right/bottom and RTL left scrollbars). Falls back to the outer
 * client rect in layout-free test environments where both `client*` and `offset*` are zero.
 */
function innerAxisSpan(
  rectStart: number,
  rectEnd: number,
  clientStart: number,
  clientSize: number,
  offsetSize: number,
): { start: number; end: number } {
  if (clientSize <= 0 && offsetSize <= 0) {
    return { start: rectStart, end: rectEnd };
  }
  const scale = offsetSize > 0 ? (rectEnd - rectStart) / offsetSize : 1;
  const start = rectStart + clientStart * scale;
  const end = Math.min(rectEnd, start + clientSize * scale);
  return { start, end };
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
      const offsetWidth = cur instanceof HTMLElement ? cur.offsetWidth : 0;
      const offsetHeight = cur instanceof HTMLElement ? cur.offsetHeight : 0;
      if (clipX) {
        const inner = innerAxisSpan(cRect.left, cRect.right, cur.clientLeft, cur.clientWidth, offsetWidth);
        left = Math.max(left, inner.start);
        right = Math.min(right, inner.end);
      }
      if (clipY) {
        const inner = innerAxisSpan(cRect.top, cRect.bottom, cur.clientTop, cur.clientHeight, offsetHeight);
        top = Math.max(top, inner.start);
        bottom = Math.min(bottom, inner.end);
      }
      if (right <= left + 1 || bottom <= top + 1) return null;
    }
    if (style.position === 'fixed') {
      fixedPending = true;
    }
  }

  return { top, left, right, bottom, width: right - left, height: bottom - top };
}

/** The part of the window that `el`'s scrollports leave visible, or null when they hide all of it. */
export function visibleScrollport(el: Element): ScrollRectLike | null {
  const { innerWidth: width, innerHeight: height } = window;
  return clipRectToScrollAncestors(el, { top: 0, left: 0, right: width, bottom: height, width, height });
}

/** True when all of `el` lies inside the visible part of its scrollports. */
export function isInScrollport(el: Element): boolean {
  const rect = el.getBoundingClientRect();
  const port = visibleScrollport(el);
  return !!port && rect.top >= port.top - 1 && rect.bottom <= port.bottom + 1 &&
    rect.left >= port.left - 1 && rect.right <= port.right + 1;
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
    /** The target's own heading when several sticky sections share a scroller. */
    stickyHeader?: HTMLElement | null;
    /** Center a group of rows through this one if they fit, otherwise keep the first in view. */
    centerThrough?: Element;
    /** A fragment to center when the full target is taller than the visible scroll area. */
    fallbackRect?: ScrollRectLike;
  } = {},
): void {
  const { block = 'nearest', inline, behavior = 'auto' } = opts;

  const yContainer = opts.container ?? findScrollAncestor(target, 'y');
  const height = yContainer?.clientHeight ?? 0;
  if (yContainer && yContainer.scrollHeight > height + 1) {
    const cRect = yContainer.getBoundingClientRect();
    const tRect = target.getBoundingClientRect();
    const cs = window.getComputedStyle(yContainer);
    let padTop = Math.max(12, Number.parseFloat(cs.scrollPaddingTop) || 0);
    const padBottom = Math.max(12, Number.parseFloat(cs.scrollPaddingBottom) || 0);
    let stickyBottom = 0;
    const stickyHeader = opts.stickyHeader ?? yContainer.querySelector<HTMLElement>('[data-sticky-header]');
    if (stickyHeader) {
      const stickyCs = window.getComputedStyle(stickyHeader);
      if (stickyCs.position === 'sticky') {
        const hRect = stickyHeader.getBoundingClientRect();
        if (hRect.height > 0) {
          const stickyTop = Number.parseFloat(stickyCs.top) || 0;
          const stuckBottom = Math.max(0, stickyTop + hRect.height);
          const liveBottom = hRect.top <= cRect.top + 24 ? hRect.bottom - cRect.top : 0;
          stickyBottom = Math.max(stuckBottom, liveBottom);
          padTop = Math.max(padTop, stickyBottom + 12);
        }
      }
    }
    const relTop = tRect.top - cRect.top + yContainer.scrollTop;
    const relBottom = relTop + tRect.height;

    let nextTop: number | null = null;
    if (block === 'center') {
      const availH = Math.max(1, height - padTop - padBottom);
      const span = opts.centerThrough ? opts.centerThrough.getBoundingClientRect().bottom - tRect.top : tRect.height;
      const focusHeight = span > tRect.height && span <= availH ? span : tRect.height;
      let offset = padTop + Math.max(0, availH - focusHeight) / 2;
      // A nested scroller can extend beyond its parent. Give up padding before clipping a fitting target.
      const clip = clipRectToScrollAncestors(yContainer, cRect);
      if (clip) {
        const top = Math.max(stickyBottom, clip.top - cRect.top);
        const bottom = Math.min(height, clip.bottom - cRect.top);
        const fallback = opts.fallbackRect && tRect.height > bottom - top ? opts.fallbackRect : tRect;
        const rect = focusHeight <= bottom - top ? { top: tRect.top, height: focusHeight } : fallback;
        const start = offset + rect.top - tRect.top;
        if (rect.height <= bottom - top && (start < top || start + rect.height > bottom)) {
          offset += top + (bottom - top - rect.height) / 2 - start;
        }
      }
      nextTop = relTop - offset;
    } else if (block === 'start') {
      nextTop = relTop - padTop;
    } else {
      const viewTop = yContainer.scrollTop + padTop;
      const viewBottom = yContainer.scrollTop + height - padBottom;
      if (relTop < viewTop) {
        nextTop = relTop - padTop;
      } else if (relBottom > viewBottom) {
        nextTop = Math.min(relTop - padTop, relBottom - height + padBottom);
      }
    }

    if (nextTop !== null) {
      const maxScroll = Math.max(0, yContainer.scrollHeight - height);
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

export type ScrollPlacement = NonNullable<Parameters<typeof scrollElementIntoContainer>[1]>;

/**
 * Keeps the reader's place in the scroller `container` while it or its contents change size: the
 * control holding keyboard focus inside it, or else the target the caller just scrolled into view
 * and passed to the returned `hold` with the same placement. The placement is repeated only for a
 * subject that was fully in view before the change, so a subject the reader scrolled away stays
 * away. A held target is kept only until the reader's next input; the focused control is kept
 * while it has focus, and a key it acts on brings it back into view. Any other key scrolls as usual.
 */
export function useKeepInView(
  container: HTMLElement | null,
  focusPlacement: (focused: Element) => ScrollPlacement = () => ({}),
): (target: Element, placement: ScrollPlacement) => void {
  const subject = useRef<{ target: Element; placement: ScrollPlacement; focus: boolean; shown: boolean } | null>(null);
  const focusPlacementRef = useRef(focusPlacement);
  useLayoutEffect(() => {
    focusPlacementRef.current = focusPlacement;
  }, [focusPlacement]);

  useEffect(() => {
    if (!container) return;
    let frame = 0;
    const size = () => `${container.clientWidth}x${container.clientHeight}:${container.scrollHeight}`;
    let measured = size();
    const check = () => {
      measured = size();
      const s = subject.current;
      if (s) s.shown = s.target.isConnected && container.contains(s.target) && isInScrollport(s.target);
    };
    // A browser clamps the scroll position when the scroller shrinks, which can be reported
    // before the resize. Only a scroll at the measured size can move the subject away.
    const onScroll = () => {
      if (size() === measured) check();
    };
    const place = () => {
      const s = subject.current;
      if (!s?.target.isConnected || !container.contains(s.target)) return;
      // A pinned heading is always in view. Placing it below its own pinned edge would creep.
      if (window.getComputedStyle(s.target).position !== 'sticky') {
        scrollElementIntoContainer(s.target, { ...s.placement, container });
      }
      check();
    };
    const onResize = () => {
      if (subject.current?.shown) place();
      else check();
    };
    const onFocusIn = (event: FocusEvent) => {
      if (!(event.target instanceof Element)) return;
      const placement = { block: 'nearest' as const, ...focusPlacementRef.current(event.target) };
      subject.current = { target: event.target, placement, focus: true, shown: false };
      check();
    };
    const onFocusOut = (event: FocusEvent) => {
      const next = event.relatedTarget;
      if (subject.current?.focus && !(next instanceof Node && container.contains(next))) subject.current = null;
    };
    const placeNextFrame = (wanted: () => boolean) => {
      window.cancelAnimationFrame(frame);
      frame = window.requestAnimationFrame(() => {
        if (wanted()) place();
      });
    };
    const onEdit = (event: Event) => {
      if (subject.current?.focus && event.target === subject.current.target) placeNextFrame(() => true);
    };
    const onInput = (event: Event) => {
      const s = subject.current;
      if (!s) return;
      if (!s.focus) {
        subject.current = null;
        return;
      }
      // A control that handles a key itself, such as a number field stepping, cancels its default.
      if (event instanceof KeyboardEvent && event.target === s.target) {
        placeNextFrame(() => event.defaultPrevented);
      }
    };
    const observer = new ResizeObserver(onResize);
    const observeChildren = () => {
      for (const child of container.children) observer.observe(child);
    };
    observer.observe(container);
    observeChildren();
    const mutations = new MutationObserver(observeChildren);
    mutations.observe(container, { childList: true });
    const inputs = ['wheel', 'touchstart', 'pointerdown', 'keydown'] as const;
    container.addEventListener('focusin', onFocusIn);
    container.addEventListener('focusout', onFocusOut);
    container.addEventListener('input', onEdit);
    container.addEventListener('scroll', onScroll, { passive: true });
    for (const type of inputs) window.addEventListener(type, onInput, { capture: true, passive: true });
    return () => {
      window.cancelAnimationFrame(frame);
      observer.disconnect();
      mutations.disconnect();
      container.removeEventListener('focusin', onFocusIn);
      container.removeEventListener('focusout', onFocusOut);
      container.removeEventListener('input', onEdit);
      container.removeEventListener('scroll', onScroll);
      for (const type of inputs) window.removeEventListener(type, onInput, { capture: true });
    };
  }, [container]);

  return useCallback((target: Element, placement: ScrollPlacement) => {
    if (subject.current?.focus && subject.current.target === document.activeElement) return;
    subject.current = { target, placement, focus: false, shown: isInScrollport(target) };
  }, []);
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
const WHEEL_REST_TRAVEL_PX = 3;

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

export function verticalWheelDirection(e: CtrlWheelEventLike): -1 | 0 | 1 {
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

/** A pointer position over a field, as `PointerEvent` reports it. */
export interface WheelRestPointer {
  pointerType: string;
  clientX: number;
  clientY: number;
}

/**
 * Whether a plain wheel over a field should step it. The field takes the wheel only once the
 * mouse itself has travelled `travelPx` onto or within it and then stayed still for `restMs`,
 * with no wheel and no scroll since. A wheel before then is a scroll, and so is everything after
 * it until the mouse travels again: rolling on after a sheet bottoms out, touchpad inertia, a
 * pause to read after a scroll brought a field under a still pointer, or a jitter of the mouse as
 * the finger leaves the wheel never change a value in passing. Travel is measured from client
 * coordinates, so the hover update a browser makes after a scroll (same place) adds nothing.
 */
export function createWheelRest(restMs = WHEEL_REST_MS, travelPx = WHEEL_REST_TRAVEL_PX) {
  // When the mouse last moved on the field after travelling far enough, or null with no rest.
  let since: number | null = null;
  let travel = 0;
  let last: { x: number; y: number } | null = null;
  const end = () => {
    since = null;
    travel = 0;
  };
  const restsAt = (now: number) => since !== null && now - since >= restMs;
  return {
    restMs,
    /** The pointer moved over the field. True when a rest (re)starts. Touch never starts one. */
    pointerMove(pointer: WheelRestPointer, now: number): boolean {
      if (pointer.pointerType !== 'mouse') return false;
      const step = last ? Math.hypot(pointer.clientX - last.x, pointer.clientY - last.y) : 0;
      last = { x: pointer.clientX, y: pointer.clientY };
      if (step === 0) return false;
      travel += step;
      if (travel < travelPx) return false;
      since = now;
      return true;
    },
    /** The pointer left the field: its travel there no longer counts. */
    pointerLeave() {
      end();
      last = null;
    },
    /** A scroll that moved the field under the pointer (see `scrollMovesField`) ends the rest. */
    scrolled() {
      end();
    },
    restsAt,
    /** A plain wheel over the field. True when it steps; otherwise it scrolls and ends the rest. */
    wheel(now: number): boolean {
      if (restsAt(now)) return true;
      end();
      return false;
    },
  };
}

/**
 * Whether a scroll event's target moved `field` under the pointer: the document or a container
 * that holds the field. A scroll anywhere else (a preview pane, a list beside the sheet) did not.
 */
export function scrollMovesField(target: unknown, field: unknown): boolean {
  if (typeof target !== 'object' || target === null || !('contains' in target)) return false;
  const contains = (target as { contains: unknown }).contains;
  return typeof contains === 'function' && Boolean(contains.call(target, field));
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
    const onMove = (e: PointerEvent) => {
      if (rest.pointerMove(e, performance.now())) startRest();
    };
    const onLeave = () => {
      rest.pointerLeave();
      disarm();
    };
    const onScroll = (e: Event) => {
      if (!scrollMovesField(e.target, el)) return;
      rest.scrolled();
      disarm();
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
    el.addEventListener('pointerleave', onLeave);
    el.addEventListener('wheel', onWheel, { passive: false });
    document.addEventListener('scroll', onScroll, true);
    return () => {
      disarm();
      el.removeEventListener('pointermove', onMove);
      el.removeEventListener('pointerleave', onLeave);
      el.removeEventListener('wheel', onWheel);
      document.removeEventListener('scroll', onScroll, true);
    };
  }, [el, enabled]);
}
