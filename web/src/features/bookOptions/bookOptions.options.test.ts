import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { describe, expect, it } from 'vitest';
import { warningActionsFor } from '@/features/panels/inspectorWarnings';
import { createTranslator, defaultTranslator, type LocaleMessages } from '@/i18n';
import { walkShownFields } from '@/ui/options/useOptionsState';
import { makeTestVolumeSettings, TEST_CONTRACT_BOUNDS } from '@/state/store/testFixtures';
import {
  AUTO_LANGUAGE,
  type BookOptionsField,
  languageOptions,
  toTypographyPatch,
} from './bookOptions.options';
import type { BookLanguage } from '@/client/types';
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
import {
  BOOK_PREVIEW_LINKS,
  type BookOptionsFormValues,
  buildBookOptionsSections,
} from './index';

const noopText = {
  draft: null,
  error: null,
  setDraft: () => {},
  commit: async () => {},
  cancel: () => {},
};

function makeBookSections(
  bookHasGroups = false,
  language = makeTestVolumeSettings().language ?? null,
  translate: Pick<ReturnType<typeof createTranslator>, 't' | 'tp'> = { t: (k) => k, tp: (k) => k },
  volumeChapters: readonly { id: number; kind: 'front_matter' | 'chapter'; label: string }[] = [
    { id: 1, kind: 'front_matter', label: 'Preface' },
    { id: 2, kind: 'chapter', label: 'Chapter 1' },
    { id: 3, kind: 'chapter', label: 'Chapter 2' },
  ],
) {
  const settings = makeTestVolumeSettings();
  const values: BookOptionsFormValues = { ...settings.layout, toc: settings.toc };
  const sections = buildBookOptionsSections({
    bounds: TEST_CONTRACT_BOUNDS.layout,
    fontFamilies: ['Liberation Serif', 'DejaVu Sans Mono'],
    ornaments: ['vine-rule'],
    initialsByLetter: { A: 'initial-A' },
    artworkDiagnostics: [],
    defaultChapterLabel: { before: 'Chapter ', after: '' },
    defaultTocTitle: 'Contents',
    language,
    locale: 'en',
    bookHasGroups,
    volumeChapters,
    maxTocLevel: 2,
    customPageCount: 1,
    labelTextField: noopText,
    inkField: noopText,
    sceneBreakField: noopText,
    tocTitleField: noopText,
    t: translate.t,
    tp: translate.tp,
    onOpenAssets: () => {},
    onOpenBookPages: () => {},
  });
  const fields = new Map<string, BookOptionsField>();
  walkShownFields(sections, values, ({ field }) => fields.set(field.id, field));
  return { sections, values, fields };
}

const languageField = (language: BookLanguage) =>
  makeBookSections(false, language).fields.get('language')!;

