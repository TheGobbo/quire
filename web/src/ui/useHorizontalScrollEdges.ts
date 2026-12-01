import { type RefObject, useEffect, useState } from 'react';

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

    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(el);
    for (const child of el.children) observer.observe(child);
    el.addEventListener('scroll', measure, { passive: true });
    return () => {
      observer.disconnect();
      el.removeEventListener('scroll', measure);
    };
  }, [ref, depsKey]);

  return edges;
}
