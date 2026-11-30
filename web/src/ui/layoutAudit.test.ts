import { describe, expect, it } from 'vitest';
import { composite, contrastRatio, groupContrastIssues, intersection, parseCssColor } from './layoutAudit';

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

describe('finding helpers', () => {
  it('groups contrast findings by test id, colors, and threshold', () => {
    const base = { testId: 'status-bar', tag: 'span', text: 'a', required: 4.5, color: 'rgb(1, 1, 1)', background: 'rgb(9, 9, 9)' };
    const grouped = groupContrastIssues([
      { ...base, ratio: 3.1 },
      { ...base, text: 'b', ratio: 2.4 },
      { ...base, required: 3, ratio: 2.4 },
      { ...base, testId: 'top-bar', ratio: 3.1 },
    ]);
    expect(grouped).toEqual([
      { ...base, ratio: 2.4, count: 2 },
      { ...base, required: 3, ratio: 2.4, count: 1 },
      { ...base, testId: 'top-bar', ratio: 3.1, count: 1 },
    ]);
  });

  it('measures box intersections and ignores boxes that only touch', () => {
    const box = (left: number, top: number, right: number, bottom: number) => ({ left, top, right, bottom });
    expect(intersection(box(0, 0, 10, 10), box(6, 2, 20, 8))).toEqual({ ...box(6, 2, 10, 8), width: 4, height: 6 });
    expect(intersection(box(0, 0, 10, 10), box(10, 0, 20, 10))).toBeNull();
    expect(intersection(box(0, 0, 10, 10), box(20, 20, 30, 30))).toBeNull();
  });
});
