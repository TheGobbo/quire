import type { ImpositionSpec, NumericBound } from '@/client/types';

// mirrors crates/quire-core/src/model/imposition.rs (ImpositionSpec::default)
/**
 * What the Print ribbon shows, disabled, while no book is open. The core gives no defaults before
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

// mirrors crates/quire-core/src/model/bounds.rs (SHEET_DIM_MIN_MM, SHEET_DIM_MAX_MM)
/** The core's sheet width and height range, for the ribbon before a book loads its bounds. */
export const BOOKLESS_SHEET_RANGE: Pick<NumericBound, 'min' | 'max'> = { min: 100, max: 1000 };
