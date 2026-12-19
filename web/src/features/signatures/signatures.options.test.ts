import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { describe, expect, it } from 'vitest';
import type { ImpositionSpec } from '@/client/types';
import { createTranslator, type LocaleMessages } from '@/i18n';
import { makeTestVolumeSettings, TEST_CONTRACT_BOUNDS } from '@/state/store/testFixtures';
import { resolveOffState } from '@/ui';
import {
  extractCoreStructKeys,
  verifyOptionsBounds,
  verifyOptionsEnumSets,
  verifyOptionsFields,
  verifyOptionsHelp,
  verifyOptionsParts,
  verifyOptionsRevealSelectors,
  verifyOptionsStructure,
} from '@/ui/options/definitionContract';
import { walkShownFields } from '@/ui/options/useOptionsState';
import { buildSignaturesSections, type SignaturesBuilderContext, type SignaturesSection } from './signatures.options';
import {
  parseCustomSigDraft,
  resolveSigPreset,
  SIGNATURES_PARTS,
  SIGNATURES_RESET_FIELDS,
  viewForSignaturesPart,
} from './signaturesModel';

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
const VALUES: ImpositionSpec = makeTestVolumeSettings().imposition;
type SignaturesField = Extract<SignaturesSection['items'][number], { control: unknown }>;

function build(overrides: Partial<SignaturesBuilderContext> = {}) {
  return buildSignaturesSections({
    bounds,
    minimumSheets: 8,
    previewFresh: true,
    customSigsField: noopTextField,
    pageRangeField: noopTextField,
    t,
    onSelectPreset: () => {},
    onCustomSigsDraftChange: () => {},
    ...overrides,
  });
}

function fieldsOf(values: ImpositionSpec, sections = build()) {
  const fields = new Map<string, SignaturesField>();
  walkShownFields(sections, values, ({ field }) => fields.set(field.id, field));
  return fields;
}

describe('Signatures definition contract', () => {
  it('reads Gatherings, then Blanks & flyleaves, every number bound to ContractBounds', () => {
    const sections = build();
    expect(sections.map((s) => s.id)).toEqual(['gatherings', 'blanks']);
    expect(verifyOptionsStructure(sections, VALUES)).toEqual([]);
    expect(verifyOptionsBounds(sections, bounds).violations).toEqual([]);
    expect(verifyOptionsBounds(sections, bounds).boundKeys.sort()).toEqual([
      'back_flyleaves', 'front_flyleaves', 'sheets_per_signature',
    ]);
    const parts = verifyOptionsParts(sections, VALUES, SIGNATURES_PARTS);
    expect(parts.violations).toEqual([]);
    expect([...parts.seenParts].sort()).toEqual([...SIGNATURES_PARTS].sort());
    expect(verifyOptionsHelp(sections, VALUES)).toEqual([]);
  });

  it('offers every core blank placement, and nothing else', () => {
    expect(verifyOptionsEnumSets(build(), VALUES, {
      blank_placement: ['all_at_back', 'more_in_back', 'split', 'more_in_front', 'all_at_front'],
    })).toEqual([]);
  });

  it('edits only imposition settings, beside the preset shortcut', () => {
    const coreTs = readFileSync(resolve(process.cwd(), 'src/client/generated/core.ts'), 'utf8');
    const impositionKeys = extractCoreStructKeys(coreTs, 'ImpositionSpec');
    expect(
      verifyOptionsFields(build(), (field) =>
        field.id === 'sig_preset' || impositionKeys.has(field.id) ? null : `unknown key ${field.id}`),
    ).toEqual([]);
  });

  it('resets each section through the settings it shows, and no setting twice', () => {
    const shown = new Map<string, string[]>();
    walkShownFields(build(), VALUES, ({ field, section }) => {
      if (field.id !== 'sig_preset') shown.set(section.id, [...(shown.get(section.id) ?? []), field.id]);
    });
    for (const [section, fields] of shown) {
      const reset: readonly string[] = SIGNATURES_RESET_FIELDS[section as keyof typeof SIGNATURES_RESET_FIELDS].imposition;
      expect([...reset].sort(), section).toEqual([...fields].sort());
    }
  });

  it('outlines the folding for the gathering and the map for blanks and flyleaves', () => {
    expect(viewForSignaturesPart('gathering', 'folding')).toBeNull();
    expect(viewForSignaturesPart('gathering', 'map')).toBe('folding');
    for (const part of ['blank', 'frontFlyleaf', 'backFlyleaf'] as const) {
      expect(viewForSignaturesPart(part, 'map')).toBeNull();
      expect(viewForSignaturesPart(part, 'folding')).toBe('map');
    }
  });

  it('routes every spotlight selector to its section and the drawing that shows it', () => {
    expect(
      verifyOptionsRevealSelectors(build(), VALUES, ['folding', 'map'], 'map', [
        ['[data-testid="select-sig-preset"]', 'gatherings', 'folding'],
        ['[data-testid="input-sheets-per-sig"]', 'gatherings', 'folding'],
        ['[data-testid="input-custom-signatures"]', 'gatherings', 'folding'],
        ['[data-testid="sig-dialog-uniform-sigs"]', 'gatherings', 'folding'],
        ['[data-testid="sig-dialog-balance-sigs"]', 'gatherings', 'folding'],
        ['[data-testid="input-page-range"]', 'gatherings', 'map'],
        ['[data-testid="sig-map-blank-placement"]', 'blanks', 'map'],
        ['[data-testid="sig-dialog-front-flyleaves"]', 'blanks', 'map'],
        ['[data-testid="sig-dialog-back-flyleaves"]', 'blanks', 'map'],
      ]),
    ).toEqual([]);
  });

  const catalogs = import.meta.glob<{ default: LocaleMessages }>('../../i18n/locales/*.json', { eager: true });
  it.each(Object.entries(catalogs).map(([file, catalog]) => [file.split('/').at(-1)!.replace('.json', ''), catalog.default] as const))(
    'keeps each select help free of its own option names in %s',
    (locale, messages) => {
      expect(verifyOptionsHelp(build({ t: createTranslator(locale, messages).t }), VALUES)).toEqual([]);
    },
  );
});

