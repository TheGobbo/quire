/*
 * Pure TypeScript mirror of the sheet geometry in crates/quire-core/src/impose.rs.
 *
 * The Impose & Sewing Options preview draws from this model so that what the dialog shows is what
 * the engine prints. Every function names the Rust function it mirrors; when the Rust changes,
 * change the twin here. Coordinates are millimetres in PDF space (origin bottom-left, +Y up), on
 * the sheet side as stored in the PDF, before the back-side rotation and offset are applied.
 */
import type { ImpositionFormat, ImpositionSpec, MarkLineStyle, MarkTone, SourceRotation } from '@/client/types';

const MAX_SHEETS_PER_SIGNATURE = 64;
const MAX_FLYLEAVES = 8;
const MAX_SEWING_STATIONS = 12;
/** One PDF point in millimetres. */
const PT = 25.4 / 72;
/** `draw_print_marks`: trim marks need this much room between the placed pages and the sheet edge. */
export const TRIM_MIN_MARGIN_MM = 2.5;

export function pagesPerSheet(format: ImpositionFormat): number {
  return format === 'octavo' ? 16 : format === 'quarto' ? 8 : 4;
}

/** `ImpositionFormat::grid_dims` → [cols, rows]. */
export function gridDims(format: ImpositionFormat): [number, number] {
  return format === 'octavo' ? [4, 2] : format === 'quarto' ? [2, 2] : [2, 1];
}

/** Paper layers wrapped by the spine fold: every fold made before it doubles the stack. */
export function spineFoldLayers(format: ImpositionFormat): number {
  return format === 'octavo' ? 4 : format === 'quarto' ? 2 : 1;
}

/** `ImpositionSpec::back_needs_180_rotation`. */
export function backNeeds180(imp: ImpositionSpec): boolean {
  const portrait = imp.sheet_height_mm > imp.sheet_width_mm;
  return imp.flip_edge === 'long_edge' ? !portrait : portrait;
}

/** Quarter turn on the sheet: `1` = 90° clockwise, `-1` = 90° counter-clockwise, `0` = upright. */
export type QuarterTurn = -1 | 0 | 1;

/** `SourceRotation::quarter_turns_for_page`: odd and even are 1-based source PDF page numbers. */
export function quarterTurnsForPage(rotation: SourceRotation | undefined, sourcePage: number): QuarterTurn {
  const odd = sourcePage % 2 === 1;
  switch (rotation ?? 'none') {
    case 'cw90':
      return 1;
    case 'ccw90':
      return -1;
    case 'odd_cw_even_ccw':
      return odd ? 1 : -1;
    case 'odd_ccw_even_cw':
      return odd ? -1 : 1;
    default:
      return 0;
  }
}

/** `plan_signatures_for_spec`: sheets per signature for `logicalPages` placed pages. */
export function planSheetsPerSig(logicalPages: number, imp: ImpositionSpec): number[] {
  const pps = pagesPerSheet(imp.format ?? 'folio');
  const target = Math.min(MAX_SHEETS_PER_SIGNATURE, Math.max(1, imp.sheets_per_signature));
  const placed =
    Math.min(MAX_FLYLEAVES, imp.front_flyleaves ?? 0) * 2 +
    logicalPages +
    Math.min(MAX_FLYLEAVES, imp.back_flyleaves ?? 0) * 2;
  const minSheets = Math.max(1, Math.ceil(placed / pps));

  const custom = imp.custom_signatures;
  if (custom && custom.length > 0) {
    const v = custom.map((k) => Math.min(MAX_SHEETS_PER_SIGNATURE, Math.max(1, k)));
    let sum = v.reduce((a, b) => a + b, 0);
    const tail = v[v.length - 1] ?? target;
    while (sum < minSheets) {
      const take = Math.min(minSheets - sum, tail);
      v.push(take);
      sum += take;
    }
    return v;
  }
  if (imp.uniform_signatures) {
    return Array.from({ length: Math.ceil(minSheets / target) }, () => target);
  }
  if (!imp.balance_signatures) {
    const v: number[] = [];
    for (let rem = minSheets; rem > 0; rem -= Math.min(rem, target)) v.push(Math.min(rem, target));
    return v;
  }
  const n = Math.ceil(minSheets / target);
  const base = Math.floor(minSheets / n);
  const extra = minSheets % n;
  return Array.from({ length: n }, (_, i) => base + (i < extra ? 1 : 0));
}

