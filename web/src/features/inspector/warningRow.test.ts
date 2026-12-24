import { expect, it } from 'vitest';
import type { ImageRole, WarningCode, WarningDetail } from '@/client/types';
import { type InspectorWarning, warningActionsFor } from '@/features/panels/inspectorWarnings';
import { defaultTranslator as en } from '@/i18n';
import { testCatalogs } from '@/i18n/testCatalogs';
import { needsEveryFix, warningRowText } from './warningRow';

const warn = (detail: WarningDetail, code: WarningCode = 'general'): InspectorWarning => ({ code, message: '', detail });
const rowOf = (w: InspectorWarning, i18n = en) => warningRowText(w, warningActionsFor(w, i18n).actions, i18n);

const MEASURED: [InspectorWarning, { title: string; brief: string; quote?: string }][] = [
  [
    warn({ kind: 'printed_gutter_narrow', inner_mm: 5, spine_mm: 1.3, recommended_mm: 8, signature_margins: [] }, 'inner_gutter_narrow'),
    { title: 'Inner margin', brief: '5.0 mm after folding, needs 8.0 mm' },
  ],
  [
    warn({ kind: 'inner_gutter_narrow', inner_mm: 5, spine_mm: 1.2, recommended_mm: 8 }, 'inner_gutter_narrow'),
    { title: 'Inner margin', brief: '5.0 mm in the reading PDF, needs 8.0 mm' },
  ],
  [
    warn({ kind: 'outer_margins_narrow', outer_mm: 12, top_mm: 4.5, bottom_mm: 3, min_mm: 5 }, 'outer_margins_narrow'),
    { title: 'Top margin', brief: '4.5 mm, needs 5.0 mm' },
  ],
  [
    warn({ kind: 'outer_margins_narrow', outer_mm: 12, top_mm: 4.99999, bottom_mm: 12, min_mm: 5 }, 'outer_margins_narrow'),
    { title: 'Top margin', brief: '<5.0 mm, needs 5.0 mm' },
  ],
  [
    warn({ kind: 'printed_spine_thick', spine_mm: 46, limit_mm: 40, is_pdf: false }, 'spine_thick'),
    { title: 'Spine thickness', brief: '46.0 mm, aim for 40.0 mm or less' },
  ],
  [
    warn({ kind: 'missing_glyphs', distinct_count: 1, samples: 'U+E000' }, 'missing_glyphs'),
    { title: 'Missing characters', brief: 'U+E000' },
  ],
  [
    warn({ kind: 'chapter_heading_font_fallback', requested_font: 'Folio' }),
    { title: 'Heading font', brief: '“Folio” is not loaded' },
  ],
  [
    warn({ kind: 'preformatted_lines_exceed_measure', count: 3, widest_mm: 140, measure_mm: 110, sample: 'let x = 1' }),
    { title: 'Monospace font', brief: '3 lines wider than the column', quote: 'let x = 1' },
  ],
  [
    warn({ kind: 'running_head_truncated', count: 1, sample: 'The Long Voyage…' }),
    { title: 'Running head size', brief: '1 running head shortened', quote: 'The Long Voyage…' },
  ],
  [
    warn({ kind: 'line_overflow', page: 4, overflow_mm: 12, clipped: true, side: 'right', snippet: 'wide' }, 'line_overflow'),
    { title: 'Text overflow', brief: '12.0 mm past the right margin and cut off', quote: 'wide' },
  ],
  [
    warn({
      kind: 'added_page_text_overflow', added_page_id: 'p1', page_kind: 'epigraph', sample: 'And then', signatures: [],
    }, 'line_overflow'),
    { title: 'Epigraph', brief: 'Too long for its page', quote: 'And then' },
  ],
];

it('names the setting to change and gives the measurement in a few words', () => {
  for (const [warning, expected] of MEASURED) expect(rowOf(warning)).toMatchObject(expected);
});

