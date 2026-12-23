import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { describe, expect, it } from 'vitest';
import type { ExportManuscriptFormat, ExportManuscriptInput, VolumeEstimate } from '@/client/types';
import { createTranslator } from '@/i18n';
import {
  verifyOptionsEnumSets,
  verifyOptionsFields,
  verifyOptionsHelp,
  verifyOptionsStructure,
} from '@/ui/options/definitionContract';
import { walkSectionFields } from '@/ui/options/useOptionsState';
import { isOptionsGroup } from '@/ui/options/optionsTypes';
import { buildExportManuscriptSections } from './exportManuscript.options';
import {
  buildExportPayload,
  EXPORT_CHOICES,
  EXPORT_FORMATS,
  type ExportManuscriptFormState,
  isManuscriptFormat,
} from './exportManuscriptModel';

const baseState: ExportManuscriptFormState<ExportManuscriptFormat> = {
  format: 'epub',
  scope: 'work',
  volumeId: 1,
  includeExcluded: false,
  bundleImages: true,
  includeSystemFonts: true,
  includeHiddenImages: false,
  includeBookLayout: false,
};

function volume(id: number): VolumeEstimate {
  return { volume_id: id, title: 'Book', subtitle: `Part ${id}` } as VolumeEstimate;
}

function makeSections(opts: { volumes: number | VolumeEstimate[]; native: boolean }) {
  const i18n = createTranslator('en', null);
  return buildExportManuscriptSections({
    ...i18n,
    volumes: typeof opts.volumes === 'number'
      ? Array.from({ length: opts.volumes }, (_, i) => volume(i + 1))
      : opts.volumes,
    excludedCount: 2,
    showSystemFontsOption: opts.native,
    canTypeset: true,
    submitting: false,
    renderNotes: () => null,
  });
}

/** Ids of the fields the sheet renders for `values`, group visibility included. */
function shownFieldIds(
  sections: ReturnType<typeof makeSections>,
  values: ExportManuscriptFormState,
): Set<string> {
  const shown = new Set<string>();
  for (const section of sections) {
    for (const item of section.items) {
      if (isOptionsGroup(item)) {
        if (item.show && !item.show(values)) continue;
        for (const f of item.fields) if (!f.show || f.show(values)) shown.add(f.id);
      } else if (!item.show || item.show(values)) {
        shown.add(item.id);
      }
    }
  }
  return shown;
}

/** The switch or select whose value fills each optional `ExportManuscriptInput` field. */
const PAYLOAD_FIELD: Record<string, keyof ExportManuscriptInput> = {
  volumeId: 'volume_id',
  includeExcluded: 'include_excluded',
  includeHiddenImages: 'include_hidden_images',
  includeBookLayout: 'include_book_layout',
  bundleImages: 'bundle_images',
  includeSystemFonts: 'include_system_fonts',
};

function coreUnion(typeName: string): string[] {
  const coreTs = readFileSync(resolve(process.cwd(), 'src/client/generated/core.ts'), 'utf8');
  const m = new RegExp(`export type ${typeName} = ([^;]+);`).exec(coreTs);
  if (!m) throw new Error(`generated core.ts missing ${typeName}`);
  return [...m[1].matchAll(/"([^"]+)"/g)].map((x) => x[1]);
}

