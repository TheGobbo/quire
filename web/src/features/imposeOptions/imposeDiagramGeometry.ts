import type {
  ContractBounds,
  ImpositionSpec,
  LightTableGeometry,
  MarkBox,
  MarkLine,
  PlacedCellGeometry,
  SewingMarksSpec,
  SheetGeometry,
  SheetMarksGeometry,
  ThroughCellGeometry,
} from '@/client/types';
import { printMm } from '@/features/printSummary';
import type { I18nContextValue } from '@/i18n';
import {
  createDiagramScale,
  DIAGRAM_DIM_PX,
  DIAGRAM_EDGE_PX,
  DIAGRAM_LABEL_PX,
  type DiagramScale,
  type DiagramScaleSpec,
  type DiagramStageBox,
  mapSchematic,
} from '@/ui/diagram';

/** Canonical long-side extent in schematic drawing units for every sheet size. */
export const IMPOSE_SHEET_LONG = 297;

/** Minimum visible part extent in CSS px (matches `ui/diagram` part floor). */
const DIAGRAM_PART_PX = 6;

export interface ImposeScaleSpecs {
  readonly sheetMargin: DiagramScaleSpec;
  readonly offset: DiagramScaleSpec;
  readonly creep: DiagramScaleSpec;
  readonly caliper: DiagramScaleSpec;
  readonly tape: DiagramScaleSpec;
  readonly sewInset: DiagramScaleSpec;
}

/**
 * Schematic scale specs bound directly to core `ContractBounds['imposition']` (zero hardcoded
 * domain maximums). `lo` is in CSS px, `hi` in drawing units, `max` from core bounds.
 */
export function buildImposeScaleSpecs(bounds: ContractBounds['imposition']): ImposeScaleSpecs {
  return {
    sheetMargin: {
      lo: DIAGRAM_DIM_PX,
      hi: 26,
      max: bounds.sheet_margin_mm.max,
      curve: 0.7,
    },
    offset: {
      lo: DIAGRAM_PART_PX,
      hi: 16,
      // The back's translation is its offset less the print correction.
      max:
        Math.max(bounds.back_offset_x_mm.max, bounds.back_offset_y_mm.max) +
        Math.max(bounds.print_offset_x_mm.max, bounds.print_offset_y_mm.max),
      curve: 0.5,
    },
    creep: {
      lo: DIAGRAM_DIM_PX,
      hi: 16,
      max: bounds.creep_mm.max,
      curve: 0.5,
    },
    caliper: {
      lo: DIAGRAM_PART_PX,
      hi: 9,
      max: bounds.paper_caliper_mm.max,
      curve: 1,
    },
    tape: {
      lo: 8,
      hi: 25,
      max: bounds.sewing_tape_width_mm.max,
      curve: 0.7,
    },
    sewInset: {
      lo: 12,
      hi: 100,
      max: bounds.sewing_margin_mm.max,
      curve: 1,
    },
  };
}

export interface SheetRect {
  readonly l: number;
  readonly t: number;
  readonly w: number;
  readonly h: number;
}

export interface SheetDiagramCell {
  readonly key: string;
  readonly col: number;
  readonly row: number;
  /** Source number, or null on an unprinted slot. */
  readonly label: number | null;
  readonly angle: number;
  readonly creepDxMm: number;
  readonly rect: SheetRect;
  readonly flatRect: SheetRect;
}

export interface SheetDiagramGeo {
  readonly realW: number;
  readonly realH: number;
  readonly realMargin: number;
  readonly K: number;
  readonly W: number;
  readonly H: number;
  readonly mg: number;
  readonly cols: number;
  readonly rows: number;
  readonly cw: number;
  readonly ch: number;
  /** Horizontal middle of the sheet. Parts anchor here; print marks never do. */
  readonly midX: number;
  readonly vFolds: readonly number[];
  readonly hFolds: readonly number[];
  readonly scale: DiagramScale;
  /** Available space before the sheet is turned for display. */
  readonly stage: DiagramStageBox;
  readonly cells: readonly SheetDiagramCell[];
  /** Maps a printed x (sheet mm) through the side's print transform to drawing units. */
  readonly printX: (x: number) => number;
  /** Maps a printed y (sheet mm, PDF y grows up) through the side's print transform. */
  readonly printY: (y: number) => number;
  /** Maps a paper rectangle (sheet mm, no print transform) to drawing units. */
  readonly paperRect: (x: number, y: number, w: number, h: number) => SheetRect;
}

