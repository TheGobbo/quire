import { describe, expect, it } from 'vitest';
import { SHEET_PRESETS } from '@/client/sheetPresets';

describe('sheet presets', () => {
  it('labels in inches only sizes that are exact half inches, and ISO sizes stay in mm', () => {
    for (const p of SHEET_PRESETS) {
      const halfInches = [p.long, p.short].every((mm) => {
        const halves = (mm / 25.4) * 2;
        return Math.abs(halves - Math.round(halves)) < 1e-9;
      });
      expect(halfInches, p.id).toBe(p.inches);
    }
  });
});
