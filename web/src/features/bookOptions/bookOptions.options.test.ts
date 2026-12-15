import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { describe, expect, it } from 'vitest';
import { warningActionsFor } from '@/features/panels/inspectorWarnings';
import { defaultTranslator } from '@/i18n';
import { walkShownFields } from '@/ui/options/useOptionsState';
import { makeTestVolumeSettings, TEST_CONTRACT_BOUNDS } from '@/state/store/testFixtures';
import {
  extractCoreStructKeys,
  verifyOptionsBounds,
  verifyOptionsEnumSets,
  verifyOptionsFields,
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

function makeBookSections() {
  const settings = makeTestVolumeSettings();
  const values: BookOptionsFormValues = { ...settings.layout, toc: settings.toc };
  const sections = buildBookOptionsSections({
    bounds: TEST_CONTRACT_BOUNDS.layout,
    fontFamilies: ['Liberation Serif', 'DejaVu Sans Mono'],
    ornaments: ['vine-rule'],
    initialsByLetter: { A: 'initial-A' },
    artworkDiagnostics: [],
    defaultChapterLabel: { before: 'Chapter ', after: '' },
    bookHasGroups: false,
    maxTocLevel: 2,
    customPageCount: 1,
    labelTextField: noopText,
    inkField: noopText,
    sceneBreakField: noopText,
    tocTitleField: noopText,
    t: (k) => k,
    tp: (k) => k,
    onOpenAssets: () => {},
    onOpenBookPages: () => {},
  });
  return { sections, values };
}

describe('Book Options definition contract', () => {
  it('binds every numeric field against ContractBounds with zero orphan bounds', () => {
    const { sections, values } = makeBookSections();
    expect(verifyOptionsStructure(sections, values)).toEqual([]);
    const res = verifyOptionsBounds(sections, TEST_CONTRACT_BOUNDS.layout);
    expect(res.violations).toEqual([]);
    expect(res.boundKeys.length).toBeGreaterThanOrEqual(14);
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
      return layoutKeys.has(field.id) ? null : `unknown LayoutSpec key ${field.id}`;
    });
    expect(violations).toEqual([]);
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
        page_number_position: ['bottom_center', 'bottom_outer', 'top_outer'],
        opening_lead_in: ['none', 'first_line', 'words'],
        opening_lead_in_style: ['small_caps', 'uppercase', 'bold_uppercase'],
        page_direction: ['ltr', 'rtl'],
        text_direction: ['ltr', 'rtl'],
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
        ['[data-testid="switch-headers"]', 'heads', 'body'],
        ['[data-testid="select-drop-cap"]', 'openings', 'chapter'],
        ['[data-testid="input-scene-break-glyph"]', 'openings', 'body'],
        ['[data-testid="select-page-direction"]', 'pages', 'pages'],
        ['[data-testid="switch-toc-enabled"]', 'pages', 'pages'],
        ['[data-testid="select-text-direction"]', 'pages', 'chapter'],
      ]),
    ).toEqual([]);
  });
});
