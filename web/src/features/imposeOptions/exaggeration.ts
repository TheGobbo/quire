/** Largest factor a preview draws a shift at, so a tiny real shift never reads as a large one. */
export const MAX_EXAGGERATION = 40;

/** Curve constant: `drawnShift` starts at `MAX_EXAGGERATION`× near zero. */
const A = 1 / (MAX_EXAGGERATION - 1);

/**
 * How far a preview draws a real shift of `real`, given `room` (same unit) before the shifted part
 * would leave its page. Compressive: about `MAX_EXAGGERATION`× near zero, strictly increasing,
 * equal to `room` only when `real` is, and true scale (1×) from there on.
 */
export function drawnShift(real: number, room: number): number {
  if (!(real > 0) || !(room > 0)) return Math.max(0, real) || 0;
  const t = real / room;
  if (t >= 1) return real;
  return (room * (1 + A) * t) / (t + A);
}

/**
 * The factor one figure draws all its shifts at: `drawnShift(real, room) / real`, where `real` is
 * the largest shift in the figure. 1 when `real` or `room` is zero or invalid.
 */
export function exaggerationFactor(real: number, room: number): number {
  if (!(real > 0) || !(room > 0)) return 1;
  return drawnShift(real, room) / real;
}

/**
 * Drawn millimetres per real millimetre of a back offset near zero. At the desktop stage (about
 * 2 CSS px per sheet mm on A4) a 0.1 mm step draws about 2.5 px and 1 mm about 15 px.
 */
export const OFFSET_GAIN = 12;

/**
 * How far the Duplex figure draws a back offset of `real` mm on one axis, given `room` mm the
 * blocks may move. Odd and strictly increasing; each further millimetre draws less than the one
 * before, and the drawn shift approaches `room` without reaching it. Each axis is drawn on its
 * own, so one offset never moves the blocks along the other axis.
 */
export function offsetShift(real: number, room: number, gain = OFFSET_GAIN): number {
  if (!Number.isFinite(real) || !(room > 0) || !(gain > 0)) return 0;
  const a = Math.abs(real) * gain;
  return (Math.sign(real) * room * a) / (room + a);
}

/**
 * Where the Duplex figure draws the back layer, in sheet mm (x right, y up): each back offset
 * times the core's shift per mm of offset, eased by `offsetShift` within one `room` for both axes.
 * `room` comes from the page sizes alone, never from the offsets.
 */
export function drawnBackShift(
  offset: { x: number; y: number },
  perOffset: { x: number; y: number },
  room: number,
): { x: number; y: number } {
  return {
    x: offsetShift(offset.x * perOffset.x, room),
    y: offsetShift(offset.y * perOffset.y, room),
  };
}

/**
 * A creep shift in mm as the preview prints it: snapped to the 0.001 mm the creep field shows.
 * Float noise goes first (at 1e-6 mm), so the two pages of one bifolium never round apart.
 */
export function snapCreepMm(mm: number): number {
  const micro = Math.round(Math.abs(mm) * 1e6);
  return Math.sign(mm) * (Math.round(micro / 1000) / 1000);
}
