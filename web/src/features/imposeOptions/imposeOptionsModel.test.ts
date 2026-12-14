import { describe, expect, it } from 'vitest';
import type { ImpositionSpec } from '@/client/types';
import { makeTestVolumeSettings, TEST_CONTRACT_BOUNDS } from '@/state/store/testFixtures';
import {
  findOwnerForSelector,
  getOptionsBound,
  normalizeLinkParts,
  resolveTargetView,
  walkSectionFields,
} from '@/ui';
import { buildImposeOptionsSections } from './imposeOptions.options';
import {
  buildDefaultSewing,
  buildImposeDialogResetPatch,
  IMPOSE_DIALOG_ENUM_DEFAULTS,
  IMPOSE_PREVIEW_LINKS,
  type ImposeOptionsFormValues,
  isImposeOptionsAtDefaults,
  leaveAfterFlush,
  parseCustomSigDraft,
  resolveSigPreset,
  snapCreepMm,
  validatePageRangeDraft,
  viewForImposeLink,
} from './imposeOptionsModel';

const bounds = TEST_CONTRACT_BOUNDS.imposition;
const t = (key: string, params?: Record<string, string | number>) =>
  params ? `${key}:${JSON.stringify(params)}` : key;
const noopTextField = {
  draft: null,
  error: null,
  setDraft: () => {},
  commit: async () => {},
  cancel: () => {},
};

function defaultSpec(): ImpositionSpec {
  const base = makeTestVolumeSettings().imposition;
  return {
    ...base,
    ...buildImposeDialogResetPatch(bounds),
    sewing_marks: buildDefaultSewing(bounds),
  } as ImpositionSpec;
}

function buildTestSections(uprightSource = true) {
  return buildImposeOptionsSections({
    bounds,
    summary: null,
    minimumSheets: 8,
    previewFresh: true,
    uprightSource,
    customSheetForced: false,
    stackSheets: 500,
    stackMm: 52.5,
    stackRangeError: null,
    customSigsField: noopTextField,
    pageRangeField: noopTextField,
    t,
    formatNumber: (n) => String(n),
    onSelectPreset: () => {},
    onSelectSheetPreset: () => {},
    onSelectOrientation: () => {},
    onEditStack: () => {},
    onCaliperChange: () => {},
    onCustomSigsDraftChange: () => {},
    onPageRangeDraftChange: () => {},
    onOpenSignaturesMap: () => {},
  });
}

describe('Impose Options Reset Defaults invariants', () => {
  it('returns true at defaults and false whenever any single resettable field is perturbed', () => {
    const def = defaultSpec();
    const defCaliper = bounds.paper_caliper_mm.default;
    expect(isImposeOptionsAtDefaults(def, defCaliper, bounds)).toBe(true);
    expect(isImposeOptionsAtDefaults(def, defCaliper + 0.02, bounds)).toBe(false);

    const resetPatch = buildImposeDialogResetPatch(bounds);
    const mutate = (key: string, val: unknown): unknown => {
      if (typeof val === 'number') return val + 1;
      if (typeof val === 'boolean') return !val;
      if (val === null) return key === 'custom_signatures' ? [4, 4] : '1-8';
      if (typeof val === 'string') return `${val}-alt`;
      return val;
    };

    for (const [key, defVal] of Object.entries(resetPatch)) {
      if (defVal === undefined || key === 'paper_caliper_mm') continue;
      if (key === 'sewing_marks') {
        const baseSewing = buildDefaultSewing(bounds);
        for (const [sKey, sVal] of Object.entries(baseSewing)) {
          const mutated: ImpositionSpec = {
            ...def,
            sewing_marks: { ...baseSewing, [sKey]: mutate(sKey, sVal) } as ImpositionSpec['sewing_marks'],
          };
          expect(isImposeOptionsAtDefaults(mutated, defCaliper, bounds), `sewing_marks.${sKey}`).toBe(
            false,
          );
        }
        continue;
      }
      const mutated = { ...def, [key]: mutate(key, defVal) } as ImpositionSpec;
      expect(isImposeOptionsAtDefaults(mutated, defCaliper, bounds), key).toBe(false);
    }
  });

  it('ignores non-reset ribbon/Signatures Map fields when checking at-defaults state', () => {
    const def = defaultSpec();
    const defCaliper = bounds.paper_caliper_mm.default;
    const mutated: ImpositionSpec = {
      ...def,
      format: 'octavo',
      sheet_width_mm: 420,
      sheet_height_mm: 297,
      fold_marks: true,
      trim_marks: true,
      collation_marks: false,
      uniform_signatures: true,
      front_flyleaves: 2,
      back_flyleaves: 2,
    };
    expect(isImposeOptionsAtDefaults(mutated, defCaliper, bounds)).toBe(true);
  });

  it('builds fresh enum defaults without sharing mutable sewing objects', () => {
    const a = buildDefaultSewing(bounds);
    const b = buildDefaultSewing(bounds);
    expect(a).toEqual({
      mode: bounds.default_sewing_mode,
      style: bounds.default_sewing_style,
      stations: bounds.sewing_stations.default,
      margin_mm: bounds.sewing_margin_mm.default,
      tape_width_mm: bounds.sewing_tape_width_mm.default,
    });
    expect(a).not.toBe(b);
    expect(buildImposeDialogResetPatch(bounds).flip_edge).toBe(IMPOSE_DIALOG_ENUM_DEFAULTS.flip_edge);
  });
});