/** `MarkTone::pdf_gray` as a CSS colour. Paper stays cream in both themes, so inks are fixed. */
export function markInk(tone: MarkTone): string {
  const gray = tone === 'light_gray' ? 0.62 : tone === 'dark_gray' ? 0.35 : 0;
  const v = Math.round(gray * 255);
  return `rgb(${v}, ${v}, ${v})`;
}

/**
 * `MarkLineStyle::pdf_dash_op` scaled up for the preview. The PDF pattern is a fraction of a
 * millimetre, which no screen can show; these keep its dash-to-gap ratio at a readable size.
 */
export function markDash(style: MarkLineStyle): string | undefined {
  return style === 'dashed' ? '3.1 2.5' : style === 'dotted' ? '1 2.1' : undefined;
}

export interface MarkLine {
  x1: number;
  y1: number;
  x2: number;
  y2: number;
  /** Stroke width in PDF points. */
  widthPt: number;
  /** Whether the PDF applies `mark_line_style` to this stroke. */
  styled: boolean;
}

export interface MarkBox {
  x: number;
  y: number;
  w: number;
  h: number;
}

export interface PlacedCell {
  col: number;
  row: number;
  rotate180: boolean;
  /** `source_rotation` turn of this page, before the row's and side's 180° turns. */
  quarterTurn: QuarterTurn;
  /** 1-based page number within the signature. */
  label: number;
  /** Placed page rectangle, already clipped to its cell. */
  x: number;
  y: number;
  w: number;
  h: number;
}

export interface SheetModel {
  sheetW: number;
  sheetH: number;
  cols: number;
  rows: number;
  cellW: number;
  cellH: number;
  margin: number;
  placedW: number;
  placedH: number;
  scale: number;
  cells: PlacedCell[];
  /** Whole side is turned 180° in the PDF (`back_needs_180_rotation`). */
  rotate180: boolean;
  offX: number;
  offY: number;
  /** Vertical fold lines and the horizontal head fold (y), for non-printing guides. */
  verticalFolds: number[];
  headFoldY: number | null;
  primaryFoldX: number;
  marks: {
    fold: MarkLine[];
    trim: MarkLine[];
    spineBounds: MarkLine[];
    collation: MarkBox[];
    sewingLines: MarkLine[];
    sewingDots: MarkBox[];
  };
  /** Trim marks are on but the engine omits them (pages closer than 2.5 mm to the edge). */
  trimSuppressed: boolean;
  /** Distance in mm from the placed pages to the nearest sheet edge the trim rule checks. */
  trimClearanceMm: number;
}

export interface SheetQuery {
  isBack: boolean;
  /** 0-based sheet within the signature. */
  sheetInSig: number;
  sheetsInSig: number;
  /** Largest signature in the plan (creep steps across it). */
  maxSheetsInSig: number;
  /** 0-based signature index (collation marks step down by it). */
  sigIndex: number;
  numSigs: number;
  /** Source page size in mm, or null when unknown (pages are then taken to fill the cell). */
  sourcePage: { w: number; h: number } | null;
  /**
   * The source pages are typeset upright (EPUB), so the engine ignores `source_rotation`.
   * Leave unset for imported PDFs.
   */
  uprightSource?: boolean;
  /**
   * 1-based source page number for a 1-based page within the signature, or null for a blank.
   * Odd/even `source_rotation` turns by it; without it the signature page number is used.
   */
  sourcePageOf?: (sigPage: number) => number | null;
}

