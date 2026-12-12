import type {
  ContractBounds,
  ImpositionFormat,
  ImpositionSpec,
  ImpositionSummary,
  LightTableGeometry,
  PlacedCellGeometry,
  SewingMarksSpec,
  SheetGeometry,
  ThroughCellGeometry,
} from '@/client/types';
import type { I18nContextValue } from '@/i18n';
import {
  createDiagramScale,
  DIAGRAM_DIM_PX,
  type DiagramScale,
  type DiagramScaleSpec,
  type DiagramStageBox,
} from '@/ui/diagram';
import type { ImposePreviewSide } from './imposeOptionsModel';

/** Canonical long-side extent in schematic drawing units for every sheet size. */
export const IMPOSE_SHEET_LONG = 297;

/** Minimum visible part extent in CSS px (matches `ui/diagram` part floor). */
const DIAGRAM_PART_PX = 6;

export interface ImposeScaleSpecs {
  readonly sheetMargin: DiagramScaleSpec;
  readonly offset: DiagramScaleSpec;
  readonly creep: DiagramScaleSpec;
  readonly creepEdge: DiagramScaleSpec;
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
      max: Math.max(bounds.back_offset_x_mm.max, bounds.back_offset_y_mm.max),
      curve: 0.5,
    },
    creep: {
      lo: DIAGRAM_DIM_PX,
      hi: 16,
      max: bounds.creep_mm.max,
      curve: 0.5,
    },
    creepEdge: {
      lo: DIAGRAM_DIM_PX,
      hi: 60,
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
  readonly label: number;
  readonly angle: number;
  readonly quarterTurn: -1 | 0 | 1;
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
  readonly spineX: number;
  readonly vFolds: readonly number[];
  readonly hFolds: readonly number[];
  readonly scale: DiagramScale;
  readonly cells: readonly SheetDiagramCell[];
  readonly pageTrimInset: boolean;
}

const FORMAT_GRID: Record<ImpositionFormat, readonly [number, number]> = {
  folio: [2, 1],
  quarto: [2, 2],
  octavo: [4, 2],
  sextodecimo: [4, 4],
};

function fallbackPageNumbers(
  format: ImpositionFormat,
  sheetsPerSig: number,
  side: ImposePreviewSide,
  rtl: boolean,
): number[][] {
  const last = Math.max(4, sheetsPerSig * 4);
  const table: Record<ImpositionFormat, [number[][], number[][]]> = {
    folio: [[[last, 1]], [[2, last - 1]]],
    quarto: [
      [
        [-5, -4],
        [8, 1],
      ],
      [
        [-3, -6],
        [2, 7],
      ],
    ],
    octavo: [
      [
        [-5, -12, -9, -8],
        [4, 13, 16, 1],
      ],
      [
        [-7, -10, -11, -6],
        [2, 15, 14, 3],
      ],
    ],
    sextodecimo: [
      [
        [-5, -28, -21, -12],
        [4, 29, 20, 13],
        [-8, -25, -24, -9],
        [1, 32, 17, 16],
      ],
      [
        [-11, -22, -27, -6],
        [14, 19, 30, 3],
        [-10, -23, -26, -7],
        [15, 18, 31, 2],
      ],
    ],
  };
  const rows = table[format][side === 'back' ? 1 : 0];
  return rtl ? rows.map((r) => [...r].reverse()) : rows;
}

function cellAngleDeg(c: PlacedCellGeometry, rotateSheet180: boolean): number {
  return (c.quarter_turn * 90 + (c.rotate_180 !== rotateSheet180 ? 180 : 0) + 360) % 360;
}

/**
 * Maps a live engine `SheetGeometry` (or a synchronous spec fallback before the first engine reply)
 * onto the schematic `ui/diagram/` coordinate space (`LONG = 297` units on the sheet's long side).
 */
