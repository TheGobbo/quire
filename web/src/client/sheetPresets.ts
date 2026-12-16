import { SHEET_PRESETS as paperSizes } from './generated/core';
import type { ImpositionSpec } from './types';

export function inchesFromMm(mm: number): number {
  return mm / 25.4;
}

export const SHEET_PRESETS = paperSizes.map(([name, long, short, inches]) => ({
  id: name.toLowerCase(),
  name,
  long,
  short,
  inches,
}));

/** Even a fraction of a millimetre can affect trim clearance. Keep those dimensions editable. */
export function matchedSheetPresetId({
  sheet_width_mm: w,
  sheet_height_mm: h,
}: Pick<ImpositionSpec, 'sheet_width_mm' | 'sheet_height_mm'>): string {
  return (
    SHEET_PRESETS.find(
      (p) => (w === p.long && h === p.short) || (w === p.short && h === p.long),
    )?.id ?? 'custom'
  );
}
