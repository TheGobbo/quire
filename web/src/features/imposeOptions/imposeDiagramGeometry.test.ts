import { describe, expect, it } from 'vitest';
import type { ImpositionFormat, ImpositionSpec, LightTableGeometry } from '@/client/types';
import { makeTestVolumeSettings, TEST_CONTRACT_BOUNDS } from '@/state/store/testFixtures';
import { createDiagramScale } from '@/ui/diagram';
import {
  buildImposeScaleSpecs,
  computeSchematicDuplexShift,
  computeSchematicSewingStations,
  computeSheetDiagramGeo,
  IMPOSE_SHEET_LONG,
  sampleBifoliumLadder,
} from './imposeDiagramGeometry';

const bounds = TEST_CONTRACT_BOUNDS.imposition;
const specs = buildImposeScaleSpecs(bounds);
const DESKTOP_BOX = { w: 640, h: 440 };
const PHONE_BOX = { w: 342, h: 191 };

function baseImp(overrides: Partial<ImpositionSpec> = {}): ImpositionSpec {
  return {
    ...makeTestVolumeSettings().imposition,
    ...overrides,
  };
}

describe('Impose schematic diagram geometry invariants', () => {
  it('binds every scale spec max directly to ContractBounds and keeps scaling strictly monotonic', () => {
    expect(specs.sheetMargin.max).toBe(bounds.sheet_margin_mm.max);
    expect(specs.creep.max).toBe(bounds.creep_mm.max);
    expect(specs.creepEdge.max).toBe(bounds.creep_mm.max);
    expect(specs.caliper.max).toBe(bounds.paper_caliper_mm.max);
    expect(specs.tape.max).toBe(bounds.sewing_tape_width_mm.max);
    expect(specs.sewInset.max).toBe(bounds.sewing_margin_mm.max);

    for (const box of [DESKTOP_BOX, PHONE_BOX]) {
      const scale = createDiagramScale(box, IMPOSE_SHEET_LONG, 210);
      for (const spec of Object.values(specs)) {
        expect(scale.scaled(spec, 0)).toBe(0);
        const low = scale.scaled(spec, spec.max * 0.05);
        const mid = scale.scaled(spec, spec.max * 0.4);
        const high = scale.scaled(spec, spec.max);
        expect(low).toBeGreaterThan(0);
        expect(mid).toBeGreaterThan(low);
        expect(high).toBeGreaterThan(mid);
      }
    }
  });

  it('produces valid non-overlapping cell boxes across every format, orientation, extreme sheet, and phone viewport', () => {
    const formats: ImpositionFormat[] = ['folio', 'quarto', 'octavo', 'sextodecimo'];
    const cases: Array<{ name: string; imp: ImpositionSpec; box: { w: number; h: number }; rotated: boolean }> = [
      ...formats.map((format) => ({
        name: `${format}-desktop`,
        imp: baseImp({ format, sheet_width_mm: 297, sheet_height_mm: 210, sheet_margin_mm: 10 }),
        box: DESKTOP_BOX,
        rotated: false,
      })),
      {
        name: 'custom-1000mm-max-margin-portrait',
        imp: baseImp({
          format: 'sextodecimo',
          sheet_width_mm: bounds.sheet_width_mm.min,
          sheet_height_mm: bounds.sheet_height_mm.max,
          sheet_margin_mm: bounds.sheet_margin_mm.max,
        }),
        box: PHONE_BOX,
        rotated: true,
      },
    ];

    for (const c of cases) {
      const g = computeSheetDiagramGeo(c.imp, null, null, c.box, specs, { rotated: c.rotated });
      expect(Math.max(g.W, g.H), c.name).toBeCloseTo(IMPOSE_SHEET_LONG, 4);
      expect(g.cells.length, c.name).toBe(g.cols * g.rows);
      for (const cell of g.cells) {
        expect(cell.rect.w, `${c.name}:${cell.key}`).toBeGreaterThan(0);
        expect(cell.rect.h, `${c.name}:${cell.key}`).toBeGreaterThan(0);
        expect(cell.rect.l, `${c.name}:${cell.key}`).toBeGreaterThanOrEqual(g.mg - 0.01);
        expect(cell.rect.l + cell.rect.w, `${c.name}:${cell.key}`).toBeLessThanOrEqual(
          g.W - g.mg + 0.01,
        );
        expect(cell.rect.t, `${c.name}:${cell.key}`).toBeGreaterThanOrEqual(g.mg - 0.01);
        expect(cell.rect.t + cell.rect.h, `${c.name}:${cell.key}`).toBeLessThanOrEqual(
          g.H - g.mg + 0.01,
        );
      }
    }
  });

  it('keeps duplex X and Y shifts strictly independent, zero at zero, and aligned to core shift signs', () => {
    const scale = createDiagramScale(DESKTOP_BOX, IMPOSE_SHEET_LONG, 210);
    const lightTable: LightTableGeometry = {
      front: {
        sheet_w: 297,
        sheet_h: 210,
        cols: 2,
        rows: 1,
        margin: 0,
        rotate_180: false,
        off_x: 0,
        off_y: 0,
        vertical_folds: [148.5],
        horizontal_folds: [],
        cells: [],
        marks: {
          fold: [],
          trim: [],
          spine_bounds: [],
          collation: [],
          sewing_lines: [],
          sewing_dots: [],
        },
      },
      back: [],
      shift_per_offset_x: -1,
      shift_per_offset_y: 1,
    };

    const zero = computeSchematicDuplexShift(
      baseImp({ back_offset_x_mm: 0, back_offset_y_mm: 0 }),
      lightTable,
      1,
      scale,
      specs,
      20,
    );
    expect(zero.hasOffset).toBe(false);
    expect(zero.dx).toBe(0);
    expect(zero.dy).toBe(0);

    // Stepping X only must never move Y, and must honor shift_per_offset_x = -1.
    const xSmall = computeSchematicDuplexShift(
      baseImp({ back_offset_x_mm: 0.25, back_offset_y_mm: 0 }),
      lightTable,
      1,
      scale,
      specs,
      20,
    );
    const xLarge = computeSchematicDuplexShift(
      baseImp({ back_offset_x_mm: 5, back_offset_y_mm: 0 }),
      lightTable,
      1,
      scale,
      specs,
      20,
    );
    expect(xSmall.dy).toBe(0);
    expect(xLarge.dy).toBe(0);
    expect(xSmall.dx).toBeLessThan(0);
    expect(xLarge.dx).toBeLessThan(xSmall.dx);
    expect(Math.abs(xLarge.dx)).toBeLessThanOrEqual(20.001);

    // Stepping Y only must never move X, and positive shift_per_offset_y moves up (negative SVG Y).
    const yPos = computeSchematicDuplexShift(
      baseImp({ back_offset_x_mm: 0, back_offset_y_mm: 2 }),
      lightTable,
      1,
      scale,
      specs,
      20,
    );
    expect(yPos.dx).toBe(0);
    expect(yPos.dy).toBeLessThan(0);
  });

  it('keeps sewing stations inside the fold and clear of adjacent tape pairs even at max station counts', () => {
    const imp = baseImp({
      sheet_width_mm: 210,
      sheet_height_mm: 297,
      sewing_marks: {
        mode: 'spine_outside',
        style: 'crosshair',
        stations: bounds.sewing_stations.max,
        margin_mm: bounds.sewing_margin_mm.min,
        tape_width_mm: bounds.sewing_tape_width_mm.max,
      },
    });
    const g = computeSheetDiagramGeo(imp, null, null, PHONE_BOX, specs);
    const foldLen = g.H - 2 * g.mg;
    const sew = computeSchematicSewingStations(
      imp.sewing_marks!,
      g.mg,
      foldLen,
      0,
      g.realH - 2 * g.realMargin,
      g.scale,
      specs,
    );
    // 2 outer kettle stations + 2 paired holes per interior tape station.
    expect(sew.ys.length).toBe(2 + (bounds.sewing_stations.max - 2) * 2);
    // All stations stay strictly inside the fold endpoints and strictly increasing.
    for (let i = 0; i < sew.ys.length; i++) {
      expect(sew.ys[i]).toBeGreaterThan(g.mg);
      expect(sew.ys[i]).toBeLessThan(g.H - g.mg);
      if (i > 0) {
        expect(sew.ys[i]).toBeGreaterThan(sew.ys[i - 1]);
      }
    }
    // A tape pair never touches the next pair, even when the tape's floor beats its ceiling.
    const pitch = (foldLen - 2 * sew.inset) / (bounds.sewing_stations.max - 1);
    expect(sew.tapeDrawn).toBeLessThan(pitch);
    expect(sew.small).toBe(true);
  });

  it('samples bifolium ladders preserving outermost and innermost leaves cleanly', () => {
    expect(sampleBifoliumLadder([0, 0.1, 0.2, 0.3], 5)).toEqual([0, 1, 2, 3]);
    const big = Array.from({ length: 16 }, (_, i) => i * 0.1);
    const sampled = sampleBifoliumLadder(big, 5);
    expect(sampled).toHaveLength(5);
    expect(sampled[0]).toBe(0);
    expect(sampled[sampled.length - 1]).toBe(15);
    for (let i = 1; i < sampled.length; i++) expect(sampled[i]).toBeGreaterThan(sampled[i - 1]);
  });
});
