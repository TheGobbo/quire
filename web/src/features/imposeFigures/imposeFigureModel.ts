import type { ImpositionSpec } from '@/client/types';
import type { ImposePreviewLink, ImposeSheetFace } from './imposePreviewStage';

/** What the imposition figures draw: the volume's imposition spec and its paper caliper. */
export type ImposeFigureValues = ImpositionSpec & {
  paper_caliper_mm: number;
};

/** True when an explicit custom signature schedule is active. */
export function hasCustomSignatures(imp: Pick<ImpositionSpec, 'custom_signatures'>): boolean {
  return Boolean(imp.custom_signatures && imp.custom_signatures.length > 0);
}

export type GatheringMode = 'custom' | 'uniform' | 'balanced' | 'fixed';

/** Inactive switches keep their saved preference, but only the active mode is shown. */
export function gatheringMode(
  imp: Pick<ImpositionSpec, 'custom_signatures' | 'uniform_signatures' | 'balance_signatures'>,
): GatheringMode {
  if (hasCustomSignatures(imp)) return 'custom';
  if (imp.uniform_signatures) return 'uniform';
  return imp.balance_signatures ? 'balanced' : 'fixed';
}

const OUTER_FRONT: ImposeSheetFace = { inner: false, side: 'front' };

/**
 * The one face of a signature that carries `link`'s printed marks, or `null` when they print on
 * every sheet, on every front, or nowhere. The sheet figure shows one face at a time, so this is
 * the face it must offer while the user points at the setting.
 */
// mirrors crates/quire-core/src/impose/geometry.rs (compute_sheet_marks_mm)
export function faceForImposeLink(
  link: ImposePreviewLink,
  imp: Pick<ImpositionSpec, 'sewing_marks'>,
  centerfoldIsBack: boolean,
): ImposeSheetFace | null {
  switch (link) {
    case 'collation':
    case 'spineTicks':
      return OUTER_FRONT;
    case 'sewing':
      if (imp.sewing_marks?.mode === 'spine_outside') return OUTER_FRONT;
      if (imp.sewing_marks?.mode === 'signature_center') {
        return { inner: true, side: centerfoldIsBack ? 'back' : 'front' };
      }
      return null;
    default:
      return null;
  }
}

/** Snaps a creep shift in mm to 0.001 mm, stripping IEEE-754 noise so sibling pages round alike. */
export function snapCreepMm(mm: number): number {
  const micro = Math.round(Math.abs(mm) * 1e6);
  return Math.sign(mm) * (Math.round(micro / 1000) / 1000);
}
