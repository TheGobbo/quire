import { describe, expect, it } from 'vitest';
import type { ImageRole } from '@/client/types';
import { makeTestImageDiagnostic, makeTestVolumeSettings } from '@/state/store/testFixtures';
import {
  buildUnlinkPatch,
  describeOrnamentUsage,
  groupFontFiles,
  removesFontFamily,
} from './AssetsDialog';

const LOADED = ['Liberation Serif', 'EB Garamond', 'Times New Roman', 'Family A', 'Family B'];

describe('groupFontFiles', () => {
  it('groups files by parsed family, keeps collections whole, and sorts by family', () => {
    const files = ['EBGaramond-Italic.ttf', 'EBGaramond-Regular.ttf', 'bundle.ttc', 'times.ttf'];
    const byFile = {
      'EBGaramond-Italic.ttf': ['EB Garamond'],
      'EBGaramond-Regular.ttf': ['EB Garamond'],
      'bundle.ttc': ['Family A', 'Family B'],
      'times.ttf': ['Times New Roman'],
    };
    expect(groupFontFiles(files, LOADED, byFile)).toEqual([
      { family: 'EB Garamond', files: ['EBGaramond-Italic.ttf', 'EBGaramond-Regular.ttf'] },
      { family: 'Family A, Family B', files: ['bundle.ttc'] },
      { family: 'Times New Roman', files: ['times.ttf'] },
    ]);
  });

  it('falls back to the filename family when unparsed and to the filename when unknown', () => {
    const files = ['EBGaramond-Bold.ttf', 'corrupt.ttf', 'mystery.otf'];
    expect(groupFontFiles(files, LOADED, { 'corrupt.ttf': [] })).toEqual([
      { family: 'corrupt.ttf', files: ['corrupt.ttf'] },
      { family: 'EB Garamond', files: ['EBGaramond-Bold.ttf'] },
      { family: 'mystery.otf', files: ['mystery.otf'] },
    ]);
  });
});

describe('removesFontFamily', () => {
  const files = ['EBGaramond-Regular.ttf', 'EBGaramond-Italic.ttf', 'bundle.ttc', 'extra.otf'];
  const byFile = {
    'EBGaramond-Regular.ttf': ['EB Garamond'],
    'EBGaramond-Italic.ttf': ['EB Garamond'],
    'bundle.ttc': ['Family A', 'Family B'],
    'extra.otf': ['Family B'],
  };

  it('unsets a family only when every file carrying it goes', () => {
    const garamond = ['EBGaramond-Regular.ttf', 'EBGaramond-Italic.ttf'];
    expect(removesFontFamily(garamond, 'EB Garamond', files, LOADED, byFile)).toBe(true);
    expect(removesFontFamily(garamond.slice(0, 1), 'EB Garamond', files, LOADED, byFile)).toBe(
      false,
    );
    expect(removesFontFamily(['bundle.ttc'], 'Family A', files, LOADED, byFile)).toBe(true);
    expect(removesFontFamily(['bundle.ttc'], 'Family B', files, LOADED, byFile)).toBe(false);
    expect(removesFontFamily(garamond, 'Family B', files, LOADED, byFile)).toBe(false);
  });
});

