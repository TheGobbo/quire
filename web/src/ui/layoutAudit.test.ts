import { describe, expect, it } from 'vitest';
import { composite, contrastRatio, parseCssColor } from './layoutAudit';

describe('contrast math', () => {
  it('matches the WCAG reference ratios', () => {
    expect(contrastRatio([0, 0, 0, 1], [255, 255, 255, 1])).toBeCloseTo(21, 5);
    expect(contrastRatio([255, 255, 255, 1], [255, 255, 255, 1])).toBe(1);
    // #767676 is the lightest gray that passes 4.5:1 on white; #777777 fails it.
    expect(contrastRatio([0x76, 0x76, 0x76, 1], [255, 255, 255, 1])).toBeGreaterThanOrEqual(4.5);
    expect(contrastRatio([0x77, 0x77, 0x77, 1], [255, 255, 255, 1])).toBeLessThan(4.5);
  });

  it('reads both computed-style color syntaxes and rejects other color spaces', () => {
    expect(parseCssColor('rgb(34, 29, 24)')).toEqual([34, 29, 24, 1]);
    expect(parseCssColor('rgba(24, 21, 18, 0.45)')).toEqual([24, 21, 18, 0.45]);
    expect(parseCssColor('rgb(34 29 24 / 0.5)')).toEqual([34, 29, 24, 0.5]);
    expect(parseCssColor('oklch(0.5 0.1 30)')).toBeNull();
  });

  it('composites a translucent layer onto an opaque one', () => {
    expect(composite([0, 0, 0, 0.5], [255, 255, 255, 1])).toEqual([127.5, 127.5, 127.5, 1]);
    expect(composite([10, 20, 30, 0], [1, 2, 3, 1])).toEqual([1, 2, 3, 1]);
  });
});
