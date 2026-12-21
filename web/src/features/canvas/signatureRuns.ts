import type { SignaturePlan } from '@/client/types';
import { formatPageRuns, type PageRefFormatter } from './spreadMath';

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

function forEachSignatureRange(
  plan: SignaturePlan,
  visit: (entry: {
    sig: number;
    sheets: number;
    firstSheet: number;
    pageOffset: number;
    pageCount: number;
    firstLogical: number;
    endLogical: number;
  }) => void,
) {
  const contentStart = plan.front_flyleaf_pages + plan.leading_blank_pages;
  let sheetCursor = 0;
  for (let index = 0; index < plan.sheets_per_sig.length; index++) {
    const sheets = plan.sheets_per_sig[index];
    const firstSheet = sheetCursor;
    const pageOffset = firstSheet * plan.pages_per_sheet;
    const pageCount = sheets * plan.pages_per_sheet;
    const firstLogical = Math.max(0, pageOffset - contentStart);
    const endLogical = Math.min(plan.logical_pages, pageOffset + pageCount - contentStart);
    visit({
      sig: index + 1,
      sheets,
      firstSheet,
      pageOffset,
      pageCount,
      firstLogical,
      endLogical,
    });
    sheetCursor += sheets;
  }
}

/** Maps each 1-based printed source page in `plan` to the first 1-based signature carrying it. */
export function signatureBySourcePage(plan: SignaturePlan): Map<number, number> {
  const map = new Map<number, number>();
  if (!plan.logical_pages) return map;
  forEachSignatureRange(plan, ({ sig, firstLogical, endLogical }) => {
    for (let logical = firstLogical; logical < endLogical; logical++) {
      const page = sourcePage(plan, logical);
      if (!map.has(page)) map.set(page, sig);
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
