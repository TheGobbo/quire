import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { afterAll, beforeAll, describe, expect, it } from 'vitest';
import type {
  ImpositionFormat,
  ImpositionPreviewQuery,
  ImpositionPreviewResult,
  ImpositionSpec,
  SheetGeometry,
} from '@/client/types';
import { makeTestVolumeSettings, TEST_CONTRACT_BOUNDS } from '@/state/store/testFixtures';
import { createDiagramScale } from '@/ui/diagram';
import { initSync, WasmQuireSession } from '@/wasm-pkg/quire_wasm.js';
import {
  blockNumberFits,
  buildImposeScaleSpecs,
  computeCreepEdge,
  computeSchematicDuplexShift,
  computeSchematicSewingStations,
  computeSheetDiagramGeo,
  IMPOSE_SHEET_LONG,
  lineRect,
  mapMarkLines,
  markHitRects,
  type SheetDiagramGeo,
  sampleBifoliumLadder,
} from './imposeDiagramGeometry';

const WEB_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../..');
const bounds = TEST_CONTRACT_BOUNDS.imposition;
const specs = buildImposeScaleSpecs(bounds);
const DESKTOP_BOX = { w: 640, h: 440 };
const PHONE_BOX = { w: 342, h: 191 };
const FORMATS: ImpositionFormat[] = ['folio', 'quarto', 'octavo', 'sextodecimo'];

function baseImp(overrides: Partial<ImpositionSpec> = {}): ImpositionSpec {
  return {
    ...makeTestVolumeSettings().imposition,
    ...overrides,
  };
}

let session: WasmQuireSession;

beforeAll(() => {
  initSync({ module: readFileSync(path.join(WEB_ROOT, 'src/wasm-pkg/quire_wasm_bg.wasm')) });
  session = new WasmQuireSession();
});

afterAll(() => {
  session.free();
});

/** The imposition result received by Studio, including the real shift per bifolium. */
function corePreview(spec: ImpositionSpec, query: ImpositionPreviewQuery = {}): ImpositionPreviewResult {
  return JSON.parse(
    session.execute_command(
      JSON.stringify({
        preview_imposition: {
          spec,
          query: { logical_pages: 128, source_page_w_mm: 105, source_page_h_mm: 148, ...query },
        },
      }),
    ),
  ) as ImpositionPreviewResult;
}

function coreSheet(spec: ImpositionSpec, query: ImpositionPreviewQuery = {}): SheetGeometry {
  return corePreview(spec, query).sheet;
}

const near = (a: number, b: number) => Math.abs(a - b) < 1e-6;

/** The drawn vertical span of each cell row, top to bottom. */
function rowSpans(g: SheetDiagramGeo): Array<[number, number]> {
  const rows = new Map<number, [number, number]>();
  for (const c of g.cells) {
    const prev = rows.get(c.row);
    const top = c.rect.t;
    const bottom = c.rect.t + c.rect.h;
    rows.set(c.row, prev ? [Math.min(prev[0], top), Math.max(prev[1], bottom)] : [top, bottom]);
  }
  return [...rows.values()];
}

