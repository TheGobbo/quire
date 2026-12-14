import type {
  ContractBounds,
  ImpositionPatch,
  ImpositionSpec,
  IntBound,
} from '@/client/types';
import type { I18nContextValue } from '@/i18n';
import type { ImposePreviewLink, ImposePreviewTab } from './imposePreviewStage';

export type { ImposePreviewLink, ImposePreviewSide, ImposePreviewTab } from './imposePreviewStage';
export { IMPOSE_PREVIEW_LINKS } from './imposePreviewStage';

export type SigPresetId = 'standard' | 'booklet' | 'perfect' | 'custom';

/** Named bookbinding gathering presets (distinct from core input bounds/defaults). */
export const PRESET_STANDARD_SHEETS = 4;
export const PRESET_PERFECT_SHEETS = 1;

/** Form values bound by Impose Options (`ImpositionSpec` + volume caliper and ruler-stack state). */
export type ImposeOptionsFormValues = ImpositionSpec & {
  paper_caliper_mm: number;
};

// These controls are independently bounded and the live geometry reports their effects.
// Sheet fit, page ranges and signature plans need validation against the rest of the book.
const PREVIEW_FIELDS = new Set<string>([
  'creep_mm', 'creep_mode', 'paper_caliper_mm',
  'back_offset_x_mm', 'back_offset_y_mm', 'flip_edge', 'duplex_mode', 'reverse_manual_backs',
  'fold_marks', 'trim_marks', 'collation_marks', 'spine_bounds_marks',
  'mark_tone', 'mark_line_style', 'sewing_marks', 'page_positioning',
] satisfies (keyof ImpositionPatch)[]);

export function canStageImposition(patch: ImpositionPatch): boolean {
  return Object.keys(patch).every((field) => PREVIEW_FIELDS.has(field));
}

export function buildDefaultSewing(bounds: ContractBounds['imposition']) {
  return {
    mode: bounds.default_sewing_mode,
    style: bounds.default_sewing_style,
    stations: bounds.sewing_stations.default,
    margin_mm: bounds.sewing_margin_mm.default,
    tape_width_mm: bounds.sewing_tape_width_mm.default,
  };
}

/**
 * Non-numeric defaults for Reset Defaults (numeric defaults come from `ContractBounds['imposition']`).
 * Sheet size, orientation and fold show here too, but they are the press setup shared with the
 * Impose ribbon, so Reset keeps them; so do the fold, trim and collation mark switches.
 */
// mirrors crates/quire-core/src/model/imposition.rs (ImpositionSpec::default)
export const IMPOSE_DIALOG_ENUM_DEFAULTS = {
  custom_signatures: null,
  page_range: null,
  page_direction: 'ltr',
  duplex_mode: 'duplex',
  reverse_manual_backs: true,
  flip_edge: 'short_edge',
  creep_mode: 'manual',
  scaling_mode: 'original',
  page_positioning: 'spine_aligned',
  source_rotation: 'none',
  spine_bounds_marks: false,
  mark_tone: 'black',
  mark_line_style: 'solid',
} as const satisfies ImpositionPatch;

/** Builds the full Reset Defaults patch combining enum defaults with core `ContractBounds`. */
export function buildImposeDialogResetPatch(
  bounds: ContractBounds['imposition'],
): ImpositionPatch {
  return {
    ...IMPOSE_DIALOG_ENUM_DEFAULTS,
    sheets_per_signature: bounds.sheets_per_signature.default,
    back_offset_x_mm: bounds.back_offset_x_mm.default,
    back_offset_y_mm: bounds.back_offset_y_mm.default,
    creep_mm: bounds.creep_mm.default,
    paper_caliper_mm: bounds.paper_caliper_mm.default,
    sheet_margin_mm: bounds.sheet_margin_mm.default,
    sewing_marks: buildDefaultSewing(bounds),
  };
}

const NUM_EPS = 1e-6;
function sameResetValue(actual: unknown, expected: unknown, key: string): boolean {
  if (typeof expected === 'number') {
    const num = typeof actual === 'number' ? actual : undefined;
    return num !== undefined && Math.abs(num - expected) <= NUM_EPS;
  }
  if (expected === null) {
    if (key === 'custom_signatures' && Array.isArray(actual)) {
      return actual.length === 0;
    }
    if (key === 'page_range' && typeof actual === 'string') {
      return actual.trim() === '';
    }
    return actual === null || actual === undefined;
  }
  if (typeof expected === 'boolean') {
    return Boolean(actual) === expected;
  }
  if (typeof expected === 'object') {
    if (typeof actual !== 'object' || actual === null) return false;
    const actObj = actual as Record<string, unknown>;
    for (const [k, v] of Object.entries(expected as Record<string, unknown>)) {
      if (!sameResetValue(actObj[k], v, `${key}.${k}`)) return false;
    }
    return true;
  }
  return actual === expected;
}

/**
 * True while every Impose Options setting matches `buildImposeDialogResetPatch(bounds)` (disables
 * Reset Defaults). Derived directly from the reset patch so no key can drift out of sync.
 */