describe('Signatures gathering modes', () => {
  it('states once why custom sizes turn off Uniform and Balance, and why Uniform turns off Balance', () => {
    const custom = { ...VALUES, custom_signatures: [4, 4] };
    const uniform = fieldsOf(custom).get('uniform_signatures')!;
    const balance = fieldsOf(custom).get('balance_signatures')!;
    expect(resolveOffState(uniform.off?.(custom))).toEqual({ disabled: true, note: { text: 'sig.customSizesActive' } });
    expect(resolveOffState(balance.off?.(custom))).toEqual({ disabled: true, note: null });

    const uniformOn = { ...VALUES, uniform_signatures: true, custom_signatures: null };
    expect(resolveOffState(uniform.off?.(uniformOn)).disabled).toBe(false);
    expect(resolveOffState(balance.off?.(uniformOn)).note?.text).toBe('sig.balanceOffUniform');
  });

  it('shows only the active mode while keeping the saved switches', () => {
    const fields = fieldsOf(VALUES);
    const uniform = fields.get('uniform_signatures')!;
    const balance = fields.get('balance_signatures')!;
    for (const uniform_signatures of [false, true]) {
      for (const balance_signatures of [false, true]) {
        const saved = { ...VALUES, custom_signatures: [4, 4], uniform_signatures, balance_signatures };
        expect([uniform.get?.(saved), balance.get?.(saved)]).toEqual([false, false]);
        const restored = { ...saved, custom_signatures: null };
        expect([uniform.get?.(restored), balance.get?.(restored)]).toEqual([
          uniform_signatures, !uniform_signatures && balance_signatures,
        ]);
      }
    }
  });
});

describe('Signatures presets and custom sizes', () => {
  it('parses custom signature schedules strictly against core sheets_per_signature bounds', () => {
    expect(parseCustomSigDraft('', bounds.sheets_per_signature, t)).toEqual({ list: null, error: null });
    expect(parseCustomSigDraft('  4, 4 2  ', bounds.sheets_per_signature, t)).toEqual({
      list: [4, 4, 2],
      error: null,
    });
    expect(parseCustomSigDraft('4, abc', bounds.sheets_per_signature, t).error).toContain(
      'impose.customSigsError.invalid',
    );
    for (const n of [bounds.sheets_per_signature.max + 1, bounds.sheets_per_signature.min - 1]) {
      expect(parseCustomSigDraft(String(n), bounds.sheets_per_signature, t).error).toContain(
        'impose.customSigsError.outOfRange',
      );
    }
  });

  it('resolves signature presets across standard, booklet, perfect, and custom states', () => {
    const max = bounds.sheets_per_signature.max;
    const def = { ...VALUES, custom_signatures: null, sheets_per_signature: 4 };
    expect(resolveSigPreset(def, 8, true, max).activePreset).toBe('standard');
    expect(resolveSigPreset({ ...def, sheets_per_signature: 1 }, 8, true, max).activePreset).toBe('perfect');
    expect(resolveSigPreset({ ...def, sheets_per_signature: 8 }, 8, true, max).activePreset).toBe('booklet');
    expect(resolveSigPreset({ ...def, custom_signatures: [4, 4] }, 8, true, max).activePreset).toBe('custom');
    expect(resolveSigPreset(def, max + 1, true, max).bookletDisabled).toBe(true);
  });

  it('matches only the minimum unpadded booklet and rejects stale or unknown counts', () => {
    const max = bounds.sheets_per_signature.max;
    for (let sheets = 1; sheets <= max; sheets++) {
      const imp = { ...VALUES, custom_signatures: null, sheets_per_signature: sheets };
      expect(resolveSigPreset(imp, sheets, true, max).activePreset).toBe('booklet');
      expect(resolveSigPreset(imp, sheets, false, max).bookletDisabled).toBe(true);
      expect(resolveSigPreset(imp, 0, true, max).bookletDisabled).toBe(true);
      expect(resolveSigPreset(imp, sheets - 1, true, max).activePreset).not.toBe('booklet');
      expect(resolveSigPreset({ ...imp, custom_signatures: [sheets] }, sheets, true, max).activePreset)
        .toBe('custom');
    }
  });

  it('offers each preset result once and Custom only while custom sizes or counts are set', () => {
    const presetOptions = (v: ImpositionSpec, minimumSheets: number) => {
      const field = fieldsOf(v, build({ minimumSheets })).get('sig_preset')!;
      const options = typeof field.options === 'function' ? field.options(v) : field.options!;
      return options.map((o) => o.value);
    };
    const standard = { ...VALUES, custom_signatures: null, sheets_per_signature: 4 };
    expect(presetOptions(standard, 8)).toEqual(['standard', 'booklet', 'perfect']);
    // A four-sheet booklet is the Standard setting: it is offered once, as Booklet.
    expect(presetOptions(standard, 4)).toEqual(['booklet', 'perfect']);
    expect(presetOptions({ ...standard, custom_signatures: [2, 3] }, 8))
      .toEqual(['standard', 'booklet', 'perfect', 'custom']);
  });
});
