import { useCallback, useLayoutEffect, useRef } from 'react';
import type { CheckboxMeta } from './QToggles';

/** Supply IDs in display order, including rows outside the virtual window. A null marks a gap in the list. */
export function useRangeSelection<T extends string | number>(visible: readonly (T | null)[], scope?: unknown) {
  const anchor = useRef<T | null>(null);
  const resetAnchor = useCallback(() => { anchor.current = null; }, []);
  useLayoutEffect(resetAnchor, [resetAnchor, scope]);

  const range = useCallback((target: T, checked: boolean, meta?: CheckboxMeta) => {
    const start = meta?.shiftKey && anchor.current !== null ? visible.indexOf(anchor.current) : -1;
    const end = start >= 0 ? visible.indexOf(target) : -1;
    anchor.current = target;
    const span = end < 0 ? null : visible.slice(Math.min(start, end), Math.max(start, end) + 1);
    const ids = span?.every((id) => id !== null) ? span : [target];

    // Resolve the anchor once per gesture. React can replay the state updater.
    const update = (current: Iterable<T>) => {
      const next = new Set(current);
      for (const id of ids) {
        if (checked) next.add(id);
        else next.delete(id);
      }
      return next;
    };
    return { ids, update };
  }, [visible]);

  return { range, resetAnchor };
}
