/**
 * Row math for windowed lists: where each row starts, and which rows a viewport shows. Shared by
 * `QWindowedList` (a list that owns its scroll box) and `QTree` (a tree that windows against the
 * scroll box it sits in), so both mount the same rows for the same scroll position.
 */

/** Start offsets of `count` rows, plus the total height at index `count`. */
export function rowOffsets(count: number, heightAt: (index: number) => number, fallback: number): number[] {
  const out = new Array<number>(count + 1);
  out[0] = 0;
  for (let i = 0; i < count; i += 1) {
    const h = heightAt(i);
    out[i + 1] = out[i] + (Number.isFinite(h) && h > 0 ? h : fallback);
  }
  return out;
}

/** The row that contains `target` (the last row whose start is at or before it). */
export function rowAt(offsets: readonly number[], target: number): number {
  let lo = 0;
  let hi = offsets.length - 2;
  if (hi < 0) return 0;
  while (lo < hi) {
    const mid = (lo + hi + 1) >>> 1;
    if (offsets[mid] <= target) {
      lo = mid;
    } else {
      hi = mid - 1;
    }
  }
  return lo;
}

export interface WindowRange {
  /** First row in view. */
  visibleFirst: number;
  /** One past the last row in view. */
  visibleLast: number;
  /** First mounted row, overscan included. */
  first: number;
  /** One past the last mounted row, overscan included. */
  last: number;
}

/**
 * The rows a viewport `[top, top + height)` shows, measured in the list's own coordinates, with
 * `overscan` rows mounted on each side so keyboard focus can move on before the next scroll.
 */
export function windowRange(
  offsets: readonly number[],
  top: number,
  height: number,
  overscan: number,
): WindowRange {
  const count = offsets.length - 1;
  if (count <= 0) return { visibleFirst: 0, visibleLast: 0, first: 0, last: 0 };
  const bottom = top + Math.max(0, height);
  let visibleFirst: number;
  let visibleLast: number;
  if (bottom <= 0) {
    visibleFirst = 0;
    visibleLast = 0;
  } else if (top >= offsets[count]) {
    visibleFirst = count;
    visibleLast = count;
  } else {
    visibleFirst = rowAt(offsets, Math.max(0, top));
    // The last row that starts before the bottom edge.
    visibleLast = Math.min(count, rowAt(offsets, bottom - 0.5) + 1);
  }
  return {
    visibleFirst,
    visibleLast,
    first: Math.max(0, visibleFirst - overscan),
    last: Math.min(count, visibleLast + overscan),
  };
}
