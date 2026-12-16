/**
 * Pure schematic scale math for options dialog previews (`Diagram` preview mode).
 *
 * A schematic diagram is intentionally not to scale, like a transit map: order, direction, and
 * "bigger is bigger" always hold while tiny values remain readable and carry their true value on
 * a dimension line when linked. What a value causes on the real book page (opener overflow, wide
 * titles, clipped marks) is always computed from true millimetres, never from schematic units.
 */

/** Outer band in CSS px reserved around a diagram so edge part outlines never clip. */
export const DIAGRAM_EDGE_PX = 4;
/** Shortest horizontal dimension line in CSS px (longer than its end ticks). */
export const DIAGRAM_DIM_PX = 10;
/** Minimum vertical part height in CSS px so a dimension label fits cleanly beside the line. */
export const DIAGRAM_LABEL_PX = 16;
/** CSS reference pixels per millimetre (96 DPI / 25.4). */
export const DIAGRAM_PX_PER_MM = 96 / 25.4;
/** Default vertical bar pitch in schematic drawing units. */
export const DIAGRAM_PITCH = 9;
/** Default horizontal text bar thickness in schematic drawing units. */
export const DIAGRAM_BAR = 3.4;

export interface DiagramStageBox {
  readonly w: number;
  readonly h: number;
}

export interface DiagramScaleSpec {
  /** Minimum drawn extent: in CSS px for `scale.scaled()`, or in drawing units for `mapSchematic()`. */
  readonly lo: number;
  /** Maximum drawn extent in drawing units. */
  readonly hi: number;
  /** Maximum true domain value (from `ContractBounds`). */
  readonly max: number;
  /** Sub-linear curve exponent (defaults to `0.6` so small values get legible room). */
  readonly curve?: number;
}

export interface DiagramBudgetItem {
  readonly d: number;
  readonly lo: number;
}

export interface DiagramBudgetResult {
  readonly factor: number;
  readonly sizes: readonly number[];
}

export interface DiagramLetterOptions {
  readonly caps?: 'as_written' | 'uppercase' | 'small_caps';
  readonly track?: number;
}

export interface DiagramPackResult {
  readonly lines: number;
  readonly wide: boolean;
  readonly need: number;
}

export interface DiagramScale {
  /** CSS pixels per drawing unit (`>= 0.2`). */
  readonly pz: number;
  /** Outer outline band expressed in drawing units (`u(DIAGRAM_EDGE_PX)`). */
  readonly edge: number;
  /** Converts CSS px to drawing units at the fitted scale. */
  u: (px: number) => number;
  /** Maps a true value through a px-floored schematic spec into drawing units. */
  scaled: (spec: DiagramScaleSpec, value: number, hiOverride?: number) => number;
}

export function clamp(value: number, lo: number, hi: number): number {
  if (Number.isNaN(value)) return lo;
  return Math.max(lo, Math.min(hi, value));
}

/**
 * Rises from `lo` at zero, follows the true value in between, and levels off below `hi`. Unlike
 * `clamp` it has no flat end, so every step of a setting still moves the drawing. A floor that
 * leaves too little room raises the ceiling (`hi >= lo * 1.4`), as in `mapSchematic`.
 */
export function softClamp(value: number, lo: number, hi: number): number {
  const room = Math.max(hi, lo * 1.4) - lo;
  if (!(value > 0) || !(room > 0)) return lo;
  const rise = Math.hypot(lo, value) - lo;
  return lo + rise / Math.hypot(1, rise / room);
}

/** Computes pixels per drawing unit (`pz >= 0.2`) fitting a `w x h` diagram inside `box`. */
export function fitDiagramZoom(box: DiagramStageBox, w: number, h: number): number {
  if (!(w > 0) || !(h > 0) || !Number.isFinite(box.w) || !Number.isFinite(box.h)) {
    return 0.2;
  }
  const availW = box.w - 2 * DIAGRAM_EDGE_PX;
  const availH = box.h - 2 * DIAGRAM_EDGE_PX;
  if (!(availW > 0) || !(availH > 0)) return 0.2;
  const raw = Math.min(
    availW / (w * DIAGRAM_PX_PER_MM),
    availH / (h * DIAGRAM_PX_PER_MM),
  );
  const zoom = Math.floor(raw * 100) / 100;
  return Math.max(0.2, zoom * DIAGRAM_PX_PER_MM);
}

/** Creates an immutable scale context for rendering one diagram into `box`. */
export function createDiagramScale(box: DiagramStageBox, w: number, h: number): DiagramScale {
  const pz = fitDiagramZoom(box, w, h);
  const u = (px: number) => px / pz;
  return {
    pz,
    edge: u(DIAGRAM_EDGE_PX),
    u,
    scaled: (spec, value, hiOverride) =>
      mapSchematic(value, {
        lo: u(spec.lo),
        hi:
          hiOverride === undefined || !Number.isFinite(hiOverride)
            ? spec.hi
            : Math.min(spec.hi, hiOverride),
        max: spec.max,
        curve: spec.curve,
      }),
  };
}