// Compact paper digits use 6–7px in the serif face, dimension digits 7px in the UI face.
const DIGIT_PX = 7;

export const BLOCK_INSET = 0.14;

export function pageTextBlock(r: SheetRect): SheetRect {
  return {
    l: r.l + r.w * BLOCK_INSET,
    t: r.t + r.h * 0.12,
    w: r.w * (1 - 2 * BLOCK_INSET),
    h: r.h * 0.76,
  };
}

/** Reserve a line for the number and its turned baseline. Quarter turns exchange the axes. */
export function blockNumberFits(
  { angle, label }: Pick<SheetDiagramCell, 'angle' | 'label'>,
  scale: DiagramScale,
  width: number,
  height: number,
  framed = false,
): boolean {
  if (label === null) return true;
  const sideways = angle === 90 || angle === 270;
  // The sheet's paper-backed number has 2px padding per side. Ink outlines need 1px.
  const digits = String(label).length * DIGIT_PX + (framed ? DIAGRAM_EDGE_PX : 2);
  return width * scale.pz >= (sideways ? DIAGRAM_LABEL_PX : digits) &&
    height * scale.pz >= (sideways ? digits : DIAGRAM_LABEL_PX);
}

/**
 * The cell that stands for the page size on a face: page 1, which the figure marks, or else the
 * lowest page number the face prints. Null when every slot is blank.
 */
export function leadPageCell(cells: readonly SheetDiagramCell[]): SheetDiagramCell | null {
  let lead: SheetDiagramCell | null = null;
  for (const cell of cells) {
    if (cell.label !== null && (lead === null || cell.label < (lead.label ?? Infinity))) lead = cell;
  }
  return lead;
}

export function pageNumbers(cells: readonly SheetDiagramCell[]): string {
  return cells.map(({ label }) => label ?? '·').join(', ');
}

/** Keep the paper fixed. Leave the value in the linked field when no clear line fits. */
export function sheetDimension(
  { scale: { pz }, stage, W, H, cells }: SheetDiagramGeo,
  value: string,
  part?: { top: number; center?: number },
): { dimPlacement?: 'in' | 'under'; dimValue?: string } {
  const halfWidth = value.length * DIGIT_PX / 2 + DIAGRAM_EDGE_PX;
  const center = !part ? W * pz / 2 : part.center === undefined ? halfWidth : part.center * pz;
  const x = (stage.w - W * pz) / 2 + center;
  if (x < halfWidth || stage.w - x < halfWidth) return {};

  // Horizontal dimension lines are 8px from the part edge, with a 4px gap to the label.
  const room = (stage.h - H * pz) / 2;
  const inset = 3 * DIAGRAM_EDGE_PX + DIAGRAM_LABEL_PX / 2;
  if (!part && room >= inset + DIAGRAM_LABEL_PX / 2) {
    return { dimPlacement: 'under', dimValue: value };
  }
  const clear = (y: number) =>
    y + room >= DIAGRAM_LABEL_PX / 2 &&
    H * pz + room - y >= DIAGRAM_LABEL_PX / 2 &&
    cells.every(({ label, rect }) =>
      label === null || Math.abs(y - (rect.t + rect.h / 2) * pz) >= 1.5 * DIAGRAM_LABEL_PX,
    );
  const top = (part?.top ?? 0) * pz;
  if (clear(top + inset)) return { dimPlacement: 'in', dimValue: value };
  if (part && clear(top - DIAGRAM_EDGE_PX)) return { dimValue: value };
  return {};
}

/**
 * One sheet axis from millimetres to drawing units. The margin band is drawn at its schematic
 * width `mg`; the area inside it, and the band itself, stay linear, so a mark keeps its side of
 * the margin line and its true share of the printable area.
 */
