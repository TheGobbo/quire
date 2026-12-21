import {
  Tree,
  TreeItem,
  TreeItemIndicator,
  TreeItemLabel,
  visibleTreeRows,
  type TreeItemData,
} from '@ui-sdk/react/tree';
import { ChevronRight } from './icons';
import React, { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { flushSync } from 'react-dom';
import { filenameEdges } from './filename';
import { QFilename } from './QFilename';
import { rowOffsets, windowRange } from './windowRange';
import styles from './navigation.module.css';

/** One node of a `QTree`: its value, the label type-ahead matches, and its children if a branch. */
export interface QTreeNode extends TreeItemData {
  children?: QTreeNode[];
}

export interface QTreeProps<N extends QTreeNode = QTreeNode> {
  /** The whole hierarchy, collapsed branches included, so keys, type-ahead and ARIA know every row. */
  items: N[];
  /** Renders one row, a `QTreeItem` for `node`. Only rows in or near the viewport render. */
  renderItem: (node: N) => React.ReactNode;
  value: string | null;
  onChange: (value: string | null) => void;
  /** Fires on every click/Enter, even when clicking the already-selected item. */
  onActivate?: (value: string) => void;
  expanded?: string[];
  onExpandedChange?: (expanded: string[]) => void;
  /**
   * Controlled reveal token. When non-null and not yet fulfilled, scrolls `value` into view once
   * the row is present and measured, then invokes `onRevealed(token)`. Omit to auto-reveal on any
   * change to a non-null `value`.
   */
  revealToken?: number | null;
  onRevealed?: (token: number) => void;
  ariaLabel: string;
  testId?: string;
}

/** Rows mounted above and below the viewport, so arrow keys and short scrolls find them ready. */
const OVERSCAN = 12;
/** One-line row height when the `--q-tree-row-h` token cannot be read (server render). */
const FALLBACK_ROW_PX = 28;
/** Edge margin when auto-revealing an off-screen selection (matches `scrollElementIntoContainer`). */
const REVEAL_EDGE_PAD_PX = 12;

const EMPTY: string[] = [];
const LabelEdges = React.createContext<ReturnType<typeof filenameEdges> | undefined>(undefined);

function scrollParentOf(el: HTMLElement): HTMLElement | null {
  for (let cur = el.parentElement; cur; cur = cur.parentElement) {
    const { overflowY } = getComputedStyle(cur);
    if (overflowY === 'auto' || overflowY === 'scroll') return cur;
  }
  return null;
}

/**
 * A tree that mounts only the rows near the viewport of the scroll box it sits in, so a book of
 * thousands of chapters costs the DOM a screenful of rows. The tree gets the whole hierarchy as
 * data, so keyboard movement, type-ahead and `aria-level` / `aria-setsize` / `aria-posinset`
 * cover rows that are not mounted. Rows are flat in the DOM and indent by `--tree-level`. The
 * selected row and the focused row stay mounted wherever they are, so the tab stop and focus
 * survive a scroll.
 */
export function QTree<N extends QTreeNode>({
  items,
  renderItem,
  value,
  onChange,
  onActivate,
  expanded,
  onExpandedChange,
  revealToken,
  onRevealed,
  ariaLabel,
  testId,
}: QTreeProps<N>) {
  const open = expanded ?? EMPTY;
  const rows = useMemo(() => visibleTreeRows(items, open), [items, open]);
  const labels = useMemo(() => filenameEdges(rows.map((row) => row.item.label)), [rows]);
  const bodyRef = useRef<HTMLDivElement>(null);
  const scrollerRef = useRef<HTMLElement | null>(null);

  // A row is one line tall (the row height token) unless its title wraps on a narrow pane. Only
  // rows measured at another height are kept, so scrolling through one-line rows re-lays nothing.
  const [rowPx, setRowPx] = useState(FALLBACK_ROW_PX);
  const rowPxRef = useRef(rowPx);
  const [heights, setHeights] = useState<ReadonlyMap<string, number>>(() => new Map());
  const [measureTick, setMeasureTick] = useState(0);
  const heightsVersionRef = useRef(0);
  // Tracks an in-flight auto-reveal until the mounted row's measured rect sits inside the
  // scrollport across two consecutive frames with stable ResizeObserver heights, or cancels
  // immediately on manual user input.
  const pendingRevealRef = useRef<{
    key: string;
    controlled: boolean;
    token: number | null;
    expectedScrollTop: number | null;
    rafId: number | null;
    stableFrames: number;
    lastHeightsVersion: number;
  } | null>(null);
  const rowElsRef = useRef<Set<HTMLDivElement>>(new Set());
  const slotByKeyRef = useRef<Map<string, HTMLDivElement>>(new Map());
  const rowObserverRef = useRef<ResizeObserver | null>(null);
  useEffect(() => {
    if (typeof ResizeObserver === 'undefined') return;
    const observer = new ResizeObserver((entries) => {
      let wakePendingReveal = false;
      const pending = pendingRevealRef.current;
      for (const entry of entries) {
        const el = entry.target as HTMLElement;
        const key = el.dataset.qTreeRow;
        const h = entry.borderBoxSize?.[0]?.blockSize ?? el.getBoundingClientRect().height;
        if (key !== undefined && h > 0 && pending && pending.key === key && pending.rafId === null) {
          wakePendingReveal = true;
        }
      }
      setHeights((prev) => {
        let next: Map<string, number> | null = null;
        for (const entry of entries) {
          const el = entry.target as HTMLElement;
          const key = el.dataset.qTreeRow;
          const h = entry.borderBoxSize?.[0]?.blockSize ?? el.getBoundingClientRect().height;
          if (key === undefined || h <= 0) continue;
          const plain = Math.abs(h - rowPxRef.current) < 0.5;
          if (plain ? !(next ?? prev).has(key) : (next ?? prev).get(key) === h) continue;
          next ??= new Map(prev);
          if (plain) next.delete(key);
          else next.set(key, h);
        }
        if (next) heightsVersionRef.current += 1;
        return next ?? prev;
      });
      if (wakePendingReveal) setMeasureTick((n) => n + 1);
    });
    rowObserverRef.current = observer;
    for (const el of rowElsRef.current) observer.observe(el);
    return () => {
      observer.disconnect();
      rowObserverRef.current = null;
    };
  }, []);
  const observeRow = useCallback((el: HTMLDivElement | null) => {
    if (!el) return;
    const key = el.dataset.qTreeRow;
    rowElsRef.current.add(el);
    if (key !== undefined) slotByKeyRef.current.set(key, el);
    rowObserverRef.current?.observe(el);
    return () => {
      rowElsRef.current.delete(el);
      if (key !== undefined && slotByKeyRef.current.get(key) === el) {
        slotByKeyRef.current.delete(key);
      }
      rowObserverRef.current?.unobserve(el);
    };
  }, []);

  // The stylesheet's gap sits between top-level rows only, as it did between nested groups.
  const [gap, setGap] = useState(0);
  const gapBefore = useCallback(
    (i: number) => (i > 0 && rows[i].level === 1 ? gap : 0),
    [rows, gap],
  );
  const offsets = useMemo(
    () =>
      rowOffsets(rows.length, (i) => (heights.get(rows[i].item.value) ?? rowPx) + gapBefore(i), rowPx),
    [rows, heights, rowPx, gapBefore],
  );

  const [range, setRange] = useState(() => windowRange(offsets, 0, FALLBACK_ROW_PX * OVERSCAN * 2, 0));
  const [layoutReady, setLayoutReady] = useState(false);
  const [hasViewport, setHasViewport] = useState(false);
  const offsetsRef = useRef(offsets);
  const scrollRafRef = useRef<number | null>(null);
  const updateRange = useCallback(() => {
    const body = bodyRef.current;
    const scroller = scrollerRef.current;
    if (!body) return;
    const top = scroller ? scroller.getBoundingClientRect().top - body.getBoundingClientRect().top : 0;
    const height = scroller ? scroller.clientHeight : window.innerHeight;
    const next = windowRange(offsetsRef.current, top, height, OVERSCAN);
    setRange((prev) => (prev.first === next.first && prev.last === next.last ? prev : next));
  }, []);

  useLayoutEffect(() => {
    const body = bodyRef.current;
    if (!body) return;
    const scroller = scrollParentOf(body);
    scrollerRef.current = scroller;
    const root = body.parentElement;
    // The row height token and the gap change with the layout (a phone has taller rows).
    const readLayout = () => {
      if (root) {
        const style = getComputedStyle(root);
        setGap(Number.parseFloat(style.rowGap) || 0);
        const px = Number.parseFloat(style.getPropertyValue('--q-tree-row-h')) || FALLBACK_ROW_PX;
        rowPxRef.current = px;
        setRowPx(px);
      }
      setHasViewport(Boolean(scroller && scroller.clientHeight > 0));
      setLayoutReady(true);
    };
    readLayout();
    const observer = new ResizeObserver(() => {
      readLayout();
      updateRange();
    });
    // Anything above the tree inside the scroll box that grows or shrinks (a folder closing, a
    // branch of another tree collapsing) resizes one of these ancestors and moves the tree, so
    // the rows in view are worked out again whatever moved it.
    for (let el: HTMLElement | null = body; el && el !== scroller; el = el.parentElement) {
      observer.observe(el);
    }
    if (scroller) observer.observe(scroller);
    const onScroll = () => {
      if (scrollRafRef.current !== null) return;
      scrollRafRef.current = window.requestAnimationFrame(() => {
        scrollRafRef.current = null;
        updateRange();
      });
    };
    const target = scroller ?? window;
    target.addEventListener('scroll', onScroll, { passive: true });
    return () => {
      if (scrollRafRef.current !== null) {
        window.cancelAnimationFrame(scrollRafRef.current);
        scrollRafRef.current = null;
      }
      observer.disconnect();
      target.removeEventListener('scroll', onScroll);
    };
  }, [updateRange]);

  // Offsets move when rows expand, collapse or get measured: the same scroll shows other rows.
  useLayoutEffect(() => {
    offsetsRef.current = offsets;
    updateRange();
  }, [offsets, updateRange]);

  const [focused, setFocused] = useState<string | null>(null);
  const indexOf = useMemo(() => {
    const map = new Map<string, number>();
    rows.forEach((row, i) => map.set(row.item.value, i));
    return map;
  }, [rows]);

  const first = Math.min(range.first, rows.length);
  const last = Math.min(range.last, rows.length);
  const mounted: number[] = [];
  for (const key of [value, focused]) {
    const i = key === null ? undefined : indexOf.get(key);
    if (i !== undefined && (i < first || i >= last) && !mounted.includes(i)) mounted.push(i);
  }
  for (let i = first; i < last; i += 1) mounted.push(i);
  // Document order is row order, so a screen reader and Tab meet the rows as they show.
  mounted.sort((a, b) => a - b);

  /** Scrolls row `index` into view (`block: 'nearest'`) and mounts the rows around it. */
  const revealRow = useCallback(
    (
      index: number,
      edgePad = 0,
      opts?: { requireMeasured?: boolean },
    ): { measured: boolean; delta: number; scrollTop: number } => {
      const body = bodyRef.current;
      const scroller = scrollerRef.current;
      if (!body || !scroller || scroller.clientHeight <= 0 || index < 0 || index >= rows.length) {
        return {
          measured: false,
          delta: 0,
          scrollTop: scroller?.scrollTop ?? 0,
        };
      }
      const key = rows[index].item.value;
      const slotEl = slotByKeyRef.current.get(key);
      const slotRect = slotEl?.getBoundingClientRect();
      const measured = Boolean(slotEl && slotRect && slotRect.height > 0);
      if (opts?.requireMeasured && !measured) {
        return {
          measured: false,
          delta: 0,
          scrollTop: scroller.scrollTop,
        };
      }
      const viewTop = scroller.getBoundingClientRect().top;
      const viewBottom = viewTop + scroller.clientHeight;
      let rowTop: number;
      let rowBottom: number;
      if (measured && slotRect) {
        rowTop = slotRect.top;
        rowBottom = slotRect.bottom;
      } else {
        // Keyboard navigation may target an unmounted row before `updateRange` mounts it.
        const bodyTop = body.getBoundingClientRect().top;
        rowTop = bodyTop + offsetsRef.current[index] + gapBefore(index);
        rowBottom = bodyTop + offsetsRef.current[index + 1];
      }
      const rowHeight = Math.max(0, rowBottom - rowTop);
      // Feasible edge padding ensures even near-viewport-height rows settle cleanly in finite frames.
      const pad =
        edgePad > 0
          ? Math.min(edgePad, Math.max(0, Math.floor((scroller.clientHeight - rowHeight) / 2)))
          : 0;
      let rawDelta = 0;
      if (rowTop < viewTop + pad) {
        rawDelta = rowTop - (viewTop + pad);
      } else if (rowBottom > viewBottom - pad) {
        rawDelta = rowBottom - (viewBottom - pad);
        if (rowTop - rawDelta < viewTop + pad) {
          rawDelta = rowTop - (viewTop + pad);
        }
      }
      const beforeScroll = scroller.scrollTop;
      const maxScroll = Math.max(0, scroller.scrollHeight - scroller.clientHeight);
      const clampedTarget = Math.max(0, Math.min(maxScroll, Math.round(beforeScroll + rawDelta)));
      const delta = clampedTarget - beforeScroll;
      if (Math.abs(delta) > 1) {
        scroller.scrollTop = clampedTarget;
      }
      updateRange();
      return { measured, delta, scrollTop: scroller.scrollTop };
    },
    [rows, gapBefore, updateRange],
  );

  const lastRevealedTokenRef = useRef<number | null>(null);
  const lastRevealedValueRef = useRef<string | null>(null);
  const onRevealedRef = useRef(onRevealed);
  useLayoutEffect(() => {
    onRevealedRef.current = onRevealed;
  }, [onRevealed]);

  const finalizePendingReveal = useCallback((notify: boolean) => {
    const pending = pendingRevealRef.current;
    if (!pending) return;
    if (pending.rafId !== null) {
      window.cancelAnimationFrame(pending.rafId);
      pending.rafId = null;
    }
    pendingRevealRef.current = null;
    if (pending.controlled) {
      lastRevealedTokenRef.current = pending.token;
      if (notify && pending.token !== null) onRevealedRef.current?.(pending.token);
    } else {
      lastRevealedValueRef.current = pending.key;
    }
  }, []);

  // Cancel any pending auto-reveal immediately on manual pointer, wheel, touch, scroll, or key input.
  useEffect(() => {
    const scroller = scrollerRef.current;
    if (!scroller) return;
    const cancel = () => {
      if (pendingRevealRef.current) finalizePendingReveal(true);
    };
    const onScroll = () => {
      const pending = pendingRevealRef.current;
      if (!pending || pending.expectedScrollTop === null) return;
      if (Math.abs(scroller.scrollTop - pending.expectedScrollTop) > 2) {
        finalizePendingReveal(true);
      }
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (
        event.key === 'ArrowUp' ||
        event.key === 'ArrowDown' ||
        event.key === 'PageUp' ||
        event.key === 'PageDown' ||
        event.key === 'Home' ||
        event.key === 'End' ||
        event.key === ' '
      ) {
        cancel();
      }
    };
    scroller.addEventListener('wheel', cancel, { passive: true });
    scroller.addEventListener('touchstart', cancel, { passive: true });
    scroller.addEventListener('pointerdown', cancel, { passive: true });
    scroller.addEventListener('scroll', onScroll, { passive: true });
    scroller.addEventListener('keydown', onKeyDown);
    return () => {
      scroller.removeEventListener('wheel', cancel);
      scroller.removeEventListener('touchstart', cancel);
      scroller.removeEventListener('pointerdown', cancel);
      scroller.removeEventListener('scroll', onScroll);
      scroller.removeEventListener('keydown', onKeyDown);
    };
  }, [layoutReady, finalizePendingReveal]);

  useEffect(
    () => () => {
      const pending = pendingRevealRef.current;
      if (pending?.rafId !== null && pending?.rafId !== undefined) {
        window.cancelAnimationFrame(pending.rafId);
      }
      pendingRevealRef.current = null;
    },
    [],
  );

  // Auto-reveal controlled selection once mounted, measured, and present in `rows`. Re-aligns
  // across ResizeObserver height updates and acknowledges only after two consecutive frames confirm
  // the mounted row's measured rect sits inside the visible scrollport with stable heights.
  useLayoutEffect(() => {
    const controlled = revealToken !== undefined;
    if (value === null) {
      if (pendingRevealRef.current?.rafId != null) {
        window.cancelAnimationFrame(pendingRevealRef.current.rafId);
      }
      pendingRevealRef.current = null;
      if (!controlled) lastRevealedValueRef.current = null;
      return;
    }
    if (!layoutReady || !hasViewport) {
      if (pendingRevealRef.current?.rafId != null) {
        window.cancelAnimationFrame(pendingRevealRef.current.rafId);
        pendingRevealRef.current.rafId = null;
      }
      return;
    }

    const alreadyDone = controlled
      ? revealToken === null || revealToken === lastRevealedTokenRef.current
      : value === lastRevealedValueRef.current;
    if (alreadyDone) return;

    const index = indexOf.get(value);
    const scroller = scrollerRef.current;
    if (index === undefined || !scroller || scroller.clientHeight <= 0) {
      if (pendingRevealRef.current?.rafId != null) {
        window.cancelAnimationFrame(pendingRevealRef.current.rafId);
        pendingRevealRef.current.rafId = null;
      }
      return;
    }

    let pending = pendingRevealRef.current;
    const sameTarget =
      pending !== null &&
      pending.key === value &&
      pending.controlled === controlled &&
      pending.token === (controlled ? revealToken : null);

    if (sameTarget && pending !== null) {
      // Preserve programmatic or manual scroll changes that happened before settlement.
      if (
        pending.expectedScrollTop !== null &&
        Math.abs(scroller.scrollTop - pending.expectedScrollTop) > 2
      ) {
        finalizePendingReveal(true);
        return;
      }
      if (pending.rafId !== null) {
        window.cancelAnimationFrame(pending.rafId);
        pending.rafId = null;
      }
    } else {
      if (pending?.rafId != null) {
        window.cancelAnimationFrame(pending.rafId);
      }
      pending = {
        key: value,
        controlled,
        token: controlled ? revealToken : null,
        expectedScrollTop: null,
        rafId: null,
        stableFrames: 0,
        lastHeightsVersion: heightsVersionRef.current,
      };
      pendingRevealRef.current = pending;
    }

    const res = revealRow(index, REVEAL_EDGE_PAD_PX, { requireMeasured: true });
    if (!res.measured) {
      // Wait passively for ResizeObserver / offsets without scheduling a rAF loop.
      return;
    }
    pending.expectedScrollTop = res.scrollTop;
    pending.stableFrames = 0;
    pending.lastHeightsVersion = heightsVersionRef.current;

    const confirm = () => {
      const cur = pendingRevealRef.current;
      if (cur !== pending) return;
      cur.rafId = null;
      const activeScroller = scrollerRef.current;
      if (!activeScroller || activeScroller.clientHeight <= 0) {
        // Wait passively for ResizeObserver / layout readiness instead of falsely acknowledging.
        return;
      }
      if (
        cur.expectedScrollTop !== null &&
        Math.abs(activeScroller.scrollTop - cur.expectedScrollTop) > 2
      ) {
        finalizePendingReveal(true);
        return;
      }
      const curIdx = indexOf.get(cur.key);
      if (curIdx === undefined) return;
      const check = revealRow(curIdx, REVEAL_EDGE_PAD_PX, { requireMeasured: true });
      if (!check.measured) {
        // Wait passively for the target row to mount and measure rather than busy-looping rAF.
        return;
      }
      cur.expectedScrollTop = check.scrollTop;
      const heightsStable = heightsVersionRef.current === cur.lastHeightsVersion;
      if (Math.abs(check.delta) <= 1 && heightsStable) {
        cur.stableFrames += 1;
        if (cur.stableFrames >= 2) {
          finalizePendingReveal(true);
          return;
        }
      } else {
        cur.stableFrames = 0;
        cur.lastHeightsVersion = heightsVersionRef.current;
      }
      cur.rafId = window.requestAnimationFrame(confirm);
    };
    pending.rafId = window.requestAnimationFrame(confirm);
  }, [value, revealToken, layoutReady, hasViewport, measureTick, indexOf, offsets, revealRow, finalizePendingReveal]);

  /**
   * ArrowRight on an open branch and ArrowLeft to a scrolled-off parent: mount the destination row
   * synchronously before `@ui-sdk` handles the key so focus lands directly on the DOM node rather
   * than passing through deferred recovery (which can drop focus on React StrictMode double-mount).
   */
  const onKeyDownCapture = (event: React.KeyboardEvent<HTMLElement>) => {
    if (event.altKey || event.ctrlKey || event.metaKey) return;
    const rtl = getComputedStyle(event.currentTarget).direction === 'rtl';
    const forward = rtl ? 'ArrowLeft' : 'ArrowRight';
    const backward = rtl ? 'ArrowRight' : 'ArrowLeft';
    if (event.key !== forward && event.key !== backward) return;
    const slot = (event.target as HTMLElement).closest<HTMLElement>('[data-q-tree-row]');
    const index = slot ? indexOf.get(slot.dataset.qTreeRow ?? '') : undefined;
    if (index === undefined) return;
    const row = rows[index];
    if (event.key === forward) {
      const child = index + 1;
      if (row.item.children === undefined || !open.includes(row.item.value) || child >= rows.length) {
        return;
      }
      if (child >= first && child < last) return;
      flushSync(() => {
        setFocused(rows[child].item.value);
        revealRow(child);
      });
      return;
    }
    const isExpandedBranch = row.item.children !== undefined && open.includes(row.item.value);
    if (isExpandedBranch || row.level <= 1) return;
    for (let parentIdx = index - 1; parentIdx >= 0; parentIdx -= 1) {
      if (rows[parentIdx].level === row.level - 1) {
        if (parentIdx < first || parentIdx >= last) {
          flushSync(() => {
            setFocused(rows[parentIdx].item.value);
            revealRow(parentIdx);
          });
        }
        break;
      }
    }
  };

  return (
    <Tree
      mode="single"
      items={items}
      value={value}
      onValueChange={(next) => onChange(typeof next === 'string' ? next : null)}
      onAction={onActivate ? (key) => onActivate(key) : undefined}
      expanded={open}
      onExpandedChange={onExpandedChange ? (next) => onExpandedChange(next) : undefined}
      // The keyboard moved focus (type-ahead included): scroll to that row and mount it synchronously.
      onHighlight={(highlighted: string, { index }: { index: number }) => {
        flushSync(() => {
          setFocused(highlighted);
          revealRow(index);
        });
      }}
      onKeyDownCapture={onKeyDownCapture}
      aria-label={ariaLabel}
      data-testid={testId}
      data-q-slot="tree"
      className={styles.treeRoot}
      onFocus={(e: React.FocusEvent<HTMLElement>) => {
        const row = (e.target as HTMLElement).closest<HTMLElement>('[data-q-tree-row]');
        if (row) setFocused(row.dataset.qTreeRow ?? null);
      }}
    >
      <LabelEdges value={labels}>
        <div ref={bodyRef} className={styles.treeBody} style={{ height: offsets[rows.length] }}>
          {mounted.map((i) => {
            const row = rows[i];
            return (
              <div
                key={row.item.value}
                ref={observeRow}
                className={styles.treeSlot}
                data-q-tree-row={row.item.value}
                style={{ transform: `translateY(${offsets[i] + gapBefore(i)}px)` }}
              >
                {renderItem(row.item as N)}
              </div>
            );
          })}
        </div>
      </LabelEdges>
    </Tree>
  );
}

export interface QTreeItemProps {
  value: string;
  label: string;
  /** A branch shows the expand indicator; its children are rows of their own. */
  branch?: boolean;
  leading?: React.ReactNode;
  trailing?: React.ReactNode;
  active?: boolean;
  testId?: string;
}

export function QTreeItem({
  value,
  label,
  branch = false,
  leading,
  trailing,
  active = false,
  testId,
}: QTreeItemProps) {
  const labels = React.useContext(LabelEdges);
  return (
    <TreeItem
      value={value}
      label={label}
      data-testid={testId}
      data-q-slot="tree-item"
      data-q-tip-from-label=""
      className={styles.treeItem}
    >
      <div className={`${styles.treeRow} ${active ? styles.treeRowActive : ''}`}>
        {branch ? (
          <TreeItemIndicator className={styles.treeIndicator}>
            <ChevronRight size={13} aria-hidden="true" />
          </TreeItemIndicator>
        ) : (
          <span className={styles.treeIndicator} aria-hidden="true" />
        )}
        {leading}
        <TreeItemLabel className={styles.treeLabel}>
          <QFilename name={label} fixed edges={labels} />
        </TreeItemLabel>
        {trailing}
      </div>
    </TreeItem>
  );
}
