import type { DuplexMode, PageDirection, SignaturePlan } from '@/client/types';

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

/** Single-page spread descriptor used on narrow mobile stages (1-up view). */
export function singlePageSpread(page: number, numPages: number, dir: PageDirection): Spread | null {
  if (numPages <= 0) return null;
  const p = Math.max(1, Math.min(numPages, Math.round(page)));
  const isRecto = p % 2 === 1;
  const onLeft = dir === 'rtl' ? isRecto : !isRecto;
  return onLeft
    ? { leftPage: p, rightPage: null, start: p, end: p }
    : { leftPage: null, rightPage: p, start: p, end: p };
}

export function nextSinglePage(page: number, numPages: number): number | null {
  if (numPages <= 0) return null;
  const p = Math.max(1, Math.min(numPages, Math.round(page)));
  return p < numPages ? p + 1 : null;
}

export function prevSinglePage(page: number, numPages: number): number | null {
  if (numPages <= 0) return null;
  const p = Math.max(1, Math.min(numPages, Math.round(page)));
  return p > 1 ? p - 1 : null;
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
 * Returns the 1-based physical sheet number and side (`'front' | 'back'`) containing 1-based
 * logical `pageNumber` under Folio (4 pp/sheet), Quarto (8 pp/sheet), Octavo (16 pp/sheet),
 * or Sextodecimo (32 pp/sheet), independent of duplex output filtering, or null if out of range.
 */
// mirrors crates/quire-core/src/impose/fold.rs (FoldCellTemplate::sig_page, FOLIO/QUARTO/OCTAVO/SEXTODECIMO tables)
export function sheetLocationForPage(
  plan: SignaturePlan,
  pageNumber: number,
): { sheetNum: number; side: 'front' | 'back' } | null {
  if (pageNumber < 1 || pageNumber > plan.logical_pages) return null;
  const pps = plan.pages_per_sheet ?? 4;
  const halfSheet = pps / 2;
  const contentOffset = (plan.front_flyleaf_pages ?? 0) + (plan.leading_blank_pages ?? 0);
  const physicalPage = contentOffset + pageNumber;
  if (physicalPage < 1 || physicalPage > plan.padded_pages) return null;

  let pageBase = 1;
  let sheetBase = 0;
  for (const sheets of plan.sheets_per_sig) {
    const sigPages = sheets * pps;
    if (physicalPage < pageBase + sigPages) {
      const rel = physicalPage - pageBase;
      for (let s = 0; s < sheets; s++) {
        const a = halfSheet * s;
        const b = sigPages - halfSheet - halfSheet * s;
        let offsetInSheet = -1;
        if (rel >= a && rel < a + halfSheet) {
          offsetInSheet = rel - a;
        } else if (rel >= b && rel < b + halfSheet) {
          offsetInSheet = halfSheet + (rel - b);
        }
        if (offsetInSheet >= 0) {
          const mod4 = offsetInSheet % 4;
          const isBack = mod4 === 1 || mod4 === 2;
          return { sheetNum: sheetBase + s + 1, side: isBack ? 'back' : 'front' };
        }
      }
      return { sheetNum: sheetBase + 1, side: 'front' };
    }
    pageBase += sigPages;
    sheetBase += sheets;
  }
  return null;
}

/**
 * Returns the 0-based imposed PDF side index containing 1-based logical `pageNumber`
 * under Folio (4 pp/sheet), Quarto (8 pp/sheet), Octavo (16 pp/sheet), or Sextodecimo (32 pp/sheet)
 * signature folding and the active `duplexMode`, or null if out of range / not emitted on the chosen side filter.
 */
export function sheetIndexForPage(
  plan: SignaturePlan,
  pageNumber: number,
  duplexMode: DuplexMode = 'duplex',
  reverseManualBacks = true,
): number | null {
  const loc = sheetLocationForPage(plan, pageNumber);
  if (!loc) return null;
  if (duplexMode === 'fronts_only' && loc.side === 'back') return null;
  if (duplexMode === 'backs_only' && loc.side === 'front') return null;
  return encodeOutputSide(loc.sheetNum, loc.side, plan.total_sheets, duplexMode, reverseManualBacks);
}

/**
 * Decodes a 0-based output PDF page index into its physical 1-based sheet number and side ('front' | 'back')
 * under the active `duplexMode` and `reverseManualBacks`.
 */
// mirrors crates/quire-core/src/impose/fold.rs (order_sides_for_output)
export function decodeOutputSide(
  pdfSideIdx: number,
  totalSheets: number,
  duplexMode: DuplexMode = 'duplex',
  reverseManualBacks = true,
): { sheetNum: number; side: 'front' | 'back' } {
  if (duplexMode === 'fronts_only') {
    return { sheetNum: pdfSideIdx + 1, side: 'front' };
  }
  if (duplexMode === 'backs_only') {
    const s = reverseManualBacks ? Math.max(0, totalSheets - 1 - pdfSideIdx) : pdfSideIdx;
    return { sheetNum: s + 1, side: 'back' };
  }
  if (duplexMode === 'manual_duplex') {
    if (pdfSideIdx < totalSheets) {
      return { sheetNum: pdfSideIdx + 1, side: 'front' };
    }
    const backIdx = pdfSideIdx - totalSheets;
    const s = reverseManualBacks ? Math.max(0, totalSheets - 1 - backIdx) : backIdx;
    return { sheetNum: s + 1, side: 'back' };
  }
  return {
    sheetNum: Math.floor(pdfSideIdx / 2) + 1,
    side: pdfSideIdx % 2 === 0 ? 'front' : 'back',
  };
}

/** Returns the 0-based output PDF index for `(sheetNum 1-based, side)` under `duplexMode`. */
// mirrors crates/quire-core/src/impose/fold.rs (order_sides_for_output)
export function encodeOutputSide(
  sheetNum: number,
  side: 'front' | 'back',
  totalSheets: number,
  duplexMode: DuplexMode = 'duplex',
  reverseManualBacks = true,
): number {
  const s = Math.max(0, Math.min(totalSheets - 1, sheetNum - 1));
  if (duplexMode === 'fronts_only') return s;
  if (duplexMode === 'backs_only') {
    return reverseManualBacks ? Math.max(0, totalSheets - 1 - s) : s;
  }
  if (duplexMode === 'manual_duplex') {
    if (side === 'front') return s;
    return totalSheets + (reverseManualBacks ? Math.max(0, totalSheets - 1 - s) : s);
  }
  return s * 2 + (side === 'back' ? 1 : 0);
}

/**
 * Resolves a 1-based page-range expression (e.g. `"10-20, 25"`) against `totalPages` into
 * the ordered list of selected source page numbers. Falls back to `1..totalPages` on empty or
 * invalid input.
 */
// mirrors crates/quire-core/src/impose/plan.rs (parse_page_range)
export function resolveSelectedPages(
  pageRange: string | null | undefined,
  totalPages: number,
): number[] {
  const all = () => Array.from({ length: totalPages }, (_, idx) => idx + 1);
  const trimmed = pageRange?.trim();
  if (!trimmed || totalPages <= 0) return all();
  const selected: number[] = [];
  for (const rawSeg of trimmed.split(',')) {
    const seg = rawSeg.trim();
    if (!seg) return all();
    if (seg.includes('-')) {
      const parts = seg.split('-');
      if (parts.length !== 2) return all();
      const startStr = parts[0].trim();
      const endStr = parts[1].trim();
      if (!/^\d+$/.test(startStr)) return all();
      const start = Number(startStr);
      const end = endStr === '' ? totalPages : /^\d+$/.test(endStr) ? Number(endStr) : NaN;
      if (!Number.isInteger(end) || start < 1 || end < start || end > totalPages) return all();
      for (let p = start; p <= end; p++) selected.push(p);
    } else {
      if (!/^\d+$/.test(seg)) return all();
      const n = Number(seg);
      if (n < 1 || n > totalPages) return all();
      selected.push(n);
    }
  }
  return selected.length > 0 ? selected : all();
}

/**
 * Wraps joined page runs in a page reference: `p. 5`, `pp. 2–4, 7`, or a locale's own form.
 * `plural` is true for anything other than one single page.
 */
export type PageRefFormatter = (runs: string, plural: boolean) => string;

const bareRuns: PageRefFormatter = (runs) => runs;

/**
 * Formats an ordered list of 1-based page numbers into compact runs (e.g. `"10–20, 25"`).
 * `pageRef` adds the page reference around them; UI callers pass `pageRefFormatter(t)`.
 */
export function formatPageRuns(pages: number[], pageRef: PageRefFormatter = bareRuns): string {
  if (pages.length === 0) return '';
  const runs: string[] = [];
  let start = pages[0];
  let prev = pages[0];
  for (let i = 1; i < pages.length; i++) {
    const p = pages[i];
    if (p === prev + 1) {
      prev = p;
    } else {
      runs.push(start === prev ? `${start}` : `${start}–${prev}`);
      start = p;
      prev = p;
    }
  }
  runs.push(start === prev ? `${start}` : `${start}–${prev}`);
  return pageRef(runs.join(', '), runs.length > 1 || runs[0].includes('–'));
}