it('keeps the full sentence beside every short line, in every locale', () => {
  for (const { locale, i18n } of testCatalogs) {
    for (const [warning] of MEASURED) {
      const { title, brief, text } = rowOf(warning, i18n);
      expect(title, locale).toBeTruthy();
      expect(title, locale).not.toMatch(/^[a-z]+\./);
      expect(brief, locale).not.toMatch(/[{}]|^inspector\./);
      expect(text.length, `${locale} ${brief}`).toBeGreaterThan(brief!.length);
    }
  }
});

it('gives a rarer warning its subject and its whole sentence', () => {
  const missing = rowOf(warn({ kind: 'epub_missing_spine_file', path: 'ch2.xhtml' }, 'dropped_content'));
  expect(missing).toMatchObject({ title: 'Import', text: expect.stringContaining('ch2.xhtml') });
  expect(missing.brief).toBeUndefined();
  expect(rowOf(warn({ kind: 'static_index_pages', node_id: 4, title: 'Index A' }, 'static_index_pages')).title).toBe('Index A');
  expect(rowOf(warn({ kind: 'source_pdf_damaged', page: 18 }, 'source_pdf_damaged')).title).toBe('Source PDF');
  expect(rowOf(warn({ kind: 'body_font_no_coverage', font_family: 'Folio' } as WarningDetail)).title).toBe('Body typeface');
  const language = rowOf(warn({ kind: 'epub_language_mismatch', opf_lang: 'en', xhtml_lang: 'fr' }));
  expect(language).toMatchObject({ title: 'Language', text: expect.stringContaining('fr') });
  const unfaded = (role: ImageRole) =>
    rowOf(warn({ kind: 'heading_ornament_not_faded', role, asset_id: 'vine' })).title;
  expect(unfaded('chapter_heading_ornament')).toBe('Chapter heading ornament');
  expect(unfaded('divider_ornament')).toBe('Divider ornament');
  // Neither a setting nor the import: the sentence stands alone instead of borrowing a wrong subject.
  expect(rowOf(warn({ kind: 'undo_budget_exceeded' } as WarningDetail)).title).toBeUndefined();
  expect(rowOf(warn({ kind: 'dropped_content', detail: 'Table' }, 'dropped_content')).title).toBeUndefined();
  // An older report can round the narrow edge up to the minimum. No edge is then safe to quote.
  const rounded = rowOf(warn({ kind: 'outer_margins_narrow', outer_mm: 12, top_mm: 5, bottom_mm: 12, min_mm: 5 }, 'outer_margins_narrow'));
  expect(rounded.brief).toBeUndefined();
  expect(rounded.text).toBeTruthy();
  // An engine message without a type says everything itself.
  expect(rowOf({ code: 'general', message: 'Plain message.' })).toEqual({ title: undefined, text: 'Plain message.' });
});

it('names the first setting the project can change', () => {
  const scaled = warn({
    kind: 'pages_scaled_down', page_w_mm: 200, page_h_mm: 300, cell_w_mm: 148.5, cell_h_mm: 210, scale_percent: 70,
  }, 'pages_scaled_down');
  const { actions } = warningActionsFor(scaled, en);
  expect(warningRowText(scaled, actions, en).title).toBe('Page size');
  expect(warningRowText(scaled, actions.filter((a) => a.tab !== 'design'), en).title).toBe('Sheet size');
});

it('tells settings that belong together from other ways to solve a warning', () => {
  const margins = { kind: 'outer_margins_narrow', outer_mm: 4, top_mm: 4, bottom_mm: 9, min_mm: 5 } as const;
  expect(needsEveryFix(warn(margins, 'outer_margins_narrow'))).toBe(true);
  expect(needsEveryFix(warn({ kind: 'text_page_direction_mismatch', rtl_text: true }))).toBe(true);
  expect(needsEveryFix({ code: 'pages_scaled_down', message: '' })).toBe(false);
});
