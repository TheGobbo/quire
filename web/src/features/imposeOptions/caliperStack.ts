/** The caliper a new book starts with, for Reset Defaults and while no volume is loaded. */
// mirrors crates/quire-core/src/model/mod.rs (DEFAULT_PAPER_CALIPER_MM)
export const DEFAULT_PAPER_CALIPER_MM = 0.105;
// mirrors crates/quire-core/src/model/mod.rs (paper_caliper_mm bounds)
export const CALIPER_MIN_MM = 0.04;
export const CALIPER_MAX_MM = 0.4;
export const DEFAULT_STACK_SHEETS = 500;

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
  bounds: { min: number; max: number } = { min: CALIPER_MIN_MM, max: CALIPER_MAX_MM },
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
export function stackHeightForCaliper(caliperMm: number, sheets: number): number {
  if (!Number.isFinite(caliperMm) || !Number.isFinite(sheets) || caliperMm <= 0 || sheets < 1) {
    return 50;
  }
  return Math.round(caliperMm * sheets * 10) / 10;
}