/**
 * Monotonic schematic mapping:
 * - `<= 0` or non-finite draws `0` (absent, never a sliver)
 * - floor always wins over ceiling (`hi >= lo * 1.4`)
 * - positive values rise smoothly from `lo` toward `hi` with sub-linear curve
 */
export function mapSchematic(value: number, spec: DiagramScaleSpec): number {
  if (!Number.isFinite(value) || !(value > 0)) return 0;
  if (!Number.isFinite(spec.lo) || !Number.isFinite(spec.hi) || !Number.isFinite(spec.max)) {
    return 0;
  }
  const lo = Math.max(0, spec.lo);
  if (!(spec.max > 0)) return lo;
  const hi = Math.max(spec.hi, lo * 1.4);
  const ratio = Math.min(1, value / spec.max);
  const curve = spec.curve !== undefined && Number.isFinite(spec.curve) && spec.curve > 0 ? spec.curve : 0.6;
  return lo + (hi - lo) * Math.pow(ratio, curve);
}

/**
 * Fits a stack of sibling sizes into `room` by shrinking only the slack above each item's floor
 * by one common factor so larger settings stay strictly larger.
 */
export function budgetSchematic(
  items: readonly DiagramBudgetItem[],
  room: number,
): DiagramBudgetResult {
  let total = 0;
  let floors = 0;
  for (const item of items) {
    total += item.d;
    floors += Math.min(item.d, item.lo);
  }
  if (total <= room || total <= floors) {
    return { factor: 1, sizes: items.map((i) => i.d) };
  }
  const factor = Math.max(0, (room - floors) / (total - floors));
  const sizes = items.map((item) => {
    const lo = Math.min(item.d, item.lo);
    return lo + (item.d - lo) * factor;
  });
  return { factor, sizes };
}

/** Average glyph width for the preview serif at `size` (px or mm), respecting case and tracking. */
export function letterWidth(size: number, opts?: DiagramLetterOptions): number {
  const factor =
    opts?.caps === 'uppercase' ? 0.68 : opts?.caps === 'small_caps' ? 0.56 : 0.5;
  const track = opts?.track ?? 0;
  return Math.max(0.01, size * Math.max(0.2, factor + track));
}

/** Word-wraps `text` in `room` given glyph width `cw` (both in the same unit: px or mm). */
export function packText(text: string, cw: number, room: number): DiagramPackResult {
  const words = text.trim().split(/\s+/).filter(Boolean);
  if (words.length === 0) return { lines: 1, wide: false, need: 0 };
  const safeCw = Math.max(0.01, cw);
  if (!(room > 0)) {
    const need = words.reduce((acc, w) => acc + w.length * safeCw * 1.04 + safeCw * 0.5, 0);
    return { lines: words.length, wide: true, need: Math.max(0, need - safeCw * 0.5) };
  }

  let lines = 1;
  let at = 0;
  let wide = false;
  let need = 0;
  const space = safeCw * 0.5;

  for (const word of words) {
    const ww = word.length * safeCw * 1.04;
    need += ww + space;
    if (ww > room) {
      wide = true;
      if (at > 0) lines += 1;
      lines += Math.ceil(ww / room) - 1;
      at = ww % room;
      continue;
    }
    if (at > 0 && at + space + ww > room) {
      lines += 1;
      at = ww;
    } else {
      at += (at > 0 ? space : 0) + ww;
    }
  }

  return { lines, wide, need: Math.max(0, need - space) };
}

export interface WordFitOptions extends DiagramLetterOptions {
  readonly maxPx?: number;
  readonly minPx?: number;
  readonly maxLines?: number;
  readonly lineHeightRatio?: number;
}

export interface WordFitResult {
  readonly px: number;
  readonly lhPx: number;
  readonly lines: number;
}

/**
 * Picks the largest readable serif size (`>= 11px` by default) that fits `text` inside `w x h`
 * drawing units, or returns `null` when the text should draw as clean bars instead.
 */
export function fitWordInBox(
  scale: DiagramScale,
  text: string,
  w: number,
  h: number,
  opts?: WordFitOptions,
): WordFitResult | null {
  const maxPx = opts?.maxPx ?? 12;
  const minPx = Math.max(11, opts?.minPx ?? 11);
  const maxLines = opts?.maxLines ?? 1;
  const lhRatio = opts?.lineHeightRatio ?? 1.25;
  const roomPx = w * scale.pz;

  for (let px = Math.floor(maxPx); px >= minPx; px -= 1) {
    const packed = packText(text, letterWidth(px, opts), roomPx);
    if (
      packed.lines <= maxLines &&
      !packed.wide &&
      scale.u(px * lhRatio * packed.lines) <= h + 0.01
    ) {
      return { px, lhPx: Math.round(px * lhRatio), lines: packed.lines };
    }
  }
  return null;
}

/** Formats a numeric coordinate cleanly for CSS custom properties. */
export function roundCoord(n: number): number {
  return Math.round(n * 100) / 100;
}
