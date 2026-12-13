import { describe, expect, it } from 'vitest';
import { rowAt, rowOffsets, windowRange } from './windowRange';

/** A small deterministic generator, so a failure names the case that broke. */
function lcg(seed: number) {
  let s = seed >>> 0;
  return () => {
    s = (Math.imul(s, 1664525) + 1013904223) >>> 0;
    return s / 2 ** 32;
  };
}

describe('windowRange', () => {
  it('shows exactly the rows that intersect the viewport, for any heights and scroll', () => {
    const rand = lcg(7);
    for (let round = 0; round < 300; round += 1) {
      const count = 1 + Math.floor(rand() * 400);
      const heights = Array.from({ length: count }, () => 20 + Math.floor(rand() * 3) * 14);
      const offsets = rowOffsets(count, (i) => heights[i], 28);
      const total = offsets[count];
      const top = Math.floor(rand() * total);
      const height = 1 + Math.floor(rand() * 900);
      const r = windowRange(offsets, top, height, 0);
      for (let i = 0; i < count; i += 1) {
        const intersects = offsets[i] < top + height && offsets[i + 1] > top;
        const shown = i >= r.visibleFirst && i < r.visibleLast;
        expect(shown, `round ${round}, row ${i}`).toBe(intersects);
      }
    }
  });

  it('mounts a number of rows that depends on the viewport, not on the size of the book', () => {
    const view = 700;
    const overscan = 12;
    const bound = Math.ceil(view / 28) + 1 + 2 * overscan;
    for (const count of [30, 3000, 6000, 60000]) {
      const offsets = rowOffsets(count, () => 28, 28);
      for (const top of [0, offsets[count] / 2, offsets[count] - view]) {
        const r = windowRange(offsets, top, view, overscan);
        expect(r.last - r.first, `${count} rows at ${top}`).toBeLessThanOrEqual(bound);
        expect(r.first).toBeGreaterThanOrEqual(0);
        expect(r.last).toBeLessThanOrEqual(count);
      }
    }
  });

  it('keeps overscan rows inside the list at both ends', () => {
    const offsets = rowOffsets(10, () => 28, 28);
    expect(windowRange(offsets, 0, 100, 4)).toEqual({ visibleFirst: 0, visibleLast: 4, first: 0, last: 8 });
    expect(windowRange(offsets, 280 - 100, 100, 4)).toEqual({
      visibleFirst: 6,
      visibleLast: 10,
      first: 2,
      last: 10,
    });
  });

  it('shows no rows when the viewport is above or below the list, and only overscan mounts', () => {
    const offsets = rowOffsets(50, () => 28, 28);
    expect(windowRange(offsets, -500, 300, 3)).toEqual({ visibleFirst: 0, visibleLast: 0, first: 0, last: 3 });
    expect(windowRange(offsets, 5000, 300, 3)).toEqual({ visibleFirst: 50, visibleLast: 50, first: 47, last: 50 });
    expect(windowRange(rowOffsets(0, () => 28, 28), 0, 300, 3)).toEqual({
      visibleFirst: 0,
      visibleLast: 0,
      first: 0,
      last: 0,
    });
  });
});

describe('rowOffsets and rowAt', () => {
  it('replaces a missing or invalid height with the fallback', () => {
    expect(rowOffsets(3, (i) => [10, Number.NaN, -4][i], 28)).toEqual([0, 10, 38, 66]);
  });

  it('finds the row that contains an offset', () => {
    const offsets = rowOffsets(4, (i) => [10, 20, 30, 40][i], 28);
    expect([0, 9, 10, 29.5, 30, 59, 60, 99, 500].map((y) => rowAt(offsets, y))).toEqual([
      0, 0, 1, 1, 2, 2, 3, 3, 3,
    ]);
  });
});
