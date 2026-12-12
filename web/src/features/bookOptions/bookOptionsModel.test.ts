import { describe, expect, it } from 'vitest';
import type { LayoutSpec, TocConfig } from '@/client/types';
import { makeTestVolumeSettings, TEST_CONTRACT_BOUNDS } from '@/state/store/testFixtures';
import { findOwnerForSelector, walkSectionFields } from '@/ui';
import { buildBookOptionsSections } from './bookOptions.options';
import {
  ACCENT_INK_PRESETS,
  accentPresetFor,
  BEHIND_START_OPACITY,
  BOOK_OPTIONS_ENUM_DEFAULTS,
  BOOK_PREVIEW_LINKS,
  buildBookOptionsResetPatch,
  customInkInput,
  headingStackHasGap,
  isBookOptionsAtDefaults,
  ornamentPositionPatch,
  viewForBookLink,
} from './bookOptionsModel';

const bounds = TEST_CONTRACT_BOUNDS.layout;
const baseLayout = (): LayoutSpec => makeTestVolumeSettings().layout;

describe('Reset Defaults', () => {
  it('sets every numeric Book Options field to its ContractBounds default', () => {
    const patch = buildBookOptionsResetPatch(bounds, false) as Record<string, unknown>;
    const numericFields = [
      'chapter_top_space_mm',
      'chapter_break_space_mm',
      'chapter_after_space_mm',
      'chapter_title_size_pt',
      'chapter_title_tracking_em',
      'chapter_ornament_gap_mm',
      'chapter_heading_ornament_height_mm',
      'chapter_heading_ornament_opacity',
      'opening_lead_in_words',
      'running_head_size_pt',
      'running_head_tracking_em',
      'scene_break_height_mm',
    ] as const;
    for (const field of numericFields) {
      expect(patch[field], field).toBe(bounds[field].default);
    }
  });

  it('clears the ink, label, lead-in, and fonts and restores the default ink targets', () => {
    const patch = buildBookOptionsResetPatch(bounds, false);
    expect(patch.accent_color).toBeNull();
    expect(patch.accent_targets).toEqual(BOOK_OPTIONS_ENUM_DEFAULTS.accent_targets);
    expect(patch.accent_targets).not.toBe(BOOK_OPTIONS_ENUM_DEFAULTS.accent_targets);
    expect(patch.chapter_label_mode).toBe('none');
    expect(patch.chapter_label_text).toBeNull();
    expect(patch.opening_lead_in).toBe('none');
    expect(patch.monospace_font).toBeNull();
    expect(patch.chapter_heading_font).toBeNull();
    expect(patch.chapter_heading_ornament_asset).toBeNull();
    expect(patch.chapter_title_case).toBe('as_written');
    expect(patch.running_head_case).toBe('as_written');
    expect(patch.running_head_recto).toBe('chapter');
  });

  it('resets every field the Book Options fixture layout carries besides page geometry and art', () => {
    const patch = buildBookOptionsResetPatch(bounds, false);
    const notReset = new Set([
      // Page geometry, body type, and paragraph settings live on the Typeset tab.
      'trim_width_mm',
      'trim_height_mm',
      'margin_inner_mm',
      'margin_outer_mm',
      'margin_top_mm',
      'margin_bottom_mm',
      'font_family',
      'font_size_pt',
      'leading_pt',
      'indent_em',
      'justify',
      'hyphenate',
      'widow_orphan_control',
      // Book Pages artwork, per-chapter overrides, and added pages have their own editors.
      'title_page_asset',
      'title_page_framing',
      'end_page_asset',
      'end_page_framing',
      'end_page_title',
      'end_page_subtitle',
      'divider_page_assets',
      'divider_page_framings',
      'added_pages',
      'chapter_overrides',
      'keep_with_next_blocks',
    ]);
    for (const field of Object.keys(baseLayout())) {
      if (notReset.has(field)) continue;
      expect(patch, field).toHaveProperty(field);
    }
  });

  it('recognizes default state vs any mutated Book Options field for Reset Defaults disabling', () => {
    const settings = makeTestVolumeSettings();
    const defLayout: LayoutSpec = {
      ...settings.layout,
      ...buildBookOptionsResetPatch(bounds, false),
    } as LayoutSpec;
    const defToc: TocConfig = {
      ...BOOK_OPTIONS_ENUM_DEFAULTS.toc,
      depth: bounds.toc_depth.default,
    };
    expect(isBookOptionsAtDefaults(defLayout, defToc, bounds, false)).toBe(true);
    expect(isBookOptionsAtDefaults({ ...defLayout, chapter_start: 'same_page' }, defToc, bounds, false)).toBe(false);
    expect(isBookOptionsAtDefaults({ ...defLayout, chapter_top_space_mm: bounds.chapter_top_space_mm.default + 4 }, defToc, bounds, false)).toBe(false);
    expect(isBookOptionsAtDefaults({ ...defLayout, accent_color: '#8B2626' }, defToc, bounds, false)).toBe(false);
    expect(
      isBookOptionsAtDefaults(
        { ...defLayout, accent_targets: { ...defLayout.accent_targets, running_head: true } },
        defToc,
        bounds,
        false,
      ),
    ).toBe(false);
    expect(isBookOptionsAtDefaults(defLayout, { ...defToc, enabled: true }, bounds, false)).toBe(false);
    expect(isBookOptionsAtDefaults(defLayout, { ...defToc, depth: 2 }, bounds, true)).toBe(true);
    expect(isBookOptionsAtDefaults(defLayout, { ...defToc, depth: 1 }, bounds, true)).toBe(false);
  });
});

