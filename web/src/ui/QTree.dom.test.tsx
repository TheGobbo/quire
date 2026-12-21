// @vitest-environment happy-dom
import { act, StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { QTree, QTreeItem, type QTreeNode } from './QTree';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

function domRect(left: number, top: number, width: number, height: number): DOMRect {
  return {
    x: left,
    y: top,
    left,
    top,
    width,
    height,
    right: left + width,
    bottom: top + height,
    toJSON: () => ({}),
  } as DOMRect;
}

function makeNestedNodes(childCount: number): QTreeNode[] {
  return [
    {
      value: 'part-1',
      label: 'Part One',
      children: Array.from({ length: childCount }, (_, i) => ({
        value: `ch-${i + 1}`,
        label: `Chapter ${i + 1}`,
      })),
    },
  ];
}

describe('QTree off-screen zero mounting and StrictMode keyboard focus', () => {
  afterEach(() => {
    document.body.innerHTML = '';
    vi.restoreAllMocks();
  });

  it('mounts zero rows when an open tree sits completely outside its scroll viewport with no active item', async () => {
    const scroller = document.createElement('div');
    scroller.style.overflowY = 'auto';
    Object.defineProperty(scroller, 'clientHeight', { configurable: true, value: 400 });
    scroller.getBoundingClientRect = () => domRect(0, 0, 260, 400);
    document.body.appendChild(scroller);

    const mount = document.createElement('div');
    scroller.appendChild(mount);
    const root = createRoot(mount);

    let treeTop = 1200; // Completely below the 400px viewport.
    vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (
      this: HTMLElement,
    ) {
      if (this === scroller) return domRect(0, 0, 260, 400);
      if (
        this.getAttribute('role') === 'tree' ||
        this.parentElement?.getAttribute('role') === 'tree'
      ) {
        return domRect(0, treeTop, 260, 2000);
      }
      return domRect(0, 0, 260, 28);
    });

    const items = makeNestedNodes(80);
    act(() => {
      root.render(
        <QTree
          items={items}
          value={null}
          expanded={['part-1']}
          onChange={() => {}}
          ariaLabel="Chapters"
          renderItem={(node) => (
            <QTreeItem
              value={node.value}
              label={node.label}
              branch={node.children !== undefined}
              testId={`row-${node.value}`}
            />
          )}
        />,
      );
    });

    expect(scroller.querySelectorAll('[role="treeitem"]').length).toBe(0);

    // Scrolling the tree back into the viewport mounts visible rows on the next frame.
    treeTop = 0;
    await act(async () => {
      scroller.dispatchEvent(new Event('scroll'));
      await new Promise<void>((resolve) => window.requestAnimationFrame(() => resolve()));
    });
    expect(scroller.querySelectorAll('[role="treeitem"]').length).toBeGreaterThan(0);

    act(() => root.unmount());
  });

  it('keeps ResizeObserver connected under React.StrictMode and preserves focus when ArrowLeft jumps to a scrolled-off parent', () => {
    let liveObservers = 0;
    let totalObserved = 0;
    class FakeResizeObserver {
      private connected = true;
      constructor(public cb: ResizeObserverCallback) {
        liveObservers += 1;
      }
      observe() {
        if (this.connected) totalObserved += 1;
      }
      unobserve() {}
      disconnect() {
        if (this.connected) {
          this.connected = false;
          liveObservers -= 1;
        }
      }
    }
    vi.stubGlobal('ResizeObserver', FakeResizeObserver);

    const scroller = document.createElement('div');
    scroller.style.overflowY = 'auto';
    Object.defineProperty(scroller, 'clientHeight', { configurable: true, value: 240 });
    document.body.appendChild(scroller);

    const mount = document.createElement('div');
    scroller.appendChild(mount);
    const root = createRoot(mount);

    // Scroll far down so parent row `part-1` (index 0) is above the viewport while `ch-45` is visible.
    const treeTop = -1200;
    vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (
      this: HTMLElement,
    ) {
      if (this === scroller) return domRect(0, 0, 260, 240);
      if (
        this.getAttribute('role') === 'tree' ||
        this.parentElement?.getAttribute('role') === 'tree'
      ) {
        return domRect(0, treeTop, 260, 2400);
      }
      return domRect(0, 0, 260, 28);
    });

    const items = makeNestedNodes(80);
    act(() => {
      root.render(
        <StrictMode>
          <QTree
            items={items}
            value="ch-45"
            expanded={['part-1']}
            onChange={() => {}}
            ariaLabel="Chapters"
            renderItem={(node) => (
              <QTreeItem
                value={node.value}
                label={node.label}
                branch={node.children !== undefined}
                testId={`row-${node.value}`}
              />
            )}
          />
        </StrictMode>,
      );
    });

    // StrictMode cleanup+remount leaves an active ResizeObserver observing mounted rows.
    expect(liveObservers).toBeGreaterThan(0);
    expect(totalObserved).toBeGreaterThan(0);

    // Parent row `part-1` is scrolled off and initially unmounted; `ch-45` is mounted.
    const childRow = scroller.querySelector<HTMLElement>('[data-testid="row-ch-45"]');
    expect(childRow).not.toBeNull();
    expect(scroller.querySelector('[data-testid="row-part-1"]')).toBeNull();

    // Focus child row and press ArrowLeft: parent must mount synchronously so focus lands cleanly.
    act(() => {
      childRow!.focus();
      childRow!.dispatchEvent(
        new KeyboardEvent('keydown', { key: 'ArrowLeft', bubbles: true, cancelable: true }),
      );
    });

    const parentRow = scroller.querySelector<HTMLElement>('[data-testid="row-part-1"]');
    expect(parentRow).not.toBeNull();
    expect(document.activeElement).not.toBe(document.body);

    act(() => root.unmount());
    vi.unstubAllGlobals();
  });

function translateYOf(el: HTMLElement): number {
  const match = /translateY\(([-\d.]+)px\)/.exec(el.style.transform);
  return match ? Number(match[1]) : 0;
}

  it('auto-reveals an externally selected off-screen row and preserves subsequent manual scroll', () => {
    const scroller = document.createElement('div');
    scroller.style.overflowY = 'auto';
    Object.defineProperty(scroller, 'clientHeight', { configurable: true, value: 240 });
    Object.defineProperty(scroller, 'scrollHeight', { configurable: true, value: 2400 });
    scroller.scrollTop = 0;
    document.body.appendChild(scroller);

    const mount = document.createElement('div');
    scroller.appendChild(mount);
    const root = createRoot(mount);

    vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (
      this: HTMLElement,
    ) {
      if (this === scroller) return domRect(0, 0, 260, 240);
      if (this.dataset.qTreeRow !== undefined) {
        return domRect(0, translateYOf(this) - scroller.scrollTop, 260, 28);
      }
      if (
        this.getAttribute('role') === 'tree' ||
        this.parentElement?.getAttribute('role') === 'tree'
      ) {
        return domRect(0, -scroller.scrollTop, 260, 2400);
      }
      return domRect(0, 0, 260, 28);
    });

    const items = makeNestedNodes(80);
    const renderTree = (value: string | null) => (
      <QTree
        items={items}
        value={value}
        expanded={['part-1']}
        onChange={() => {}}
        ariaLabel="Chapters"
        renderItem={(node) => (
          <QTreeItem
            value={node.value}
            label={node.label}
            branch={node.children !== undefined}
            testId={`row-${node.value}`}
          />
        )}
      />
    );

    act(() => root.render(renderTree('ch-1')));
    expect(scroller.scrollTop).toBe(0);

    // Selecting row ch-60 (index 60 -> 1680..1708px) scrolls it cleanly into the 240px viewport.
    act(() => root.render(renderTree('ch-60')));
    const rowTop = 60 * 28 - scroller.scrollTop;
    const rowBottom = 61 * 28 - scroller.scrollTop;
    expect(scroller.scrollTop).toBeGreaterThan(1000);
    expect(rowTop).toBeGreaterThanOrEqual(0);
    expect(rowBottom).toBeLessThanOrEqual(240);

    // Manual scroll back to top must stay put across unrelated re-renders while value is unchanged.
    scroller.scrollTop = 0;
    act(() => root.render(renderTree('ch-60')));
    expect(scroller.scrollTop).toBe(0);

    act(() => root.unmount());
  });

  it('waits for measured DOM bounds across delayed ResizeObserver growth, handles near-viewport rows in finite frames, waits passively while hidden, and cancels on wheel', async () => {
    const observers: Array<{ cb: ResizeObserverCallback; targets: Set<Element> }> = [];
    class MockResizeObserver {
      private entry: { cb: ResizeObserverCallback; targets: Set<Element> };
      constructor(cb: ResizeObserverCallback) {
        this.entry = { cb, targets: new Set() };
        observers.push(this.entry);
      }
      observe(el: Element) {
        this.entry.targets.add(el);
      }
      unobserve(el: Element) {
        this.entry.targets.delete(el);
      }
      disconnect() {
        this.entry.targets.clear();
      }
    }
    vi.stubGlobal('ResizeObserver', MockResizeObserver);

    let viewportHeight = 0;
    const scroller = document.createElement('div');
    scroller.style.overflowY = 'auto';
    Object.defineProperty(scroller, 'clientHeight', {
      configurable: true,
      get: () => viewportHeight,
    });
    Object.defineProperty(scroller, 'scrollHeight', { configurable: true, value: 4000 });
    scroller.scrollTop = 0;
    document.body.appendChild(scroller);

    const mount = document.createElement('div');
    scroller.appendChild(mount);
    const root = createRoot(mount);

    const wrappedHeights = new Map<string, number>();
    let zeroRowHeights = false;
    vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (
      this: HTMLElement,
    ) {
      if (this === scroller) return domRect(0, 0, 260, viewportHeight);
      if (
        this.getAttribute('role') === 'tree' ||
        this.parentElement?.getAttribute('role') === 'tree'
      ) {
        return domRect(0, -scroller.scrollTop, 260, 4000);
      }
      const key = this.dataset.qTreeRow;
      if (key !== undefined) {
        const h = zeroRowHeights ? 0 : (wrappedHeights.get(key) ?? 28);
        return domRect(0, translateYOf(this) - scroller.scrollTop, 260, h);
      }
      return domRect(0, 0, 260, 28);
    });

    const onRevealed = vi.fn();
    const items = makeNestedNodes(80);
    const renderTree = (value: string | null, revealToken: number | null) => (
      <QTree
        items={items}
        value={value}
        revealToken={revealToken}
        onRevealed={onRevealed}
        expanded={['part-1']}
        onChange={() => {}}
        ariaLabel="Chapters"
        renderItem={(node) => (
          <QTreeItem
            value={node.value}
            label={node.label}
            branch={node.children !== undefined}
            testId={`row-${node.value}`}
          />
        )}
      />
    );

    const rafCallbacks = new Map<number, FrameRequestCallback>();
    let nextRafId = 1;
    let totalRafsScheduled = 0;
    vi.spyOn(window, 'requestAnimationFrame').mockImplementation((cb) => {
      totalRafsScheduled += 1;
      const id = nextRafId++;
      rafCallbacks.set(id, cb);
      return id;
    });
    vi.spyOn(window, 'cancelAnimationFrame').mockImplementation((id) => {
      rafCallbacks.delete(id);
    });
    const flushFrame = () =>
      act(() => {
        const batch = [...rafCallbacks.entries()];
        rafCallbacks.clear();
        for (const [, cb] of batch) cb(performance.now());
      });

    // 1) Zero-height / hidden scroller waits passively with 0 scheduled rAFs until sized.
    act(() => root.render(renderTree('ch-60', 1)));
    expect(totalRafsScheduled).toBe(0);
    expect(scroller.scrollTop).toBe(0);
    expect(onRevealed).not.toHaveBeenCalled();

    // Unmeasured 0px row inside a sized viewport also waits passively with 0 scheduled rAFs.
    viewportHeight = 240;
    zeroRowHeights = true;
    const layoutObserver = observers.find((o) => o.targets.has(scroller))!;
    expect(layoutObserver).toBeDefined();
    act(() => {
      layoutObserver.cb([], {} as ResizeObserver);
    });
    expect(totalRafsScheduled).toBe(0);
    expect(onRevealed).not.toHaveBeenCalled();

    // Once the row measures at non-zero height, ResizeObserver wakes reveal cleanly.
    zeroRowHeights = false;
    const rowObserver = observers.find((o) =>
      [...o.targets].some((t) => (t as HTMLElement).dataset?.qTreeRow !== undefined),
    )!;
    const ch60Slot = scroller.querySelector<HTMLElement>('[data-q-tree-row="ch-60"]')!;
    act(() => {
      rowObserver.cb(
        [
          {
            target: ch60Slot,
            borderBoxSize: [{ blockSize: 28, inlineSize: 260 }],
          } as unknown as ResizeObserverEntry,
        ],
        {} as ResizeObserver,
      );
    });
    const initialScrollTop = scroller.scrollTop;
    expect(initialScrollTop).toBeGreaterThan(1000);
    expect(onRevealed).not.toHaveBeenCalled();

    // 2) Delayed ResizeObserver wrapped-row height growth arriving after frame 1 re-adjusts scrollTop
    // and withholds onRevealed until two consecutive stable frames pass.
    flushFrame();
    expect(onRevealed).not.toHaveBeenCalled();

    const resizedEntries: ResizeObserverEntry[] = [];
    for (const el of rowObserver.targets) {
      const key = (el as HTMLElement).dataset.qTreeRow;
      if (!key) continue;
      const num = Number(key.replace('ch-', ''));
      if (Number.isFinite(num) && num >= 48 && num <= 60) {
        wrappedHeights.set(key, 60);
        resizedEntries.push({
          target: el,
          borderBoxSize: [{ blockSize: 60, inlineSize: 260 }],
        } as unknown as ResizeObserverEntry);
      }
    }
    act(() => {
      rowObserver.cb(resizedEntries, {} as ResizeObserver);
    });

    expect(scroller.scrollTop).toBeGreaterThan(initialScrollTop + 200);
    expect(onRevealed).not.toHaveBeenCalled();
    const settledRect = ch60Slot.getBoundingClientRect();
    expect(settledRect.top).toBeGreaterThanOrEqual(0);
    expect(settledRect.bottom).toBeLessThanOrEqual(240);

    flushFrame();
    expect(onRevealed).not.toHaveBeenCalled();
    flushFrame();
    expect(onRevealed).toHaveBeenCalledExactlyOnceWith(1);
    expect(rafCallbacks.size).toBe(0);

    // 3) Near-viewport-height row (60px row in 64px viewport) settles in finite frames with zero
    // infinite rAF loop (feasible padding = floor((64 - 60) / 2) = 2px).
    onRevealed.mockClear();
    viewportHeight = 64;
    wrappedHeights.set('ch-40', 60);
    act(() => {
      layoutObserver.cb([], {} as ResizeObserver);
    });
    const rafBeforeTight = totalRafsScheduled;
    act(() => root.render(renderTree('ch-40', 2)));
    for (let step = 0; step < 5 && rafCallbacks.size > 0; step += 1) {
      flushFrame();
    }
    expect(onRevealed).toHaveBeenCalledExactlyOnceWith(2);
    expect(rafCallbacks.size).toBe(0);
    expect(totalRafsScheduled - rafBeforeTight).toBeLessThanOrEqual(4);
    const tightRect = scroller.querySelector<HTMLElement>('[data-q-tree-row="ch-40"]')!.getBoundingClientRect();
    expect(tightRect.top).toBeGreaterThanOrEqual(0);
    expect(tightRect.bottom).toBeLessThanOrEqual(64);

    // 4) Mid-settlement manual wheel input cancels immediately without snapping back.
    onRevealed.mockClear();
    viewportHeight = 240;
    act(() => {
      layoutObserver.cb([], {} as ResizeObserver);
    });
    act(() => root.render(renderTree('ch-10', 3)));
    flushFrame();
    expect(onRevealed).not.toHaveBeenCalled();
    scroller.scrollTop = 900;
    act(() => {
      scroller.dispatchEvent(new Event('wheel'));
    });
    expect(rafCallbacks.size).toBe(0);
    flushFrame();
    expect(scroller.scrollTop).toBe(900);
    expect(onRevealed).toHaveBeenCalledExactlyOnceWith(3);

    act(() => root.unmount());
    vi.unstubAllGlobals();
  });
});
