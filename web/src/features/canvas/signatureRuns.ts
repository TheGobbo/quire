import type { DuplexMode, SignaturePlan } from '@/client/types';
import {
  formatPageRuns,
  sheetIndexForPage,
  sheetSlotInSignature,
  type PageRefFormatter,
} from './spreadMath';

export interface SignatureRange {
  /** 1-based signature index. */
  sig: number;
  sheets: number;
  /** 0-based index of the first physical sheet in this signature. */
  firstSheet: number;
  /** 0-based physical slot offset of this signature within the padded book. */
  pageOffset: number;
  pageCount: number;
  /** Inclusive 0-based start index into `plan`'s logical content pages. */
  firstLogical: number;
  /** Exclusive 0-based end index into `plan`'s logical content pages. */
  endLogical: number;
}

export interface SignatureRun {
  /** 1-based signature index. */
  sig: number;
  sheets: number;
  /** 0-based index of the first physical sheet in this signature. */
  firstSheet: number;
  /** 0-based physical slot offset of this signature within the padded book. */
  pageOffset: number;
  pageCount: number;
  /** First 1-based source page printed in this signature, or null for a blank gathering. */
  startPage: number | null;
  rangeLabel: string;
}

/** 1-based signature that holds 1-based `sheetNum`, or 0 when the sheet is outside the plan. */
export function signatureOfSheet(plan: SignaturePlan | null | undefined, sheetNum: number): number {
  if (!plan) return 0;
  let last = 0;
  for (let i = 0; i < plan.sheets_per_sig.length; i++) {
    last += plan.sheets_per_sig[i];
    if (sheetNum <= last) return sheetNum > 0 ? i + 1 : 0;
  }
  return 0;
}

function sourcePage(plan: SignaturePlan, logical: number): number {
  return (plan.source_page_indices?.[logical] ?? logical) + 1;
}

/** A physical slot in reading order, with 1-based numbers for source pages. */
export function signatureSlot(
  plan: SignaturePlan,
  offset: number,
): 'front_flyleaf' | 'back_flyleaf' | 'blank' | number {
  if (offset < plan.front_flyleaf_pages) return 'front_flyleaf';
  if (offset >= plan.padded_pages - plan.back_flyleaf_pages) return 'back_flyleaf';
  const logical = offset - plan.front_flyleaf_pages - plan.leading_blank_pages;
  return logical < 0 || logical >= plan.logical_pages ? 'blank' : sourcePage(plan, logical);
}

function buildSignatureRange(plan: SignaturePlan, index: number, firstSheet: number): SignatureRange {
  const contentStart = plan.front_flyleaf_pages + plan.leading_blank_pages;
  const sheets = plan.sheets_per_sig[index];
  const pageOffset = firstSheet * plan.pages_per_sheet;
  const pageCount = sheets * plan.pages_per_sheet;
  return {
    sig: index + 1,
    sheets,
    firstSheet,
    pageOffset,
    pageCount,
    firstLogical: Math.max(0, pageOffset - contentStart),
    endLogical: Math.min(plan.logical_pages, pageOffset + pageCount - contentStart),
  };
}

/** Returns the logical/physical bounds for 1-based signature `sig`, or `null` when out of range. */
export function signatureRange(plan: SignaturePlan, sig: number): SignatureRange | null {
  if (sig < 1 || sig > plan.sheets_per_sig.length) return null;
  let firstSheet = 0;
  for (let i = 0; i < sig - 1; i += 1) {
    firstSheet += plan.sheets_per_sig[i];
  }
  return buildSignatureRange(plan, sig - 1, firstSheet);
}

function forEachSignatureRange(plan: SignaturePlan, visit: (entry: SignatureRange) => void) {
  let sheetCursor = 0;
  for (let index = 0; index < plan.sheets_per_sig.length; index++) {
    const entry = buildSignatureRange(plan, index, sheetCursor);
    visit(entry);
    sheetCursor += entry.sheets;
  }
}

/**
 * Resolves the 1-based logical page slot for 1-based `targetPage` under `(duplexMode,
 * reverseManualBacks)`: prefers the first occurrence emitted by the active pass (so repeated
 * pages in a custom range land on the printed occurrence) and falls back to the first physical
 * occurrence when every occurrence sits on an omitted side.
 */
export function resolveLogicalPageForSource(
  plan: SignaturePlan,
  targetPage: number,
  duplexMode: DuplexMode = 'duplex',
  reverseManualBacks = true,
): number | null {
  if (!plan.logical_pages) return null;
  const selected = plan.source_page_indices;
  if (!selected) {
    return targetPage >= 1 && targetPage <= plan.logical_pages ? targetPage : null;
  }
  const source = targetPage - 1;
  let firstPhysical = -1;
  const limit = Math.min(plan.logical_pages, selected.length);
  for (let i = 0; i < limit; i += 1) {
    if (selected[i] !== source) continue;
    if (firstPhysical < 0) firstPhysical = i;
    if (sheetIndexForPage(plan, i + 1, duplexMode, reverseManualBacks) !== null) {
      return i + 1;
    }
  }
  return firstPhysical >= 0 ? firstPhysical + 1 : null;
}

/**
 * Maps each 1-based printed source page in `plan` to the 1-based signature that navigation lands
 * on under `(duplexMode, reverseManualBacks)` in a single linear `O(logical_pages)` pass: prefers
 * an emitted occurrence in the active pass and falls back to the first physical signature carrying
 * the page.
 */
export function signatureBySourcePage(
  plan: SignaturePlan,
  duplexMode: DuplexMode = 'duplex',
  _reverseManualBacks = true,
): Map<number, number> {
  const map = new Map<number, number>();
  if (!plan.logical_pages) return map;
  const pps = plan.pages_per_sheet ?? 4;
  const contentStart = (plan.front_flyleaf_pages ?? 0) + (plan.leading_blank_pages ?? 0);
  const emitted = new Set<number>();
  forEachSignatureRange(plan, ({ sig, sheets, pageOffset, firstLogical, endLogical }) => {
    for (let logical = firstLogical; logical < endLogical; logical += 1) {
      const page = sourcePage(plan, logical);
      if (emitted.has(page)) continue;
      const rel = contentStart + logical - pageOffset;
      const { side } = sheetSlotInSignature(sheets, pps, rel);
      const isEmitted =
        duplexMode === 'fronts_only'
          ? side === 'front'
          : duplexMode === 'backs_only'
            ? side === 'back'
            : true;
      if (isEmitted) {
        map.set(page, sig);
        emitted.add(page);
      } else if (!map.has(page)) {
        map.set(page, sig);
      }
    }
  });
  return map;
}

/** Both lists need labels. Only the open map draws individual slots. */
export function buildSignatureRuns(
  plan: SignaturePlan,
  { emptyLabel, pageRef }: { emptyLabel: string; pageRef?: PageRefFormatter },
): SignatureRun[] {
  const runs: SignatureRun[] = [];
  forEachSignatureRange(
    plan,
    ({ sig, sheets, firstSheet, pageOffset, pageCount, firstLogical, endLogical }) => {
      const pages: number[] = [];
      for (let logical = firstLogical; logical < endLogical; logical++) {
        pages.push(sourcePage(plan, logical));
      }
      runs.push({
        sig,
        sheets,
        firstSheet,
        pageOffset,
        pageCount,
        startPage: pages[0] ?? null,
        rangeLabel: pages.length > 0 ? formatPageRuns(pages, pageRef) : emptyLabel,
      });
    },
  );
  return runs;
}
