import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';
import { testCatalogs } from '@/i18n/testCatalogs';
import {
  caliperFromStack,
  caliperStackNote,
  DEFAULT_PAPER_CALIPER_MM,
  DEFAULT_STACK_SHEETS,
  stackHeightForCaliper,
} from './caliperStack';

const SAVED = { min: 0.04, max: 0.4, default: 0.105 };
const PREVIEW = { min: 0.01, max: 2, default: 0.105 };
const CORE_BOUNDS = { paper_caliper_mm: SAVED, preview_caliper_mm: PREVIEW };

describe('caliperStack', () => {
  it('computes single-sheet caliper from a ream or stack to 0.001 mm precision', () => {
    expect(caliperFromStack(51.5, 500, CORE_BOUNDS)).toEqual({ caliperMm: 0.103, range: 'saved' });
    expect(caliperFromStack(52, 500, CORE_BOUNDS)).toEqual({ caliperMm: 0.104, range: 'saved' });
    expect(caliperFromStack(11, 100, CORE_BOUNDS)).toEqual({ caliperMm: 0.11, range: 'saved' });
    expect(caliperFromStack(4, 100, CORE_BOUNDS)).toEqual({ caliperMm: SAVED.min, range: 'saved' });
    expect(caliperFromStack(40, 100, CORE_BOUNDS)).toEqual({ caliperMm: SAVED.max, range: 'saved' });
  });

  it('separates stock a book saves from stock only a preview draws and from neither', () => {
    for (const [stackMm, caliperMm, range] of [
      [0.9, 0.009, 'refused'],
      [1, PREVIEW.min, 'preview'],
      [3.9, 0.039, 'preview'],
      [40.1, 0.401, 'preview'],
      [60, 0.6, 'preview'],
      [200, PREVIEW.max, 'preview'],
      [200.1, 2.001, 'refused'],
    ] as const) {
      const result = caliperFromStack(stackMm, 100, CORE_BOUNDS);
      expect(result).toEqual({ caliperMm, range });
      const note = caliperStackNote(result!, CORE_BOUNDS, testCatalogs[0].i18n);
      expect(note.error).toBe(range === 'refused');
    }
  });

  it('names the saved range beside a trial and the preview range beside a refused value', () => {
    for (const { i18n } of testCatalogs) {
      const num = (n: number) => i18n.formatNumber(n, 2, 2);
      const trial = caliperStackNote({ caliperMm: 0.6, range: 'preview' }, CORE_BOUNDS, i18n).text;
      for (const n of [0.6, SAVED.min, SAVED.max]) expect(trial).toContain(num(n));
      const refused = caliperStackNote({ caliperMm: 3, range: 'refused' }, CORE_BOUNDS, i18n).text;
      for (const n of [3, PREVIEW.min, PREVIEW.max]) expect(refused).toContain(num(n));
    }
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
    expect(boundConst('PREVIEW_CALIPER_MIN_MM')).toBe(PREVIEW.min);
    expect(boundConst('PREVIEW_CALIPER_MAX_MM')).toBe(PREVIEW.max);
    expect(boundConst('PAPER_CALIPER_MIN_MM')).toBe(SAVED.min);
    expect(boundConst('PAPER_CALIPER_MAX_MM')).toBe(SAVED.max);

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
