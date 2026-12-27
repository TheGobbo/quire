import { describe, expect, it } from 'vitest';
import type { LayoutSpec } from '@/client/types';
import { makeTestVolumeSettings, TEST_CONTRACT_BOUNDS } from '@/state/store/testFixtures';
import { findOwnerForSelector, walkSectionFields } from '@/ui';
import { buildBookOptionsSections } from './bookOptions.options';
import {
  ACCENT_INK_PRESETS,
  accentPresetFor,
  BOOK_PREVIEW_LINKS,
  countCustomBookPages,
  customInkInput,
  headingStackHasGap,
  viewForBookLink,
} from './bookOptionsModel';
import { packMeasuredText } from './previewType';

const bounds = TEST_CONTRACT_BOUNDS.layout;
const baseLayout = (): LayoutSpec => makeTestVolumeSettings().layout;

describe('countCustomBookPages and unspaced preview wrapping', () => {
  it('includes added pages alongside title, end, and divider artwork assignments', () => {
    expect(
      countCustomBookPages({
        title_page_asset: 'title-art',
        end_page_asset: null,
        divider_page_assets: { '3': 'div-art' },
        added_pages: [
          {
            id: 'ded-1',
            kind: 'dedication',
            position: { slot: 'after_title' },
            starts_on: 'recto',
            name: 'Dedication',
            heading: null,
            text: 'For all',
            source: null,
            asset_id: null,
            framing: { fit: 'contain', rotation: 'deg0', zoom: 1, offset_x: 0, offset_y: 0 },
            list_in_contents: false,
            enabled: true,
          },
        ],
      }),
    ).toBe(3);
  });

  it('wraps Thai, Lao, Khmer, Myanmar, and CJK Extension B+ text without false wide overflow', () => {
    const fixedAdvance = (text: string) => [...text].length * 4;
    const samples = [
      'หนังสือเล่มนี้ยาวเกินหนึ่งบรรทัด', // Thai
      'ປຶ້ມຫົວນີ້ຍາວເກີນໜຶ່ງແຖວ', // Lao
      'សៀវភៅនេះវែងជាងមួយបន្ទាត់', // Khmer
      'ဤစာအုပ်သည်တစ်ကြောင်းထက်ရှည်သည်', // Myanmar
      '𠀀𠀁𠀂𠀃𠀄𠀅𠀆𠀇𠀈𠀉', // CJK Extension B (surrogate pairs)
    ];
    for (const sample of samples) {
      const res = packMeasuredText(sample, 4, 24, undefined, fixedAdvance);
      expect(res.wide, sample).toBe(false);
      expect(res.lines, sample).toBeGreaterThan(1);
    }
    // A single unspaced Latin word wider than the measure still flags wide overflow.
    expect(packMeasuredText('Supercalifragilistic', 4, 24, undefined, fixedAdvance).wide).toBe(true);
  });
});

describe('headingStackHasGap', () => {
  it('is true exactly when the heading stacks a label, art above or below, or a rule', () => {
    const cases: Array<[Partial<LayoutSpec>, boolean]> = [
      [{}, false],
      [{ chapter_label_mode: 'roman' }, true],
      [{ chapter_heading_style: 'ornamental' }, true],
      [{ chapter_heading_ornament_asset: 'vine', chapter_heading_ornament_position: 'above' }, true],
      [{ chapter_heading_ornament_asset: 'vine', chapter_heading_ornament_position: 'below' }, true],
      [{ chapter_heading_ornament_asset: 'vine', chapter_heading_ornament_position: 'behind' }, false],
      [
        {
          chapter_heading_ornament_asset: 'vine',
          chapter_heading_ornament_position: 'behind',
          chapter_label_mode: 'number',
        },
        true,
      ],
      // Art below replaces the Ornamental rule, and the art itself stacks.
      [
        {
          chapter_heading_style: 'ornamental',
          chapter_heading_ornament_asset: 'vine',
          chapter_heading_ornament_position: 'below',
        },
        true,
      ],
      // A position without art stacks nothing.
      [{ chapter_heading_ornament_position: 'above' }, false],
    ];
    for (const [over, expected] of cases) {
      expect(headingStackHasGap({ ...baseLayout(), ...over }), JSON.stringify(over)).toBe(expected);
    }
  });
});

describe('custom ink', () => {
  it('adds a left-out # and otherwise sends the typed text for core to judge', () => {
    expect(customInkInput(' 7a1f5c ')).toBe('#7a1f5c');
    expect(customInkInput('#8b2626')).toBe('#8b2626');
    expect(customInkInput('red')).toBe('#red');
    expect(customInkInput('#zzz')).toBe('#zzz');
    expect(customInkInput('   ')).toBe('');
  });

  it('maps every preset to itself and stored case variants to the same preset', () => {
    for (const p of ACCENT_INK_PRESETS) {
      expect(accentPresetFor(p.hex)).toBe(p.id);
      expect(accentPresetFor(p.hex.toLowerCase())).toBe(p.id);
    }
    expect(accentPresetFor('#123456')).toBeNull();
    expect(accentPresetFor(null)).toBeNull();
  });
});

