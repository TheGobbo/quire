/** The caliper a new book starts with, for Reset Defaults and while no volume is loaded. */
// mirrors crates/quire-core/src/model/mod.rs (DEFAULT_PAPER_CALIPER_MM)
export const DEFAULT_PAPER_CALIPER_MM = 0.105;
export const DEFAULT_STACK_SHEETS = 500;

/** Ruler-calculator helper bounds (UI aid only; computed caliper is validated against core bounds). */
export const STACK_SHEETS_MIN = 10;
export const STACK_SHEETS_MAX = 5000;
export const STACK_HEIGHT_MIN_MM = 0.5;
export const STACK_HEIGHT_MAX_MM = 2000;

export interface StackCaliperResult {
  /** Computed single-sheet thickness rounded to 0.001 mm (1 micrometre). */
  caliperMm: number;
  /** Whether the computed caliper falls within the core's accepted range. */
  inRange: boolean;
}

/**
 * Converts a ruler measurement of a paper stack or ream into a single-sheet caliper (mm).
 * Returns `null` when either input is non-positive or non-finite.
 */
export function caliperFromStack(
  stackMm: number,
  sheets: number,
  bounds: { min: number; max: number },
): StackCaliperResult | null {
  if (!Number.isFinite(stackMm) || !Number.isFinite(sheets) || stackMm <= 0 || sheets < 1) {
    return null;
  }
  const caliperMm = Math.round((stackMm / sheets) * 1000) / 1000;
  return {
    caliperMm,
    inRange: caliperMm >= bounds.min && caliperMm <= bounds.max,
  };
}

/** Prefills the stack height input (rounded to 0.1 mm) from the active single-sheet caliper. */
export function stackHeightForCaliper(
  caliperMm: number,
  sheets: number,
  defaultCaliperMm: number = DEFAULT_PAPER_CALIPER_MM,
): number {
  const effectiveCaliper = Number.isFinite(caliperMm) && caliperMm > 0 ? caliperMm : defaultCaliperMm;
  const effectiveSheets = Number.isFinite(sheets) && sheets >= 1 ? sheets : DEFAULT_STACK_SHEETS;
  return Math.round(effectiveCaliper * effectiveSheets * 10) / 10;
}