describe('Book Options definition contract', () => {
  it.each([false, true])('keeps a pending heading out of independent Contents choices (groups %s)', (grouped) => {
    const { values, fields } = makeBookSections(grouped);
    const before = {
      ...values,
      toc: { ...values.toc, enabled: false, depth: 1, title: 'Pending heading' },
    };
    const enable = fields.get('toc.enabled')!.set!(true, before);
    const enabled = { ...before, ...enable };
    expect(enabled.toc.title).toBe(before.toc.title);
    expect(toTypographyPatch(before, enable)).toEqual({
      toc: grouped ? { enabled: true, depth: 2 } : { enabled: true },
    });
    expect(toTypographyPatch(enabled, fields.get('toc.enabled')!.set!(false, enabled)))
      .toEqual({ toc: { enabled: false } });

    const style = fields.get('toc.style')!.set!;
    const depth = fields.get('toc.depth')!.set!;
    const selection = style('clean', enabled);
    const pending = { ...enabled, ...selection };
    expect(toTypographyPatch(enabled, selection)).toEqual({ toc: { style: 'clean' } });
    expect(toTypographyPatch(pending, depth('3', pending))).toEqual({ toc: { depth: 3 } });
    expect(toTypographyPatch(pending, style(enabled.toc.style, pending)))
      .toEqual({ toc: { style: enabled.toc.style } });
    expect(toTypographyPatch(pending, style('clean', pending))).toBeNull();
  });

  it('sends only the toggled ink target, including a reversal before confirmation', () => {
    const { values, fields } = makeBookSections();
    const targets = fields.get('accent_targets')!.chips!;
    const chips = typeof targets === 'function' ? targets(values) : targets;
    expect(chips).toHaveLength(Object.keys(values.accent_targets).length);
    for (const chip of chips) {
      const on = chip.pressed(values);
      const change = chip.onToggle(!on, values)!;
      const pending = { ...values, ...change };
      expect(toTypographyPatch(values, change)).toEqual({ accent_targets: { [chip.id]: !on } });
      expect(toTypographyPatch(pending, chip.onToggle(on, pending)!))
        .toEqual({ accent_targets: { [chip.id]: on } });
      expect(toTypographyPatch(pending, change)).toBeNull();
    }
  });

  it('binds every numeric field against ContractBounds with zero orphan bounds', () => {
    const { sections, values } = makeBookSections();
    expect(verifyOptionsStructure(sections, values)).toEqual([]);
    const res = verifyOptionsBounds(sections, TEST_CONTRACT_BOUNDS.layout);
    expect(res.violations).toEqual([]);
    expect(res.boundKeys.length).toBeGreaterThanOrEqual(14);
  });

  const catalogs = import.meta.glob<{ default: LocaleMessages }>('../../i18n/locales/*.json', { eager: true });
  it.each(Object.entries(catalogs).map(([file, catalog]) => [file.split('/').at(-1)!.replace('.json', ''), catalog.default] as const))(
    'keeps each select help free of its own option names in %s',
    (locale, messages) => {
      const { sections, values } = makeBookSections(false, undefined, createTranslator(locale, messages));
      expect(verifyOptionsHelp(sections, values)).toEqual([]);
    },
  );

  it('explains every built-in control and keeps body type on the Design tab', () => {
    const { sections, values } = makeBookSections();
    expect(verifyOptionsHelp(sections, values)).toEqual([]);
    const ids = new Set<string>();
    walkShownFields(sections, values, ({ field }) => ids.add(field.id));
    for (const id of [
      'trim_width_mm', 'trim_height_mm', 'font_family', 'font_size_pt', 'leading_pt', 'indent_em',
      'justify', 'hyphenate', 'widow_orphan_control',
    ]) {
      expect(ids.has(id), id).toBe(false);
    }
  });

  it('references only valid typed BookPreviewLink keys across fields and chips', () => {
    const { sections, values } = makeBookSections();
    const res = verifyOptionsParts(sections, values, BOOK_PREVIEW_LINKS);
    expect(res.violations).toEqual([]);
    expect(res.seenParts.size).toBe(BOOK_PREVIEW_LINKS.length);
  });

  it('maps every field id to a real LayoutSpec / TocConfig property or explicit action button', () => {
    const { sections } = makeBookSections();
    const coreTs = readFileSync(resolve(process.cwd(), 'src/client/generated/core.ts'), 'utf8');
    const layoutKeys = extractCoreStructKeys(coreTs, 'LayoutSpec');
    const tocKeys = extractCoreStructKeys(coreTs, 'TocConfig');
    const dropCapKeys = new Set(['lines', 'gap_mm', 'font_family']);
    const explicitAliases = new Set(['scene_break_glyph_standalone']);

    const violations = verifyOptionsFields(sections, (field) => {
      if (field.control === 'button') return null;
      if (explicitAliases.has(field.id)) return null;
      if (field.id.startsWith('toc.')) {
        return tocKeys.has(field.id.slice(4)) ? null : `unknown toc key ${field.id}`;
      }
      if (field.id.startsWith('drop_cap.')) {
        return dropCapKeys.has(field.id.slice(9)) ? null : `unknown drop_cap key ${field.id}`;
      }
      if (field.id === 'page_number_start.node_id') {
        return null;
      }
      return layoutKeys.has(field.id) ? null : `unknown LayoutSpec key ${field.id}`;
    });
    expect(violations).toEqual([]);
  });

  it('names every offered language, keeps a stored tag, and returns Auto to core as null', () => {
    const language = makeTestVolumeSettings().language!;
    for (const locale of ['en', 'pt-BR', 'es', 'fr', 'de']) {
      const options = languageOptions(language, 'grc', locale, (k) => k);
      expect(options[0].value).toBe(AUTO_LANGUAGE);
      expect(options.slice(1).map((o) => o.value).sort()).toEqual(['grc', ...language.choices].sort());
      expect(options.filter((o) => o.label === o.value)).toEqual([]);
      const labels = options.slice(1).map((o) => String(o.label));
      expect(labels).toEqual([...labels].sort((a, b) => a.localeCompare(b, locale)));
    }
    const { values, fields } = makeBookSections();
    const field = fields.get('language')!;
    expect(field.nullOptionValue).toBe(AUTO_LANGUAGE);
    expect(toTypographyPatch(values, { language: null })).toEqual({ language: null });
  });

  it('says when the language is a guess, has no word breaks, or changes nothing in the preview', () => {
    const base = { ...makeTestVolumeSettings().language! };
    const { values } = makeBookSections();
    const contents = { ...values.toc, enabled: true, title: 'Contents' };
    const notes = (language: BookLanguage, change: Partial<BookOptionsFormValues>) => {
      const field = languageField(language);
      return [field.note!({ ...values, ...change }) ?? []]
        .flat()
        .map((n) => n.testId!.replace('book-opt-reason-language-', ''));
    };
    const still = { toc: { ...contents, enabled: false } };
    const unnamed = { ...base, detected: false };
    const unbroken = { ...base, hyphenates: false };
    expect(notes(base, still)).toEqual(['preview']);
    expect(notes(unnamed, still)).toEqual(['unnamed', 'preview']);
    expect(notes(unnamed, { ...still, language: 'pt' })).toEqual(['preview']);
    expect(notes(unbroken, { ...still, hyphenate: true })).toEqual(['hyphens', 'preview']);
    expect(notes(unbroken, { ...still, hyphenate: false })).toEqual(['preview']);
    expect(notes(base, { toc: contents })).toEqual([]);
    expect(notes(base, { toc: { ...contents, title: 'Stories' } })).toEqual(['preview']);
    expect(notes(base, { ...still, chapter_label_mode: 'labeled_number' })).toEqual([]);
    expect(notes(base, { ...still, chapter_label_mode: 'labeled_number', chapter_label_text: 'Tale' }))
      .toEqual(['preview']);

    const view = languageField(base).view as (v: BookOptionsFormValues, cur: string) => string | null;
    const label = { chapter_label_mode: 'labeled_number' } as const;
    expect(view({ ...values, ...still }, 'body')).toBeNull();
    expect(view({ ...values, toc: contents }, 'chapter')).toBe('pages');
    expect(view({ ...values, ...still, ...label }, 'pages')).toBe('chapter');
    for (const cur of ['pages', 'chapter']) {
      expect(view({ ...values, toc: contents, ...label }, cur)).toBeNull();
    }
  });

  it('matches every static enum select/segment option set against generated core enum unions', () => {
    const { sections, values } = makeBookSections();
    expect(
      verifyOptionsEnumSets(sections, values, {
        chapter_start: ['recto', 'next_page', 'same_page'],
        chapter_heading_style: ['centered', 'left', 'ornamental'],
        chapter_label_mode: ['none', 'number', 'roman', 'labeled_number', 'labeled_roman'],
        chapter_heading_ornament_position: ['above', 'below', 'behind'],
        running_head_recto: ['chapter', 'part_and_chapter', 'book'],
        page_number_position: ['none', 'bottom_center', 'bottom_outer', 'top_outer'],
        page_number_start: ['first_page', 'first_chapter', 'chapter'],
        opening_lead_in: ['none', 'first_line', 'words'],
        opening_lead_in_style: ['small_caps', 'uppercase', 'bold_uppercase'],
        'toc.style': ['classic', 'clean', 'compact'],
        'toc.depth': ['1', '2', '3'],
      }),
    ).toEqual([]);
  });

  it('keeps each chapter warning target visible and unique for every chapter start', () => {
    const { sections, values } = makeBookSections();
    const warnings = [
      { code: 'chapter_folio_overlap', message: '' },
      {
        code: 'general', message: '',
        detail: {
          kind: 'chapter_title_exceeds_sink', count: 1, sample_title: 'Title',
          title_height_mm: 18, sink_mm: 10,
        },
      },
    ] as const;
    for (const chapter_start of ['same_page', 'next_page', 'recto'] as const) {
      const controls: string[] = [];
      walkShownFields(sections, { ...values, chapter_start }, ({ shown, field }) => {
        if (shown && field.testId) controls.push(`[data-testid="${field.testId}"]`);
      });
      expect(controls.includes('[data-testid="input-chapter-break-space"]')).toBe(chapter_start === 'same_page');
      for (const warning of warnings) {
        const { actions } = warningActionsFor(warning, defaultTranslator);
        expect(actions.map((action) => action.selector)).toContain('[data-testid="input-chapter-top-space"]');
        for (const { selector } of actions) {
          expect(controls.filter((id) => id === selector), `${chapter_start}: ${selector}`).toHaveLength(1);
        }
      }
    }
  });

  it('routes every Command Palette Book Options spotlight selector to its section and preview view', () => {
    const { sections, values } = makeBookSections();
    expect(
      verifyOptionsRevealSelectors(sections, values, ['chapter', 'body', 'pages'], 'pages', [
        ['[data-testid="select-chapter-start"]', 'opener', 'chapter'],
        ['[data-testid="input-chapter-top-space"]', 'opener', 'chapter'],
        ['[data-testid="input-chapter-break-space"]', 'opener', 'chapter'],
        ['[data-testid="select-page-number-position"]', 'heads', 'body'],
        ['[data-testid="select-page-number-start"]', 'heads', 'body'],
        ['[data-testid="input-page-number-first"]', 'heads', 'body'],
        ['[data-testid="input-page-number-size"]', 'heads', 'body'],
        ['[data-testid="switch-headers"]', 'heads', 'body'],
        ['[data-testid="select-drop-cap"]', 'openings', 'chapter'],
        ['[data-testid="input-scene-break-glyph"]', 'openings', 'body'],
        ['[data-testid="switch-toc-enabled"]', 'pages', 'pages'],
        ['[data-testid="select-book-language"]', 'pages', 'pages'],
      ]),
    ).toEqual([]);
  });

  it('dims Page numbering controls when Page numbers is None and routes Specific chapter choices', () => {
    const { sections, values, fields } = makeBookSections();
    const posField = fields.get('page_number_position')!;
    expect(posField.subOff!(values)).toBe(false);
    expect(posField.subOff!({ ...values, page_number_position: 'none' })).toMatchObject({
      testId: 'book-opt-reason-page-numbers',
    });

    const startField = fields.get('page_number_start')!;
    // Switching to Specific chapter picks the first body chapter (id 2), skipping FrontMatter (id 1).
    expect(startField.set!('chapter', values)).toEqual({
      page_number_start: { mode: 'chapter', node_id: 2 },
    });
    expect(startField.set!('first_chapter', values)).toEqual({
      page_number_start: { mode: 'first_chapter' },
    });
    expect(startField.set!('first_page', values)).toEqual({
      page_number_start: { mode: 'first_page' },
    });

    // Missing/excluded node_id keeps an explicit fallback option rather than a blank select.
    const chapterValues: BookOptionsFormValues = {
      ...values,
      page_number_start: { mode: 'chapter', node_id: 99 },
    };
    let chapterField: BookOptionsField | undefined;
    walkShownFields(sections, chapterValues, ({ field, shown }) => {
      if (shown && field.id === 'page_number_start.node_id') chapterField = field;
    });
    expect(chapterField).toBeDefined();
    const opts = typeof chapterField!.options === 'function' ? chapterField!.options(chapterValues) : [];
    expect(opts[0]).toEqual({ value: '99', label: 'bookOpt.pageNumberChapterMissing' });
    // Empty strings and IDs absent from the volume's core-supplied chapter list emit no patch.
    expect(chapterField!.set!('', chapterValues)).toEqual({});
    expect(chapterField!.set!('0', chapterValues)).toEqual({});
    expect(chapterField!.set!('3', chapterValues)).toEqual({
      page_number_start: { mode: 'chapter', node_id: 3 },
    });
    // NodeId(0) IS accepted when it actually appears in the volume's core-supplied chapter list.
    const { sections: zeroSections } = makeBookSections(
      false,
      undefined,
      undefined,
      [{ id: 0, kind: 'chapter', label: 'Chapter 0' }],
    );
    let zeroField: BookOptionsField | undefined;
    walkShownFields(zeroSections, chapterValues, ({ field, shown }) => {
      if (shown && field.id === 'page_number_start.node_id') zeroField = field;
    });
    expect(zeroField!.set!('0', chapterValues)).toEqual({
      page_number_start: { mode: 'chapter', node_id: 0 },
    });
  });
});
