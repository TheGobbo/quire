import { describe, expect, it } from 'vitest';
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
      code_font_family: 'EB Garamond',
      drop_cap: { mode: 'typographic' as const, lines: 3, gap_mm: 1.5, font_family: 'EB Garamond' },
      scene_break_asset: 'fleuron',
      chapter_heading_ornament_asset: 'fleuron',
    };
    const unsets = (_ids: readonly string[], fam: string | null | undefined) =>
      fam === 'EB Garamond';
    expect(buildUnlinkPatch('fonts', ['EBGaramond.ttf'], book2, unsets)).toEqual({
      font_family: 'Liberation Serif',
      chapter_heading_font: null,
      code_font_family: null,
      drop_cap: { mode: 'typographic', lines: 3, gap_mm: 1.5, font_family: null },
    });
    expect(buildUnlinkPatch('ornaments', ['fleuron'], book2, unsets)).toEqual({
      scene_break_asset: null,
      chapter_heading_ornament_asset: null,
    });
    expect(buildUnlinkPatch('ornaments', ['other'], book2, unsets)).toBeNull();
  });
});

describe('describeOrnamentUsage', () => {
  it('shows the chapter-heading ornament badge for heading-only ornaments and picks worst DPI', () => {
    const base = makeTestVolumeSettings().layout;
    const headingOnly = {
      ...base,
      scene_break_asset: null,
      chapter_heading_ornament_asset: 'flourish',
    };
    const headingWarn = makeTestImageDiagnostic({
      asset_id: 'flourish',
      role: 'chapter_heading_ornament',
      severity: 'critical',
      effective_dpi: 80,
    });
    const sceneWarn = makeTestImageDiagnostic({
      asset_id: 'flourish',
      role: 'scene_break',
      severity: 'low',
      effective_dpi: 150,
    });

    expect(describeOrnamentUsage('flourish', headingOnly, [headingWarn], true)).toEqual({
      isUsedSceneBreak: false,
      isUsedHeading: true,
      showHeadingBadge: true,
      dpiWarning: headingWarn,
    });
    // Non-typeset (PDF) projects never display heading/scene-break usage badges.
    expect(describeOrnamentUsage('flourish', headingOnly, [headingWarn], false)).toEqual({
      isUsedSceneBreak: false,
      isUsedHeading: false,
      showHeadingBadge: false,
      dpiWarning: null,
    });
    // When used in both roles, keeps the heading badge and surfaces the lower effective DPI.
    const bothRoles = { ...headingOnly, scene_break_asset: 'flourish' };
    expect(describeOrnamentUsage('flourish', bothRoles, [sceneWarn, headingWarn], true)).toEqual({
      isUsedSceneBreak: true,
      isUsedHeading: true,
      showHeadingBadge: true,
      dpiWarning: headingWarn,
    });
    // Unused ornaments stay unmarked.
    expect(describeOrnamentUsage('unused', headingOnly, [headingWarn], true)).toEqual({
      isUsedSceneBreak: false,
      isUsedHeading: false,
      showHeadingBadge: false,
      dpiWarning: null,
    });
  });
});
