import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { describe, expect, it } from 'vitest';
import {
  BOOK_PREVIEW_LINKS,
  type BookOptionsFormValues,
  buildBookOptionsSections,
} from '@/features/bookOptions';
import { makeTestVolumeSettings, TEST_CONTRACT_BOUNDS } from '@/state/store/testFixtures';
import {
  findOwnerForSelector,
  getOptionsBound,
  normalizeLinkParts,
  resolveTargetView,
  walkSectionFields,
} from '@/ui/options';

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
    initials: ['initial-A'],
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

describe('Options dialog definitions contract (Book Options)', () => {
  it('binds every numeric field against ContractBounds with zero orphan bounds', () => {
    const { sections } = makeBookSections();
    const boundKeys: string[] = [];
    walkSectionFields(sections, ({ field }) => {
      if (field.control === 'number' || field.control === 'slider' || field.boundKey) {
        const key = field.boundKey ?? field.id;
        const bound = getOptionsBound(TEST_CONTRACT_BOUNDS.layout, key);
        expect(bound, `field ${field.id} missing ContractBounds['layout'].${key}`).toBeDefined();
        expect(bound!.min).toBeLessThanOrEqual(bound!.default);
        expect(bound!.default).toBeLessThanOrEqual(bound!.max);
        boundKeys.push(key);
      }
    });
    expect(boundKeys.length).toBeGreaterThanOrEqual(14);
  });

  it('references only valid typed BookPreviewLink keys across fields and chips', () => {
    const { sections, values } = makeBookSections();
    const validParts = new Set<string>(BOOK_PREVIEW_LINKS);
    const seenParts = new Set<string>();
    walkSectionFields(sections, ({ field }) => {
      for (const p of normalizeLinkParts(field.part)) {
        expect(validParts.has(p), `orphan part ${p} on field ${field.id}`).toBe(true);
        seenParts.add(p);
      }
      if (field.chips) {
        const chips = typeof field.chips === 'function' ? field.chips(values) : field.chips;
        for (const c of chips) {
          if (c.part) {
            expect(validParts.has(c.part), `orphan chip part ${c.part}`).toBe(true);
            seenParts.add(c.part);
          }
        }
      }
    });
    expect(seenParts.size).toBe(BOOK_PREVIEW_LINKS.length);
  });

  it('maps every field id to a real LayoutSpec / TocConfig property or explicit action button', () => {
    const { sections } = makeBookSections();
    const coreTs = readFileSync(resolve(process.cwd(), 'src/client/generated/core.ts'), 'utf8');
    const extractStructKeys = (typeName: string): Set<string> => {
      const start = coreTs.indexOf(`export type ${typeName} = {`);
      expect(start, `generated core.ts missing ${typeName}`).toBeGreaterThan(-1);
      let depth = 0;
      let bodyStart = -1;
      let bodyEnd = -1;
      for (let i = start; i < coreTs.length; i += 1) {
        const ch = coreTs[i];
        if (ch === '{') {
          if (depth === 0) bodyStart = i + 1;
          depth += 1;
        } else if (ch === '}') {
          depth -= 1;
          if (depth === 0) {
            bodyEnd = i;
            break;
          }
        }
      }
      const body = coreTs.slice(bodyStart, bodyEnd).replace(/\/\*[\s\S]*?\*\//g, '');
      const keys = new Set<string>();
      for (const m of body.matchAll(/(?:^|[,{])\s*([a-z0-9_]+)\??\s*:/g)) {
        keys.add(m[1]);
      }
      return keys;
    };
    const layoutKeys = extractStructKeys('LayoutSpec');
    const tocKeys = extractStructKeys('TocConfig');
    const dropCapKeys = new Set(['lines', 'gap_mm', 'font_family']);
    const explicitAliases = new Set(['scene_break_glyph_standalone']);

    walkSectionFields(sections, ({ field }) => {
      if (field.control === 'button') return;
      if (explicitAliases.has(field.id)) return;
      if (field.id.startsWith('toc.')) {
        expect(tocKeys.has(field.id.slice(4)), `unknown toc key ${field.id}`).toBe(true);
        return;
      }
      if (field.id.startsWith('drop_cap.')) {
        expect(dropCapKeys.has(field.id.slice(9)), `unknown drop_cap key ${field.id}`).toBe(true);
        return;
      }
      expect(layoutKeys.has(field.id), `unknown LayoutSpec key ${field.id}`).toBe(true);
    });
  });

  it('matches every static enum select/segment option set against generated core enum unions', () => {
    const { sections, values } = makeBookSections();
    const expectedOptions: Record<string, readonly string[]> = {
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
    };

    const byId = new Map<string, readonly string[]>();
    walkSectionFields(sections, ({ field }) => {
      if (!field.options) return;
      const opts = typeof field.options === 'function' ? field.options(values) : field.options;
      byId.set(
        field.id,
        opts.map((o) => o.value),
      );
    });

    for (const [id, expected] of Object.entries(expectedOptions)) {
      expect(byId.get(id), `enum options for ${id}`).toEqual(expected);
    }
  });

  it('routes every Command Palette Book Options spotlight selector to its section and preview view', () => {
    const { sections, values } = makeBookSections();
    const views = ['chapter', 'body', 'pages'] as const;
    const spotlightCases: ReadonlyArray<[string, string, 'chapter' | 'body' | 'pages']> = [
      ['[data-testid="select-chapter-start"]', 'opener', 'chapter'],
      ['[data-testid="input-chapter-top-space"]', 'opener', 'chapter'],
      ['[data-testid="select-page-number-position"]', 'heads', 'body'],
      ['[data-testid="switch-headers"]', 'heads', 'body'],
      ['[data-testid="select-drop-cap"]', 'openings', 'chapter'],
      ['[data-testid="input-scene-break-glyph"]', 'openings', 'body'],
      ['[data-testid="select-page-direction"]', 'pages', 'pages'],
      ['[data-testid="switch-toc-enabled"]', 'pages', 'pages'],
      ['[data-testid="select-text-direction"]', 'pages', 'chapter'],
    ];

    for (const [selector, expectedSection, expectedView] of spotlightCases) {
      const hit = findOwnerForSelector(sections, values, selector);
      expect(hit, selector).not.toBeNull();
      expect(hit!.section.id, selector).toBe(expectedSection);
      const targetView =
        resolveTargetView(values, 'pages', hit!.section, hit!.field, views) ?? 'pages';
      expect(targetView, selector).toBe(expectedView);
    }
  });
});