describe('Impose Options blur-commit draft validation invariants', () => {
  it('parses custom signature schedules strictly against core sheets_per_signature bounds', () => {
    expect(parseCustomSigDraft('', bounds.sheets_per_signature, t)).toEqual({
      list: null,
      error: null,
    });
    expect(parseCustomSigDraft('  4, 4 2  ', bounds.sheets_per_signature, t)).toEqual({
      list: [4, 4, 2],
      error: null,
    });
    expect(parseCustomSigDraft('4, abc', bounds.sheets_per_signature, t).error).toContain(
      'impose.customSigsError.invalid',
    );
    expect(
      parseCustomSigDraft(String(bounds.sheets_per_signature.max + 1), bounds.sheets_per_signature, t)
        .error,
    ).toContain('impose.customSigsError.outOfRange');
    expect(
      parseCustomSigDraft(String(bounds.sheets_per_signature.min - 1), bounds.sheets_per_signature, t)
        .error,
    ).toContain('impose.customSigsError.outOfRange');
  });

  it('validates 1-based page ranges including open-ended ranges, reversals, and page-count caps', () => {
    expect(validatePageRangeDraft('   ', 32, t)).toEqual({ normalized: null, error: null });
    expect(validatePageRangeDraft('1-8, 12, 20-', 32, t)).toEqual({
      normalized: '1-8, 12, 20-',
      error: null,
    });
    expect(validatePageRangeDraft('1,,3', 32, t).error).toContain('impose.pageRangeError.empty');
    expect(validatePageRangeDraft('0-8', 32, t).error).toContain('impose.pageRangeError.startAtOne');
    expect(validatePageRangeDraft('10-4', 32, t).error).toContain('impose.pageRangeError.reversed');
    expect(validatePageRangeDraft('1-40', 32, t).error).toContain('impose.pageRangeError.exceeds');
    expect(validatePageRangeDraft('40-', 32, t).error).toContain('impose.pageRangeError.exceeds');
    expect(validatePageRangeDraft('1-2-3', 32, t).error).toContain(
      'impose.pageRangeError.invalidRange',
    );
  });
});

