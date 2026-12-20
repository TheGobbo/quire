import { describe, expect, it } from 'vitest';
import type { ImpositionSpec } from '@/client/types';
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
import type { ImposeFigureValues } from '@/features/imposeFigures/imposeFigureModel';
import { IMPOSE_PREVIEW_LINKS } from '@/features/imposeFigures/imposePreviewStage';
import { canStageImposition } from '@/features/imposeFigures/useImpositionPreview';
import { PAGE_PAPER_PARTS } from '@/features/pagePaper/pagePaper.options';
import { buildImposeOptionsSections } from './imposeOptions.options';
import { SIGNATURES_PARTS } from '@/features/signatures/signaturesModel';
import {
  buildDefaultSewing,
  markPrinterChecked,
  viewForImposeLink,
} from './imposeOptionsModel';

const bounds = TEST_CONTRACT_BOUNDS.imposition;
const defaults = TEST_IMPOSITION_DEFAULTS;
const t = (key: string, params?: Record<string, string | number>) =>
  params ? `${key}:${JSON.stringify(params)}` : key;

function defaultSpec(): ImpositionSpec {
  const base = makeTestVolumeSettings().imposition;
  return {
    ...base,
    ...defaults,
    sewing_marks: buildDefaultSewing(bounds),
  } as ImpositionSpec;
}

type SectionsContext = Parameters<typeof buildImposeOptionsSections>[0];

function buildTestSections(translate: SectionsContext['t'] = t) {
  return buildImposeOptionsSections(buildTestSectionsContext(translate));
}

function buildTestSectionsContext(translate: SectionsContext['t'] = t): SectionsContext {
  return {
    bounds,
    summary: null,
    stackSheets: 500,
    stackMm: 52.5,
    stackNote: null,
    t: translate,
    formatNumber: (n) => String(n),
    onEditStack: () => {},
    onCaliperChange: () => {},
    outputHeld: false,
    onDownloadCalibrationSheet: () => {},
    onPrinterTrue: () => {},
  };
}