function sheetAxis(real: number, realMargin: number, drawn: number, mg: number) {
  const innerReal = Math.max(1, real - 2 * realMargin);
  const innerDrawn = Math.max(1, drawn - 2 * mg);
  return (v: number): number => {
    if (realMargin > 0 && v < realMargin) return (v / realMargin) * mg;
    if (realMargin > 0 && v > real - realMargin) return drawn - ((real - v) / realMargin) * mg;
    return mg + ((v - realMargin) / innerReal) * innerDrawn;
  };
}

function cellAngleDeg(c: PlacedCellGeometry, rotateSheet180: boolean): number {
  return (c.quarter_turn * 90 + (c.rotate_180 !== rotateSheet180 ? 180 : 0) + 360) % 360;
}

/**
 * Maps a live engine `SheetGeometry` onto the schematic `ui/diagram/` coordinate space
 * (`LONG = 297` units on the sheet's long side). Until the engine replies (`model` is `null`) the
 * sheet is paper only: no cells, folds, or marks.
 */
export function computeSheetDiagramGeo(
  imp: ImpositionSpec,
  model: SheetGeometry | null,
  box: DiagramStageBox,
  specs: ImposeScaleSpecs,
  options: {
    rotated?: boolean;
    /**
     * Applies the side's PDF transform (180° turn and translation). Off for the light table,
     * which draws each face's translation schematically (`computeSchematicDuplexShift`).
     */
    applySheetRotate180?: boolean;
    fitBox?: DiagramStageBox;
  } = {},
): SheetDiagramGeo {
  const rotated = Boolean(options.rotated);
  const applyRot = options.applySheetRotate180 ?? true;

  const realW = Math.max(1, model?.sheet_w ?? imp.sheet_width_mm);
  const realH = Math.max(1, model?.sheet_h ?? imp.sheet_height_mm);
  const realMargin = Math.max(0, model?.margin ?? imp.sheet_margin_mm ?? 0);
  const cols = Math.max(1, model?.cols ?? 1);
  const rows = Math.max(1, model?.rows ?? 1);

  const K = IMPOSE_SHEET_LONG / Math.max(realW, realH);
  const W = realW * K;
  const H = realH * K;
  const scale = createDiagramScale(options.fitBox ?? box, rotated ? H : W, rotated ? W : H);

  const mg =
    realMargin > 0
      ? scale.scaled(specs.sheetMargin, realMargin, Math.min(W, H) * 0.12)
      : 0;
  const cw = Math.max(1, W - 2 * mg) / cols;
  const ch = Math.max(1, H - 2 * mg) / rows;

  const axisX = sheetAxis(realW, realMargin, W, mg);
  const axisY = sheetAxis(realH, realMargin, H, mg);
  const paperX = axisX;
  const paperY = (y: number) => H - axisY(y);

  // mirrors crates/quire-core/src/impose/render.rs (side CTM)
  const rotate180 = Boolean(applyRot && model?.rotate_180);
  const offX = applyRot ? (model?.off_x ?? 0) : 0;
  const offY = applyRot ? (model?.off_y ?? 0) : 0;
  const printX = (x: number) => paperX(rotate180 ? realW - offX - x : x + offX);
  const printY = (y: number) => paperY(rotate180 ? realH - offY - y : y + offY);

  const rectOf = (
    fx: (x: number) => number,
    fy: (y: number) => number,
    x: number,
    y: number,
    w: number,
    h: number,
  ): SheetRect => {
    const xa = fx(x);
    const xb = fx(x + w);
    const ya = fy(y);
    const yb = fy(y + h);
    return { l: Math.min(xa, xb), t: Math.min(ya, yb), w: Math.abs(xb - xa), h: Math.abs(yb - ya) };
  };
  const paperRect = (x: number, y: number, w: number, h: number) =>
    rectOf(paperX, paperY, x, y, w, h);

  const cells: SheetDiagramCell[] = (model?.cells ?? [])
    .filter((c) => c.w > 0 && c.h > 0)
    .map((c) => ({
      key: `${c.col}-${c.row}`,
      col: c.col,
      row: c.row,
      label: c.source_page,
      angle: cellAngleDeg(c, rotate180),
      creepDxMm: c.creep_dx_mm,
      rect: rectOf(printX, printY, c.x, c.y, c.w, c.h),
      flatRect: rectOf(printX, printY, c.page_x - c.creep_dx_mm, c.y, c.page_w, c.h),
    }));

  return {
    realW,
    realH,
    realMargin,
    K,
    W,
    H,
    mg,
    cols,
    rows,
    cw,
    ch,
    midX: W / 2,
    vFolds: (model?.vertical_folds ?? []).map(paperX),
    hFolds: (model?.horizontal_folds ?? []).map(paperY),
    scale,
    stage: rotated ? { w: box.h, h: box.w } : box,
    cells,
    printX,
    printY,
    paperRect,
  };
}

