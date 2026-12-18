import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';
import type { ImpositionPreviewQuery, ImpositionPreviewResult, ImpositionSpec } from '@/client/types';
import { createTranslator, type LocaleMessages } from '@/i18n';
import { makeTestVolumeSettings, TEST_CONTRACT_BOUNDS, TEST_IMPOSITION_DEFAULTS } from '@/state/store/testFixtures';
import {
  findOwnerForSelector,
  getOptionsBound,
  normalizeLinkParts,
  resolveTargetView,
  walkSectionFields,
} from '@/ui';
import { verifyOptionsHelp } from '@/ui/options/definitionContract';
import { initSync, WasmQuireSession } from '@/wasm-pkg/quire_wasm.js';
import { creepMmText } from './ImposeCreepFigures';
import { formatDimMm } from './imposeDiagramGeometry';
import { buildImposeOptionsSections } from './imposeOptions.options';
import {
  buildDefaultSewing,
  buildImposeDialogResetPatch,
  pageMarginsQuery,
  IMPOSE_PREVIEW_LINKS,
  type ImposeOptionsFormValues,
  isImposeOptionsAtDefaults,
  parseCustomSigDraft,
  resolveSigPreset,
  snapCreepMm,
  viewForImposeLink,
} from './imposeOptionsModel';

const bounds = TEST_CONTRACT_BOUNDS.imposition;
const defaults = TEST_IMPOSITION_DEFAULTS;
const resetPatch = () => buildImposeDialogResetPatch(defaults, bounds);
const atDefaults = (imp: ImpositionSpec, caliper: number) =>
  isImposeOptionsAtDefaults(imp, caliper, defaults, bounds);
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
    ...resetPatch(),
    sewing_marks: buildDefaultSewing(bounds),
  } as ImpositionSpec;
}

type SectionsContext = Parameters<typeof buildImposeOptionsSections>[0];

function buildTestSections(uprightSource = true, translate: SectionsContext['t'] = t) {
  return buildImposeOptionsSections(buildTestSectionsContext(uprightSource, translate));
}

function buildTestSectionsContext(uprightSource = true, translate: SectionsContext['t'] = t): SectionsContext {
  return {
    bounds,
    summary: null,
    minimumSheets: 8,
    previewFresh: true,
    uprightSource,
    customSheetForced: false,
    stackSheets: 500,
    stackMm: 52.5,
    stackNote: null,
    customSigsField: noopTextField,
    pageRangeField: noopTextField,
    t: translate,
    formatNumber: (n) => String(n),
    onSelectPreset: () => {},
    onSelectSheetPreset: () => {},
    onSelectOrientation: () => {},
    onEditStack: () => {},
    onCaliperChange: () => {},
    onCustomSigsDraftChange: () => {},
    onOpenSignaturesMap: () => {},
    outputHeld: false,
    onDownloadCalibrationSheet: () => {},
  };
}