describe('Impose Options section contracts', () => {
  const catalogs = import.meta.glob<{ default: LocaleMessages }>('../../i18n/locales/*.json', { eager: true });
  it.each(Object.entries(catalogs).map(([file, catalog]) => [file.split('/').at(-1)!.replace('.json', ''), catalog.default] as const))(
    'keeps each select help free of its own option names in %s',
    (locale, messages) => {
      const sections = buildTestSections(createTranslator(locale, messages).t);
      const values: ImposeFigureValues = { ...defaultSpec(), paper_caliper_mm: bounds.paper_caliper_mm.default };
      expect(verifyOptionsHelp(sections, values)).toEqual([]);
    },
  );

  it('covers every preview link part, binds every numeric field to ContractBounds, and routes every Command Palette spotlight', () => {
    const sections = buildTestSections();
    const values: ImposeFigureValues = {
      ...defaultSpec(),
      paper_caliper_mm: bounds.paper_caliper_mm.default,
    };

    expect(verifyOptionsHelp(sections, values)).toEqual([]);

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
    // The paper, its fold and the page cells belong to Page & Paper, which draws the same sheet,
    // and the gathered sheets to the Signatures dialog, which draws the same folding.
    for (const link of IMPOSE_PREVIEW_LINKS) {
      const elsewhere = [...PAGE_PAPER_PARTS, ...SIGNATURES_PARTS] as readonly string[];
      expect(usedParts.has(link), `preview link part "${link}" is owned by exactly one dialog`)
        .toBe(!elsewhere.includes(link));
      const owner = viewForImposeLink(link, 'signatures') ?? 'signatures';
      expect(['signatures', 'sheet', 'duplex', 'creep']).toContain(owner);
      expect(viewForImposeLink(link, owner), link).toBeNull();
    }

    // Every Impose Options Command Palette spotlight selector must resolve to its owning section.
    const paletteExpectations: ReadonlyArray<readonly [string, string, string]> = [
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
  it('lists Image shift before Back, both bound to the core bounds and previewed live', () => {
    const duplex = buildImposeOptionsSections(buildTestSectionsContext()).find((section) => section.id === 'duplex')!;
    const ids = duplex.items.map((item) => item.id);
    const order = [
      'print_offset_x_mm', 'print_offset_y_mm', 'back_offset_x_mm', 'back_offset_y_mm', 'calibration_note', 'calibration_sheet',
    ];
    expect(ids.slice(ids.indexOf(order[0]), ids.indexOf(order[0]) + order.length)).toEqual(order);
    for (const id of order.slice(0, 4)) {
      expect(duplex.items.find((item) => item.id === id), id).toMatchObject({ control: 'number', boundKey: id, step: 0.25 });
      expect(canStageImposition({ [id]: 1 }), id).toBe(true);
    }
  });

  it('explains itself in a note right under the back shift it measures', () => {
    const duplex = buildImposeOptionsSections(buildTestSectionsContext()).find((section) => section.id === 'duplex')!;
    const ids = duplex.items.map((item) => item.id);
    expect(duplex.items[ids.indexOf('back_offset_y_mm') + 1]).toMatchObject({
      id: 'calibration_note',
      control: 'info',
      part: 'registration',
      label: 'impose.calibrationNote',
    });
  });

  it('downloads the sheet from a labelled row under its note, held while output is', () => {
    let downloads = 0;
    for (const outputHeld of [false, true]) {
      const duplex = buildImposeOptionsSections({
        ...buildTestSectionsContext(),
        outputHeld,
        onDownloadCalibrationSheet: () => { downloads += 1; },
      }).find((section) => section.id === 'duplex')!;
      const ids = duplex.items.map((item) => item.id);
      const row = duplex.items[ids.indexOf('calibration_note') + 1]!;
      // A label and a button, so the button lines up with the controls above and below it.
      expect(row).toMatchObject({
        id: 'calibration_sheet',
        control: 'button',
        label: 'impose.calibrationSheetLabel',
        testId: 'impose-options-calibration',
      });
      expect('wide' in row && row.wide).toBeFalsy();
      if (!('onAction' in row)) throw new Error('the calibration row is a button');
      const values = { ...defaultSpec(), paper_caliper_mm: bounds.paper_caliper_mm.default };
      expect(row.buttonHeld?.(values)).toBe(outputHeld);
      row.onAction?.(values, { requestClose: () => {}, requestGuard: () => {} } as never);
    }
    expect(downloads).toBe(2);
  });
});

describe('the printer check in Printer & duplex', () => {
  const OFFSETS = ['print_offset_x_mm', 'print_offset_y_mm', 'back_offset_x_mm', 'back_offset_y_mm'] as const;

  it('marks the printer checked with any calibration value, 0 included, and with nothing else', () => {
    for (const field of OFFSETS) {
      for (const value of [0, -0.5, 1.25]) {
        const patch = markPrinterChecked({ [field]: value });
        expect(patch, field).toEqual({ [field]: value, printer_checked: true });
        expect(canStageImposition(patch), field).toBe(true);
      }
    }
    for (const patch of [{ creep_mm: 1 }, { flip_edge: 'long_edge' as const }, { duplex_mode: 'manual_duplex' as const }]) {
      expect(markPrinterChecked(patch)).toEqual(patch);
    }
  });

  it('never overrides a printer check the patch already states', () => {
    const reset = { print_offset_x_mm: 0, back_offset_y_mm: 0, printer_checked: false };
    expect(markPrinterChecked(reset)).toEqual(reset);
  });

  it('offers "prints true" under the calibration sheet only while the printer is unchecked', () => {
    let marked = 0;
    const duplex = buildImposeOptionsSections({
      ...buildTestSectionsContext(),
      onPrinterTrue: () => { marked += 1; },
    }).find((section) => section.id === 'duplex')!;
    const ids = duplex.items.map((item) => item.id);
    const row = duplex.items[ids.indexOf('calibration_sheet') + 1]!;
    expect(row).toMatchObject({ id: 'printer_checked', control: 'button', testId: 'impose-options-printer-true' });
    if (!('onAction' in row)) throw new Error('the prints true row is a button');
    const values = { ...defaultSpec(), paper_caliper_mm: bounds.paper_caliper_mm.default };
    expect(row.show?.({ ...values, printer_checked: false })).toBe(true);
    expect(row.show?.({ ...values, printer_checked: true })).toBe(false);
    row.onAction?.(values, { requestClose: () => {}, requestGuard: () => {} } as never);
    expect(marked).toBe(1);
  });
});
