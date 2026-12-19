import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { describe, expect, it } from 'vitest';
import type { PageFitFixes, ScalingMode, TrimPresetFit } from '@/client/types';
import { pageFitLine } from '@/features/printSummary';
import { createTranslator, defaultTranslator, type LocaleMessages } from '@/i18n';
import { makeTestVolumeSettings, TEST_CONTRACT_BOUNDS } from '@/state/store/testFixtures';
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
import {
  buildPagePaperSections,
  FIT_PAGE_SIZE,
  PAGE_PAPER_PARTS,
  PAGE_PAPER_RESET_FIELDS,
  pagePaperBounds,
  pagePaperResetFields,
  type PagePaperField,
  type PagePaperValues,
  pageFloorNote,
  pageRoomNote,
  trimFitWord,
  trimPresetOptions,
  viewForPagePaperPart,
} from './pagePaper.options';

const settings = makeTestVolumeSettings();
const VALUES: PagePaperValues = {
  ...settings.imposition,
  ...settings.layout,
};

function build(overrides: Partial<Parameters<typeof buildPagePaperSections>[0]> = {}) {
  const sections = buildPagePaperSections({
    t: defaultTranslator.t,
    formatNumber: defaultTranslator.formatNumber,
    canTypeset: true,
    summary: settings.imposition_summary,
    trimPresets: settings.trim_presets,
    pageFitFixes: null,
    customTrimForced: false,
    customSheetForced: false,
    onSelectSheetPreset: () => {},
    onSelectOrientation: () => {},
    onSelectTrim: () => {},
    pageFloor: { width_mm: settings.page_floor_width_mm, height_mm: settings.page_floor_height_mm },
    marginsHeld: null,
    directionNote: null,
    ...overrides,
  });
  const fields = new Map<string, PagePaperField>();
  walkShownFields(sections, VALUES, ({ field }) => fields.set(field.id, field));
  return { sections, fields };
}

const ROOM = { page_room_width_mm: 143.5, page_room_height_mm: 200 };
const optionLabels = (values: PagePaperValues, presets: readonly TrimPresetFit[], pageScale: number) =>
  trimPresetOptions(defaultTranslator, presets, values, { page_scale: pageScale, ...ROOM }).map((o) => String(o.label));

const catalogs = import.meta.glob<{ default: LocaleMessages }>('../../i18n/locales/*.json', { eager: true });