/**
 * Maps `LightTableGeometry.back` through-paper cells into the same schematic diagram space as the
 * front `SheetDiagramGeo` so zero back-offset prints exact registration.
 */
export function mapThroughCellsToDiagram(
  backCells: readonly ThroughCellGeometry[],
  g: SheetDiagramGeo,
): readonly SheetDiagramCell[] {
  return backCells
    .filter((c) => c.w > 0 && c.h > 0)
    .map((c, idx) => {
      const rect = g.paperRect(c.x, c.y, c.w, c.h);
      const angle = (c.quarter_turn * 90 + (c.rotate_180 ? 180 : 0) + 360) % 360;
      return {
        key: `back-${idx}-${c.label}`,
        col: 0,
        row: 0,
        label: c.source_page,
        angle,
        creepDxMm: 0,
        rect,
        flatRect: rect,
      };
    });
}

/** A printed mark stroke in drawing units, as the core places it. */
export interface DrawnMarkLine {
  readonly x1: number;
  readonly y1: number;
  readonly x2: number;
  readonly y2: number;
  /** Whether the PDF applies `mark_line_style` dashing to this stroke. */
  readonly styled: boolean;
}

/**
 * Maps the core's printed lines through the sheet's print transform. A stroke shorter than
 * `minLen` (drawing units) grows about its midpoint, so it stays visible on a small stage.
 */
export function mapMarkLines(
  lines: readonly MarkLine[],
  g: SheetDiagramGeo,
  minLen: number,
): DrawnMarkLine[] {
  return lines.map((l) => {
    const x1 = g.printX(l.x1);
    const y1 = g.printY(l.y1);
    const x2 = g.printX(l.x2);
    const y2 = g.printY(l.y2);
    const len = Math.hypot(x2 - x1, y2 - y1);
    if (len >= minLen || len === 0) return { x1, y1, x2, y2, styled: l.styled };
    const k = minLen / len / 2;
    const mx = (x1 + x2) / 2;
    const my = (y1 + y2) / 2;
    return {
      x1: mx - (x2 - x1) * k,
      y1: my - (y2 - y1) * k,
      x2: mx + (x2 - x1) * k,
      y2: my + (y2 - y1) * k,
      styled: l.styled,
    };
  });
}

/** Enlarge a collation block about its centre, leaving room for a nearby piercing point. */
export function mapMarkBoxes(
  boxes: readonly MarkBox[],
  g: SheetDiagramGeo,
  minW: number,
  minH: number,
  stations: readonly { x: number; y: number }[] = [],
): SheetRect[] {
  return boxes.map((b) => {
    const l = g.printX(b.x);
    const r = g.printX(b.x + b.w);
    const t = g.printY(b.y + b.h);
    const btm = g.printY(b.y);
    const cx = (l + r) / 2;
    const cy = (t + btm) / 2;
    let room = minH;
    for (const station of stations) {
      if (Math.abs(station.x - cx) > minW) continue;
      room = Math.min(room, 2 * (Math.abs(station.y - cy) - g.scale.u(3)));
    }
    const h = Math.max(room, Math.abs(btm - t));
    const w = Math.max(Math.min(minW, h * 0.65), Math.abs(r - l));
    return { l: cx - w / 2, t: cy - h / 2, w, h };
  });
}

/**
 * Hit areas for one kind of printed mark: each mark's box padded on both axes, with overlapping
 * areas merged, so a cross or a trim corner is one part.
 */
