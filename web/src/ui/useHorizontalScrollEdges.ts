import { type RefObject, useEffect, useState } from 'react';
import { scrollElementIntoContainer } from './scroll';

export interface HorizontalScrollEdges {
  canScrollStart: boolean;
  canScrollEnd: boolean;
}

/**
 * Tracks whether a horizontally scrollable element has hidden content off its start or end edge.
 * RTL scroll offsets run negative from 0, so distance from the start edge is `Math.abs(scrollLeft)`.
 */
export function useHorizontalScrollEdges(
  ref: RefObject<HTMLElement | null>,
  depsKey?: string | number,
  revealSelector?: string,
): HorizontalScrollEdges {
  const [edges, setEdges] = useState<HorizontalScrollEdges>({
    canScrollStart: false,
    canScrollEnd: false,
  });

  useEffect(() => {
    const el = ref.current;
    if (!el) return;

    const measure = () => {
      const offset = Math.abs(el.scrollLeft);
      const max = el.scrollWidth - el.clientWidth;
      const canScrollStart = offset > 1;
      const canScrollEnd = max > 1 && offset < max - 1;
      setEdges((prev) =>
        prev.canScrollStart === canScrollStart && prev.canScrollEnd === canScrollEnd
          ? prev
          : { canScrollStart, canScrollEnd },
      );
    };

    // Re-reveal on selection and layout changes (rotation, translated labels), never on
    // scroll: a finger browsing neighbouring tabs must be free to move the selected one away.
    const onLayout = () => {
      const selected = revealSelector && el.querySelector<HTMLElement>(revealSelector);
      if (selected) scrollElementIntoContainer(selected, { inline: 'nearest', container: el });
      measure();
    };
    onLayout();
    const observer = new ResizeObserver(onLayout);
    observer.observe(el);
    for (const child of el.children) observer.observe(child);
    el.addEventListener('scroll', measure, { passive: true });
    return () => {
      observer.disconnect();
      el.removeEventListener('scroll', measure);
    };
  }, [ref, depsKey, revealSelector]);

  return edges;
}