describe('preview link routing', () => {
  it('routes every link to a view that is not the current one, or to none', () => {
    for (const link of BOOK_PREVIEW_LINKS) {
      for (const mode of ['chapter', 'body', 'pages'] as const) {
        expect(viewForBookLink(link, mode), `${link} on ${mode}`).not.toBe(mode);
      }
    }
  });

  it('leaves the pages view for a spread view on ink and rule links, and stays on spreads', () => {
    for (const link of ['accentInk', 'accentRules'] as const) {
      expect(viewForBookLink(link, 'pages')).toBe('chapter');
      expect(viewForBookLink(link, 'chapter')).toBeNull();
      expect(viewForBookLink(link, 'body')).toBeNull();
    }
    expect(viewForBookLink('accentRunningHead', 'chapter')).toBe('body');
    expect(viewForBookLink('leadIn', 'body')).toBe('chapter');
  });

  it('resolves every Book Options control test id back to its owning section via definitions', () => {
    const settings = makeTestVolumeSettings();
    const values = { ...settings.layout, toc: settings.toc };
    const noopText = { draft: null, error: null, setDraft: () => {}, commit: async () => {}, cancel: () => {} };
    const sections = buildBookOptionsSections({
      bounds,
      fontFamilies: ['Liberation Serif'],
      ornaments: ['vine'],
      initialsByLetter: { A: 'A' },
      artworkDiagnostics: [],
      defaultChapterLabel: { before: 'Chapter ', after: '' },
      defaultTocTitle: 'Contents',
      language: makeTestVolumeSettings().language ?? null,
      locale: 'en',
      bookHasGroups: false,
      maxTocLevel: 2,
      customPageCount: 0,
      labelTextField: noopText,
      inkField: noopText,
      sceneBreakField: noopText,
      tocTitleField: noopText,
      t: (k) => k,
      tp: (k) => k,
      onOpenAssets: () => {},
      onOpenBookPages: () => {},
    });

    const controlIds: string[] = [];
    walkSectionFields(sections, ({ field }) => {
      if (field.testId) controlIds.push(field.testId);
      if (field.chips) {
        const chips = typeof field.chips === 'function' ? field.chips(values) : field.chips;
        for (const c of chips) if (c.testId) controlIds.push(c.testId);
      }
    });
    expect(controlIds.length).toBeGreaterThan(30);
    for (const id of controlIds) {
      const owner = findOwnerForSelector(sections, values, `[data-testid="${id}"]`);
      expect(owner, id).not.toBeNull();
    }
    expect(findOwnerForSelector(sections, values, '[data-testid="chip-accent-running-head"]')?.section.id).toBe('accent');
    expect(findOwnerForSelector(sections, values, '[data-testid="select-page-number-position"]')?.section.id).toBe('heads');
    expect(findOwnerForSelector(sections, values, '[data-testid="select-code-font"]')?.section.id).toBe('pre');
  });

  it('page_number_start.node_id setter requires membership in core-supplied volumeChapters', () => {
    const settings = makeTestVolumeSettings();
    const volumeChapters = Array.from({ length: 250 }, (_, i) => ({
      id: i + 1,
      kind: 'chapter' as const,
      label: `Chapter ${i + 1}`,
    }));
    const noopText = { draft: null, error: null, setDraft: () => {}, commit: async () => {}, cancel: () => {} };
    const sections = buildBookOptionsSections({
      bounds,
      fontFamilies: ['Liberation Serif'],
      ornaments: [],
      initialsByLetter: {},
      artworkDiagnostics: [],
      defaultChapterLabel: { before: 'Chapter ', after: '' },
      defaultTocTitle: 'Contents',
      language: settings.language ?? null,
      locale: 'en',
      bookHasGroups: false,
      volumeChapters,
      maxTocLevel: 2,
      customPageCount: 0,
      labelTextField: noopText,
      inkField: noopText,
      sceneBreakField: noopText,
      tocTitleField: noopText,
      t: (k) => k,
      tp: (k) => k,
      onOpenAssets: () => {},
      onOpenBookPages: () => {},
    });
    const values = {
      ...settings.layout,
      page_number_start: { mode: 'chapter' as const, node_id: 240 },
      toc: settings.toc,
    };
    let checked = false;
    walkSectionFields(sections, ({ field }) => {
      if (field.id !== 'page_number_start.node_id') return;
      expect(field.control).toBe('select');
      if (field.control !== 'select') return;
      checked = true;
      expect(field.set!('', values)).toEqual({});
      expect(field.set!('999', values)).toEqual({});
      expect(field.set!('240', values)).toEqual({
        page_number_start: { mode: 'chapter', node_id: 240 },
      });
      const opts = typeof field.options === 'function' ? field.options(values) : (field.options ?? []);
      expect(opts).toHaveLength(250);
      expect(opts[239]).toEqual({ value: '240', label: 'Chapter 240' });
    });
    expect(checked).toBe(true);
  });
});
