import { describe, expect, it } from 'vitest';
import type { DuplexMode, SignaturePlan } from '@/client/types';
import {
  decodeOutputSide,
  encodeOutputSide,
  formatPageRuns,
  nextSinglePage,
  nextSpreadStart,
  prevSinglePage,
  prevSpreadStart,
  resolveSelectedPages,
  sheetIndexForPage,
  sheetLocationForPage,
  singlePageSpread,
  spreadCount,
  spreadFor,
  spreadIndex,
  spreadStart,
} from './spreadMath';

describe('spreadMath', () => {
  it('maps facing-page spreads for LTR and RTL bindings', () => {
    expect(spreadStart(1, 10)).toBe(1);
    expect(spreadStart(2, 10)).toBe(2);
    expect(spreadStart(3, 10)).toBe(2);
    expect(spreadStart(10, 10)).toBe(10);

    expect(spreadFor(1, 5, 'ltr')).toEqual({ leftPage: null, rightPage: 1, start: 1, end: 1 });
    expect(spreadFor(1, 5, 'rtl')).toEqual({ leftPage: 1, rightPage: null, start: 1, end: 1 });
    expect(spreadFor(3, 5, 'ltr')).toEqual({ leftPage: 2, rightPage: 3, start: 2, end: 3 });
    expect(spreadFor(3, 5, 'rtl')).toEqual({ leftPage: 3, rightPage: 2, start: 2, end: 3 });
    expect(spreadFor(4, 4, 'ltr')).toEqual({ leftPage: 4, rightPage: null, start: 4, end: 4 });
    expect(spreadFor(1, 0, 'ltr')).toBeNull();
  });

  it('navigates spread bounds and counts accurately', () => {
    expect(spreadCount(0)).toBe(0);
    expect(spreadCount(1)).toBe(1);
    expect(spreadCount(2)).toBe(2);
    expect(spreadCount(5)).toBe(3);
    expect(spreadIndex(1, 10)).toBe(1);
    expect(spreadIndex(2, 10)).toBe(2);
    expect(spreadIndex(3, 10)).toBe(2);
    expect(spreadIndex(4, 10)).toBe(3);

    expect(nextSpreadStart(1, 1)).toBeNull();
    expect(nextSpreadStart(1, 5)).toBe(2);
    expect(nextSpreadStart(2, 5)).toBe(4);
    expect(nextSpreadStart(4, 5)).toBeNull();
    expect(prevSpreadStart(1, 5)).toBeNull();
    expect(prevSpreadStart(2, 5)).toBe(1);
    expect(prevSpreadStart(4, 5)).toBe(2);
  });

  it('locates logical pages on physical sheets across Folio, Quarto, Octavo, and 16mo with flyleaves', () => {
    const folioPlan: SignaturePlan = {
      logical_pages: 16,
      padded_pages: 20,
      blank_pages: 2,
      front_flyleaf_pages: 2,
      back_flyleaf_pages: 0,
      leading_blank_pages: 0,
      trailing_blank_pages: 2,
      sheets_per_sig: [5],
      minimum_sheets: 5,
      total_sheets: 5,
      pages_per_sheet: 4,
    };
    // Physical pages 1-2 are front flyleaves; logical page 1 lands on physical page 3 -> sheet 2 front.
    expect(sheetLocationForPage(folioPlan, 1)).toEqual({ sheetNum: 2, side: 'front' });
    expect(sheetLocationForPage(folioPlan, 0)).toBeNull();
    expect(sheetLocationForPage(folioPlan, 17)).toBeNull();

    const sextodecimoPlan: SignaturePlan = {
      logical_pages: 32,
      padded_pages: 32,
      blank_pages: 0,
      front_flyleaf_pages: 0,
      back_flyleaf_pages: 0,
      leading_blank_pages: 0,
      trailing_blank_pages: 0,
      sheets_per_sig: [1],
      minimum_sheets: 1,
      total_sheets: 1,
      pages_per_sheet: 32,
    };
    expect(sheetLocationForPage(sextodecimoPlan, 1)).toEqual({ sheetNum: 1, side: 'front' });
    expect(sheetLocationForPage(sextodecimoPlan, 2)).toEqual({ sheetNum: 1, side: 'back' });
    expect(sheetLocationForPage(sextodecimoPlan, 3)).toEqual({ sheetNum: 1, side: 'back' });
    expect(sheetLocationForPage(sextodecimoPlan, 4)).toEqual({ sheetNum: 1, side: 'front' });
  });

  it('round-trips encodeOutputSide and decodeOutputSide across every duplex mode', () => {
    const modes: DuplexMode[] = ['duplex', 'manual_duplex', 'fronts_only', 'backs_only'];
    for (const mode of modes) {
      for (const reverse of [true, false]) {
        const totalSheets = 4;
        const outputPages = mode === 'fronts_only' || mode === 'backs_only' ? totalSheets : totalSheets * 2;
        for (let idx = 0; idx < outputPages; idx++) {
          const decoded = decodeOutputSide(idx, totalSheets, mode, reverse);
          const reencoded = encodeOutputSide(
            decoded.sheetNum,
            decoded.side,
            totalSheets,
            mode,
            reverse,
          );
          expect(reencoded).toBe(idx);
        }
      }
    }

    const plan: SignaturePlan = {
      logical_pages: 8,
      padded_pages: 8,
      blank_pages: 0,
      front_flyleaf_pages: 0,
      back_flyleaf_pages: 0,
      leading_blank_pages: 0,
      trailing_blank_pages: 0,
      sheets_per_sig: [2],
      minimum_sheets: 2,
      total_sheets: 2,
      pages_per_sheet: 4,
    };
    // Page 2 is on sheet 1 back -> omitted in fronts_only, present in backs_only.
    expect(sheetIndexForPage(plan, 2, 'fronts_only')).toBeNull();
    expect(sheetIndexForPage(plan, 2, 'backs_only', true)).toBe(1);
    expect(sheetIndexForPage(plan, 2, 'backs_only', false)).toBe(0);
  });

  it('parses page ranges and formats compact page runs', () => {
    expect(resolveSelectedPages('2-4, 7', 10)).toEqual([2, 3, 4, 7]);
    expect(resolveSelectedPages('8-', 10)).toEqual([8, 9, 10]);
    expect(resolveSelectedPages('bad-range', 5)).toEqual([1, 2, 3, 4, 5]);
    expect(resolveSelectedPages('6-3', 10)).toEqual([1, 2, 3, 4, 5, 6, 7, 8, 9, 10]);

    expect(formatPageRuns([])).toBe('');
    expect(formatPageRuns([5])).toBe('5');
    expect(formatPageRuns([2, 3, 4, 7, 9, 10])).toBe('2–4, 7, 9–10');
    const ref = (runs: string, plural: boolean) => (plural ? `pp. ${runs}` : `p. ${runs}`);
    expect(formatPageRuns([], ref)).toBe('');
    expect(formatPageRuns([5], ref)).toBe('p. 5');
    expect(formatPageRuns([5, 6], ref)).toBe('pp. 5–6');
    expect(formatPageRuns([2, 3, 4, 7, 9, 10], ref)).toBe('pp. 2–4, 7, 9–10');
  });

  it('computes single-page spread geometry and 1-page stepping in LTR and RTL', () => {
    expect(singlePageSpread(1, 5, 'ltr')).toEqual({ leftPage: null, rightPage: 1, start: 1, end: 1 });
    expect(singlePageSpread(2, 5, 'ltr')).toEqual({ leftPage: 2, rightPage: null, start: 2, end: 2 });
    expect(singlePageSpread(1, 5, 'rtl')).toEqual({ leftPage: 1, rightPage: null, start: 1, end: 1 });
    expect(singlePageSpread(2, 5, 'rtl')).toEqual({ leftPage: null, rightPage: 2, start: 2, end: 2 });
    expect(singlePageSpread(0, 0, 'ltr')).toBeNull();

    expect(prevSinglePage(1, 5)).toBeNull();
    expect(nextSinglePage(1, 5)).toBe(2);
    expect(prevSinglePage(2, 5)).toBe(1);
    expect(nextSinglePage(5, 5)).toBeNull();
  });
});
