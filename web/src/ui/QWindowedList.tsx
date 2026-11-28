import React, { Fragment, useLayoutEffect, useRef, useState } from 'react';

export interface QWindowedListProps<T> {
  items: readonly T[];
  /** Height of every row in px. Rows must not grow: style them to this exact height. */
  rowHeight: number;
  /** Rows mounted above and below the visible ones, so keyboard focus can move on. */
  overscan?: number;
  /** Viewport height used until the list is measured. */
  initialHeight?: number;
  /** Row scrolled to the top on mount. */
  initialIndex?: number;
  itemKey: (item: T, index: number) => React.Key;
  renderItem: (item: T, index: number) => React.ReactNode;
  className?: string;
  testId?: string;
}

/**
 * A scroll box that mounts only the rows in view. Lists of a few thousand chapters stay
 * cheap to open, tick and close; short lists mount every row, as a plain list would.
 */
export function QWindowedList<T>({
  items,
  rowHeight,
  overscan = 8,
  initialHeight = 240,
  initialIndex = 0,
  itemKey,
  renderItem,
  className,
  testId,
}: QWindowedListProps<T>) {
  const ref = useRef<HTMLDivElement>(null);
  const [initialTop] = useState(() => Math.max(0, initialIndex) * rowHeight);
  const [scrollTop, setScrollTop] = useState(initialTop);
  const [height, setHeight] = useState(initialHeight);

  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    if (initialTop > 0) el.scrollTop = initialTop;
    // The observer reports the first size right after `observe`.
    const observer = new ResizeObserver(() => setHeight(el.clientHeight));
    observer.observe(el);
    return () => observer.disconnect();
  }, [initialTop]);

  const first = Math.max(0, Math.floor(scrollTop / rowHeight) - overscan);
  const last = Math.min(items.length, Math.ceil((scrollTop + height) / rowHeight) + overscan);
  const rows = items.slice(first, last);

  return (
    <div
      ref={ref}
      className={className}
      data-testid={testId}
      onScroll={(e) => setScrollTop(e.currentTarget.scrollTop)}
    >
      <div style={{ height: items.length * rowHeight, flexShrink: 0 }}>
        <div style={{ transform: `translateY(${first * rowHeight}px)` }}>
          {rows.map((item, i) => (
            <Fragment key={itemKey(item, first + i)}>{renderItem(item, first + i)}</Fragment>
          ))}
        </div>
      </div>
    </div>
  );
}
