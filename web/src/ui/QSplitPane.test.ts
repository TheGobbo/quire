import { describe, expect, it } from 'vitest';
import { clampSplitSizes } from './QSplitPane';

describe('clampSplitSizes (W2B-18)', () => {
  it('enforces both minA and minB floor invariants', () => {
    expect(clampSplitSizes(80, 20, 90, 30)).toEqual([70, 30]);
    expect(clampSplitSizes(10, 20, 90, 30)).toEqual([20, 80]);
    expect(clampSplitSizes(50, 20, 90, 30)).toEqual([50, 50]);
  });

  it('respects maxA when stricter than 100 - minB', () => {
    expect(clampSplitSizes(75, 20, 64, 25)).toEqual([64, 36]);
    expect(clampSplitSizes(75, 20, 80, 35)).toEqual([65, 35]);
  });

  it('stays safe when minA + minB exceeds 100%', () => {
    const [a, b] = clampSplitSizes(50, 60, 100, 60);
    expect(a + b).toBeCloseTo(100, 5);
    expect(a).toBeGreaterThanOrEqual(0);
    expect(b).toBeGreaterThanOrEqual(0);
  });
});
