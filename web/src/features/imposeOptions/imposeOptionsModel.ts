import type {
  ContractBounds,
  ImpositionPatch,
  ImpositionPreviewQuery,
  ImpositionSpec,
  IntBound,
  SourceRotation,
} from '@/client/types';
import type { I18nContextValue, MessageKey } from '@/i18n';
import type {
  ImposePreviewLink,
  ImposePreviewTab,
  ImposeSheetFace,
} from './imposePreviewStage';

export type {
  ImposePreviewLink,
  ImposePreviewSide,
  ImposePreviewTab,
  ImposeSheetFace,
} from './imposePreviewStage';
export { IMPOSE_PREVIEW_LINKS } from './imposePreviewStage';

export type SigPresetId = 'standard' | 'booklet' | 'perfect' | 'custom';

/** Named bookbinding gathering presets (distinct from core input bounds/defaults). */
export const PRESET_STANDARD_SHEETS = 4;
export const PRESET_PERFECT_SHEETS = 1;

/** Labels for how a PDF's source pages turn, in the order Impose Options lists them. */
export const SOURCE_ROTATION_LABELS = {
  none: 'impose.rotNone',
  cw90: 'impose.rotCw',
  ccw90: 'impose.rotCcw',
  odd_cw_even_ccw: 'impose.rotOddCw',
  odd_ccw_even_cw: 'impose.rotOddCcw',
} as const satisfies Record<SourceRotation, MessageKey>;

/** Form values bound by Impose Options (`ImpositionSpec` + volume caliper and ruler-stack state). */
export type ImposeOptionsFormValues = ImpositionSpec & {
  paper_caliper_mm: number;
};

// These controls are independently bounded and the live geometry reports their effects.
// Sheet fit, page ranges and signature plans need validation against the rest of the book.
const PREVIEW_FIELDS = new Set<string>([
  'creep_mm', 'creep_mode', 'paper_caliper_mm',
  'print_offset_x_mm', 'print_offset_y_mm', 'back_offset_x_mm', 'back_offset_y_mm', 'printer_checked',
  'flip_edge', 'duplex_mode', 'reverse_manual_backs',
  'fold_marks', 'trim_marks', 'collation_marks', 'spine_bounds_marks',
  'mark_tone', 'mark_line_style', 'sewing_marks', 'page_positioning',
] satisfies (keyof ImpositionPatch)[]);

export function canStageImposition(patch: ImpositionPatch): boolean {
  return Object.keys(patch).every((field) => PREVIEW_FIELDS.has(field));
}

const CALIBRATION_FIELDS = [
  'print_offset_x_mm', 'print_offset_y_mm', 'back_offset_x_mm', 'back_offset_y_mm',
] as const satisfies readonly (keyof ImpositionPatch)[];

/**
 * Entering a reading from the calibration sheet checks the printer. A field only commits a value
 * that changed, so a reading of 0 in a field already at 0 sends nothing: "My printer prints true"
 * covers all four readings at 0. The core never infers the check from the offsets, so the edit
 * says so, and a patch that already states the check (Reset) keeps it.
 */
export function markPrinterChecked<P extends ImpositionPatch>(patch: P): P {
  return patch.printer_checked === undefined && CALIBRATION_FIELDS.some((field) => patch[field] !== undefined)
    ? { ...patch, printer_checked: true }
    : patch;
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

/** Every setting Impose Options shows that its Reset Defaults puts back. Gathering switches and flyleaves belong to the Signatures Map. */
const IMPOSE_RESET_FIELDS = [
  'sheet_width_mm',
  'sheet_height_mm',
  'format',
  'sheets_per_signature',
  'custom_signatures',
  'page_range',
  'page_direction',
  'duplex_mode',
  'reverse_manual_backs',
  'flip_edge',
  'creep_mm',
  'creep_mode',
  'print_offset_x_mm',
  'print_offset_y_mm',
  'back_offset_x_mm',
  'back_offset_y_mm',
  'printer_checked',
  'sheet_margin_mm',
  'scaling_mode',
  'page_positioning',
  'source_rotation',
  'fold_marks',
  'trim_marks',
  'collation_marks',
  'spine_bounds_marks',
  'mark_tone',
  'mark_line_style',
] as const satisfies readonly (keyof ImpositionPatch & keyof ImpositionSpec)[];

/**
 * Builds the Reset Defaults patch for every field Impose Options shows from the imposition a new
 * book starts with (`VolumeSettingsView.imposition_defaults`), plus the paper thickness default.
 */
export function buildImposeDialogResetPatch(
  defaults: ImpositionSpec,
  bounds: ContractBounds['imposition'],
): ImpositionPatch {
  const patch: Record<string, unknown> = {};
  for (const key of IMPOSE_RESET_FIELDS) patch[key] = defaults[key] ?? null;
  return {
    ...(patch as ImpositionPatch),
    sewing_marks: { ...defaults.sewing_marks },
    paper_caliper_mm: bounds.paper_caliper_mm.default,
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
 * True while every Impose Options setting matches `buildImposeDialogResetPatch` (disables Reset
 * Defaults). Derived directly from the reset patch so no key can drift out of sync.
 */
export function isImposeOptionsAtDefaults(
  imp: ImpositionSpec,
  caliperMm: number,
  defaults: ImpositionSpec,
  bounds: ContractBounds['imposition'],
): boolean {
  const def = buildImposeDialogResetPatch(defaults, bounds);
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
    case 'center':
    case 'registration':
      return currentView === 'duplex' ? null : 'duplex';
    case 'creep':
      return currentView === 'creep' ? null : 'creep';
  }
}

const OUTER_FRONT: ImposeSheetFace = { inner: false, side: 'front' };

/**
 * The one face of a signature that carries `link`'s printed marks, or `null` when they print on
 * every sheet, on every front, or nowhere. The Sheet layout figure shows one face at a time, so
 * this is the face it must offer while the user points at the setting.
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

/** The faces that carry marks the book prints on no other face. */
export function singleFaceMarks(
  imp: Pick<ImpositionSpec, 'collation_marks' | 'spine_bounds_marks' | 'sewing_marks'>,
  centerfoldIsBack: boolean,
): ImposeSheetFace[] {
  const links: ImposePreviewLink[] = ['sewing'];
  if (imp.collation_marks) links.push('collation');
  if (imp.spine_bounds_marks) links.push('spineTicks');
  return links.flatMap((link) => faceForImposeLink(link, imp, centerfoldIsBack) ?? []);
}

/** The Printed marks setting behind each spec field, for faces a change or a press should show. */
const MARK_FIELD_LINKS: Partial<Record<string, ImposePreviewLink>> = {
  collation_marks: 'collation',
  spine_bounds_marks: 'spineTicks',
  sewing_marks: 'sewing',
};

/** The link of a spec field or a sheet field id (`sewing_marks.stations`) whose marks sit on one face. */
export function markLinkOfField(field: string): ImposePreviewLink | null {
  return MARK_FIELD_LINKS[field.split('.')[0]] ?? null;
}

/** The part of a preview query that picks the face the Sheet layout and Duplex figures draw. */
export function sheetFaceQuery(face: ImposeSheetFace): Pick<ImpositionPreviewQuery, 'is_back' | 'sheet_target'> {
  return { is_back: face.side === 'back', sheet_target: face.inner ? 'innermost' : undefined };
}

/** Snaps a creep shift in mm to 0.001 mm, stripping IEEE-754 noise so sibling pages round alike. */
export function snapCreepMm(mm: number): number {
  const micro = Math.round(Math.abs(mm) * 1e6);
  return Math.sign(mm) * (Math.round(micro / 1000) / 1000);
}
