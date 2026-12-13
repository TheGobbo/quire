import type { SignaturePlan } from '@/client/types';
import { formatPageRuns, type PageRefFormatter } from './spreadMath';

export type SignatureSlotKind = 'front_flyleaf' | 'back_flyleaf' | 'blank' | 'text';

export interface SignatureSlot {
  kind: SignatureSlotKind;
  /** 1-based source page number when `kind === 'text'`, else `null`. */
  sourcePage: number | null;
}

export interface SignatureRun {
  /** 1-based signature index. */
  sig: number;
  sheets: number;
  /** 0-based index of the first physical sheet in this signature. */
  firstSheet: number;
  /** 0-based physical slot offset of this signature within the padded book. */
  pageOffset: number;
  /** Total physical page slots in this signature (`sheets * pages_per_sheet`). */
  pageCount: number;
  /** Ordered 1-based source page numbers printed in this signature (empty if blanks/flyleaves only). */
  sourcePages: number[];
  /** First 1-based source page printed in this signature, or `null` if none. */
  startPage: number | null;
  /** Compact run label (e.g. `"pp. 1–16"`), or `emptyLabel` when the signature holds no text pages. */
  rangeLabel: string;
  /** Physical slots on the first half of the gathering (before the centerfold). */
  leftSlots: SignatureSlot[];
  /** Physical slots on the second half of the gathering (after the centerfold). */
  rightSlots: SignatureSlot[];
}

export interface BuildSignatureRunsOptions {
  /** Ordered 1-based source pages selected by `page_range`; defaults to `1..plan.logical_pages`. */
  sourcePages?: readonly number[];
  /** Label used when a signature contains only blanks or flyleaves. */
  emptyLabel: string;
  /** Localized page reference around each range label; bare runs when omitted. */
  pageRef?: PageRefFormatter;
  /**
   * Clamps logical content to `sourcePages.length` when a stale PDF signature plan has not yet
   * caught up to a narrower `page_range`.
   */
  clampToSourcePages?: boolean;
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

/**
 * Walks a `SignaturePlan`'s gatherings in sheet order and derives each signature's sheet cursor,
 * physical slot classification (flyleaf / blank / text), source page list, and compact range label.
 */
export function buildSignatureRuns(
  plan: SignaturePlan,
  options: BuildSignatureRunsOptions,
): SignatureRun[] {
  const { sourcePages, emptyLabel, pageRef, clampToSourcePages = false } = options;
  const pps = plan.pages_per_sheet ?? 4;
  const frontFly = plan.front_flyleaf_pages ?? 0;
  const leadBlank = plan.leading_blank_pages ?? 0;
  const contentStart = frontFly + leadBlank;
  const logicalCount =
    clampToSourcePages && sourcePages
      ? Math.min(plan.logical_pages, sourcePages.length)
      : plan.logical_pages;
  const contentEnd = contentStart + logicalCount;
  const backFlyStart = plan.padded_pages - (plan.back_flyleaf_pages ?? 0);

  const labelForLogical = (oneBasedPos: number): number =>
    sourcePages && oneBasedPos >= 1 && oneBasedPos <= sourcePages.length
      ? sourcePages[oneBasedPos - 1]
      : oneBasedPos;

  const classify = (globalIdx: number): SignatureSlot => {
    if (globalIdx < frontFly) return { kind: 'front_flyleaf', sourcePage: null };
    if (globalIdx >= backFlyStart) return { kind: 'back_flyleaf', sourcePage: null };
    if (globalIdx >= contentStart && globalIdx < contentEnd) {
      return { kind: 'text', sourcePage: labelForLogical(globalIdx - contentStart + 1) };
    }
    return { kind: 'blank', sourcePage: null };
  };

  const runs: SignatureRun[] = [];
  let sheetCursor = 0;
  let pageCursor = 0;
  for (let i = 0; i < plan.sheets_per_sig.length; i++) {
    const sheets = plan.sheets_per_sig[i];
    const pageCount = sheets * pps;
    const half = pageCount / 2;
    const leftSlots: SignatureSlot[] = [];
    const rightSlots: SignatureSlot[] = [];
    const sigSourcePages: number[] = [];

    for (let p = 0; p < pageCount; p++) {
      const slot = classify(pageCursor + p);
      if (slot.kind === 'text' && slot.sourcePage !== null) {
        sigSourcePages.push(slot.sourcePage);
      }
      if (p < half) leftSlots.push(slot);
      else rightSlots.push(slot);
    }

    runs.push({
      sig: i + 1,
      sheets,
      firstSheet: sheetCursor,
      pageOffset: pageCursor,
      pageCount,
      sourcePages: sigSourcePages,
      startPage: sigSourcePages[0] ?? null,
      rangeLabel: sigSourcePages.length > 0 ? formatPageRuns(sigSourcePages, pageRef) : emptyLabel,
      leftSlots,
      rightSlots,
    });
    sheetCursor += sheets;
    pageCursor += pageCount;
  }
  return runs;
}