describe('Page & Paper definition contract', () => {
  it('reads Paper & Fit, then Margins, for a manuscript', () => {
    const { sections, fields } = build();
    expect(verifyOptionsStructure(sections, VALUES)).toEqual([]);
    expect(sections.map((section) => [section.id, section.view])).toEqual([['paper', 'sheet'], ['margins', 'pages']]);
    expect(sections[0].items.map((item) => item.id)).toEqual(['paper-fold', 'page-fit']);
    const bounds = { ...TEST_CONTRACT_BOUNDS.imposition, ...TEST_CONTRACT_BOUNDS.layout };
    expect(verifyOptionsBounds(sections, bounds).violations).toEqual([]);
    const res = verifyOptionsParts(sections, VALUES, PAGE_PAPER_PARTS);
    expect(res.violations).toEqual([]);
    expect(res.seenParts.size).toBe(PAGE_PAPER_PARTS.length);
    expect(verifyOptionsHelp(sections, VALUES, ['sheet_orientation'])).toEqual([]);
    // The text direction sits right under the binding direction.
    const pageFit = sections[0].items[1];
    const order = 'fields' in pageFit ? pageFit.fields.map((field) => field.id) : [];
    expect(order.indexOf('text_direction')).toBe(order.indexOf('page_direction') + 1);
    expect(fields.has('source_rotation')).toBe(false);
  });

  it('keeps a PDF to the paper, fold, fit, binding and source rotation on the sheet', () => {
    const { sections, fields } = build({ canTypeset: false });
    expect(verifyOptionsStructure(sections, VALUES)).toEqual([]);
    expect(sections.map((section) => [section.id, section.view])).toEqual([['paper', 'sheet']]);
    const res = verifyOptionsParts(sections, VALUES, PAGE_PAPER_PARTS);
    expect(res.violations).toEqual([]);
    expect([...res.seenParts].sort()).toEqual(['binding', 'cells', 'format', 'sheet', 'sheetMargin']);
    expect(verifyOptionsHelp(sections, VALUES, ['sheet_orientation'])).toEqual([]);
    for (const id of ['trim_preset', 'text_direction', 'margin_inner_mm']) expect(fields.has(id), id).toBe(false);
    for (const id of ['page_direction', 'scaling_mode', 'sheet_margin_mm', 'source_rotation']) {
      expect(fields.has(id), id).toBe(true);
    }
  });

  it('offers every core value of each choice, and nothing else', () => {
    const fit = { scaling_mode: ['original', 'fit'], page_positioning: ['spine_aligned', 'centered'], page_direction: ['ltr', 'rtl'] };
    expect(verifyOptionsEnumSets(build().sections, VALUES, { ...fit, text_direction: ['ltr', 'rtl'] })).toEqual([]);
    expect(verifyOptionsEnumSets(build({ canTypeset: false }).sections, VALUES, {
      ...fit,
      source_rotation: ['none', 'cw90', 'ccw90', 'odd_cw_even_ccw', 'odd_ccw_even_cw'],
    })).toEqual([]);
  });

  it('resets each section through its own fields, a PDF without typography', () => {
    expect(pagePaperResetFields('paper', true)).toBe(PAGE_PAPER_RESET_FIELDS.paper);
    expect(pagePaperResetFields('paper', false)).toBe(PAGE_PAPER_RESET_FIELDS.paperPdf);
    expect(pagePaperResetFields('margins', true)).toBe(PAGE_PAPER_RESET_FIELDS.margins);
    expect(PAGE_PAPER_RESET_FIELDS.paperPdf.typography).toEqual([]);
    const paperKeys: string[] = [...PAGE_PAPER_RESET_FIELDS.paper.imposition, ...PAGE_PAPER_RESET_FIELDS.paper.typography];
    for (const key of PAGE_PAPER_RESET_FIELDS.margins.typography) expect(paperKeys).not.toContain(key);
  });

  it('notes a text and binding direction that disagree under the text direction only', () => {
    const note = 'The text runs right to left but the pages bind on the left.';
    const { fields } = build({ directionNote: note });
    expect(fields.get('text_direction')!.note!(VALUES)).toEqual({ text: note, tone: 'warn', testId: 'direction-mismatch-note' });
    expect(fields.get('page_direction')!.note?.(VALUES) ?? null).toBeNull();
    expect(build().fields.get('text_direction')!.note!(VALUES)).toBeNull();
  });

  it('outlines a part from the other drawing, and the binding on neither', () => {
    expect(viewForPagePaperPart('binding', 'sheet')).toBeNull();
    expect(viewForPagePaperPart('binding', 'pages')).toBeNull();
    expect(viewForPagePaperPart('textFlow', 'sheet')).toBe('pages');
    expect(viewForPagePaperPart('marginInner', 'sheet')).toBe('pages');
    expect(viewForPagePaperPart('cells', 'pages')).toBe('sheet');
    expect(viewForPagePaperPart('sheetMargin', 'sheet')).toBeNull();
  });

  it.each(Object.entries(catalogs).map(([file, catalog]) => [file.split('/').at(-1)!.replace('.json', ''), catalog.default] as const))(
    'keeps each select help free of its own option names in %s',
    (locale, messages) => {
      const translate = createTranslator(locale, messages);
      const { sections } = build({ t: translate.t, formatNumber: translate.formatNumber });
      expect(verifyOptionsHelp(sections, VALUES, ['sheet_orientation'])).toEqual([]);
    },
  );

  it('edits only the imposition and the layout the other surfaces edit', () => {
    const { sections } = build();
    const coreTs = readFileSync(resolve(process.cwd(), 'src/client/generated/core.ts'), 'utf8');
    const layoutKeys = extractCoreStructKeys(coreTs, 'LayoutSpec');
    const impositionKeys = extractCoreStructKeys(coreTs, 'ImpositionSpec');
    const picks = new Set(['sheet_preset', 'sheet_orientation', 'trim_preset']);
    expect(
      verifyOptionsFields(sections, (field) =>
        picks.has(field.id) || layoutKeys.has(field.id) || impositionKeys.has(field.id)
          ? null
          : `unknown key ${field.id}`),
    ).toEqual([]);
  });

  it('routes every spotlight selector to the drawing of its part', () => {
    const { sections } = build({ customTrimForced: true });
    expect(
      verifyOptionsRevealSelectors(sections, VALUES, ['sheet', 'pages'], 'sheet', [
        ['[data-testid="select-sheet-preset-dialog"]', 'paper', 'sheet'],
        ['[data-testid="select-impose-format-dialog"]', 'paper', 'sheet'],
        ['[data-testid="select-trim-preset-dialog"]', 'paper', 'sheet'],
        ['[data-testid="input-trim-width-dialog"]', 'paper', 'sheet'],
        ['[data-testid="input-sheet-margin"]', 'paper', 'sheet'],
        ['[data-testid="select-scaling-mode"]', 'paper', 'sheet'],
        ['[data-testid="select-page-positioning"]', 'paper', 'sheet'],
        ['[data-testid="select-page-direction"]', 'paper', 'sheet'],
        ['[data-testid="select-text-direction"]', 'paper', 'pages'],
        ['[data-testid="input-margin-inner-dialog"]', 'margins', 'pages'],
        ['[data-testid="input-margin-outer-dialog"]', 'margins', 'pages'],
        ['[data-testid="input-margin-top-dialog"]', 'margins', 'pages'],
        ['[data-testid="input-margin-bottom-dialog"]', 'margins', 'pages'],
      ]),
    ).toEqual([]);
  });
});

