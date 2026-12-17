import type { ImpositionBounds, NumericBound } from '@/client/types';
import type { I18nContextValue } from '@/i18n';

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
  /** A book can save it, only a preview can draw it, or neither accepts it. */
  range: 'saved' | 'preview' | 'refused';
}

/**
 * Converts a ruler measurement of a paper stack or ream into a single-sheet caliper (mm).
 * Returns `null` when either input is non-positive or non-finite.
 */
export function caliperFromStack(
  stackMm: number,
  sheets: number,
  bounds: Pick<ImpositionBounds, 'paper_caliper_mm' | 'preview_caliper_mm'>,
): StackCaliperResult | null {
  if (!Number.isFinite(stackMm) || !Number.isFinite(sheets) || stackMm <= 0 || sheets < 1) {
    return null;
  }
  const caliperMm = Math.round((stackMm / sheets) * 1000) / 1000;
  const within = ({ min, max }: NumericBound) => caliperMm >= min && caliperMm <= max;
  return {
    caliperMm,
    range: within(bounds.paper_caliper_mm)
      ? 'saved'
      : within(bounds.preview_caliper_mm) ? 'preview' : 'refused',
  };
}

/** Why the stack's thickness is not stored: a preview-only trial, or a value no preview draws. */
export function caliperStackNote(
  { caliperMm, range }: StackCaliperResult,
  bounds: Pick<ImpositionBounds, 'paper_caliper_mm' | 'preview_caliper_mm'>,
  { t, formatNumber }: Pick<I18nContextValue, 't' | 'formatNumber'>,
): { text: string; error: boolean } {
  const trial = range === 'preview';
  const { min, max } = trial ? bounds.paper_caliper_mm : bounds.preview_caliper_mm;
  return {
    text: t(trial ? 'warn.caliperPreviewOnly' : 'impose.caliperStackRange', {
      mm: formatNumber(caliperMm, 3, 2),
      min: formatNumber(min, 2, 2),
      max: formatNumber(max, 2, 2),
    }),
    error: !trial,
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