export function computeSheetDiagramGeo(
  imp: ImpositionSpec,
  model: SheetGeometry | null,
  summary: ImpositionSummary | null,
  box: DiagramStageBox,
  specs: ImposeScaleSpecs,
  options: {
    rotated?: boolean;
    side?: ImposePreviewSide;
    applySheetRotate180?: boolean;
    fitBox?: DiagramStageBox;
  } = {},
): SheetDiagramGeo {
  const rotated = Boolean(options.rotated);
  const side = options.side ?? 'front';
  const applyRot = options.applySheetRotate180 ?? true;
  const format = imp.format ?? 'folio';
  const [fallbackCols, fallbackRows] = FORMAT_GRID[format];

  const realW = Math.max(1, model?.sheet_w ?? imp.sheet_width_mm);
  const realH = Math.max(1, model?.sheet_h ?? imp.sheet_height_mm);
  const realMargin = Math.max(0, model?.margin ?? imp.sheet_margin_mm ?? 0);
  const cols = Math.max(1, model?.cols ?? fallbackCols);
  const rows = Math.max(1, model?.rows ?? fallbackRows);

  const K = IMPOSE_SHEET_LONG / Math.max(realW, realH);
  const W = realW * K;
  const H = realH * K;
  const scale = createDiagramScale(options.fitBox ?? box, rotated ? H : W, rotated ? W : H);

  const mg =
    realMargin > 0
      ? scale.scaled(specs.sheetMargin, realMargin, Math.min(W, H) * 0.12)
      : 0;
  const innerDrawnW = Math.max(1, W - 2 * mg);
  const innerDrawnH = Math.max(1, H - 2 * mg);
  const cw = innerDrawnW / cols;
  const ch = innerDrawnH / rows;

  const innerRealW = Math.max(1, realW - 2 * realMargin);
  const innerRealH = Math.max(1, realH - 2 * realMargin);

  const mapPdfBox = (
    x: number,
    y: number,
    w: number,
    h: number,
    rotate180: boolean,
  ): SheetRect => {
    const rx = rotate180 ? realW - (x + w) : x;
    const ry = rotate180 ? realH - (y + h) : y;
    const l = mg + ((rx - realMargin) / innerRealW) * innerDrawnW;
    const t = mg + ((realH - realMargin - (ry + h)) / innerRealH) * innerDrawnH;
    const dw = (w / innerRealW) * innerDrawnW;
    const dh = (h / innerRealH) * innerDrawnH;
    return { l, t, w: Math.max(0, dw), h: Math.max(0, dh) };
  };

  const rotate180 = Boolean(applyRot && model?.rotate_180);
  const trimMarksPrint = Boolean(imp.trim_marks && !summary?.trim_suppressed);
  let pageTrimInset = false;

  let cells: SheetDiagramCell[];
  if (model && model.cells.length > 0) {
    const valid = model.cells.filter((c) => c.w > 0 && c.h > 0);
    cells = valid.map((c) => {
      const rect = mapPdfBox(c.x, c.y, c.w, c.h, rotate180);
      const flatX = c.page_x - c.creep_dx_mm;
      const flatRect = mapPdfBox(flatX, c.y, c.page_w, c.h, rotate180);
      return {
        key: `${c.col}-${c.row}`,
        col: c.col,
        row: c.row,
        label: c.label,
        angle: cellAngleDeg(c, rotate180),
        quarterTurn: c.quarter_turn,
        creepDxMm: c.creep_dx_mm,
        rect,
        flatRect,
      };
    });
  } else {
    // Synchronous fallback before first engine reply: place A5-like pages inside each grid cell.
    const nums = fallbackPageNumbers(
      format,
      imp.sheets_per_signature,
      side,
      imp.page_direction === 'rtl',
    );
    const need = Math.max(0, scale.u(trimMarksPrint ? 16 : 4) - mg);
    const padX = Math.min(cw * 0.14, need);
    const padY = Math.min(ch * 0.14, need);
    if (padX > 0.5 || padY > 0.5) pageTrimInset = true;
    const pw = Math.max(1, cw - (imp.page_positioning === 'centered' ? 2 * padX : padX));
    const ph = Math.max(
      1,
      ch - (imp.page_positioning === 'centered' || rows === 1 ? 2 * padY : padY),
    );
    const slackX = cw - pw;
    const slackY = ch - ph;
    cells = [];
    for (let r = 0; r < rows; r += 1) {
      for (let c = 0; c < cols; c += 1) {
        const raw = nums[r]?.[c] ?? c + 1;
        const cellX = mg + c * cw;
        const cellY = mg + r * ch;
        const l =
          imp.page_positioning === 'centered'
            ? cellX + slackX / 2
            : c % 2 === 0
              ? cellX + slackX
              : cellX;
        const t =
          imp.page_positioning === 'centered' || rows === 1
            ? cellY + slackY / 2
            : r % 2 === 0
              ? cellY + slackY
              : cellY;
        const rect: SheetRect = { l, t, w: pw, h: ph };
        cells.push({
          key: `${c}-${r}`,
          col: c,
          row: r,
          label: Math.abs(raw),
          angle: raw < 0 ? 180 : 0,
          quarterTurn: 0,
          creepDxMm: 0,
          rect,
          flatRect: rect,
        });
      }
    }
  }

  const vFolds: number[] = [];
  for (let c = 1; c < cols; c += 1) vFolds.push(mg + c * cw);
  const hFolds: number[] = [];
  for (let r = 1; r < rows; r += 1) hFolds.push(mg + r * ch);

  // Primary spine fold runs down the vertical center of the sheet.
  const spineX = mg + cw * (cols / 2);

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
    spineX,
    vFolds,
    hFolds,
    scale,
    cells,
    pageTrimInset,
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
  const innerRealW = Math.max(1, g.realW - 2 * g.realMargin);
  const innerRealH = Math.max(1, g.realH - 2 * g.realMargin);
  const innerDrawnW = Math.max(1, g.W - 2 * g.mg);
  const innerDrawnH = Math.max(1, g.H - 2 * g.mg);
  return backCells
    .filter((c) => c.w > 0 && c.h > 0)
    .map((c, idx) => {
      const rect: SheetRect = {
        l: g.mg + ((c.x - g.realMargin) / innerRealW) * innerDrawnW,
        t: g.mg + ((g.realH - g.realMargin - (c.y + c.h)) / innerRealH) * innerDrawnH,
        w: Math.max(0, (c.w / innerRealW) * innerDrawnW),
        h: Math.max(0, (c.h / innerRealH) * innerDrawnH),
      };
      const angle = (c.quarter_turn * 90 + (c.rotate_180 ? 180 : 0) + 360) % 360;
      return {
        key: `back-${idx}-${c.label}`,
        col: 0,
        row: 0,
        label: c.label,
        angle,
        quarterTurn: c.quarter_turn,
        creepDxMm: 0,
        rect,
        flatRect: rect,
      };
    });
}

