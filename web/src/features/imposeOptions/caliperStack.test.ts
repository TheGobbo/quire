import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';
import {
  caliperFromStack,
  DEFAULT_PAPER_CALIPER_MM,
  DEFAULT_STACK_SHEETS,
  stackHeightForCaliper,
} from './caliperStack';

const CORE_BOUNDS = { min: 0.04, max: 0.4 };

describe('caliperStack', () => {
  it('computes single-sheet caliper from a ream or stack to 0.001 mm precision', () => {
    expect(caliperFromStack(51.5, 500, CORE_BOUNDS)).toEqual({ caliperMm: 0.103, inRange: true });
    expect(caliperFromStack(52, 500, CORE_BOUNDS)).toEqual({ caliperMm: 0.104, inRange: true });
    expect(caliperFromStack(11, 100, CORE_BOUNDS)).toEqual({ caliperMm: 0.11, inRange: true });
    expect(caliperFromStack(4, 100, CORE_BOUNDS)).toEqual({ caliperMm: CORE_BOUNDS.min, inRange: true });
    expect(caliperFromStack(40, 100, CORE_BOUNDS)).toEqual({ caliperMm: CORE_BOUNDS.max, inRange: true });
  });

  it('flags computed calipers outside the caller-supplied bounds while still returning the computed value', () => {
    expect(caliperFromStack(1, 100, CORE_BOUNDS)).toEqual({ caliperMm: 0.01, inRange: false });
    expect(caliperFromStack(60, 100, CORE_BOUNDS)).toEqual({ caliperMm: 0.6, inRange: false });
  });

  it('rejects non-positive or non-finite inputs', () => {
    expect(caliperFromStack(0, 500, CORE_BOUNDS)).toBeNull();
    expect(caliperFromStack(-10, 500, CORE_BOUNDS)).toBeNull();
    expect(caliperFromStack(52, 0, CORE_BOUNDS)).toBeNull();
    expect(caliperFromStack(Number.NaN, 500, CORE_BOUNDS)).toBeNull();
  });

  it('prefills a ruler-friendly stack height rounded to 0.1 mm', () => {
    expect(stackHeightForCaliper(0.105, DEFAULT_STACK_SHEETS)).toBe(52.5);
    expect(stackHeightForCaliper(0.103, 500)).toBe(51.5);
    expect(stackHeightForCaliper(0.105, 100)).toBe(10.5);
  });

  it('keeps the fallback default caliper equal to the core constant it mirrors', () => {
    const repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../../..');
    const modelRust = readFileSync(path.join(repoRoot, 'crates/quire-core/src/model/mod.rs'), 'utf8');
    const defaultMatch = /pub const DEFAULT_PAPER_CALIPER_MM: f64 = ([0-9.]+);/.exec(modelRust);
    expect(defaultMatch).not.toBeNull();
    expect(Number(defaultMatch![1])).toBe(DEFAULT_PAPER_CALIPER_MM);

    const boundsRust = readFileSync(
      path.join(repoRoot, 'crates/quire-core/src/model/bounds.rs'),
      'utf8',
    );
    const boundConst = (name: string): number => {
      const m = new RegExp(`pub const ${name}: f64 = ([0-9.]+);`).exec(boundsRust);
      expect(m, `bounds.rs missing ${name}`).not.toBeNull();
      return Number(m![1]);
    };
    expect(boundConst('PAPER_CALIPER_MIN_MM')).toBe(CORE_BOUNDS.min);
    expect(boundConst('PAPER_CALIPER_MAX_MM')).toBe(CORE_BOUNDS.max);

    // Both validators must check the ContractBounds entry built from the bounds.rs constants.
    expect(boundsRust.replace(/\s+/g, '')).toContain(
      'paper_caliper_mm:NumericBound{min:PAPER_CALIPER_MIN_MM,max:PAPER_CALIPER_MAX_MM,',
    );
    const layoutOpsRust = readFileSync(
      path.join(repoRoot, 'crates/quire-core/src/session/layout_ops.rs'),
      'utf8',
    );
    for (const src of [modelRust, layoutOpsRust]) {
      expect(src.replace(/\s+/g, '')).toContain(
        'BOUNDS.imposition.paper_caliper_mm.check("paper_caliper_mm",',
      );
    }
  });
});
