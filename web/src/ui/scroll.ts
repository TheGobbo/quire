import { type RefObject, useEffect, useRef } from 'react';

/**
 * Scrolls `target` into view inside its nearest explicitly scrollable ancestor (`auto` / `scroll`)
 * without ever scrolling `overflow: hidden` / `overflow: clip` shell containers or the viewport.
 */
export function scrollElementIntoContainer(
  target: Element,
  opts: { block?: 'center' | 'start' | 'nearest'; behavior?: ScrollBehavior; container?: HTMLElement | null } = {},
): void {
  const { block = 'nearest', behavior = 'auto' } = opts;
  let container = opts.container ?? null;

  if (!container) {
    let cur: HTMLElement | null = target.parentElement;
    while (cur && cur !== document.body && cur !== document.documentElement) {
      const style = window.getComputedStyle(cur);
      const oy = style.overflowY;
      if ((oy === 'auto' || oy === 'scroll') && cur.scrollHeight > cur.clientHeight + 1) {
        container = cur;
        break;
      }
      cur = cur.parentElement;
    }
  }

  if (!container) return;

  const cRect = container.getBoundingClientRect();
  const tRect = target.getBoundingClientRect();
  const relTop = tRect.top - cRect.top + container.scrollTop;
  const relBottom = relTop + tRect.height;

  let nextTop: number;
  if (block === 'center') {
    nextTop = relTop - (container.clientHeight - tRect.height) / 2;
  } else if (block === 'start') {
    nextTop = relTop - 12;
  } else {
    // 'nearest': only scroll if outside the visible bounds of `container`.
    const viewTop = container.scrollTop;
    const viewBottom = viewTop + container.clientHeight;
    if (relTop < viewTop) {
      nextTop = relTop - 12;
    } else if (relBottom > viewBottom) {
      nextTop = relBottom - container.clientHeight + 12;
    } else {
      return;
    }
  }

  const maxScroll = Math.max(0, container.scrollHeight - container.clientHeight);
  container.scrollTo({
    top: Math.max(0, Math.min(maxScroll, Math.round(nextTop))),
    behavior,
  });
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
