import { describe, expect, it } from 'vitest';
import {
  budgetSchematic,
  clamp,
  createDiagramScale,
  DIAGRAM_EDGE_PX,
  DIAGRAM_LABEL_PX,
  fitDiagramZoom,
  fitWordInBox,
  letterWidth,
  mapSchematic,
  softClamp,
  packText,
} from './scale';

describe('schematic diagram scale invariants', () => {
  it('fits zoom monotonically and never returns below 0.2 or non-finite on degenerate boxes', () => {
    const small = fitDiagramZoom({ w: 200, h: 120 }, 140, 210);
    const medium = fitDiagramZoom({ w: 480, h: 360 }, 140, 210);
    const large = fitDiagramZoom({ w: 800, h: 600 }, 140, 210);
    expect(small).toBeGreaterThanOrEqual(0.2);
    expect(medium).toBeGreaterThan(small);
    expect(large).toBeGreaterThan(medium);

    // Every diagram drawn at `pz` fits within `box - 2 * DIAGRAM_EDGE_PX`.
    const box = { w: 420, h: 310 };
    const pz = fitDiagramZoom(box, 140, 210);
    expect(140 * pz).toBeLessThanOrEqual(box.w - 2 * DIAGRAM_EDGE_PX + 1);
    expect(210 * pz).toBeLessThanOrEqual(box.h - 2 * DIAGRAM_EDGE_PX + 1);

    // Degenerate dimensions clamp safely to 0.2 without NaN/Infinity.
    for (const [b, w, h] of [
      [{ w: 0, h: 0 }, 140, 210],
      [{ w: 5, h: 5 }, 140, 210],
      [{ w: 400, h: 400 }, 0, 210],
      [{ w: 400, h: 400 }, 140, -10],
      [{ w: Number.NaN, h: 400 }, 140, 210],
    ] as const) {
      const degenerate = fitDiagramZoom(b, w, h);
      expect(Number.isFinite(degenerate)).toBe(true);
      expect(degenerate).toBe(0.2);
    }
  });

  it('maps 0/negative to 0, stays strictly monotonic on (0, max], and lets floor beat ceiling', () => {
    const spec = { lo: 10, hi: 60, max: 100, curve: 0.6 };
    expect(mapSchematic(0, spec)).toBe(0);
    expect(mapSchematic(-5, spec)).toBe(0);
    expect(mapSchematic(Number.NaN, spec)).toBe(0);

    const samples = [0.01, 1, 5, 10, 25, 50, 75, 100];
    let prev = 0;
    for (const s of samples) {
      const mapped = mapSchematic(s, spec);
      expect(mapped).toBeGreaterThan(prev);
      expect(mapped).toBeGreaterThanOrEqual(spec.lo);
      expect(mapped).toBeLessThanOrEqual(spec.hi);
      prev = mapped;
    }
    expect(mapSchematic(100, spec)).toBeCloseTo(spec.hi, 6);
    expect(mapSchematic(250, spec)).toBeCloseTo(spec.hi, 6);

    // Floor always wins over a tighter ceiling (hi expands to lo * 1.4).
    const tight = { lo: 30, hi: 20, max: 50 };
    expect(mapSchematic(1, tight)).toBeGreaterThanOrEqual(30);
    expect(mapSchematic(50, tight)).toBeCloseTo(30 * 1.4, 6);

    // Degenerate or non-finite spec inputs return 0 safely instead of NaN.
    expect(mapSchematic(10, { lo: Number.NaN, hi: 60, max: 100 })).toBe(0);
    expect(mapSchematic(10, { lo: 10, hi: Number.NaN, max: 100 })).toBe(0);
    expect(mapSchematic(10, { lo: 10, hi: 60, max: Number.NaN })).toBe(0);

    // Sub-linear curve gives small values more visual headroom than linear proportion.
    const quarter = mapSchematic(25, spec);
    const linearQuarter = spec.lo + (spec.hi - spec.lo) * 0.25;
    expect(quarter).toBeGreaterThan(linearQuarter);
  });

  it('softClamp stays inside its limits without a flat end', () => {
    expect(softClamp(0, 10, 60)).toBe(10);
    expect(softClamp(-5, 10, 60)).toBe(10);
    expect(softClamp(Number.NaN, 10, 60)).toBe(10);
    let prev = 10;
    for (const value of [0.5, 2, 8, 20, 40, 60, 120, 500]) {
      const drawn = softClamp(value, 10, 60);
      expect(drawn, String(value)).toBeGreaterThan(prev);
      expect(drawn, String(value)).toBeLessThan(60);
      prev = drawn;
    }
    // A floor above the ceiling still leaves every step visible, as it does in `mapSchematic`.
    expect(softClamp(0, 30, 20)).toBe(30);
    expect(softClamp(20, 30, 20)).toBeGreaterThan(32);
    expect(softClamp(40, 30, 20)).toBeGreaterThan(softClamp(20, 30, 20));
    expect(softClamp(500, 30, 20)).toBeLessThan(42);
  });

  it('budgets shared room without breaking ordering or floors', () => {
    // When everything fits, items pass through untouched.
    const fits = budgetSchematic(
      [
        { d: 20, lo: 10 },
        { d: 30, lo: 10 },
      ],
      60,
    );
    expect(fits.factor).toBe(1);
    expect(fits.sizes).toEqual([20, 30]);

    // When items exceed room, slack above floors shrinks uniformly and preserves strict order.
    const tight = budgetSchematic(
      [
        { d: 60, lo: 12 },
        { d: 40, lo: 12 },
        { d: 20, lo: 12 },
      ],
      72,
    );
    expect(tight.factor).toBeGreaterThan(0);
    expect(tight.factor).toBeLessThan(1);
    const sum = tight.sizes.reduce((a, b) => a + b, 0);
    expect(sum).toBeCloseTo(72, 5);
    expect(tight.sizes[0]).toBeGreaterThan(tight.sizes[1]);
    expect(tight.sizes[1]).toBeGreaterThan(tight.sizes[2]);
    for (const s of tight.sizes) expect(s).toBeGreaterThanOrEqual(12);

    // Zero-sized items stay zero and never steal floor budget.
    const withZero = budgetSchematic(
      [
        { d: 0, lo: 12 },
        { d: 50, lo: 12 },
        { d: 50, lo: 12 },
      ],
      60,
    );
    expect(withZero.sizes[0]).toBe(0);
    expect(withZero.sizes[1] + withZero.sizes[2]).toBeCloseTo(60, 5);

    // Unequal floors: when slack > 0, each item respects its own floor and sum equals room.
    const unequal = budgetSchematic(
      [
        { d: 40, lo: 16 },
        { d: 30, lo: 10 },
      ],
      48,
    );
    expect(unequal.factor).toBeGreaterThan(0);
    expect(unequal.factor).toBeLessThan(1);
    expect(unequal.sizes[0]).toBeGreaterThanOrEqual(16);
    expect(unequal.sizes[1]).toBeGreaterThanOrEqual(10);
    expect(unequal.sizes[0] + unequal.sizes[1]).toBeCloseTo(48, 5);
  });

  it('packs words accurately, flags overly wide unbroken words, and guards negative tracking', () => {
    const cw = letterWidth(12, { caps: 'as_written', track: 0 });
    expect(cw).toBeCloseTo(6, 5);
    expect(letterWidth(12, { caps: 'uppercase' })).toBeGreaterThan(cw);
    expect(letterWidth(12, { track: -10 })).toBeGreaterThan(0);

    expect(packText('', cw, 100)).toEqual({ lines: 1, wide: false, need: 0 });
    const normal = packText('The Canterville Ghost', cw, 200);
    expect(normal.lines).toBe(1);
    expect(normal.wide).toBe(false);

    const wrapped = packText('The Canterville Ghost', cw, 80);
    expect(wrapped.lines).toBeGreaterThan(1);
    expect(wrapped.wide).toBe(false);

    const unbroken = packText('Supercalifragilisticexpialidocious', cw, 60);
    expect(unbroken.wide).toBe(true);
    expect(unbroken.lines).toBeGreaterThan(1);
  });

  it('keeps fitWordInBox strictly >= 11px and falls back to null when space is too tight', () => {
    const scale = createDiagramScale({ w: 500, h: 400 }, 140, 210);
    const roomy = fitWordInBox(scale, 'Chapter One', 100, scale.u(DIAGRAM_LABEL_PX + 8), {
      maxPx: 14,
      maxLines: 1,
    });
    expect(roomy).not.toBeNull();
    expect(roomy!.px).toBeGreaterThanOrEqual(11);
    expect(roomy!.px).toBeLessThanOrEqual(14);

    // Tiny phone box that cannot fit even 11px returns null so caller renders bars instead.
    const tiny = fitWordInBox(scale, 'Chapter One Title', 10, scale.u(8), {
      maxPx: 12,
      maxLines: 1,
    });
    expect(tiny).toBeNull();
  });

  it('clamps finite and non-finite inputs safely', () => {
    expect(clamp(5, 0, 10)).toBe(5);
    expect(clamp(-2, 0, 10)).toBe(0);
    expect(clamp(20, 0, 10)).toBe(10);
    expect(clamp(Number.POSITIVE_INFINITY, 0, 10)).toBe(10);
    expect(clamp(Number.NEGATIVE_INFINITY, 0, 10)).toBe(0);
    expect(clamp(Number.NaN, 3, 10)).toBe(3);
  });
});
