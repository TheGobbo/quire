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
});
