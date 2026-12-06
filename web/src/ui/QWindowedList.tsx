import React, { Fragment, useEffect, useImperativeHandle, useLayoutEffect, useMemo, useRef, useState } from 'react';

export interface QWindowedListHandle {
  scrollToIndex: (index: number, align?: 'start' | 'center' | 'nearest') => void;
  readonly element: HTMLDivElement | null;
}

export interface QWindowedListProps<T> {
  items: readonly T[];
  /** Default/uniform height of a row in px (or fallback when `getRowHeight` is omitted). */
  rowHeight: number;
  /** Optional per-item height callback in px for variable-height windowed lists (`DA-10`). */
  getRowHeight?: (item: T, index: number) => number;
  /** Rows mounted above and below the visible ones, so keyboard focus can move on. */
  overscan?: number;
  /** Viewport height used until the list is measured. */
  initialHeight?: number;
  /** Row scrolled to the top on mount. */
  initialIndex?: number;
  itemKey: (item: T, index: number) => React.Key;
  renderItem: (item: T, index: number) => React.ReactNode;
  /** Called whenever the visible `[first, last]` item index range (exclusive of `last`) changes. */
  onVisibleRangeChange?: (range: { first: number; last: number }) => void;
  /** Imperative scroll handle (`scrollToIndex` and underlying scroll element). */
  listRef?: React.Ref<QWindowedListHandle>;
  role?: React.AriaRole;
  ariaLabel?: string;
  onKeyDown?: React.KeyboardEventHandler<HTMLDivElement>;
  onPointerLeave?: React.PointerEventHandler<HTMLDivElement>;
  className?: string;
  testId?: string;
}

function lowerBound(offsets: readonly number[], target: number): number {
  let lo = 0;
  let hi = offsets.length - 1;
  while (lo < hi) {
    const mid = (lo + hi) >>> 1;
    if (offsets[mid + 1] <= target) {
      lo = mid + 1;
    } else {
      hi = mid;
    }
  }
  return lo;
}

/**
 * A scroll box that mounts only the rows in view, supporting both uniform-height and
 * variable-height rows (`getRowHeight`), visible-range reporting, and imperative `scrollToIndex`.
 */
export function QWindowedList<T>({
  items,
  rowHeight,
  getRowHeight,
  overscan = 8,
  initialHeight = 240,
  initialIndex = 0,
  itemKey,
  renderItem,
  onVisibleRangeChange,
  listRef,
  role,
  ariaLabel,
  onKeyDown,
  onPointerLeave,
  className,
  testId,
}: QWindowedListProps<T>) {
  const ref = useRef<HTMLDivElement>(null);

  const offsets = useMemo(() => {
    if (!getRowHeight) return null;
    const out = new Array<number>(items.length + 1);
    out[0] = 0;
    for (let i = 0; i < items.length; i += 1) {
      const h = getRowHeight(items[i], i);
      out[i + 1] = out[i] + (Number.isFinite(h) && h > 0 ? h : rowHeight);
    }
    return out;
  }, [items, getRowHeight, rowHeight]);

  const totalHeight = offsets ? offsets[items.length] : items.length * rowHeight;

  const offsetFor = (index: number): number => {
    const clamped = Math.max(0, Math.min(items.length, index));
    return offsets ? offsets[clamped] : clamped * rowHeight;
  };

  const heightFor = (index: number): number => {
    if (index < 0 || index >= items.length) return rowHeight;
    return offsets ? offsets[index + 1] - offsets[index] : rowHeight;
  };

  const [initialTop] = useState(() => offsetFor(Math.max(0, initialIndex)));
  const [scrollTop, setScrollTop] = useState(initialTop);
  const [height, setHeight] = useState(initialHeight);

  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    if (initialTop > 0) el.scrollTop = initialTop;
    const observer = new ResizeObserver(() => setHeight(el.clientHeight));
    observer.observe(el);
    return () => observer.disconnect();
  }, [initialTop]);

  useImperativeHandle(
    listRef,
    () => ({
      get element() {
        return ref.current;
      },
      scrollToIndex(index: number, align: 'start' | 'center' | 'nearest' = 'nearest') {
        const el = ref.current;
        if (!el || items.length === 0) return;
        const clamped = Math.max(0, Math.min(items.length - 1, index));
        const itemTop = offsetFor(clamped);
        const itemH = heightFor(clamped);
        const viewH = el.clientHeight || height;
        let nextTop = el.scrollTop;
        if (align === 'start') {
          nextTop = itemTop;
        } else if (align === 'center') {
          nextTop = Math.max(0, itemTop - (viewH - itemH) / 2);
        } else {
          if (itemTop < el.scrollTop) {
            nextTop = itemTop;
          } else if (itemTop + itemH > el.scrollTop + viewH) {
            nextTop = itemTop + itemH - viewH;
          }
        }
        el.scrollTop = nextTop;
        setScrollTop(el.scrollTop);
      },
    }),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [items.length, offsets, rowHeight, height],
  );

  let visibleFirst = 0;
  let visibleLast = 0;
  if (items.length > 0) {
    if (offsets) {
      visibleFirst = lowerBound(offsets, scrollTop);
      visibleLast = Math.min(items.length, lowerBound(offsets, scrollTop + height) + 1);
    } else {
      visibleFirst = Math.max(0, Math.floor(scrollTop / rowHeight));
      visibleLast = Math.min(items.length, Math.ceil((scrollTop + height) / rowHeight));
    }
  }

  const first = Math.max(0, visibleFirst - overscan);
  const last = Math.min(items.length, visibleLast + overscan);
  const rows = items.slice(first, last);
  const translateY = offsetFor(first);

  const rangeCbRef = useRef(onVisibleRangeChange);
  useEffect(() => {
    rangeCbRef.current = onVisibleRangeChange;
  });
  useEffect(() => {
    rangeCbRef.current?.({ first: visibleFirst, last: visibleLast });
  }, [visibleFirst, visibleLast]);

  return (
    <div
      ref={ref}
      role={role}
      aria-label={ariaLabel}
      className={className}
      data-testid={testId}
      onKeyDown={onKeyDown}
      onPointerLeave={onPointerLeave}
      onScroll={(e) => setScrollTop(e.currentTarget.scrollTop)}
    >
      <div style={{ height: totalHeight, flexShrink: 0 }}>
        <div style={{ transform: `translateY(${translateY}px)` }}>
          {rows.map((item, i) => (
            <Fragment key={itemKey(item, first + i)}>{renderItem(item, first + i)}</Fragment>
          ))}
        </div>
      </div>
    </div>
  );
}