describe('Export Manuscript definition contract', () => {
  it('distinguishes identical titles by physical book without repeating the book label', () => {
    const volumes = [
      { ...volume(7), title: 'River', subtitle: 'North' },
      { ...volume(3), title: 'River', subtitle: null },
      { ...volume(5), title: 'River', subtitle: 'North' },
      { ...volume(9), title: 'Book 9', subtitle: 'Book 9' },
    ];
    const sections = makeSections({ volumes, native: false });
    const choices = sections[0]!.items.find((item) => item.id === 'volumeId');
    if (!choices || isOptionsGroup(choices)) throw new Error('Missing book selector');
    expect(choices.options).toEqual([
      { value: '7', label: 'Book 7 · River · North' },
      { value: '3', label: 'Book 3 · River' },
      { value: '5', label: 'Book 5 · River · North' },
      { value: '9', label: 'Book 9' },
    ]);
  });

  it('has unique ids and an accessible name on every field', () => {
    for (const volumes of [1, 2]) {
      for (const native of [true, false]) {
        expect(verifyOptionsStructure(makeSections({ volumes, native }), baseState)).toEqual([]);
        expect(
          verifyOptionsHelp(makeSections({ volumes, native }), baseState, [
            'scope', 'volumeId', 'includeExcluded', 'includeHiddenImages',
          ]),
        ).toEqual([]);
      }
    }
  });

  it('binds every plain field to an ExportManuscriptFormState key', () => {
    const keys = new Set(Object.keys(baseState));
    const violations = verifyOptionsFields(makeSections({ volumes: 2, native: true }), (field) => {
      if (field.control === 'custom') return null;
      return keys.has(field.id) ? null : `unknown form key ${field.id}`;
    });
    expect(violations).toEqual([]);
  });

  it('offers exactly the generated ExportManuscriptFormat and ExportScope unions', () => {
    expect([...EXPORT_FORMATS]).toEqual(coreUnion('ExportManuscriptFormat'));
    expect(
      verifyOptionsEnumSets(makeSections({ volumes: 2, native: true }), baseState, {
        scope: coreUnion('ExportScope'),
        volumeId: ['1', '2'],
      }),
    ).toEqual([]);
  });

  it('shows a control exactly when the payload sends the value it sets', () => {
    for (const native of [true, false]) {
      for (const volumes of [1, 2]) {
        const sections = makeSections({ volumes, native });
        for (const format of EXPORT_FORMATS) {
          for (const scope of ['work', 'volume'] as const) {
            const values = { ...baseState, format, scope };
            const shown = shownFieldIds(sections, values);
            const payload = buildExportPayload(values, native);
            for (const [fieldId, payloadKey] of Object.entries(PAYLOAD_FIELD)) {
              const sent = payload[payloadKey] !== undefined;
              // A single volume needs no choice; Typst without native fonts always sends false.
              const choosable =
                sent &&
                !(fieldId === 'volumeId' && volumes < 2) &&
                !(fieldId === 'includeSystemFonts' && !native);
              const where = `${format}/${scope}/${volumes} vol/${native ? 'native' : 'wasm'}`;
              expect(shown.has(fieldId), `${fieldId} at ${where}`).toBe(choosable);
            }
            expect(shown.has('scope')).toBe(format !== 'typst_bundle');
            expect(shown.has('scopeTypst')).toBe(format === 'typst_bundle');
          }
        }
      }
    }
  });

  it('shows no scope or option row for the .quire file and the Reading PDF', () => {
    for (const native of [true, false]) {
      for (const volumes of [1, 2]) {
        const sections = makeSections({ volumes, native });
        for (const format of EXPORT_CHOICES.filter((c) => !isManuscriptFormat(c))) {
          for (const scope of ['work', 'volume'] as const) {
            expect([...shownFieldIds(sections, { ...baseState, format, scope })]).toEqual(['format']);
          }
        }
      }
    }
  });

  it('keeps every e2e control test id on the sheet', () => {
    const ids = new Set<string>();
    walkSectionFields(makeSections({ volumes: 2, native: true }), ({ field }) => {
      if (field.testId) ids.add(field.testId);
    });
    for (const id of [
      'export-scope-control',
      'export-scope-typst-note',
      'export-volume-select',
      'export-opt-include-excluded',
      'export-opt-include-hidden',
      'export-opt-book-layout',
      'export-opt-bundle-images',
      'export-opt-system-fonts',
    ]) {
      expect(ids, id).toContain(id);
    }
  });
});
