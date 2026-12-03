import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';
import {
  CALIPER_MAX_MM,
  CALIPER_MIN_MM,
  caliperFromStack,
  DEFAULT_PAPER_CALIPER_MM,
  DEFAULT_STACK_SHEETS,
  stackHeightForCaliper,
} from './caliperStack';

describe('caliperStack', () => {
  it('computes single-sheet caliper from a ream or stack to 0.001 mm precision', () => {
    expect(caliperFromStack(51.5, 500)).toEqual({ caliperMm: 0.103, inRange: true });
    expect(caliperFromStack(52, 500)).toEqual({ caliperMm: 0.104, inRange: true });
    expect(caliperFromStack(11, 100)).toEqual({ caliperMm: 0.11, inRange: true });
    expect(caliperFromStack(4, 100)).toEqual({ caliperMm: CALIPER_MIN_MM, inRange: true });
    expect(caliperFromStack(40, 100)).toEqual({ caliperMm: CALIPER_MAX_MM, inRange: true });
  });

  it('flags computed calipers outside the core range while still returning the computed value', () => {
    expect(caliperFromStack(1, 100)).toEqual({ caliperMm: 0.01, inRange: false });
    expect(caliperFromStack(60, 100)).toEqual({ caliperMm: 0.6, inRange: false });
  });

  it('rejects non-positive or non-finite inputs', () => {
    expect(caliperFromStack(0, 500)).toBeNull();
    expect(caliperFromStack(-10, 500)).toBeNull();
    expect(caliperFromStack(52, 0)).toBeNull();
    expect(caliperFromStack(Number.NaN, 500)).toBeNull();
  });

  it('prefills a ruler-friendly stack height rounded to 0.1 mm', () => {
    expect(stackHeightForCaliper(0.105, DEFAULT_STACK_SHEETS)).toBe(52.5);
    expect(stackHeightForCaliper(0.103, 500)).toBe(51.5);
    expect(stackHeightForCaliper(0.105, 100)).toBe(10.5);
  });

  it('keeps the default caliper and bounds equal to the core constants they mirror', () => {
    const repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../../..');
    const modelRust = readFileSync(path.join(repoRoot, 'crates/quire-core/src/model/mod.rs'), 'utf8');
    const defaultMatch = /pub const DEFAULT_PAPER_CALIPER_MM: f64 = ([0-9.]+);/.exec(modelRust);
    expect(defaultMatch).not.toBeNull();
    expect(Number(defaultMatch![1])).toBe(DEFAULT_PAPER_CALIPER_MM);

    const modelBoundsMatch = /!\(([0-9.]+)\.\.=([0-9.]+)\)\.contains\(&vol\.paper_caliper_mm\)/.exec(
      modelRust,
    );
    expect(modelBoundsMatch).not.toBeNull();
    expect(Number(modelBoundsMatch![1])).toBe(CALIPER_MIN_MM);
    expect(Number(modelBoundsMatch![2])).toBe(CALIPER_MAX_MM);

    const layoutOpsRust = readFileSync(
      path.join(repoRoot, 'crates/quire-core/src/session/layout_ops.rs'),
      'utf8',
    );
    const opsBoundsMatch =
      /patch\.paper_caliper_mm[\s\S]*?!\(([0-9.]+)\.\.=([0-9.]+)\)\.contains\(&v\)/.exec(
        layoutOpsRust,
      );
    expect(opsBoundsMatch).not.toBeNull();
    expect(Number(opsBoundsMatch![1])).toBe(CALIPER_MIN_MM);
    expect(Number(opsBoundsMatch![2])).toBe(CALIPER_MAX_MM);
  });
});