describe('Impose schematic diagram geometry invariants', () => {
  it('keeps room for every digit and turns the label with its block at any zoom', () => {
    for (const box of [PHONE_BOX, DESKTOP_BOX]) {
      const scale = createDiagramScale(box, IMPOSE_SHEET_LONG, 210);
      for (const framed of [false, true]) {
        let previous = 0;
        for (const label of [1, 10, 100, 1000, 10000]) {
          const fits = (angle: number, w: number, h: number) =>
            blockNumberFits({ label, angle }, scale, scale.u(w), scale.u(h), framed);
          const widths = Array.from({ length: 64 }, (_, i) => i + 1);
          const first = widths.find((w) => fits(0, w, 24))!;
          expect(first).toBeGreaterThan(previous);
          previous = first;
          for (const angle of [0, 90, 180, 270]) {
            const turned = angle === 90 || angle === 270;
            expect(widths.map((w) => turned ? fits(angle, 24, w) : fits(angle, w, 24)))
              .toEqual(widths.map((w) => w >= first));
          }
        }
      }
    }
  });

  it('binds every scale spec max directly to ContractBounds and keeps scaling strictly monotonic', () => {
    expect(specs.sheetMargin.max).toBe(bounds.sheet_margin_mm.max);
    expect(specs.creep.max).toBe(bounds.creep_mm.max);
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

  it('keeps every core cell inside the drawn margin across every format, extreme sheet, and phone viewport', () => {
    const cases: Array<{ name: string; imp: ImpositionSpec; box: { w: number; h: number }; rotated: boolean }> = [
      ...FORMATS.map((format) => ({
        name: `${format}-desktop`,
        imp: baseImp({ format, sheet_width_mm: 420, sheet_height_mm: 297, sheet_margin_mm: 10 }),
        box: DESKTOP_BOX,
        rotated: false,
      })),
      {
        name: 'sextodecimo-max-margin-portrait-phone',
        imp: baseImp({
          format: 'sextodecimo',
          sheet_width_mm: 600,
          sheet_height_mm: bounds.sheet_height_mm.max,
          sheet_margin_mm: bounds.sheet_margin_mm.max,
        }),
        box: PHONE_BOX,
        rotated: true,
      },
    ];

    for (const c of cases) {
      const model = coreSheet(c.imp);
      const g = computeSheetDiagramGeo(c.imp, model, c.box, specs, { rotated: c.rotated });
      expect(Math.max(g.W, g.H), c.name).toBeCloseTo(IMPOSE_SHEET_LONG, 4);
      expect(g.cells.length, c.name).toBe(model.cells.filter((cell) => cell.w > 0 && cell.h > 0).length);
      expect(g.vFolds.length, c.name).toBe(model.vertical_folds.length);
      expect(g.hFolds.length, c.name).toBe(model.horizontal_folds.length);
      for (const cell of g.cells) {
        expect(cell.rect.w, `${c.name}:${cell.key}`).toBeGreaterThan(0);
        expect(cell.rect.h, `${c.name}:${cell.key}`).toBeGreaterThan(0);
        expect(cell.rect.l, `${c.name}:${cell.key}`).toBeGreaterThanOrEqual(g.mg - 0.01);
        expect(cell.rect.l + cell.rect.w, `${c.name}:${cell.key}`).toBeLessThanOrEqual(g.W - g.mg + 0.01);
        expect(cell.rect.t, `${c.name}:${cell.key}`).toBeGreaterThanOrEqual(g.mg - 0.01);
        expect(cell.rect.t + cell.rect.h, `${c.name}:${cell.key}`).toBeLessThanOrEqual(g.H - g.mg + 0.01);
      }
    }
  });

  it('draws only the paper until the engine replies', () => {
    const g = computeSheetDiagramGeo(baseImp({ format: 'sextodecimo' }), null, DESKTOP_BOX, specs);
    expect(g.cells).toHaveLength(0);
    expect(g.vFolds).toHaveLength(0);
    expect(g.hFolds).toHaveLength(0);
  });

  it('maps printed content through the side transform: 180 degree turn and back offset', () => {
    const model: SheetGeometry = {
      sheet_w: 297,
      sheet_h: 210,
      cols: 2,
      rows: 1,
      margin: 0,
      rotate_180: false,
      off_x: 3.5,
      off_y: -2,
      cells: [],
      vertical_folds: [148.5],
      horizontal_folds: [],
      marks: { fold: [], trim: [], spine_bounds: [], collation: [], sewing_lines: [], sewing_dots: [] },
    };
    const imp = baseImp({ sheet_margin_mm: 0 });
    const upright = computeSheetDiagramGeo(imp, model, DESKTOP_BOX, specs);
    const k = upright.K;
    expect(upright.printX(10)).toBeCloseTo((10 + 3.5) * k, 6);
    expect(upright.printY(20)).toBeCloseTo(upright.H - (20 - 2) * k, 6);
    const turned = computeSheetDiagramGeo(imp, { ...model, rotate_180: true }, DESKTOP_BOX, specs);
    expect(turned.printX(10)).toBeCloseTo((297 - 3.5 - 10) * k, 6);
    expect(turned.printY(20)).toBeCloseTo(turned.H - (210 + 2 - 20) * k, 6);
    // Folds are paper features: the print transform never moves them.
    expect(turned.vFolds[0]).toBeCloseTo(148.5 * k, 6);
    // The light table draws its faces upright.
    const lightTable = computeSheetDiagramGeo(imp, { ...model, rotate_180: true }, DESKTOP_BOX, specs, {
      applySheetRotate180: false,
    });
    expect(lightTable.printX(10)).toBeCloseTo(10 * k, 6);
  });

  it('moves front pages by the print correction as the core prints them', () => {
    const plain = baseImp({ sheet_width_mm: 297, sheet_height_mm: 210, sheet_margin_mm: 0 });
    const shifted = { ...plain, print_offset_x_mm: 2, print_offset_y_mm: -1.5 };
    const front = coreSheet(shifted);
    expect([front.off_x, front.off_y]).toEqual([2, -1.5]);
    const before = computeSheetDiagramGeo(plain, coreSheet(plain), DESKTOP_BOX, specs);
    const after = computeSheetDiagramGeo(shifted, front, DESKTOP_BOX, specs);
    expect(after.cells.length).toBeGreaterThan(0);
    after.cells.forEach((cell, i) => {
      expect(cell.rect.l - before.cells[i].rect.l).toBeCloseTo(2 * after.K, 6);
      expect(cell.rect.t - before.cells[i].rect.t).toBeCloseTo(1.5 * after.K, 6);
    });
    // The back keeps its offset relative to the front, so it undoes the front's X correction.
    const back = coreSheet(shifted, { is_back: true });
    expect([back.off_x, back.off_y]).toEqual([-2, -1.5]);
  });

  it('places every printed mark where the core prints it, for every format, direction, and sewing mode', () => {
    const modes = ['spine_outside', 'signature_center', 'all_folios'] as const;
    for (const format of FORMATS) {
      for (const direction of ['ltr', 'rtl'] as const) {
        for (const mode of modes) {
          const name = `${format}-${direction}-${mode}`;
          const imp = baseImp({
            format,
            page_direction: direction,
            sheet_width_mm: 420,
            sheet_height_mm: 297,
            sheet_margin_mm: 5,
            sheets_per_signature: 1,
            fold_marks: true,
            trim_marks: true,
            spine_bounds_marks: true,
            collation_marks: true,
            sewing_marks: { mode, stations: 5, margin_mm: 10, tape_width_mm: 10, style: 'crosshair' },
          });
          // Signature-centre sewing prints on whichever side holds the centrefold.
          const front = coreSheet(imp);
          const model = front.marks.sewing_dots.length > 0 ? front : coreSheet(imp, { is_back: true });
          const g = computeSheetDiagramGeo(imp, model, DESKTOP_BOX, specs);
          expect(model.marks.fold.length, name).toBeGreaterThan(0);
          expect(model.marks.trim.length, name).toBeGreaterThan(0);
          expect(model.marks.sewing_dots.length, name).toBeGreaterThan(0);

          // A sewing station sits on a drawn fold and inside one page row, as the core prints it.
          const sewingLayout = computeSchematicSewingStations(model.marks, imp.sewing_marks!, g, specs);
          const coreXs = new Set(model.marks.sewing_dots.map((d) => g.printX(d.x + d.w / 2).toFixed(6)));
          const rows = rowSpans(g);
          for (const st of sewingLayout.stations) {
            expect(coreXs.has(st.x.toFixed(6)), name).toBe(true);
            expect(g.vFolds.some((fx) => near(fx, st.x)), name).toBe(true);
            expect(rows.some(([top, bottom]) => st.y > top && st.y < bottom), name).toBe(true);
          }
          if (mode === 'spine_outside' && sewingLayout.stations.length > 0) {
            const inOneRow = rows.some(([top, bottom]) =>
              sewingLayout.stations.every((st) => st.y > top && st.y < bottom),
            );
            expect(inOneRow, name).toBe(true);
          }
          expect(sewingLayout.tapeFloored, name).toBe(false);

          // Fold marks stand on the drawn folds.
          for (const l of mapMarkLines(model.marks.fold, g, 0)) {
            const onFold =
              (near(l.x1, l.x2) && g.vFolds.some((fx) => near(fx, l.x1))) ||
              (near(l.y1, l.y2) && g.hFolds.some((fy) => near(fy, l.y1)));
            expect(onFold, name).toBe(true);
          }

          // Trim marks stand at the outer corners of the page block, never on an inner fold.
          const left = Math.min(...g.cells.map((c) => c.rect.l));
          const right = Math.max(...g.cells.map((c) => c.rect.l + c.rect.w));
          const top = Math.min(...g.cells.map((c) => c.rect.t));
          const bottom = Math.max(...g.cells.map((c) => c.rect.t + c.rect.h));
          for (const l of mapMarkLines(model.marks.trim, g, 0)) {
            const onEdge = near(l.x1, l.x2)
              ? near(l.x1, left) || near(l.x1, right)
              : near(l.y1, top) || near(l.y1, bottom);
            expect(onEdge, name).toBe(true);
          }
        }
      }
    }
  });

  it('merges overlapping mark hit areas and keeps separate marks apart', () => {
    const cross = [
      { l: 10, t: 9, w: 0, h: 2 },
      { l: 9, t: 10, w: 2, h: 0 },
    ];
    const far = { l: 100, t: 10, w: 0, h: 2 };
    const rects = markHitRects([...cross, far], 2);
    expect(rects).toHaveLength(2);
    expect(rects[0]).toEqual({ l: 7, t: 7, w: 6, h: 6 });
    expect(rects[1]).toEqual({ l: 98, t: 8, w: 4, h: 6 });
    expect(markHitRects([], 2)).toEqual([]);
  });

  it('splits close targets along a fold without shrinking their free sides', () => {
    for (const gap of [0.25, 1, 3, 10, 24]) {
      const tick = { l: 10, t: 0, w: 0, h: 6 };
      const block = { l: 8, t: 6 + gap, w: 4, h: 8 };
      const [upper] = markHitRects([tick], 8, [block]);
      const [lower] = markHitRects([block], 8, [tick]);
      expect(upper.t + upper.h).toBeLessThanOrEqual(lower.t);
      expect(upper.t).toBe(-8);
      expect(lower.t + lower.h).toBe(block.t + block.h + 8);
    }
  });

  it('grows a short stroke about its midpoint and keeps a long one as printed', () => {
    const model = coreSheet(baseImp({ format: 'octavo', fold_marks: true }));
    const g = computeSheetDiagramGeo(baseImp(), model, PHONE_BOX, specs);
    const minLen = g.scale.u(6);
    const raw = mapMarkLines(model.marks.fold, g, 0);
    const floored = mapMarkLines(model.marks.fold, g, minLen);
    floored.forEach((l, i) => {
      const r = lineRect(raw[i]);
      const f = lineRect(l);
      expect(Math.hypot(f.w, f.h)).toBeGreaterThanOrEqual(minLen - 1e-6);
      expect(f.l + f.w / 2).toBeCloseTo(r.l + r.w / 2, 6);
      expect(f.t + f.h / 2).toBeCloseTo(r.t + r.h / 2, 6);
    });
  });

  it('keeps duplex X and Y shifts independent, zero at zero, and aligned to the core translations', () => {
    const scale = createDiagramScale(DESKTOP_BOX, IMPOSE_SHEET_LONG, 210);
    const shiftOf = (offsets: Partial<ImpositionSpec>) => {
      const imp = baseImp({ sheet_width_mm: 297, sheet_height_mm: 210, ...offsets });
      const lightTable = corePreview(imp, { include_light_table: true }).light_table!;
      return computeSchematicDuplexShift(lightTable.front, lightTable, 1, scale, specs, 20);
    };

    const zero = shiftOf({});
    expect(zero.hasOffset).toBe(false);
    expect(zero.k).toBe(1);
    expect([zero.front, zero.back]).toEqual([{ dx: 0, dy: 0 }, { dx: 0, dy: 0 }]);

    // A back offset moves only the back pages: +X to the left seen through the paper, +Y up.
    const xSmall = shiftOf({ back_offset_x_mm: 0.25 });
    const xLarge = shiftOf({ back_offset_x_mm: 5 });
    for (const s of [xSmall, xLarge]) {
      expect(s.front).toEqual({ dx: 0, dy: 0 });
      expect(s.back.dy).toBe(0);
    }
    expect(xSmall.back.dx).toBeLessThan(0);
    expect(xLarge.back.dx).toBeLessThan(xSmall.back.dx);
    expect(Math.abs(xLarge.back.dx)).toBeLessThanOrEqual(20.001);
    const yBack = shiftOf({ back_offset_y_mm: 2 });
    expect(yBack.back.dx).toBe(0);
    expect(yBack.back.dy).toBeLessThan(0);

    // The print correction moves both faces together: right for +X, up for +Y.
    for (const [x, y] of [[2, 0], [0, -1.5], [2, -1.5], [-5, 5]]) {
      const s = shiftOf({ print_offset_x_mm: x, print_offset_y_mm: y });
      expect(s.hasOffset).toBe(true);
      expect(Math.sign(s.front.dx)).toBe(Math.sign(x));
      expect(Math.sign(s.front.dy)).toBe(-Math.sign(y) + 0);
      expect(s.back.dx).toBeCloseTo(s.front.dx, 9);
      expect(s.back.dy).toBeCloseTo(s.front.dy, 9);
    }

    // With both set, each axis keeps one factor: the faces part by the back offset's share.
    const both = shiftOf({ print_offset_x_mm: 2, print_offset_y_mm: -1.5, back_offset_x_mm: 1, back_offset_y_mm: 3 });
    const perX = both.front.dx / 2;
    const perY = -both.front.dy / -1.5;
    expect(perX).toBeGreaterThan(0);
    expect(perY).toBeGreaterThan(0);
    expect(both.back.dx - both.front.dx).toBeCloseTo(-1 * perX, 9);
    expect(both.back.dy - both.front.dy).toBeCloseTo(-3 * perY, 9);
  });

  it.each([
    { margin_mm: 40, tape_width_mm: 12, centres: [40, 50, 60], holes: [40, 44, 56, 60] },
    { margin_mm: 20, tape_width_mm: 18, centres: [20, 40, 60, 80], holes: [20, 31, 49, 51, 69, 80] },
    { margin_mm: 10, tape_width_mm: 0, centres: [10, 50, 90], holes: [10, 50, 90] },
    { margin_mm: 10, tape_width_mm: 12, centres: [10, 90], holes: [10, 90] },
  ])('matches the printed holes at $margin_mm mm inset and $tape_width_mm mm tape', ({
    margin_mm, tape_width_mm, centres, holes,
  }) => {
    const sewing = {
      mode: 'spine_outside' as const,
      style: 'crosshair' as const,
      stations: centres.length,
      margin_mm,
      tape_width_mm,
    };
    const imp = baseImp({ sewing_marks: sewing });
    const { sheet, summary } = corePreview(imp, { source_page_w_mm: 70, source_page_h_mm: 100 });
    expect(summary.sewing_layout).toEqual({
      spine_height_mm: 100,
      station_centres_mm: centres,
      tape_width_mm: centres.length === 2 ? 0 : tape_width_mm,
    });
    const tail = sheet.cells[0].y;
    const g = computeSheetDiagramGeo(imp, sheet, DESKTOP_BOX, specs);
    const drawn = computeSchematicSewingStations(sheet.marks, sewing, g, specs);
    expect(drawn.stations).toHaveLength(holes.length);
    for (const [i, offset] of holes.entries()) {
      const dot = sheet.marks.sewing_dots[i];
      expect(dot.y + dot.h / 2).toBeCloseTo(tail + offset);
      expect(sheet.marks.sewing_lines[i].y1).toBeCloseTo(tail + offset);
      expect(drawn.stations[i].y).toBeCloseTo(g.printY(tail + offset));
    }
  });

  it.each([
    { margin_mm: bounds.sewing_margin_mm.max, tape_width_mm: 0 },
    { margin_mm: bounds.sewing_margin_mm.min, tape_width_mm: bounds.sewing_tape_width_mm.max },
  ])('warns and omits impossible marks at $margin_mm mm inset and $tape_width_mm mm tape', (values) => {
    const sewing = {
      mode: 'all_folios' as const,
      style: 'crosshair' as const,
      stations: bounds.sewing_stations.max,
      ...values,
    };
    const imp = baseImp({ format: 'sextodecimo', sewing_marks: sewing });
    const { sheet, summary, structured_warnings } = corePreview(imp);
    expect(summary.sewing_layout ?? null).toBeNull();
    expect(structured_warnings).toContainEqual(expect.objectContaining({
      code: 'sewing_marks_suppressed',
      detail: { kind: 'sewing_marks_suppressed' },
      informational: false,
    }));
    expect(sheet.marks.sewing_lines).toHaveLength(0);
    expect(sheet.marks.sewing_dots).toHaveLength(0);
    const g = computeSheetDiagramGeo(imp, sheet, PHONE_BOX, specs);
    expect(computeSchematicSewingStations(sheet.marks, sewing, g, specs).stations).toHaveLength(0);
  });

  it('keeps adjacent tape pairs in order even when the preferred spacing exceeds the page row', () => {
    for (const format of FORMATS) {
      const sewing = {
        mode: 'all_folios' as const,
        style: 'crosshair' as const,
        stations: bounds.sewing_stations.max,
        margin_mm: 12,
        tape_width_mm: 1,
      };
      const imp = baseImp({ format, sewing_marks: sewing });
      const model = coreSheet(imp);
      const g = computeSheetDiagramGeo(imp, model, { w: 280, h: 110 }, specs);
      const drawn = computeSchematicSewingStations(model.marks, sewing, g, specs);
      expect(drawn.stations.length, format).toBeGreaterThan(0);
      expect(drawn.tapeFloored, format).toBe(true);
      for (let i = 1; i < drawn.stations.length; i++) {
        const a = drawn.stations[i - 1];
        const b = drawn.stations[i];
        if (a.x === b.x) expect(a.y, format).toBeGreaterThan(b.y);
      }
    }
  });

  it('widens a narrow tape pair to the tape floor without moving its centre or losing a station', () => {
    const sewing = {
      mode: 'spine_outside' as const,
      style: 'crosshair' as const,
      stations: bounds.sewing_stations.max,
      margin_mm: bounds.sewing_margin_mm.min,
      tape_width_mm: 1,
    };
    const imp = baseImp({ format: 'folio', sheet_width_mm: 297, sheet_height_mm: 210, sewing_marks: sewing });
    const model = coreSheet(imp);
    const g = computeSheetDiagramGeo(imp, model, PHONE_BOX, specs);
    const layout = computeSchematicSewingStations(model.marks, sewing, g, specs);
    const truth = computeSchematicSewingStations(model.marks, { ...sewing, tape_width_mm: 0 }, g, specs);
    // 2 kettle stations + 2 paired holes per inner tape station.
    expect(layout.stations).toHaveLength(2 + (bounds.sewing_stations.max - 2) * 2);
    expect(layout.tapeFloored).toBe(true);
    expect(layout.small).toBe(true);
    const ys = layout.stations.map((st) => st.y);
    const trueYs = truth.stations.map((st) => st.y);
    expect(ys[0]).toBeCloseTo(trueYs[0], 6);
    expect(ys[ys.length - 1]).toBeCloseTo(trueYs[trueYs.length - 1], 6);
    for (let i = 1; i < ys.length - 1; i += 2) {
      expect(Math.abs(ys[i + 1] - ys[i])).toBeGreaterThanOrEqual(g.scale.u(specs.tape.lo) - 1e-6);
      expect((ys[i] + ys[i + 1]) / 2).toBeCloseTo((trueYs[i] + trueYs[i + 1]) / 2, 6);
    }
  });

  it('keeps the folds fixed as compensation draws the ink inward to the outer text edge', () => {
    for (const format of FORMATS) {
      for (const caliper of [bounds.paper_caliper_mm.min, 0.105, bounds.paper_caliper_mm.max]) {
        const edge = (creep: number | 'auto') => {
          const imp = baseImp({
            format,
            sheets_per_signature: 3,
            creep_mode: creep === 'auto' ? 'auto' : 'manual',
            creep_mm: creep === 'auto' ? 0 : creep,
          });
          const { bifolium_creep_mm } = corePreview(imp, { caliper_mm: caliper });
          return computeCreepEdge(bifolium_creep_mm, caliper, specs.caliper);
        };
        const flat = edge(0);
        const auto = edge('auto');
        const max = edge(bounds.creep_mm.max);
        expect(flat.leaves.length).toBeGreaterThan(1);
        expect(auto.leaves).toHaveLength(flat.leaves.length);
        for (const [i, leaf] of flat.leaves.entries()) {
          const aligned = auto.leaves[i];
          const excessive = max.leaves[i];
          expect(leaf.shift).toBe(0);
          expect(aligned.radius).toBe(leaf.radius);
          expect(aligned.edge).toBe(leaf.edge);
          expect(excessive.edge).toBe(leaf.edge);
          expect(aligned.inkEnd - aligned.shift).toBeCloseTo(flat.guideX, 6);
          expect(excessive.shift).toBeGreaterThanOrEqual(aligned.shift);
          expect(excessive.inkStart - excessive.shift).toBeGreaterThanOrEqual(flat.spineX);
          if (i > 0) {
            expect(leaf.radius).toBeLessThan(flat.leaves[i - 1].radius);
            expect(leaf.edge).toBeGreaterThan(flat.leaves[i - 1].edge);
            expect(leaf.inkEnd).toBeGreaterThan(flat.guideX);
          }
        }
      }
    }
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
