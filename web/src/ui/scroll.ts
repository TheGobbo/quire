import { type RefObject, useEffect, useRef } from 'react';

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

/**
 * Intersects `rect` with every ancestor that clips overflow so overlay beacons never paint
 * outside a scroll track or on top of pinned sibling controls.
 */
export function clipRectToScrollAncestors(
  el: Element,
  rect: ScrollRectLike,
): ScrollRectLike | null {
  let top = rect.top;
  let left = rect.left;
  let right = rect.right;
  let bottom = rect.bottom;

  for (let cur = el.parentElement; cur && cur !== document.body && cur !== document.documentElement; cur = cur.parentElement) {
    const style = window.getComputedStyle(cur);
    const clipX = isClipOverflow(style.overflowX);
    const clipY = isClipOverflow(style.overflowY);
    if (!clipX && !clipY) continue;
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
    const relTop = tRect.top - cRect.top + yContainer.scrollTop;
    const relBottom = relTop + tRect.height;

    let nextTop: number | null = null;
    if (block === 'center') {
      nextTop = relTop - (yContainer.clientHeight - tRect.height) / 2;
    } else if (block === 'start') {
      nextTop = relTop - 12;
    } else {
      const viewTop = yContainer.scrollTop;
      const viewBottom = viewTop + yContainer.clientHeight;
      if (relTop < viewTop) {
        nextTop = relTop - 12;
      } else if (relBottom > viewBottom) {
        nextTop = relBottom - yContainer.clientHeight + 12;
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