export interface SchematicSewingLayout {
  readonly ys: readonly number[];
  readonly inset: number;
  readonly small: boolean;
  readonly tapeDrawn: number;
}

/**
 * Places sewing station markers along a fold of schematic length `len`, preserving true share
 * above the fold-mark clearance floor and pairing tape stations without crowding adjacent pairs.
 */
export function computeSchematicSewingStations(
  sewing: Pick<SewingMarksSpec, 'stations' | 'margin_mm' | 'tape_width_mm'>,
  top: number,
  len: number,
  foldClearUnits: number,
  realFoldMm: number,
  scale: DiagramScale,
  specs: ImposeScaleSpecs,
): SchematicSewingLayout {
  const n = Math.max(2, Math.round(sewing.stations));
  const safeReal = Math.max(1, realFoldMm);
  const floor = foldClearUnits + scale.u(specs.sewInset.lo + 0.3 * sewing.margin_mm);
  const inset = Math.min(len * 0.34, Math.max((sewing.margin_mm * len) / safeReal, floor));
  const sp = (len - 2 * inset) / (n - 1);
  // The tape's floor beats its 55% ceiling at many stations on a small stage; the last clamp keeps
  // a tape pair from touching the next pair.
  const tape =
    sewing.tape_width_mm > 0
      ? Math.min(scale.scaled(specs.tape, sewing.tape_width_mm, sp * 0.55), sp * 0.8)
      : 0;
  const ys: number[] = [];
  for (let i = 0; i < n; i += 1) {
    const y = top + inset + sp * i;
    if (tape > 0 && i > 0 && i < n - 1) {
      ys.push(y - tape / 2, y + tape / 2);
    } else {
      ys.push(y);
    }
  }
  const near = tape > 0 ? Math.min(tape, sp - tape) : sp;
  return {
    ys,
    inset,
    small: near * scale.pz < 28,
    tapeDrawn: tape,
  };
}

export interface SchematicDuplexShift {
  /** Horizontal shift in schematic drawing units (+ right, - left). */
  readonly dx: number;
  /** Vertical shift in schematic drawing units (+ down, - up in CSS screen coords). */
  readonly dy: number;
  /** Ratio `drawn / true` on the active offset axis (`1` when zero offset). */
  readonly k: number;
  readonly hasOffset: boolean;
}

/**
 * Maps back registration offsets (`back_offset_x_mm`, `back_offset_y_mm`) through the schematic
 * scale in the exact screen direction given by core's `LightTableGeometry` (`shift_per_offset_*`).
 * Each axis maps independently so stepping X never shifts Y.
 */
export function computeSchematicDuplexShift(
  imp: Pick<ImpositionSpec, 'back_offset_x_mm' | 'back_offset_y_mm'>,
  lightTable: LightTableGeometry | null,
  sheetK: number,
  scale: DiagramScale,
  specs: ImposeScaleSpecs,
  maxShiftUnits?: number,
): SchematicDuplexShift {
  const offX = imp.back_offset_x_mm ?? 0;
  const offY = imp.back_offset_y_mm ?? 0;
  const perX = lightTable?.shift_per_offset_x ?? -1;
  const perY = lightTable?.shift_per_offset_y ?? 1;

  const magX = scale.scaled(specs.offset, Math.abs(offX), maxShiftUnits);
  const magY = scale.scaled(specs.offset, Math.abs(offY), maxShiftUnits);

  const dx = offX === 0 || perX === 0 ? 0 : Math.sign(offX * perX) * magX;
  // PDF Y grows upward; CSS top grows downward, so positive PDF Y shift moves upward (negative dy).
  const dy = offY === 0 || perY === 0 ? 0 : -Math.sign(offY * perY) * magY;

  const maxOff = Math.max(Math.abs(offX), Math.abs(offY));
  const maxDrawn = Math.max(Math.abs(dx), Math.abs(dy));
  const trueUnits = maxOff * sheetK;
  const k = trueUnits > 0 ? maxDrawn / trueUnits : 1;

  return { dx, dy, k, hasOffset: maxOff > 0 };
}

/** Evenly spaced indices into `values`, at most `max`, always including the first and last. */
export function sampleBifoliumLadder(values: readonly number[], max: number): number[] {
  const n = values.length;
  if (n <= 0) return [];
  if (n <= max) return Array.from({ length: n }, (_, i) => i);
  return Array.from({ length: max }, (_, i) => Math.round((i * (n - 1)) / (max - 1)));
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
  digits?: number,
): string {
  const d = digits ?? (Math.abs(value % 1) > 1e-4 ? 1 : 0);
  return `${formatNumber(value, d, d)} ${unit}`;
}