/** `ImpositionSpec::cell_available_mm`. */
function cellAvailable(imp: ImpositionSpec): [number, number] {
  const [cols, rows] = gridDims(imp.format ?? 'folio');
  const m = Math.max(0, imp.sheet_margin_mm ?? 0);
  const w = Math.max(1, imp.sheet_width_mm / cols - m);
  const h = rows === 1 ? Math.max(1, imp.sheet_height_mm - 2 * m) : Math.max(1, imp.sheet_height_mm / rows - m);
  return [w, h];
}

/** `compute_placement_scale`, with the 0.5 pt tolerance converted to mm. */
function placementScale(srcW: number, srcH: number, availW: number, availH: number, fit: boolean): number {
  const tol = 0.5 * PT;
  if (!fit && srcW <= availW + tol && srcH <= availH + tol) return 1;
  return Math.min(availW / srcW, availH / srcH);
}

/** `build_sheet_sides`: 0-based page within the signature for each cell of one side. */
function sideCells(
  format: ImpositionFormat,
  rtl: boolean,
  k: number,
  s: number,
  isBack: boolean,
): Array<{ col: number; row: number; rotate180: boolean; page: number }> {
  const sigPages = k * pagesPerSheet(format);
  if (format === 'folio') {
    const [fl, fr, bl, br] = rtl
      ? [2 * s, sigPages - 1 - 2 * s, sigPages - 2 - 2 * s, 2 * s + 1]
      : [sigPages - 1 - 2 * s, 2 * s, 2 * s + 1, sigPages - 2 - 2 * s];
    const [l, r] = isBack ? [bl, br] : [fl, fr];
    return [
      { col: 0, row: 0, rotate180: false, page: l },
      { col: 1, row: 0, rotate180: false, page: r },
    ];
  }
  if (format === 'quarto') {
    const a = 4 * s;
    const b = sigPages - 4 - 4 * s;
    const [fTop, fBot, bTop, bBot] = rtl
      ? [[a + 3, b], [a, b + 3], [b + 1, a + 2], [b + 2, a + 1]]
      : [[b, a + 3], [b + 3, a], [a + 2, b + 1], [a + 1, b + 2]];
    const [top, bot] = isBack ? [bTop, bBot] : [fTop, fBot];
    return [
      { col: 0, row: 0, rotate180: false, page: bot[0] },
      { col: 1, row: 0, rotate180: false, page: bot[1] },
      { col: 0, row: 1, rotate180: true, page: top[0] },
      { col: 1, row: 1, rotate180: true, page: top[1] },
    ];
  }
  const a = 8 * s;
  const b = sigPages - 8 - 8 * s;
  const [fTop, fBot, bTop, bBot] = rtl
    ? [
        [a + 7, b, b + 3, a + 4],
        [a, b + 7, b + 4, a + 3],
        [a + 5, b + 2, b + 1, a + 6],
        [a + 2, b + 5, b + 6, a + 1],
      ]
    : [
        [a + 4, b + 3, b, a + 7],
        [a + 3, b + 4, b + 7, a],
        [a + 6, b + 1, b + 2, a + 5],
        [a + 1, b + 6, b + 5, a + 2],
      ];
  const [top, bot] = isBack ? [bTop, bBot] : [fTop, fBot];
  return [
    ...bot.map((page, col) => ({ col, row: 0, rotate180: false, page })),
    ...top.map((page, col) => ({ col, row: 1, rotate180: true, page })),
  ];
}

/** `placed_row_vertical_span` → [bottom, top]. */
function rowSpan(
  imp: ImpositionSpec,
  row: number,
  rows: number,
  cellH: number,
  availH: number,
  margin: number,
  placedH: number,
): [number, number] {
  if (rows === 1) {
    const bot = Math.max(0, margin + (availH - placedH) * 0.5);
    return [bot, Math.min(cellH, bot + placedH)];
  }
  if ((imp.page_positioning ?? 'spine_aligned') === 'centered') {
    const safeY0 = row === 0 ? margin : cellH;
    const bot = Math.max(0, safeY0 + (availH - placedH) * 0.5);
    return [bot, Math.min(cellH * 2, bot + placedH)];
  }
  return row === 0 ? [Math.max(0, cellH - placedH), cellH] : [cellH, Math.min(cellH * 2, cellH + placedH)];
}