export function isImposeOptionsAtDefaults(
  imp: ImpositionSpec,
  caliperMm: number,
  bounds: ContractBounds['imposition'],
): boolean {
  const def = buildImposeDialogResetPatch(bounds);
  const current: Record<string, unknown> = {
    ...imp,
    paper_caliper_mm: caliperMm,
    sewing_marks: { ...buildDefaultSewing(bounds), ...imp.sewing_marks },
  };
  for (const [key, expected] of Object.entries(def)) {
    if (expected === undefined) continue;
    if (!sameResetValue(current[key], expected, key)) return false;
  }
  return true;
}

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

/** Resolves the named gathering preset matching the current signature settings. */
export function resolveSigPreset(
  imp: Pick<ImpositionSpec, 'custom_signatures' | 'sheets_per_signature'>,
  totalSheets: number,
  previewFresh: boolean,
  sheetsMax: number,
): {
  activePreset: SigPresetId;
  bookletUnsupported: boolean;
  bookletDisabled: boolean;
} {
  const hasCustom = hasCustomSignatures(imp);
  const bookletUnsupported = totalSheets > sheetsMax;
  const bookletDisabled = !previewFresh || bookletUnsupported;
  const isBooklet =
    previewFresh &&
    !hasCustom &&
    !bookletUnsupported &&
    totalSheets > 1 &&
    imp.sheets_per_signature >= totalSheets;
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

/** Validates a 1-based source page range expression against the compiled page count. */
export function validatePageRangeDraft(
  raw: string,
  maxPages: number | null,
  t: Translate,
): { normalized: string | null; error: string | null } {
  const trimmed = raw.trim();
  if (!trimmed) return { normalized: null, error: null };

  const segments = trimmed.split(',');
  for (const rawSeg of segments) {
    const seg = rawSeg.trim();
    if (!seg) {
      return { normalized: null, error: t('impose.pageRangeError.empty') };
    }
    if (seg.includes('-')) {
      const bounds = seg.split('-');
      if (bounds.length !== 2) {
        return { normalized: null, error: t('impose.pageRangeError.invalidRange', { seg }) };
      }
      const startStr = bounds[0].trim();
      const endStr = bounds[1].trim();
      if (!/^\d+$/.test(startStr)) {
        return { normalized: null, error: t('impose.pageRangeError.invalidStart', { seg }) };
      }
      const start = Number(startStr);
      if (start < 1) {
        return { normalized: null, error: t('impose.pageRangeError.startAtOne') };
      }
      if (endStr === '') {
        if (maxPages !== null && start > maxPages) {
          return {
            normalized: null,
            error: t('impose.pageRangeError.exceeds', { page: start, total: maxPages }),
          };
        }
        continue;
      }
      if (!/^\d+$/.test(endStr)) {
        return { normalized: null, error: t('impose.pageRangeError.invalidEnd', { seg }) };
      }
      const end = Number(endStr);
      if (end < start) {
        return { normalized: null, error: t('impose.pageRangeError.reversed', { seg }) };
      }
      if (maxPages !== null && end > maxPages) {
        return {
          normalized: null,
          error: t('impose.pageRangeError.exceeds', { page: end, total: maxPages }),
        };
      }
    } else {
      if (!/^\d+$/.test(seg)) {
        return { normalized: null, error: t('impose.pageRangeError.invalidPage', { seg }) };
      }
      const n = Number(seg);
      if (n < 1) {
        return { normalized: null, error: t('impose.pageRangeError.startAtOne') };
      }
      if (maxPages !== null && n > maxPages) {
        return {
          normalized: null,
          error: t('impose.pageRangeError.exceeds', { page: n, total: maxPages }),
        };
      }
    }
  }
  return { normalized: trimmed, error: null };
}

/**
 * Resolves the preview view that owns `link` when a control is hovered off-view, or `null` when
 * `link` is already drawn on `currentView`.
 */
export function viewForImposeLink(
  link: ImposePreviewLink,
  currentView: ImposePreviewTab,
): ImposePreviewTab | null {
  switch (link) {
    case 'gathering':
      return currentView === 'signatures' ? null : 'signatures';
    case 'sheet':
    case 'sheetMargin':
    case 'cells':
    case 'format':
    case 'foldMarks':
    case 'trimMarks':
    case 'spineTicks':
      return currentView === 'sheet' ? null : 'sheet';
    case 'collation':
    case 'sewing':
      return currentView === 'signatures' || currentView === 'sheet' ? null : 'sheet';
    case 'printer':
    case 'flip':
    case 'registration':
      return currentView === 'duplex' ? null : 'duplex';
    case 'creep':
      return currentView === 'creep' ? null : 'creep';
  }
}

/** Snaps a creep shift in mm to 0.001 mm, stripping IEEE-754 noise so sibling pages round alike. */
export function snapCreepMm(mm: number): number {
  const micro = Math.round(Math.abs(mm) * 1e6);
  return Math.sign(mm) * (Math.round(micro / 1000) / 1000);
}

/**
 * Leaves Impose Options once its text drafts have flushed, unless it closed meanwhile (Escape or
 * Close while a commit was still out): leaving then would open the Map, whose return reopens the
 * dialog the user had just closed.
 */
export async function leaveAfterFlush(
  flush: () => Promise<boolean | void>,
  stillOpen: () => boolean,
  leave: () => void,
): Promise<void> {
  await flush();
  if (stillOpen()) leave();
}