describe('ornamentPositionPatch', () => {
  it('fades full-strength art when it first moves behind the title', () => {
    expect(ornamentPositionPatch('behind', 1, bounds)).toEqual({
      chapter_heading_ornament_position: 'behind',
      chapter_heading_ornament_opacity: BEHIND_START_OPACITY,
    });
  });

  it('keeps a chosen opacity and never touches it for above or below', () => {
    expect(ornamentPositionPatch('behind', 0.55, bounds)).toEqual({
      chapter_heading_ornament_position: 'behind',
    });
    for (const position of ['above', 'below'] as const) {
      for (const opacity of [0.3, 1]) {
        expect(ornamentPositionPatch(position, opacity, bounds)).toEqual({
          chapter_heading_ornament_position: position,
        });
      }
    }
  });

  it('starts inside the core opacity bounds', () => {
    const { min, max } = bounds.chapter_heading_ornament_opacity;
    expect(BEHIND_START_OPACITY).toBeGreaterThanOrEqual(min);
    expect(BEHIND_START_OPACITY).toBeLessThanOrEqual(max);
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
        for (const toc of [false, true]) {
          expect(viewForBookLink(link, mode, toc), `${link} on ${mode}`).not.toBe(mode);
        }
      }
    }
  });

  it('leaves the pages view for a spread view on ink and rule links, and stays on spreads', () => {
    for (const link of ['accentInk', 'accentRules'] as const) {
      expect(viewForBookLink(link, 'pages', false)).toBe('chapter');
      expect(viewForBookLink(link, 'chapter', false)).toBeNull();
      expect(viewForBookLink(link, 'body', false)).toBeNull();
    }
    expect(viewForBookLink('accentRunningHead', 'chapter', false)).toBe('body');
    expect(viewForBookLink('leadIn', 'body', false)).toBe('chapter');
  });

  it('resolves every Book Options control test id back to its owning section via definitions', () => {
    const settings = makeTestVolumeSettings();
    const values = { ...settings.layout, toc: settings.toc };
    const noopText = { draft: null, error: null, setDraft: () => {}, commit: async () => {}, cancel: () => {} };
    const sections = buildBookOptionsSections({
      bounds,
      fontFamilies: ['Liberation Serif'],
      ornaments: ['vine'],
      initials: ['A'],
      artworkDiagnostics: [],
      defaultChapterLabel: { before: 'Chapter ', after: '' },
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
});