describe('Page & Paper page sizes', () => {
  const modes: ScalingMode[] = ['original', 'fit'];

  it('labels the current size with the fit the fold line states, whatever the stored preset scale', () => {
    const a5 = { ...VALUES, trim_width_mm: 148, trim_height_mm: 210 };
    for (const scaling_mode of modes) {
      for (const pageScale of [0.5, 0.94, 0.999, 1, 1.07]) {
        const values = { ...a5, scaling_mode };
        // The stored preset scale lags behind; the summary is the scale the sheets print at.
        const stale = settings.trim_presets.map((p) => ({ ...p, page_scale: 0.3 }));
        const label = optionLabels(values, stale, pageScale)[1];
        expect(label.startsWith('A5 (148 × 210 mm) · ')).toBe(true);
        const fit = label.split(' · ')[1];
        expect(fit).toBe(trimFitWord(defaultTranslator, pageScale, scaling_mode));
        // The fold's note names the same percentage, or none when the page fits.
        const line = pageFitLine(defaultTranslator, values, { page_scale: pageScale }).text;
        const pct = /(\d+)%/.exec(line)?.[1];
        if (fit === 'fits') expect(pct).toBeUndefined();
        else if (fit === 'too big') expect(pct).toBeDefined();
        else expect(fit).toBe(`prints at ${pct}%`);
      }
    }
  });

  it('labels the other sizes with the core scale for their own page', () => {
    const values = { ...VALUES, trim_width_mm: 120, trim_height_mm: 180 };
    const presets: TrimPresetFit[] = [
      { preset: 'a5', width_mm: 148, height_mm: 210, page_scale: 1 },
      { preset: 'trade', width_mm: 152.4, height_mm: 228.6, page_scale: 0.875 },
      { preset: 'pocket', width_mm: 110, height_mm: 178, page_scale: 1.1 },
      { preset: 'royal', width_mm: 156, height_mm: 234, page_scale: 0.8549 },
    ];
    expect(optionLabels({ ...values, scaling_mode: 'original' }, presets, 0.2)).toEqual([
      'Fit paper & fold · 143.5 × 200 mm',
      'A5 (148 × 210 mm) · fits',
      'Trade 6×9" (152.4 × 228.6 mm) · too big',
      'Pocket (110 × 178 mm) · prints at 110%',
      'Royal (156 × 234 mm) · too big',
      'Custom (mm)',
    ]);
    expect(optionLabels({ ...values, scaling_mode: 'fit' }, presets, 0.2).slice(2, 5)).toEqual([
      'Trade 6×9" (152.4 × 228.6 mm) · prints at 87%',
      'Pocket (110 × 178 mm) · prints at 110%',
      'Royal (156 × 234 mm) · prints at 85%',
    ]);
  });

  it('states the room the core gives one page while the page keeps its own size', () => {
    const room = { page_room_width_mm: 143.5, page_room_height_mm: 69.25 };
    for (const scaling_mode of modes) {
      for (const page_scale of [0.9, 1]) {
        if (scaling_mode === 'original' && page_scale < 1) continue;
        const note = pageRoomNote(defaultTranslator, { ...VALUES, scaling_mode }, { ...room, page_scale }, [], null);
        expect(note).toEqual({
          text: 'This paper and fold give pages up to 143.5 × 69.25 mm.',
          tone: 'muted',
          testId: 'page-room-note',
        });
      }
    }
    const { fields } = build();
    expect(fields.get('trim_preset')!.note!(VALUES)).toEqual(
      pageRoomNote(defaultTranslator, VALUES, settings.imposition_summary, settings.trim_presets, null),
    );
  });

  it('names the fix the core found while Original scaling shrinks the page', () => {
    const pocket: PagePaperValues = {
      ...VALUES,
      sheet_width_mm: 297,
      sheet_height_mm: 210,
      format: 'octavo',
      scaling_mode: 'original',
      trim_width_mm: 110,
      trim_height_mm: 178,
    };
    const summary = { page_scale: 0.5899, page_room_width_mm: 74.25, page_room_height_mm: 105 };
    const a3 = { name: 'A3', width_mm: 420, height_mm: 297 };
    const note = (values: PagePaperValues, fixes: PageFitFixes | null) =>
      pageRoomNote(defaultTranslator, values, summary, settings.trim_presets, fixes);
    const shrunk = 'Pocket prints at 58% on A4 folded three times.';
    for (const [fixes, fix] of [
      [{ format: 'quarto', sheet: a3 }, 'To print it full size, fold it twice (Quarto) or use A3 paper.'],
      [{ format: 'quarto' }, 'To print it full size, fold it twice (Quarto).'],
      [{ sheet: a3 }, 'To print it full size, use A3 paper.'],
      [{}, 'To print it full size, pick a page size up to 74.25 × 105 mm.'],
      [null, 'To print it full size, pick a page size up to 74.25 × 105 mm.'],
    ] as const) {
      expect(note(pocket, fixes), JSON.stringify(fixes)).toEqual({
        text: `${shrunk} ${fix}`,
        tone: 'warn',
        testId: 'page-room-note',
      });
    }
    // A page size of its own, on a paper of its own.
    const custom = { ...pocket, trim_width_mm: 111, sheet_width_mm: 290 };
    expect(note(custom, { format: 'folio' }).text).toBe(
      'Your page prints at 58% on 290\u00a0×\u00a0210\u00a0mm folded three times. To print it full size, fold it once (Folio).',
    );
    // Fit scaling resizes the page on purpose: no warning.
    expect(note({ ...pocket, scaling_mode: 'fit' }, { format: 'quarto' }).tone).toBe('muted');
  });

  it.each(Object.entries(catalogs).map(([file, catalog]) => [file.split('/').at(-1)!.replace('.json', ''), catalog.default] as const))(
    'says every fix in its own words in %s',
    (locale, messages) => {
      const translate = createTranslator(locale, messages);
      const values: PagePaperValues = { ...VALUES, scaling_mode: 'original', format: 'sextodecimo' };
      const summary = { page_scale: 0.5, page_room_width_mm: 52.5, page_room_height_mm: 74.25 };
      const a3 = { name: 'A3', width_mm: 420, height_mm: 297 };
      const texts = (['folio', 'quarto', 'octavo'] as const).flatMap((format) =>
        [{ format, sheet: a3 }, { format }, { sheet: a3 }, {}].map(
          (fixes) => pageRoomNote(translate, values, summary, settings.trim_presets, fixes).text,
        ),
      );
      for (const text of texts) expect(text, locale).not.toMatch(/[{}]/);
      // Each fold and each mix of fixes reads differently; the paper-only and size-only lines repeat per fold.
      expect(new Set(texts).size, locale).toBe(3 * 2 + 2);
    },
  );

  it('shows width and height for a custom or turned page size only', () => {
    for (const [w, h, custom] of [[148, 210, false], [210, 148, true], [148.5, 210, true]] as const) {
      const values = { ...VALUES, trim_width_mm: w, trim_height_mm: h };
      const ids: string[] = [];
      const { sections } = build();
      walkShownFields(sections, values, ({ field, shown }) => {
        if (shown) ids.push(field.id);
      });
      expect(ids.includes('trim_width_mm'), `${w}×${h}`).toBe(custom);
      expect(build().fields.get('trim_preset')!.get!(values)).toBe(custom ? 'custom' : 'a5');
    }
  });
});

