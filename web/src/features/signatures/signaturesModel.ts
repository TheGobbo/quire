import type { ImpositionSpec, IntBound, SettingResetFields } from '@/client/types';
import { hasCustomSignatures } from '@/features/imposeFigures/imposeFigureModel';
import type { I18nContextValue } from '@/i18n';

/** The two drawings of the Signatures dialog: the folded gathering and the map of every signature. */
export type SignaturesView = 'folding' | 'map';

/** The test id prefix of a signature's row on the map, which a warning about it spotlights. */
export const SIGNATURE_ROW_TESTID = 'sig-dialog-row-';

export function signatureRowTestId(sig: number): string {
  return `${SIGNATURE_ROW_TESTID}${sig}`;
}

/**
 * The parts the fields light up: the gathered sheets on the folding, and on the map the blank
 * pages the printer adds and the flyleaves at each end of the book.
 */
export type SignaturesPart = 'gathering' | 'blank' | 'frontFlyleaf' | 'backFlyleaf';

export const SIGNATURES_PARTS: readonly SignaturesPart[] = ['gathering', 'blank', 'frontFlyleaf', 'backFlyleaf'];

/** The drawing that shows `part`, or `null` when `currentView` already does. */
export function viewForSignaturesPart(part: SignaturesPart, currentView: SignaturesView): SignaturesView | null {
  const home: SignaturesView = part === 'gathering' ? 'folding' : 'map';
  return home === currentView ? null : home;
}

/** What each section's reset puts back, by section id. */
export const SIGNATURES_RESET_FIELDS = {
  gatherings: {
    imposition: ['sheets_per_signature', 'custom_signatures', 'uniform_signatures', 'balance_signatures', 'page_range'],
  },
  blanks: { imposition: ['blank_placement', 'front_flyleaves', 'back_flyleaves'] },
} as const satisfies Record<string, SettingResetFields>;

export type SigPresetId = 'standard' | 'booklet' | 'perfect' | 'custom';

/** Named bookbinding gathering presets (distinct from core input bounds/defaults). */
export const PRESET_STANDARD_SHEETS = 4;
export const PRESET_PERFECT_SHEETS = 1;

/** Resolves the named gathering preset matching the current signature settings. */
export function resolveSigPreset(
  imp: Pick<ImpositionSpec, 'custom_signatures' | 'sheets_per_signature'>,
  minimumSheets: number,
  previewFresh: boolean,
  sheetsMax: number,
): {
  activePreset: SigPresetId;
  bookletUnsupported: boolean;
  bookletDisabled: boolean;
} {
  const hasCustom = hasCustomSignatures(imp);
  const bookletUnsupported = minimumSheets > sheetsMax;
  const bookletDisabled = !previewFresh || minimumSheets < 1 || bookletUnsupported;
  const isBooklet = !bookletDisabled && !hasCustom && imp.sheets_per_signature === minimumSheets;
  const isStandard = !hasCustom && imp.sheets_per_signature === PRESET_STANDARD_SHEETS && !isBooklet;
  const isPerfect = !hasCustom && imp.sheets_per_signature === PRESET_PERFECT_SHEETS && !isBooklet;
  const activePreset: SigPresetId = isStandard
    ? 'standard'
    : isBooklet
      ? 'booklet'
      : isPerfect
        ? 'perfect'
        : 'custom';
  return { activePreset, bookletUnsupported, bookletDisabled };
}

type Translate = I18nContextValue['t'];

/** Parses and validates a custom signature schedule string against core `sheets_per_signature` bounds. */
export function parseCustomSigDraft(
  raw: string,
  sheetsBounds: IntBound,
  t: Translate,
): { list: number[] | null; error: string | null } {
  const trimmed = raw.trim();
  if (!trimmed) return { list: null, error: null };
  const parts = trimmed.split(/[\s,]+/).filter(Boolean);
  const out: number[] = [];
  for (const p of parts) {
    if (!/^\d+$/.test(p)) {
      return { list: null, error: t('impose.customSigsError.invalid', { value: p }) };
    }
    const n = Number(p);
    if (n < sheetsBounds.min || n > sheetsBounds.max) {
      return { list: null, error: t('impose.customSigsError.outOfRange', { n }) };
    }
    out.push(n);
  }
  return { list: out.length > 0 ? out : null, error: null };
}
