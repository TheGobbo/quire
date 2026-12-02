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
