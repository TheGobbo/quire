import React, {
  useCallback,
  useEffect,
  useImperativeHandle,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from 'react';
import { rowOffsets, windowRange } from './windowRange';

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
  /**
   * A row that stays mounted while scrolled out of view: a list with a roving tab stop passes that
   * row, so Tab can always reach the list and focus inside the row survives a scroll.
   */
  keepMounted?: number;
  itemKey: (item: T, index: number) => React.Key;
  renderItem: (item: T, index: number) => React.ReactNode;
  /** Called whenever the visible `[first, last]` item index range (exclusive of `last`) changes. */
  onVisibleRangeChange?: (range: { first: number; last: number }) => void;
  /** Imperative scroll handle (`scrollToIndex` and underlying scroll element). */
  listRef?: React.Ref<QWindowedListHandle>;
  role?: React.AriaRole;
  /** `aria-rowcount` for a grid, whose rows give their own `aria-rowindex`. */
  ariaRowCount?: number;
  ariaLabel?: string;
  onKeyDown?: React.KeyboardEventHandler<HTMLDivElement>;
  onPointerLeave?: React.PointerEventHandler<HTMLDivElement>;
  className?: string;
  testId?: string;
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
  keepMounted,
  itemKey,
  renderItem,
  onVisibleRangeChange,
  listRef,
  role,
  ariaRowCount,
  ariaLabel,
  onKeyDown,
  onPointerLeave,
  className,
  testId,
}: QWindowedListProps<T>) {
  const ref = useRef<HTMLDivElement>(null);

  const offsets = useMemo(
    () =>
      rowOffsets(items.length, (i) => (getRowHeight ? getRowHeight(items[i], i) : rowHeight), rowHeight),
    [items, getRowHeight, rowHeight],
  );

  const totalHeight = offsets[items.length];

  const offsetFor = (index: number): number => offsets[Math.max(0, Math.min(items.length, index))];

  const heightFor = (index: number): number => {
    if (index < 0 || index >= items.length) return rowHeight;
    return offsets[index + 1] - offsets[index];
  };

  const [initialTop] = useState(() => offsetFor(Math.max(0, initialIndex)));
  // Store a fractional row for uniform lists. A responsive pitch change must render
  // the same rows immediately, before a layout effect can restore the scroll box.
  const unit = !getRowHeight && Number.isFinite(rowHeight) && rowHeight > 0 ? rowHeight : 1;
  const unitRef = useRef(unit);
  const atEndRef = useRef(false);
  const [position, setPosition] = useState(initialTop / unit);
  const scrollTop = position * unit;
  const [height, setHeight] = useState(initialHeight);
  const scrollRafRef = useRef<number | null>(null);

  useEffect(
    () => () => {
      if (scrollRafRef.current !== null) {
        window.cancelAnimationFrame(scrollRafRef.current);
        scrollRafRef.current = null;
      }
    },
    [],
  );

  const readScroll = useCallback((el: HTMLElement) => {
    const top = el.scrollTop;
    atEndRef.current = top > 0 && top + el.clientHeight >= el.scrollHeight - 1;
    setPosition(top / unitRef.current);
  }, []);

  const handleScroll = useCallback(() => {
    if (scrollRafRef.current !== null) return;
    scrollRafRef.current = window.requestAnimationFrame(() => {
      scrollRafRef.current = null;
      const el = ref.current;
      if (el) readScroll(el);
    });
  }, [readScroll]);

  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    if (initialTop > 0) el.scrollTop = initialTop;
    const observer = new ResizeObserver(() => setHeight(el.clientHeight));
    observer.observe(el);
    return () => observer.disconnect();
  }, [initialTop]);

  useLayoutEffect(() => {
    const el = ref.current;
    if (!el || unitRef.current === unit) return;
    unitRef.current = unit;
    el.scrollTop = atEndRef.current ? el.scrollHeight : scrollTop;

    // When rows grow, the last visible control can fall below the new window.
    const focused = document.activeElement;
    if (focused && el.contains(focused)) {
      const view = el.getBoundingClientRect();
      const control = focused.getBoundingClientRect();
      if (control.top < view.top) el.scrollTop += control.top - view.top;
      else if (control.bottom > view.bottom) el.scrollTop += control.bottom - view.bottom;
    }
  }, [scrollTop, unit]);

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
        if (scrollRafRef.current !== null) {
          window.cancelAnimationFrame(scrollRafRef.current);
          scrollRafRef.current = null;
        }
        el.scrollTop = nextTop;
        readScroll(el);
      },
    }),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [items.length, offsets, rowHeight, height, readScroll],
  );

  const { visibleFirst, visibleLast, first, last } = windowRange(offsets, scrollTop, height, overscan);
  const translateY = offsetFor(first);
  const mounted: number[] = [];
  const pinned = keepMounted !== undefined && keepMounted >= 0 && keepMounted < items.length;
  if (pinned && keepMounted < first) mounted.push(keepMounted);
  for (let i = first; i < last; i += 1) mounted.push(i);
  if (pinned && keepMounted >= last) mounted.push(keepMounted);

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
      aria-rowcount={ariaRowCount}
      aria-label={ariaLabel}
      className={className}
      data-testid={testId}
      onKeyDown={onKeyDown}
      onPointerLeave={onPointerLeave}
      onScroll={handleScroll}
    >
      <div style={{ height: totalHeight, flexShrink: 0 }}>
        <div style={{ transform: `translateY(${translateY}px)` }}>
          {/* Every row keeps one wrapper whether in the window or kept outside it, so moving
              between the two never remounts the row and drops its focus. */}
          {mounted.map((i) => (
            <div
              key={itemKey(items[i], i)}
              style={
                i < first || i >= last
                  ? { position: 'absolute', insetInline: 0, top: offsetFor(i) - translateY }
                  : { display: 'contents' }
              }
            >
              {renderItem(items[i], i)}
            </div>
          ))}
        </div>
      </div>
    </div>
  );
}
