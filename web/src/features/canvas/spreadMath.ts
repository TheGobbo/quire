import type { PageDirection } from '@/client/types';

/**
 * Facing-page geometry for a bound book.
 *
 * Page 1 is a recto and sits alone: on the right in a left-bound (LTR) book, on the left in a
 * right-bound (RTL) book. After that pages pair as [2, 3], [4, 5], … with the even page on the
 * binding's "first" side. Every spread is identified by its lowest page number (1, 2, 4, 6, …).
 */
export interface Spread {
  leftPage: number | null;
  rightPage: number | null;
  /** Lowest page number shown; the canonical key for this spread. */
  start: number;
  /** Highest page number shown. */
  end: number;
}

export function spreadStart(page: number, numPages: number): number {
  const p = Math.max(1, Math.min(Math.max(1, numPages), Math.round(page)));
  if (p === 1) return 1;
  return p % 2 === 0 ? p : p - 1;
}

export function spreadFor(page: number, numPages: number, dir: PageDirection): Spread | null {
  if (numPages <= 0) return null;
  const start = spreadStart(page, numPages);
  if (start === 1) {
    return dir === 'rtl'
      ? { leftPage: 1, rightPage: null, start: 1, end: 1 }
      : { leftPage: null, rightPage: 1, start: 1, end: 1 };
  }
  const second = start + 1 <= numPages ? start + 1 : null;
  const end = second ?? start;
  return dir === 'rtl'
    ? { leftPage: second, rightPage: start, start, end }
    : { leftPage: start, rightPage: second, start, end };
}

export function nextSpreadStart(page: number, numPages: number): number | null {
  const start = spreadStart(page, numPages);
  const next = start === 1 ? 2 : start + 2;
  return next <= numPages ? next : null;
}

export function prevSpreadStart(page: number, numPages: number): number | null {
  const start = spreadStart(page, numPages);
  if (start <= 1) return null;
  return start <= 2 ? 1 : start - 2;
}

export function spreadCount(numPages: number): number {
  if (numPages <= 0) return 0;
  return 1 + Math.ceil((numPages - 1) / 2);
}

/** 1-based ordinal of the spread containing `page`. */
export function spreadIndex(page: number, numPages: number): number {
  const start = spreadStart(page, numPages);
  return start === 1 ? 1 : start / 2 + 1;
}
