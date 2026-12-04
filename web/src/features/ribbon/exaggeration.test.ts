import { describe, expect, it } from 'vitest';
import {
  drawnBackShift,
  drawnShift,
  exaggerationFactor,
  MAX_EXAGGERATION,
  OFFSET_GAIN,
  offsetShift,
  snapCreepMm,
} from './exaggeration';

describe('drawnShift', () => {
  const room = 7;

  it('is strictly increasing', () => {
    let prev = drawnShift(0, room);
    for (let real = 0.001; real < 20; real += 0.037) {
      const next = drawnShift(real, room);
      expect(next).toBeGreaterThan(prev);
      prev = next;
    }
  });

  it('stays inside the room below the room', () => {
    for (const real of [0.001, 0.05, 0.5, 2, 6.9, 6.999]) {
      expect(drawnShift(real, room)).toBeLessThanOrEqual(room);
    }
  });

  it('draws at true scale at and above the room', () => {
    expect(drawnShift(room, room)).toBeCloseTo(room, 12);
    expect(drawnShift(9, room)).toBe(9);
    expect(drawnShift(150, room)).toBe(150);
  });
});

describe('exaggerationFactor', () => {
  it('tends to the maximum near zero and falls to 1 at the room', () => {
    expect(exaggerationFactor(1e-7, 7)).toBeCloseTo(MAX_EXAGGERATION, 3);
    expect(exaggerationFactor(1e-7, 7)).toBeLessThanOrEqual(MAX_EXAGGERATION);
    expect(exaggerationFactor(0.5, 7)).toBeGreaterThan(exaggerationFactor(2, 7));
    expect(exaggerationFactor(7, 7)).toBeCloseTo(1, 12);
    expect(exaggerationFactor(12, 7)).toBe(1);
  });

  it('draws a zero or invalid shift at true scale', () => {
    expect(exaggerationFactor(0, 7)).toBe(1);
    expect(exaggerationFactor(-1, 7)).toBe(1);
    expect(exaggerationFactor(Number.NaN, 7)).toBe(1);
    expect(exaggerationFactor(0.5, 0)).toBe(1);
    expect(exaggerationFactor(0.5, -3)).toBe(1);
  });
});

describe('offsetShift', () => {
  const room = 20;
  const values = Array.from({ length: 251 }, (_, i) => i / 10);

  it('is odd and zero at zero', () => {
    expect(offsetShift(0, room)).toBe(0);
    for (const v of [0.1, 1, 7.5, 25]) expect(offsetShift(-v, room)).toBe(-offsetShift(v, room));
  });

  it('moves further at every step, each step less than the one before, never reaching the room', () => {
    let prevShift = 0;
    let prevStep = Infinity;
    for (const v of values.slice(1)) {
      const shift = offsetShift(v, room);
      const step = shift - prevShift;
      expect(step).toBeGreaterThan(0);
      expect(step).toBeLessThan(prevStep);
      expect(shift).toBeLessThan(room);
      prevShift = shift;
      prevStep = step;
    }
  });

  it('starts gently: the first 0.1 mm draws OFFSET_GAIN times as far, then slows', () => {
    expect(offsetShift(0.1, room)).toBeLessThan(0.1 * OFFSET_GAIN);
    expect(offsetShift(0.1, room)).toBeGreaterThan(0.09 * OFFSET_GAIN);
    expect(offsetShift(1, room)).toBeGreaterThan(room / 3);
  });

  it('draws nothing for an invalid value or room', () => {
    expect(offsetShift(Number.NaN, room)).toBe(0);
    expect(offsetShift(1, 0)).toBe(0);
    expect(offsetShift(1, -5)).toBe(0);
  });
});

describe('drawnBackShift', () => {
  const per = { x: -1, y: 1 };
  const room = 20;
  const steps = Array.from({ length: 61 }, (_, i) => i / 10);

  it('draws X from Back ΔX alone and Y from Back ΔY alone', () => {
    for (const other of [0, -1, 1.5, 6, -25]) {
      for (const v of steps) {
        expect(drawnBackShift({ x: v, y: other }, per, room).x).toBe(drawnBackShift({ x: v, y: 0 }, per, room).x);
        expect(drawnBackShift({ x: v, y: other }, per, room).y).toBe(drawnBackShift({ x: 0, y: other }, per, room).y);
        expect(drawnBackShift({ x: other, y: v }, per, room).y).toBe(drawnBackShift({ x: 0, y: v }, per, room).y);
        expect(drawnBackShift({ x: other, y: v }, per, room).x).toBe(drawnBackShift({ x: other, y: 0 }, per, room).x);
      }
    }
  });

  it('moves the way the core says, further at every step by less each time', () => {
    let prev = { x: 0, y: 0, dx: Infinity, dy: Infinity };
    for (const v of steps.slice(1)) {
      const s = drawnBackShift({ x: v, y: v }, per, room);
      const dx = prev.x - s.x; // shift_per_offset_x is -1: a larger Back ΔX draws further left
      const dy = s.y - prev.y;
      expect(dx).toBeGreaterThan(0);
      expect(dy).toBeGreaterThan(0);
      expect(dx).toBeLessThan(prev.dx);
      expect(dy).toBeLessThan(prev.dy);
      prev = { x: s.x, y: s.y, dx, dy };
    }
  });
});

describe('snapCreepMm', () => {
  it('snaps to the creep field precision of 0.001 mm', () => {
    expect(snapCreepMm(0.105 * 3)).toBe(0.315);
    expect(snapCreepMm(0.6)).toBe(0.6);
    expect(snapCreepMm(0.0857142857)).toBe(0.086);
  });

  it('gives both pages of one bifolium the same value despite float noise', () => {
    expect(snapCreepMm(0.5249999999999999)).toBe(snapCreepMm(0.5250000000000001));
    expect(snapCreepMm(0.1575 - 1e-15)).toBe(0.158);
    expect(snapCreepMm(0.1575 + 1e-15)).toBe(0.158);
  });

  it('keeps the sign and rounds both directions alike', () => {
    expect(snapCreepMm(-0.1575)).toBe(-0.158);
    expect(snapCreepMm(0)).toBe(0);
  });
});