export function markHitRects(
  rects: readonly SheetRect[],
  pad: number,
  neighbours: readonly SheetRect[] = [],
): SheetRect[] {
  const out = rects.map((r) => {
    let top = r.t - pad;
    let bottom = r.t + r.h + pad;
    // Split the gap along a fold so the padding never covers the neighbouring mark.
    for (const other of neighbours) {
      if (other.l > r.l + r.w || other.l + other.w < r.l) continue;
      if ((!r.w && !r.h) || (!other.w && !other.h)) {
        // A station is a point, sometimes within a pixel of the edge of a
        // collation block. Split at the midpoint of the two ink centres.
        const y = r.t + r.h / 2;
        const otherY = other.t + other.h / 2;
        if (otherY > y) bottom = Math.min(bottom, (y + otherY) / 2);
        if (otherY < y) top = Math.max(top, (y + otherY) / 2);
        continue;
      }
      if (other.t >= r.t + r.h) bottom = Math.min(bottom, (r.t + r.h + other.t) / 2);
      if (other.t + other.h <= r.t) top = Math.max(top, (other.t + other.h + r.t) / 2);
    }
    return { l: r.l - pad, t: top, r: r.l + r.w + pad, b: bottom };
  });
  let merged = true;
  while (merged) {
    merged = false;
    for (let i = 0; i < out.length && !merged; i += 1) {
      for (let j = i + 1; j < out.length; j += 1) {
        const a = out[i];
        const b = out[j];
        if (a.l <= b.r && b.l <= a.r && a.t <= b.b && b.t <= a.b) {
          out[i] = {
            l: Math.min(a.l, b.l),
            t: Math.min(a.t, b.t),
            r: Math.max(a.r, b.r),
            b: Math.max(a.b, b.b),
          };
          out.splice(j, 1);
          merged = true;
          break;
        }
      }
    }
  }
  return out.map((r) => ({ l: r.l, t: r.t, w: r.r - r.l, h: r.b - r.t }));
}

/** The bounding rectangle of a drawn line. */
export function lineRect(l: DrawnMarkLine): SheetRect {
  return {
    l: Math.min(l.x1, l.x2),
    t: Math.min(l.y1, l.y2),
    w: Math.abs(l.x2 - l.x1),
    h: Math.abs(l.y2 - l.y1),
  };
}

export interface SchematicSewingLayout {
  /** Station centres in drawing units, at the core's positions unless a tape pair was floored. */
  readonly stations: readonly { readonly x: number; readonly y: number }[];
  /** Stations sit so close that the small station glyph is drawn. */
  readonly small: boolean;
  /** At the tightest spacings even the small dot would cover the adjacent station. */
  readonly dense: boolean;
  /** A tape pair was drawn wider than its true width to stay readable. */
  readonly tapeFloored: boolean;
}

/**
 * Station centres from the core's sewing marks (each station is a line, a dot, or both, centred
 * on the station). Stations sharing a fold x form one run. When `sewing` asks for tape, each
 * segment of a run holds two kettle stations and one pair per inner station; a pair drawn
 * narrower than the tape floor widens about its centre.
 */
