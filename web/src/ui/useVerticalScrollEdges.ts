import { type RefObject, useEffect, useState } from 'react';

export interface VerticalScrollEdges {
  canScrollTop: boolean;
  canScrollBottom: boolean;
}

const EDGE_THRESHOLD_PX = 4;

/**
 * Tracks whether a vertically scrollable container has hidden content above or below its
 * viewport, including when conditional sections mount or resize dynamically inside it.
 */
export function useVerticalScrollEdges(
  target: RefObject<HTMLElement | null> | HTMLElement | null,
  depsKey?: string | number | boolean,
): VerticalScrollEdges {
  const [edges, setEdges] = useState<VerticalScrollEdges>({
    canScrollTop: false,
    canScrollBottom: false,
  });

  useEffect(() => {
    const el = target && 'current' in target ? target.current : target;
    if (!el) return;

    let frame = 0;
    const measure = () => {
      const remaining = el.scrollHeight - el.clientHeight - el.scrollTop;
      const canScrollTop = el.scrollTop > EDGE_THRESHOLD_PX;
      const canScrollBottom = remaining > EDGE_THRESHOLD_PX;
      setEdges((prev) =>
        prev.canScrollTop === canScrollTop && prev.canScrollBottom === canScrollBottom
          ? prev
          : { canScrollTop, canScrollBottom },
      );
    };

    const scheduleMeasure = () => {
      if (frame !== 0) return;
      frame = window.requestAnimationFrame(() => {
        frame = 0;
        measure();
      });
    };

    measure();
    const resizeObserver = new ResizeObserver(measure);
    resizeObserver.observe(el);
    for (const child of el.children) resizeObserver.observe(child);

    const mutationObserver = new MutationObserver(() => {
      for (const child of el.children) resizeObserver.observe(child);
      scheduleMeasure();
    });
    mutationObserver.observe(el, { childList: true, subtree: true });

    el.addEventListener('scroll', measure, { passive: true });
    return () => {
      if (frame !== 0) window.cancelAnimationFrame(frame);
      resizeObserver.disconnect();
      mutationObserver.disconnect();
      el.removeEventListener('scroll', measure);
    };
  }, [target, depsKey]);

  return edges;
}
