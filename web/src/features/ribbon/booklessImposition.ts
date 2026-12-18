import type { ImpositionSpec, NumericBound } from '@/client/types';

/**
 * What the Impose ribbon shows, disabled, while no book is open. The core gives no defaults before
 * a book exists, so coreParity holds these to `ImpositionSpec::default()`.
 */
export const BOOKLESS_IMPOSITION: Pick<
  ImpositionSpec,
  'sheet_width_mm' | 'sheet_height_mm' | 'format' | 'duplex_mode' | 'flip_edge'
> = {
  sheet_width_mm: 297,
  sheet_height_mm: 210,
  format: 'folio',
  duplex_mode: 'duplex',
  flip_edge: 'long_edge',
};

/** The core's sheet width and height range, for the ribbon before a book loads its bounds. */
export const BOOKLESS_SHEET_RANGE: Pick<NumericBound, 'min' | 'max'> = { min: 100, max: 1000 };