export function computeSchematicSewingStations(
  marks: Pick<SheetMarksGeometry, 'sewing_lines' | 'sewing_dots'>,
  sewing: Pick<SewingMarksSpec, 'stations' | 'tape_width_mm'>,
  g: SheetDiagramGeo,
  specs: ImposeScaleSpecs,
): SchematicSewingLayout {
  const centres = new Map<string, { x: number; y: number }>();
  const add = (x: number, y: number) => centres.set(`${x.toFixed(3)}|${y.toFixed(3)}`, { x, y });
  for (const l of marks.sewing_lines) add((l.x1 + l.x2) / 2, (l.y1 + l.y2) / 2);
  for (const d of marks.sewing_dots) add(d.x + d.w / 2, d.y + d.h / 2);

  const runs = new Map<string, number[]>();
  for (const c of centres.values()) {
    const key = c.x.toFixed(2);
    runs.set(key, [...(runs.get(key) ?? []), c.y]);
  }

  const n = Math.max(2, Math.round(sewing.stations));
  const perTapeSegment = 2 + 2 * (n - 2);
  const stations: { x: number; y: number }[] = [];
  let tapeFloored = false;
  let nearest = Number.POSITIVE_INFINITY;

  for (const [key, ysMm] of runs) {
    const x = g.printX(Number(key));
    const ys = [...ysMm].sort((a, b) => a - b).map((y) => g.printY(y));
    const paired = sewing.tape_width_mm > 0 && n > 2 && ys.length % perTapeSegment === 0;
    if (paired) {
      for (let s = 0; s < ys.length; s += perTapeSegment) {
        // A fixed pixel floor can put adjacent pairs out of order on a dense phone sheet.
        const pitch = Math.abs(ys[s + perTapeSegment - 1] - ys[s]) / (n - 1);
        const tapeFloor = Math.min(g.scale.u(specs.tape.lo), pitch * 0.8);
        for (let i = s + 1; i < s + perTapeSegment - 1; i += 2) {
          const gap = Math.abs(ys[i + 1] - ys[i]);
          if (gap < tapeFloor) {
            const mid = (ys[i] + ys[i + 1]) / 2;
            const dir = Math.sign(ys[i + 1] - ys[i]) || 1;
            ys[i] = mid - (dir * tapeFloor) / 2;
            ys[i + 1] = mid + (dir * tapeFloor) / 2;
            tapeFloored = true;
          }
        }
      }
    }
    for (let i = 0; i < ys.length; i += 1) {
      stations.push({ x, y: ys[i] });
      if (i > 0) nearest = Math.min(nearest, Math.abs(ys[i] - ys[i - 1]));
    }
  }

  return {
    stations,
    small: nearest * g.scale.pz < 28,
    dense: nearest * g.scale.pz < 5,
    tapeFloored,
  };
}

/** A face's shift on the light table in schematic drawing units (+ right, + down on screen). */
export interface SchematicFaceShift {
  readonly dx: number;
  readonly dy: number;
}

export interface SchematicDuplexShift {
  /** The front pages move by the print correction. */
  readonly front: SchematicFaceShift;
  /** The back pages, seen through the paper, move by the back's whole translation. */
  readonly back: SchematicFaceShift;
  /** Ratio `drawn / true` on the axis with the larger shift (`1` when nothing moves). */
  readonly k: number;
  readonly hasOffset: boolean;
}

/**
 * Maps each face's translation from core (`SheetGeometry.off_*` for the front, and
 * `LightTableGeometry.back_off_*` in the direction of `shift_per_offset_*` for the back) through
 * the schematic offset scale. Each axis maps independently so stepping X never shifts Y. Both
 * faces share one factor per axis, so the gap between them stays the back offset's share and the
 * faces stay together when only the print correction is set.
 */
export function computeSchematicDuplexShift(
  front: Pick<SheetGeometry, 'off_x' | 'off_y'> | null,
  lightTable: LightTableGeometry | null,
  sheetK: number,
  scale: DiagramScale,
  specs: ImposeScaleSpecs,
  maxShiftUnits?: number,
): SchematicDuplexShift {
  // Light table view millimetres: + right, + up.
  const frontX = front?.off_x ?? 0;
  const frontY = front?.off_y ?? 0;
  const backX = lightTable ? lightTable.back_off_x * lightTable.shift_per_offset_x : 0;
  const backY = lightTable ? lightTable.back_off_y * lightTable.shift_per_offset_y : 0;

  const axis = (a: number, b: number) => {
    const most = Math.max(Math.abs(a), Math.abs(b));
    const perMm = most > 0 ? scale.scaled(specs.offset, most, maxShiftUnits) / most : 0;
    return { most, perMm };
  };
  const x = axis(frontX, backX);
  const y = axis(frontY, backY);
  // PDF Y grows upward; CSS top grows downward, so an upward shift is a negative dy. Adding
  // zero turns a negative zero into zero.
  const shift = (mmX: number, mmY: number): SchematicFaceShift => ({
    dx: mmX * x.perMm + 0,
    dy: -mmY * y.perMm + 0,
  });

  const lead = x.most >= y.most ? x : y;
  const k = lead.most > 0 ? lead.perMm / sheetK : 1;

  return {
    front: shift(frontX, frontY),
    back: shift(backX, backY),
    k,
    hasOffset: lead.most > 0,
  };
}

