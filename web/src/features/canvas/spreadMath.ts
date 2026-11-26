import type { PageDirection, SignaturePlan } from '@/client/types';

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

/**
 * Returns the 0-based imposed PDF side index (0 = Sheet 1 Front, 1 = Sheet 1 Back, …)
 * containing 1-based logical `pageNumber` under folio signature folding, or null if out of range.
 */
export function sheetIndexForPage(plan: SignaturePlan, pageNumber: number): number | null {
  if (pageNumber < 1 || pageNumber > plan.logical_pages) return null;
  const contentOffset = (plan.front_flyleaf_pages ?? 0) + (plan.leading_blank_pages ?? 0);
  const physicalPage = contentOffset + pageNumber;
  if (physicalPage < 1 || physicalPage > plan.padded_pages) return null;
  let pageBase = 1;
  let sheetBase = 0;
  for (const sheets of plan.sheets_per_sig) {
    const sigPages = sheets * 4;
    if (physicalPage < pageBase + sigPages) {
      const rel = physicalPage - pageBase; // 0 .. sigPages - 1
      for (let k = 0; k < sheets; k++) {
        const frontLeft = sigPages - 1 - 2 * k;
        const frontRight = 2 * k;
        if (rel === frontLeft || rel === frontRight) {
          return (sheetBase + k) * 2;
        }
        const backLeft = 2 * k + 1;
        const backRight = sigPages - 2 - 2 * k;
        if (rel === backLeft || rel === backRight) {
          return (sheetBase + k) * 2 + 1;
        }
      }
      return sheetBase * 2;
    }
    pageBase += sigPages;
    sheetBase += sheets;
  }
  return null;
}