describe('Impose Options Reset Defaults invariants', () => {
  it('returns true at defaults and false whenever any single resettable field is perturbed', () => {
    const def = defaultSpec();
    const defCaliper = bounds.paper_caliper_mm.default;
    expect(atDefaults(def, defCaliper)).toBe(true);
    expect(atDefaults(def, defCaliper + 0.02)).toBe(false);

    const patch = resetPatch();
    const mutate = (key: string, val: unknown): unknown => {
      if (typeof val === 'number') return val + 1;
      if (typeof val === 'boolean') return !val;
      if (val === null) return key === 'custom_signatures' ? [4, 4] : '1-8';
      if (typeof val === 'string') return `${val}-alt`;
      return val;
    };

    for (const [key, defVal] of Object.entries(patch)) {
      if (defVal === undefined || key === 'paper_caliper_mm') continue;
      if (key === 'sewing_marks') {
        const baseSewing = buildDefaultSewing(bounds);
        for (const [sKey, sVal] of Object.entries(baseSewing)) {
          const mutated: ImpositionSpec = {
            ...def,
            sewing_marks: { ...baseSewing, [sKey]: mutate(sKey, sVal) } as ImpositionSpec['sewing_marks'],
          };
          expect(atDefaults(mutated, defCaliper), `sewing_marks.${sKey}`).toBe(
            false,
          );
        }
        continue;
      }
      const mutated = { ...def, [key]: mutate(key, defVal) } as ImpositionSpec;
      expect(atDefaults(mutated, defCaliper), key).toBe(false);
    }
  });

  it('resets every setting a field of the dialog edits, and nothing else', () => {
    const values = { ...defaultSpec(), paper_caliper_mm: bounds.paper_caliper_mm.default };
    const edited = new Set<string>();
    walkSectionFields(buildTestSections(), ({ field }) => {
      const key = field.id.split('.')[0];
      if (key in values) edited.add(key);
    });
    expect(new Set(Object.keys(resetPatch()))).toEqual(edited);
  });

  it('resets each imposition field to the core imposition_defaults, never a copy of them', () => {
    const turned: ImpositionSpec = {
      ...defaults,
      sheet_width_mm: 210,
      sheet_height_mm: 297,
      format: 'octavo',
      fold_marks: true,
      sheet_margin_mm: 7,
      sewing_marks: { ...defaults.sewing_marks, stations: 3 },
    };
    for (const spec of [defaults, turned]) {
      const { paper_caliper_mm: caliper, ...patch } = buildImposeDialogResetPatch(spec, bounds);
      expect(caliper).toBe(bounds.paper_caliper_mm.default);
      for (const [key, value] of Object.entries(patch)) {
        expect(value, key).toEqual(spec[key as keyof ImpositionSpec] ?? null);
      }
    }
  });

  it('ignores Signatures Map fields when checking at-defaults state', () => {
    const def = defaultSpec();
    const defCaliper = bounds.paper_caliper_mm.default;
    const mutated: ImpositionSpec = {
      ...def,
      uniform_signatures: !def.uniform_signatures,
      balance_signatures: !def.balance_signatures,
      blank_placement: 'all_at_front',
      front_flyleaves: 2,
      back_flyleaves: 2,
    };
    expect(atDefaults(mutated, defCaliper)).toBe(true);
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
    expect(resetPatch().sewing_marks).not.toBe(defaults.sewing_marks);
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

  it.each(['en', 'de', 'fr', 'pt-BR', 'es'])('keeps print dimensions readable at field precision in %s', (locale) => {
    const { formatNumber } = createTranslator(locale, null);
    for (const mm of [0, 0.0004, 0.001, 0.004, 0.105, 0.5, 2]) {
      const expected = formatNumber(mm, 4, 2);
      expect(creepMmText(formatNumber, mm)).toBe(expected);
      expect(formatDimMm(mm, 'mm', formatNumber, 2)).toBe(`${expected} mm`);
      expect(formatDimMm(-mm, 'mm', formatNumber, 2)).toBe(`${formatNumber(-mm, 4, 2)} mm`);
    }
    for (const size of [0.0004, 0.012, 210, 297.123]) {
      expect(formatDimMm(size, 'mm', formatNumber)).toBe(`${formatNumber(size, 4)} mm`);
    }
  });

  const catalogs = import.meta.glob<{ default: LocaleMessages }>('../../i18n/locales/*.json', { eager: true });
  it.each(Object.entries(catalogs).map(([file, catalog]) => [file.split('/').at(-1)!.replace('.json', ''), catalog.default] as const))(
    'keeps each select help free of its own option names in %s',
    (locale, messages) => {
      const sections = buildTestSections(false, createTranslator(locale, messages).t);
      const values: ImposeOptionsFormValues = { ...defaultSpec(), paper_caliper_mm: bounds.paper_caliper_mm.default };
      expect(verifyOptionsHelp(sections, values, ['sheet_orientation', 'source_rotation'])).toEqual([]);
    },
  );

  it('covers every preview link part, binds every numeric field to ContractBounds, and routes every Command Palette spotlight', () => {
    const sections = buildTestSections(false);
    const values: ImposeOptionsFormValues = {
      ...defaultSpec(),
      paper_caliper_mm: bounds.paper_caliper_mm.default,
    };

    expect(verifyOptionsHelp(sections, values, ['sheet_orientation', 'source_rotation'])).toEqual([]);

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
      ['[data-testid="select-duplex-mode-dialog"]', 'duplex', 'duplex'],
      ['[data-testid="select-flip-edge-dialog"]', 'duplex', 'duplex'],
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

describe('the calibration sheet in Printer & duplex', () => {
  it('lists Center before Back, both bound to the core bounds and previewed live', () => {
    const duplex = buildImposeOptionsSections(buildTestSectionsContext()).find((section) => section.id === 'duplex')!;
    const ids = duplex.items.map((item) => item.id);
    const order = ['print_offset_x_mm', 'print_offset_y_mm', 'back_offset_x_mm', 'back_offset_y_mm', 'calibration_sheet'];
    expect(ids.slice(ids.indexOf(order[0]), ids.indexOf(order[0]) + order.length)).toEqual(order);
    for (const id of order.slice(0, 4)) {
      expect(duplex.items.find((item) => item.id === id), id).toMatchObject({ control: 'number', boundKey: id, step: 0.25 });
      expect(canStageImposition({ [id]: 1 }), id).toBe(true);
    }
  });

  it('sits right under the back shift it measures and downloads the sheet, held while output is', () => {
    let downloads = 0;
    for (const outputHeld of [false, true]) {
      const duplex = buildImposeOptionsSections({
        ...buildTestSectionsContext(),
        outputHeld,
        onDownloadCalibrationSheet: () => { downloads += 1; },
      }).find((section) => section.id === 'duplex')!;
      const ids = duplex.items.map((item) => item.id);
      const row = duplex.items[ids.indexOf('back_offset_y_mm') + 1]!;
      expect(row).toMatchObject({ id: 'calibration_sheet', control: 'button', testId: 'impose-options-calibration' });
      if (!('onAction' in row)) throw new Error('the calibration row is a button');
      const values = { ...defaultSpec(), paper_caliper_mm: bounds.paper_caliper_mm.default };
      expect(row.buttonHeld?.(values)).toBe(outputHeld);
      row.onAction?.(values, { requestClose: () => {}, requestGuard: () => {} } as never);
    }
    expect(downloads).toBe(2);
  });
});

describe('the preview query for a typeset book', () => {
  it('judges a print correction on the text block, as compile does', () => {
    const webRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../..');
    initSync({ module: readFileSync(path.join(webRoot, 'src/wasm-pkg/quire_wasm_bg.wasm')) });
    const session = new WasmQuireSession();
    try {
      const settings = makeTestVolumeSettings();
      const { layout } = settings;
      const clips = (spec: ImpositionSpec, margins: ImpositionPreviewQuery) => {
        const result: ImpositionPreviewResult = JSON.parse(session.execute_command(JSON.stringify({
          preview_imposition: {
            spec,
            query: {
              logical_pages: 64,
              source_page_w_mm: layout.trim_width_mm,
              source_page_h_mm: layout.trim_height_mm,
              upright_source: true,
              ...margins,
            },
          },
        })));
        return result.structured_warnings.filter((w) => w.code === 'back_page_clipped');
      };
      const bound = bounds.print_offset_y_mm;
      for (const y of [bound.min, bound.max]) {
        // A folio sheet the size of the spread: any vertical shift moves a page edge off the paper.
        const spec: ImpositionSpec = {
          ...settings.imposition,
          format: 'folio',
          sheet_width_mm: 2 * layout.trim_width_mm,
          sheet_height_mm: layout.trim_height_mm,
          sheet_margin_mm: 0,
          print_offset_y_mm: y,
        };
        expect(clips(spec, pageMarginsQuery(layout)), `${y} mm`).toEqual([]);
        // Without the head and foot margins the preview judges the whole page and warns.
        const { margin_top_mm: _top, margin_bottom_mm: _bottom, ...sides } = pageMarginsQuery(layout);
        expect(clips(spec, sides).map((w) => w.detail), `${y} mm`).toContainEqual(
          expect.objectContaining({ kind: 'back_page_clipped', vertical: true }),
        );
      }
      // A PDF page reports no margins, so the same shift is judged on the whole page.
      expect(pageMarginsQuery(null)).toEqual({
        margin_inner_mm: null, margin_outer_mm: null, margin_top_mm: null, margin_bottom_mm: null,
      });
    } finally {
      session.free();
    }
  });
});