export const NO_SHIFT: SchematicFaceShift = { dx: 0, dy: 0 };

/** The smallest rectangle holding every rectangle in `rects`. */
export function unionRect(rects: readonly SheetRect[]): SheetRect {
  const l = Math.min(...rects.map((r) => r.l));
  const t = Math.min(...rects.map((r) => r.t));
  const r = Math.max(...rects.map((r) => r.l + r.w));
  const b = Math.max(...rects.map((r) => r.t + r.h));
  return { l, t, w: r - l, h: b - t };
}

/** `rect` at every shift in `shifts`, as one rectangle padded by `pad` on each side. */
export function shiftedBox(rect: SheetRect, shifts: readonly SchematicFaceShift[], pad: number): SheetRect {
  return unionRect(shifts.map(({ dx, dy }) => ({
    l: rect.l + dx - pad,
    t: rect.t + dy - pad,
    w: rect.w + 2 * pad,
    h: rect.h + 2 * pad,
  })));
}

/** Evenly spaced indices into `values`, at most `max`, always including the first and last. */
export function sampleBifoliumLadder(values: readonly number[], max: number): number[] {
  const n = values.length;
  if (n <= 0) return [];
  if (n <= max) return Array.from({ length: n }, (_, i) => i);
  return Array.from({ length: max }, (_, i) => Math.round((i * (n - 1)) / (max - 1)));
}

/** Maximum number of nested folds at which the paper and ink remain distinct on phones. */
const MAX_EDGE_BIFOLIA = 8;

/**
 * A head-on section through equal-length folded leaves. The extra paper spent on each quarter
 * turn is also the natural push-out of the next leaf. One such step represents one caliper.
 * Keep real ladder indices when sampling so the engine's Auto shifts still align the ink.
 */
export function computeCreepEdge(
  ladder: readonly number[],
  caliperMm: number,
  caliper: DiagramScaleSpec,
) {
  const width = 300;
  const inset = 12;
  const inkLength = 128;
  const margin = 44;
  const indices = ladder.length ? sampleBifoliumLadder(ladder, MAX_EDGE_BIFOLIA) : [0];
  const depth = Math.max(1, ladder.length - 1);
  // Leave the innermost fold open for its label and reserve the top and bottom for captions.
  const spread = Math.min(30, (indices.length - 1) * 15) * (mapSchematic(caliperMm, caliper) / caliper.hi);
  const outerRadius = 11 + spread;
  const spineX = inset + outerRadius;
  const pitch = spread / depth;
  const push = (Math.PI * pitch) / 2;
  const guideX = width - inset - margin - push * depth;
  const room = guideX - inkLength - spineX;
  const leaves = indices.map((index) => {
    const protrusion = index * push;
    const end = guideX + protrusion;
    const projected = caliperMm > 0 ? ((ladder[index] ?? 0) * push) / caliperMm : 0;
    // Compress overcompensation smoothly so even excessive shifts stay on the flat leaf.
    const over = Math.max(0, projected - protrusion);
    const shift = Math.min(protrusion, projected) + (over * room) / (room + over);
    return {
      index,
      radius: outerRadius - index * pitch,
      edge: end + margin,
      inkStart: end - inkLength,
      inkEnd: end,
      shift,
    };
  });
  return { width, spineX, outerRadius, guideX, leaves };
}

/** Formats a scale factor note (`Shift drawn 12×` or `Shift compressed`), or `null` near 1×. */
export function formatScaleNote(
  { t, formatNumber }: Pick<I18nContextValue, 't' | 'formatNumber'>,
  k: number,
): string | null {
  if (!Number.isFinite(k) || k <= 0) return null;
  if (k < 0.67) return t('impose.preview.offsetCompressed');
  if (k >= 1.5) {
    return t('impose.preview.offsetScale', {
      k: formatNumber(Math.round(k), 0, 0),
    });
  }
  return null;
}

/** Formats a true millimetre dimension for a Linked-part dimension line. */
export function formatDimMm(
  value: number,
  unit: string,
  formatNumber: I18nContextValue['formatNumber'],
  minDigits = 0,
): string {
  return `${printMm(formatNumber, value, minDigits)} ${unit}`;
}
