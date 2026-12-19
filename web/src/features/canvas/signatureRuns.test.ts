import { describe, expect, it } from 'vitest';
import { signatureOfSheet } from './signatureRuns';

describe('signatureOfSheet', () => {
  it('maps 1-based sheet numbers to their owning 1-based signature', () => {
    const plan = {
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
});