describe('buildUnlinkPatch', () => {
  it('unlinks fonts, ornaments, and woodcut initials per volume layout', () => {
    const base = makeTestVolumeSettings().layout;
    const book2 = {
      ...base,
      font_family: 'EB Garamond',
      chapter_heading_font: 'EB Garamond',
      monospace_font: 'EB Garamond',
      drop_cap: { mode: 'typographic' as const, lines: 3, gap_mm: 1.5, font_family: 'EB Garamond' },
      scene_break_asset: 'fleuron',
      chapter_heading_ornament_asset: 'fleuron',
      title_page_ornament: { ...base.title_page_ornament, asset: 'fleuron' },
      divider_ornament: { ...base.divider_ornament, asset: 'fleuron' },
      end_page_ornament: { ...base.end_page_ornament, asset: 'fleuron' },
    };
    const unsets = (_ids: readonly string[], fam: string | null | undefined) =>
      fam === 'EB Garamond';
    expect(buildUnlinkPatch('fonts', ['EBGaramond.ttf'], book2, unsets)).toEqual({
      font_family: 'Liberation Serif',
      chapter_heading_font: null,
      monospace_font: null,
      drop_cap: { mode: 'typographic', lines: 3, gap_mm: 1.5, font_family: null },
    });
    expect(buildUnlinkPatch('ornaments', ['fleuron'], book2, unsets)).toEqual({
      scene_break_asset: null,
      chapter_heading_ornament_asset: null,
      title_page_ornament: { asset: null },
      divider_ornament: { asset: null },
      end_page_ornament: { asset: null },
    });
    expect(buildUnlinkPatch('ornaments', ['other'], book2, unsets)).toBeNull();
    // An ornament printed in one place is only cleared there.
    for (const page of ['title_page_ornament', 'divider_ornament', 'end_page_ornament'] as const) {
      const one = { ...book2, [page]: { ...base[page], asset: 'flourish' } };
      expect(buildUnlinkPatch('ornaments', ['flourish'], one, unsets), page)
        .toEqual({ [page]: { asset: null } });
    }
  });
});

describe('describeOrnamentUsage', () => {
  const base = makeTestVolumeSettings().layout;
  const warning = (role: ImageRole, effective_dpi: number) =>
    makeTestImageDiagnostic({
      asset_id: 'flourish', role, effective_dpi, severity: effective_dpi < 150 ? 'critical' : 'low',
    });

  it('names every place an ornament prints and warns with the lowest DPI among them', () => {
    const scene = warning('scene_break', 150);
    const heading = warning('chapter_heading_ornament', 80);
    const title = warning('title_page_ornament', 70);
    const divider = warning('divider_ornament', 60);
    const end = warning('end_page_ornament', 50);
    const all = [scene, heading, title, divider, end];
    const on = (page: 'title_page_ornament' | 'divider_ornament' | 'end_page_ornament') => ({
      [page]: { ...base[page], asset: 'flourish' },
    });
    for (const [layout, expected] of [
      [{ scene_break_asset: 'flourish' }, { roles: ['scene_break'], dpiWarning: scene }],
      [
        { chapter_heading_ornament_asset: 'flourish' },
        { roles: ['chapter_heading_ornament'], dpiWarning: heading },
      ],
      [on('title_page_ornament'), { roles: ['title_page_ornament'], dpiWarning: title }],
      [on('divider_ornament'), { roles: ['divider_ornament'], dpiWarning: divider }],
      [on('end_page_ornament'), { roles: ['end_page_ornament'], dpiWarning: end }],
      [
        { scene_break_asset: 'flourish', chapter_heading_ornament_asset: 'flourish' },
        { roles: ['scene_break', 'chapter_heading_ornament'], dpiWarning: heading },
      ],
      [
        {
          scene_break_asset: 'flourish',
          chapter_heading_ornament_asset: 'flourish',
          ...on('title_page_ornament'),
          ...on('divider_ornament'),
          ...on('end_page_ornament'),
        },
        {
          roles: [
            'scene_break', 'chapter_heading_ornament', 'title_page_ornament', 'divider_ornament',
            'end_page_ornament',
          ],
          dpiWarning: end,
        },
      ],
    ] as const) {
      expect(describeOrnamentUsage('flourish', { ...base, ...layout }, all, true)).toEqual(expected);
    }
  });

  it('leaves an unused ornament and every ornament of an imposed PDF unmarked', () => {
    const used = { ...base, divider_ornament: { ...base.divider_ornament, asset: 'flourish' } };
    const unmarked = { roles: [], dpiWarning: null };
    const warnings = [warning('divider_ornament', 60)];
    expect(describeOrnamentUsage('other', used, warnings, true)).toEqual(unmarked);
    expect(describeOrnamentUsage('flourish', used, warnings, false)).toEqual(unmarked);
  });
});
