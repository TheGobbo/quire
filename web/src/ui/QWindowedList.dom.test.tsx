// @vitest-environment happy-dom
import { act, createRef } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, describe, expect, it } from 'vitest';
import { QWindowedList, type QWindowedListHandle } from './QWindowedList';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const ROWS = 400;
const ROW_PX = 20;

function renderList(tabStop: number) {
  const mount = document.createElement('div');
  document.body.appendChild(mount);
  const root = createRoot(mount);
  const listRef = createRef<QWindowedListHandle>();
  const items = Array.from({ length: ROWS }, (_, i) => i);
  const render = (stop: number) =>
    act(() => {
      root.render(
        <QWindowedList
          items={items}
          rowHeight={ROW_PX}
          initialHeight={200}
          keepMounted={stop}
          listRef={listRef}
          role="grid"
          itemKey={(i) => i}
          renderItem={(i) => (
            <div role="row" data-i={i} tabIndex={i === stop ? 0 : -1} style={{ height: ROW_PX }} />
          )}
        />,
      );
    });
  render(tabStop);
  const rows = () => [...mount.querySelectorAll<HTMLElement>('[role="row"]')];
  const scrollTo = (index: number) => act(() => listRef.current!.scrollToIndex(index, 'start'));
  return { mount, root, rows, render, scrollTo };
}

describe('QWindowedList kept row', () => {
  afterEach(() => {
    document.body.innerHTML = '';
  });

  it('keeps exactly one tab stop mounted, in row order, wherever the list scrolls', () => {
    let seed = 7;
    const next = (n: number) => {
      seed = (seed * 1103515245 + 12345) % 2147483648;
      return seed % n;
    };
    const list = renderList(0);
    for (let step = 0; step < 200; step += 1) {
      const stop = next(ROWS);
      list.render(stop);
      list.scrollTo(next(ROWS));
      const rows = list.rows();
      const stops = rows.filter((row) => row.tabIndex === 0);
      expect(stops.map((row) => Number(row.dataset.i))).toEqual([stop]);
      const order = rows.map((row) => Number(row.dataset.i));
      expect(order).toEqual([...order].sort((a, b) => a - b));
      expect(rows.length).toBeLessThan(ROWS);
    }
    act(() => list.root.unmount());
  });

  it('keeps the focused row the same element while it scrolls out of the window and back', () => {
    const list = renderList(3);
    const row = list.rows().find((el) => el.dataset.i === '3')!;
    row.focus();
    for (const index of [ROWS - 1, 150, 3, ROWS - 20, 0]) {
      list.scrollTo(index);
      expect(list.rows().some((el) => el.dataset.i === String(index))).toBe(true);
      expect(list.rows().find((el) => el.dataset.i === '3')).toBe(row);
      expect(document.activeElement).toBe(row);
    }
    act(() => list.root.unmount());
  });
});
