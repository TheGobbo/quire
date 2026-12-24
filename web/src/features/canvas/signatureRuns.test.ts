import { describe, expect, it } from 'vitest';
import type { SignaturePlan } from '@/client/types';
import { sheetIndexForTargetPage } from './readingSync';
import { signatureBySourcePage, signatureOfSheet } from './signatureRuns';

describe('signatureOfSheet', () => {
  it('maps 1-based sheet numbers to their owning 1-based signature', () => {
    const plan: SignaturePlan = {
      sheets_per_sig: [4, 3, 2],
      minimum_sheets: 8,
      total_sheets: 9,
      logical_pages: 32,
      padded_pages: 36,
      pages_per_sheet: 4,
      blank_pages: 4,
      leading_blank_pages: 0,
      trailing_blank_pages: 4,
      front_flyleaf_pages: 0,
      back_flyleaf_pages: 0,
    };
    expect(signatureOfSheet(plan, 0)).toBe(0);
    expect(signatureOfSheet(plan, 1)).toBe(1);
    expect(signatureOfSheet(plan, 4)).toBe(1);
    expect(signatureOfSheet(plan, 5)).toBe(2);
    expect(signatureOfSheet(plan, 7)).toBe(2);
    expect(signatureOfSheet(plan, 8)).toBe(3);
    expect(signatureOfSheet(plan, 10)).toBe(0);
  });

  it('agrees with sheetIndexForTargetPage across repeated pages, fronts_only, backs_only, and reverse_manual_backs', () => {
    // Two 1-sheet folio signatures with range 1,3,4,5,3,6,7,8:
    // source page 3 appears on the back of Sig 1 (logical 2) and on the front of Sig 2 (logical 5).
    const plan: SignaturePlan = {
      sheets_per_sig: [1, 1],
      minimum_sheets: 2,
      total_sheets: 2,
      logical_pages: 8,
      padded_pages: 8,
      pages_per_sheet: 4,
      blank_pages: 0,
      leading_blank_pages: 0,
      trailing_blank_pages: 0,
      front_flyleaf_pages: 0,
      back_flyleaf_pages: 0,
      source_page_indices: [0, 2, 3, 4, 2, 5, 6, 7],
    };

    for (const [duplexMode, reverseBacks, expectedSig] of [
      ['duplex', true, 1],
      ['fronts_only', true, 2],
      ['backs_only', true, 1],
      ['backs_only', false, 1],
    ] as const) {
      const byPage = signatureBySourcePage(plan, duplexMode, reverseBacks);
      const jump = sheetIndexForTargetPage(plan, 3, duplexMode, reverseBacks);
      expect(jump, `${duplexMode}/${reverseBacks}`).not.toBeNull();
      const jumpSig = signatureOfSheet(plan, jump!.location.sheetNum);
      expect(byPage.get(3), `${duplexMode}/${reverseBacks}`).toBe(expectedSig);
      expect(jumpSig, `${duplexMode}/${reverseBacks}`).toBe(byPage.get(3));
    }

    // A page whose only occurrence sits on an omitted side falls back cleanly to its physical signature.
    const frontsMap = signatureBySourcePage(plan, 'fronts_only', true);
    expect(frontsMap.get(4)).toBe(1);
    expect(
      signatureOfSheet(plan, sheetIndexForTargetPage(plan, 4, 'fronts_only', true)!.location.sheetNum),
    ).toBe(1);
  });

  it.each([4, 8, 16, 32] as const)(
    'matches sheetIndexForTargetPage in O(N) across %i pp/sheet folding with flyleaves and leading blanks',
    (pagesPerSheet) => {
      const sheetsPerSig = [3, 2];
      const totalSheets = 5;
      const paddedPages = totalSheets * pagesPerSheet;
      const frontFlyleaf = 2;
      const leadingBlanks = 2;
      const logicalPages = paddedPages - frontFlyleaf - leadingBlanks - 3;
      const plan: SignaturePlan = {
        sheets_per_sig: sheetsPerSig,
        minimum_sheets: totalSheets,
        total_sheets: totalSheets,
        logical_pages: logicalPages,
        padded_pages: paddedPages,
        pages_per_sheet: pagesPerSheet,
        blank_pages: leadingBlanks + 3,
        leading_blank_pages: leadingBlanks,
        trailing_blank_pages: 3,
        front_flyleaf_pages: frontFlyleaf,
        back_flyleaf_pages: 0,
      };
      for (const mode of ['duplex', 'fronts_only', 'backs_only'] as const) {
        const byPage = signatureBySourcePage(plan, mode, true);
        for (let page = 1; page <= logicalPages; page += 1) {
          const jump = sheetIndexForTargetPage(plan, page, mode, true);
          expect(jump, `pps=${pagesPerSheet} mode=${mode} page=${page}`).not.toBeNull();
          expect(byPage.get(page), `pps=${pagesPerSheet} mode=${mode} page=${page}`).toBe(
            signatureOfSheet(plan, jump!.location.sheetNum),
          );
        }
      }
    },
  );
});