describe('Impose Options presets, snapping, and section contracts', () => {
  it('resolves signature presets cleanly across standard, booklet, perfect, and custom states', () => {
    const def = defaultSpec();
    expect(resolveSigPreset(def, 8, true, bounds.sheets_per_signature.max).activePreset).toBe(
      'standard',
    );
    expect(
      resolveSigPreset({ ...def, sheets_per_signature: 1 }, 8, true, bounds.sheets_per_signature.max)
        .activePreset,
    ).toBe('perfect');
    expect(
      resolveSigPreset({ ...def, sheets_per_signature: 8 }, 8, true, bounds.sheets_per_signature.max)
        .activePreset,
    ).toBe('booklet');
    expect(
      resolveSigPreset(
        { ...def, custom_signatures: [4, 4] },
        8,
        true,
        bounds.sheets_per_signature.max,
      ).activePreset,
    ).toBe('custom');
    expect(
      resolveSigPreset(def, bounds.sheets_per_signature.max + 1, true, bounds.sheets_per_signature.max)
        .bookletDisabled,
    ).toBe(true);
  });

  it('matches only the minimum unpadded booklet and rejects stale or unknown counts', () => {
    const max = bounds.sheets_per_signature.max;
    const def = defaultSpec();
    for (let sheets = 1; sheets <= max; sheets++) {
      const imp = { ...def, sheets_per_signature: sheets };
      expect(resolveSigPreset(imp, sheets, true, max).activePreset).toBe('booklet');
      expect(resolveSigPreset(imp, sheets, false, max).bookletDisabled).toBe(true);
      expect(resolveSigPreset(imp, 0, true, max).bookletDisabled).toBe(true);
      expect(resolveSigPreset(imp, sheets - 1, true, max).activePreset).not.toBe('booklet');
      expect(resolveSigPreset({ ...imp, custom_signatures: [sheets] }, sheets, true, max).activePreset)
        .toBe('custom');
    }
  });

  it("snaps creep to the field's 0.001 mm and rounds both pages of a bifolium alike", () => {
    expect(snapCreepMm(0.105 * 3)).toBe(0.315);
    expect(snapCreepMm(0.6)).toBe(0.6);
    expect(snapCreepMm(0.0857142857)).toBe(0.086);
    expect(snapCreepMm(0)).toBe(0);
    expect(snapCreepMm(-0.0857142857)).toBe(-0.086);
    expect(snapCreepMm(0.5249999999999999)).toBe(snapCreepMm(0.5250000000000001));
    expect(snapCreepMm(0.1575 - 1e-15)).toBe(0.158);
    expect(snapCreepMm(0.1575 + 1e-15)).toBe(0.158);
  });

  it('covers every preview link part, binds every numeric field to ContractBounds, and routes every Command Palette spotlight', () => {
    const sections = buildTestSections(false);
    const values: ImposeOptionsFormValues = {
      ...defaultSpec(),
      paper_caliper_mm: bounds.paper_caliper_mm.default,
    };

    const usedParts = new Set<string>();
    walkSectionFields(sections, ({ field }) => {
      for (const part of normalizeLinkParts(field.part)) {
        expect(IMPOSE_PREVIEW_LINKS).toContain(part);
        usedParts.add(part);
      }
      if (field.control === 'number' || field.boundKey) {
        const key = field.boundKey ?? field.id;
        expect(getOptionsBound(bounds, key), `missing ContractBound for ${key}`).toBeDefined();
      }
    });
    for (const link of IMPOSE_PREVIEW_LINKS) {
      expect(usedParts.has(link), `preview link part "${link}" has no owning control`).toBe(true);
      const owner = viewForImposeLink(link, 'signatures') ?? 'signatures';
      expect(['signatures', 'sheet', 'duplex', 'creep']).toContain(owner);
      expect(viewForImposeLink(link, owner), link).toBeNull();
    }

    // Every Impose Options Command Palette spotlight selector must resolve to its owning section.
    const paletteExpectations: ReadonlyArray<readonly [string, string, string]> = [
      ['[data-testid="input-sheets-per-sig"]', 'signatures', 'signatures'],
      ['[data-testid="input-custom-signatures"]', 'signatures', 'signatures'],
      ['[data-testid="input-page-range"]', 'signatures', 'signatures'],
      ['[data-testid="select-sheet-preset-dialog"]', 'layout', 'sheet'],
      ['[data-testid="sheet-orientation-control-dialog"]', 'layout', 'sheet'],
      ['[data-testid="select-impose-format-dialog"]', 'layout', 'sheet'],
      ['[data-testid="select-impose-page-direction"]', 'layout', 'sheet'],
      ['[data-testid="input-sheet-margin"]', 'layout', 'sheet'],
      ['[data-testid="select-scaling-mode"]', 'layout', 'sheet'],
      ['[data-testid="select-page-positioning"]', 'layout', 'sheet'],
      ['[data-testid="select-source-rotation"]', 'layout', 'sheet'],
      ['[data-testid="select-duplex-mode"]', 'duplex', 'duplex'],
      ['[data-testid="select-flip-edge"]', 'duplex', 'duplex'],
      ['[data-testid="creep-mode-control"]', 'creep', 'creep'],
      ['[data-testid="input-offset-x"]', 'duplex', 'duplex'],
      ['[data-testid="input-offset-y"]', 'duplex', 'duplex'],
      ['[data-testid="switch-fold-marks-dialog"]', 'marks', 'sheet'],
      ['[data-testid="switch-trim-marks-dialog"]', 'marks', 'sheet'],
      ['[data-testid="switch-collation-marks-dialog"]', 'marks', 'sheet'],
      ['[data-testid="select-sewing-mode"]', 'marks', 'sheet'],
      ['[data-testid="input-sewing-margin"]', 'marks', 'sheet'],
    ];

    const allViews = ['signatures', 'sheet', 'duplex', 'creep'] as const;
    for (const [selector, expectedSection, expectedView] of paletteExpectations) {
      const owner = findOwnerForSelector(sections, values, selector);
      expect(owner, `selector ${selector} should resolve in Impose Options`).not.toBeNull();
      expect(owner!.section.id, selector).toBe(expectedSection);
      const resolvedView = resolveTargetView(
        values,
        null,
        owner!.section,
        owner!.field,
        allViews,
      );
      expect(resolvedView, selector).toBe(expectedView);
    }
  });
});

describe('leaveAfterFlush', () => {
  const deferred = () => {
    let resolve!: () => void;
    const promise = new Promise<void>((r) => {
      resolve = r;
    });
    return { promise, resolve };
  };

  it('leaves once the drafts have flushed, not before', async () => {
    const flush = deferred();
    const left: string[] = [];
    const done = leaveAfterFlush(() => flush.promise, () => true, () => left.push('map'));
    await Promise.resolve();
    expect(left).toEqual([]);
    flush.resolve();
    await done;
    expect(left).toEqual(['map']);
  });

  it('stays put when the dialog closed while a commit was still out', async () => {
    const flush = deferred();
    let open = true;
    const left: string[] = [];
    const done = leaveAfterFlush(() => flush.promise, () => open, () => left.push('map'));
    open = false; // Escape before the reply
    flush.resolve();
    await done;
    expect(left).toEqual([]);
  });
});