describe('Page & Paper Fit paper & fold', () => {
  const fit: PagePaperValues = { ...VALUES, page_size: 'fit_sheet' };

  it('offers the page the paper and fold give first, and picks it while the page follows them', () => {
    const options = trimPresetOptions(defaultTranslator, settings.trim_presets, fit, settings.imposition_summary);
    expect(options[0]).toEqual({ value: FIT_PAGE_SIZE, label: 'Fit paper & fold · 143.5 × 200 mm' });
    const field = build().fields.get('trim_preset')!;
    for (const [w, h] of [[148, 210], [143.5, 200], [52.5, 74.25]] as const) {
      const values = { ...fit, trim_width_mm: w, trim_height_mm: h };
      // A Fit page that lands on a preset size is still a Fit page, and its width and height follow the sheet.
      expect(field.get!(values), `${w}×${h}`).toBe(FIT_PAGE_SIZE);
      const shown: string[] = [];
      walkShownFields(build().sections, values, ({ field: f, shown: on }) => {
        if (on) shown.push(f.id);
      });
      expect(shown).not.toContain('trim_width_mm');
      expect(build().fields.get('trim_preset')!.get!({ ...values, page_size: 'fixed' })).not.toBe(FIT_PAGE_SIZE);
    }
    // Custom picked on a Fit page shows the sizes to type.
    expect(build({ customTrimForced: true }).fields.get('trim_preset')!.get!(fit)).toBe('custom');
  });

  it('sends the Fit pick, a preset and Custom to the dialog as picked', () => {
    const picks: string[] = [];
    const field = build({ onSelectTrim: (pick) => picks.push(pick) }).fields.get('trim_preset')!;
    for (const pick of [FIT_PAGE_SIZE, 'a5', 'custom']) expect(field.set!(pick, VALUES)).toEqual({});
    expect(picks).toEqual([FIT_PAGE_SIZE, 'a5', 'custom']);
  });

  it('says the page follows the paper and fold instead of the room note while it fits', () => {
    for (const page_scale of [0.5, 1]) {
      const note = pageRoomNote(defaultTranslator, { ...fit, scaling_mode: 'original' }, { ...ROOM, page_scale }, [], null);
      expect(note).toEqual({ text: 'The page follows the paper and fold.', tone: 'muted', testId: 'page-room-note' });
    }
  });

  it('notes held margins under the margins of a Fit page only', () => {
    const held = { horizontal: true, vertical: false, text_mm: 20 };
    const note = build({ marginsHeld: held }).fields.get('margin_bottom_mm')!.note!;
    expect(note(fit)).toEqual({
      text: 'Side margins narrowed to keep 20 mm of text on this page.',
      tip: 'Your margins come back on a page big enough for them.',
      tone: 'warn',
      testId: 'margins-held-note',
    });
    expect(note(VALUES)).toBeNull();
    expect(build().fields.get('margin_bottom_mm')!.note!(fit)).toBeNull();
    const ends = build({ marginsHeld: { ...held, horizontal: false, vertical: true } });
    expect((ends.fields.get('margin_bottom_mm')!.note!(fit) as { text: string }).text).toBe(
      'Top and bottom margins narrowed to keep 20 mm of text on this page.',
    );
  });
});