/** One printed sheet side, laid out the way `impose_loaded_pdf_with_options` lays it out. */
export function buildSheetModel(imp: ImpositionSpec, q: SheetQuery): SheetModel {
  const format = imp.format ?? 'folio';
  const rtl = imp.page_direction === 'rtl';
  const centered = (imp.page_positioning ?? 'spine_aligned') === 'centered';
  const W = imp.sheet_width_mm;
  const H = imp.sheet_height_mm;
  const [cols, rows] = gridDims(format);
  const cellW = W / cols;
  const cellH = H / rows;
  const margin = Math.max(0, imp.sheet_margin_mm ?? 0);
  const [availW, availH] = cellAvailable(imp);

  const rotation = q.uprightSource ? 'none' : (imp.source_rotation ?? 'none');
  const given = q.sourcePage ?? { w: availW, h: availH };
  // `ImpositionSpec::placed_source_dims`: every source rotation is a quarter turn.
  const src = rotation === 'none' || !q.sourcePage ? given : { w: given.h, h: given.w };
  const scale = placementScale(src.w, src.h, availW, availH, (imp.scaling_mode ?? 'original') === 'fit');
  const placedW = src.w * scale;
  const placedH = src.h * scale;

  const creepStep = q.maxSheetsInSig > 1 ? (imp.creep_mm ?? 0) / (q.maxSheetsInSig - 1) : 0;
  const creep = creepStep * q.sheetInSig;

  const cells: PlacedCell[] = sideCells(format, rtl, q.sheetsInSig, q.sheetInSig, q.isBack).map((c) => {
    const pairFoldX = (2 * Math.floor(c.col / 2) + 1) * cellW;
    const left = c.col % 2 === 0;
    const safeX0 = left ? pairFoldX - availW : pairFoldX;
    const safeY0 = rows === 1 || c.row === 0 ? margin : cellH;
    let px0: number;
    if (!centered) {
      px0 = left ? pairFoldX - placedW + creep : pairFoldX - creep;
    } else {
      const base = safeX0 + (availW - placedW) * 0.5;
      px0 = left ? base + creep : base - creep;
    }
    const py0 =
      rows === 1 || centered ? safeY0 + (availH - placedH) * 0.5 : c.row === 0 ? cellH - placedH : cellH;
    // Each page is clipped to its own cell (`re W n` in the content stream).
    const clipX0 = c.col * cellW;
    const clipY0 = c.row * cellH;
    const x0 = Math.max(px0, clipX0);
    const y0 = Math.max(py0, clipY0);
    const x1 = Math.min(px0 + placedW, clipX0 + cellW);
    const y1 = Math.min(py0 + placedH, clipY0 + cellH);
    return {
      col: c.col,
      row: c.row,
      rotate180: c.rotate180,
      quarterTurn: quarterTurnsForPage(rotation, q.sourcePageOf?.(c.page + 1) ?? c.page + 1),
      label: c.page + 1,
      x: x0,
      y: y0,
      w: Math.max(0, x1 - x0),
      h: Math.max(0, y1 - y0),
    };
  });

  const primaryFoldX = format === 'octavo' ? (rtl ? W * 0.25 : W * 0.75) : W * 0.5;
  const verticalFolds = format === 'octavo' ? [W * 0.25, W * 0.5, W * 0.75] : [W * 0.5];
  const headFoldY = rows === 2 ? H * 0.5 : null;

  // `draw_print_marks`
  const fold: MarkLine[] = [];
  const line = (x1: number, y1: number, x2: number, y2: number, widthPt = 0.25, styled = true): MarkLine => ({
    x1,
    y1,
    x2,
    y2,
    widthPt,
    styled,
  });
  if (imp.fold_marks) {
    const inset = 5.5;
    const len = 5;
    for (const fx of verticalFolds) {
      fold.push(line(fx, inset, fx, inset + len), line(fx, H - inset - len, fx, H - inset));
    }
    if (headFoldY !== null) {
      const fy = headFoldY;
      fold.push(line(inset, fy, inset + len, fy), line(W - inset - len, fy, W - inset, fy));
      const cross = 2.5;
      for (const fx of verticalFolds) {
        fold.push(line(fx - cross, fy, fx + cross, fy), line(fx, fy - cross, fx, fy + cross));
      }
    }
  }

  let leftX: number;
  let rightX: number;
  if (centered) {
    const pad = (availW - placedW) * 0.5;
    leftX = Math.max(0, margin + pad);
    rightX = Math.min(W, W - margin - pad);
  } else if (format === 'octavo') {
    leftX = Math.max(0, W * 0.25 - placedW);
    rightX = Math.min(W, W * 0.75 + placedW);
  } else {
    leftX = Math.max(0, W * 0.5 - placedW);
    rightX = Math.min(W, W * 0.5 + placedW);
  }
  const [botY] = rowSpan(imp, 0, rows, cellH, availH, margin, placedH);
  const [, topY] = rowSpan(imp, rows - 1, rows, cellH, availH, margin, placedH);
  const trimRoom = leftX >= TRIM_MIN_MARGIN_MM && botY >= TRIM_MIN_MARGIN_MM;
  const trim: MarkLine[] = [];
  if (imp.trim_marks && trimRoom) {
    const gap = 1.5;
    const len = 3.5;
    const clampX = (v: number) => Math.min(W, Math.max(0, v));
    const clampY = (v: number) => Math.min(H, Math.max(0, v));
    const corner = (cx: number, cy: number, sx: number, sy: number) => {
      trim.push(
        line(clampX(cx + sx * gap), cy, clampX(cx + sx * (gap + len)), cy),
        line(cx, clampY(cy + sy * gap), cx, clampY(cy + sy * (gap + len))),
      );
    };
    corner(leftX, botY, -1, -1);
    corner(rightX, botY, 1, -1);
    corner(leftX, topY, -1, 1);
    corner(rightX, topY, 1, 1);
  }

  const outerFront = !q.isBack && q.sheetInSig === 0;
  const [segBot, segTop] = rowSpan(imp, 0, rows, cellH, availH, margin, placedH);

  const spineBounds: MarkLine[] = [];
  if (imp.spine_bounds_marks && outerFront) {
    const half = 2.2;
    const dead = 4.5;
    if (segBot >= dead && segBot <= H - dead) {
      spineBounds.push(line(primaryFoldX - half, segBot, primaryFoldX + half, segBot, 0.4));
    }
    if (segTop >= dead && segTop <= H - dead) {
      if (rows === 2 && imp.fold_marks && Math.abs(segTop - H * 0.5) < PT) {
        const inner = 3.2;
        const outer = 5.4;
        spineBounds.push(
          line(primaryFoldX - outer, segTop, primaryFoldX - inner, segTop, 0.4),
          line(primaryFoldX + inner, segTop, primaryFoldX + outer, segTop, 0.4),
        );
      } else {
        spineBounds.push(line(primaryFoldX - half, segTop, primaryFoldX + half, segTop, 0.4));
      }
    }
  }

  const collation: MarkBox[] = [];
  if (imp.collation_marks && outerFront) {
    const segH = Math.max(12, segTop - segBot);
    const markW = 1.4;
    const pad = Math.min(22, segH * 0.16);
    const total = Math.max(8, segH - 2 * pad);
    const rawStep = q.numSigs > 1 ? Math.min(total / q.numSigs, 6) : 6;
    const markH = Math.min(4, Math.max(1, rawStep * 0.72));
    const usable = Math.max(markH, total - markH);
    const step = q.numSigs > 1 ? Math.min(usable / (q.numSigs - 1), 6) : 0;
    const yTop = segTop - pad - q.sigIndex * step;
    const yBot = Math.max(yTop - markH, segBot + pad);
    collation.push({ x: primaryFoldX - markW * 0.5, y: yBot, w: markW, h: yTop - yBot });
  }

  // `draw_sewing_marks`
  const sewingLines: MarkLine[] = [];
  const sewingDots: MarkBox[] = [];
  const sewing = imp.sewing_marks;
  if (sewing && sewing.mode !== 'none') {
    const innermost = q.sheetInSig + 1 === q.sheetsInSig;
    const segments: Array<[number, number, number]> = [];
    if (sewing.mode === 'spine_outside') {
      if (outerFront) segments.push([primaryFoldX, segBot, segTop]);
    } else if (sewing.mode === 'signature_center') {
      if (format === 'folio') {
        if (q.isBack && innermost) segments.push([primaryFoldX, segBot, segTop]);
      } else if (!q.isBack && innermost) {
        const [b, t] = rowSpan(imp, 1, rows, cellH, availH, margin, placedH);
        segments.push([primaryFoldX, b, t]);
      }
    } else if (!q.isBack) {
      const folds = format === 'octavo' ? [W * 0.25, W * 0.75] : [W * 0.5];
      for (let r = 0; r < rows; r++) {
        const [b, t] = rowSpan(imp, r, rows, cellH, availH, margin, placedH);
        for (const fx of folds) segments.push([fx, b, t]);
      }
    }
    const stations = Math.min(MAX_SEWING_STATIONS, Math.max(2, sewing.stations));
    const style = sewing.style ?? 'crosshair';
    for (const [fx, b, t] of segments) {
      const segH = t - b;
      if (segH < 8) continue;
      const endInset = Math.min(sewing.margin_mm, segH * 0.35);
      const span = Math.max(PT, segH - 2 * endInset);
      const step = span / (stations - 1);
      const halfTape = Math.min(sewing.tape_width_mm * 0.5, step * 0.4);
      const ys: number[] = [];
      for (let i = 0; i < stations; i++) {
        const cy = b + endInset + step * i;
        const kettle = i === 0 || i + 1 === stations;
        if (!kettle && halfTape > 0.4 * PT) ys.push(cy - halfTape, cy + halfTape);
        else ys.push(cy);
      }
      for (const y of ys) {
        if (style === 'crosshair') {
          sewingLines.push(line(fx - 1.4, y, fx + 1.4, y, 0.35, false));
          sewingDots.push({ x: fx - 0.42, y: y - 0.42, w: 0.84, h: 0.84 });
        } else if (style === 'tick') {
          sewingLines.push(line(fx - 1.15, y, fx + 1.15, y, 0.3, false));
        } else {
          sewingDots.push({ x: fx - 0.28, y: y - 0.28, w: 0.56, h: 0.56 });
        }
      }
    }
  }

  return {
    sheetW: W,
    sheetH: H,
    cols,
    rows,
    cellW,
    cellH,
    margin,
    placedW,
    placedH,
    scale,
    cells,
    rotate180: q.isBack && backNeeds180(imp),
    offX: q.isBack ? (imp.back_offset_x_mm ?? 0) : 0,
    offY: q.isBack ? (imp.back_offset_y_mm ?? 0) : 0,
    verticalFolds,
    headFoldY,
    primaryFoldX,
    marks: { fold, trim, spineBounds, collation, sewingLines, sewingDots },
    trimSuppressed: Boolean(imp.trim_marks) && !trimRoom,
    trimClearanceMm: Math.max(0, Math.min(leftX, botY)),
  };
}

/**
 * Creep that would line up the fore-edges of the largest signature: every inner sheet wraps the
 * paper layers outside it, so it pushes out by about one caliper per wrapped layer.
 */
export function suggestedCreepMm(caliperMm: number, maxSheetsInSig: number, format: ImpositionFormat): number {
  if (maxSheetsInSig <= 1 || !(caliperMm > 0)) return 0;
  const raw = caliperMm * (maxSheetsInSig - 1) * spineFoldLayers(format);
  return Math.min(15, Math.round(raw * 20) / 20);
}