describe('Page & Paper page floor', () => {
  it('stops each page side at the core page floor, never below the contract bound', () => {
    const { layout } = TEST_CONTRACT_BOUNDS;
    for (const [floorW, floorH] of [[10, 10], [layout.trim_width_mm.min, 60], [94, 130.5]] as const) {
      const bounds = pagePaperBounds({ ...settings, page_floor_width_mm: floorW, page_floor_height_mm: floorH });
      expect(bounds.trim_width_mm.min).toBe(Math.max(layout.trim_width_mm.min, floorW));
      expect(bounds.trim_height_mm.min).toBe(Math.max(layout.trim_height_mm.min, floorH));
      expect(bounds.trim_width_mm.max).toBe(layout.trim_width_mm.max);
      expect(bounds.margin_inner_mm).toEqual(layout.margin_inner_mm);
      expect(bounds.sheet_width_mm).toEqual(TEST_CONTRACT_BOUNDS.imposition.sheet_width_mm);
    }
  });

  it('names the smallest page under a side at the floor, with the margins that make it', () => {
    expect(pageFloorNote(defaultTranslator, 94.5, 94, [37, 37])).toBeNull();
    expect(pageFloorNote(defaultTranslator, 94, 94, [37, 37])).toEqual({
      text: 'Smallest page for these margins: 94 mm.',
      tip: 'Margins 37 + 37 mm need 74 mm, and the text needs at least 20 mm.',
      tone: 'warn',
      testId: 'page-floor-note',
    });
    const { fields } = build({ customTrimForced: true, pageFloor: { width_mm: 53, height_mm: 56 } });
    expect(fields.get('trim_width_mm')!.note!({ ...VALUES, trim_width_mm: 53 })).not.toBeNull();
    expect(fields.get('trim_height_mm')!.note!({ ...VALUES, trim_height_mm: 56 })).not.toBeNull();
    expect(fields.get('trim_height_mm')!.note!(VALUES)).toBeNull();
  });
});

