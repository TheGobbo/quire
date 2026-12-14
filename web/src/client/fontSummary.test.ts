import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';
import {
  DEFAULT_FONT_FAMILY,
  fontFileFamily,
  removesLastFontFace,
  summarizeRegisteredFamilies,
} from './fontSummary';

const FAMILIES = ['EB Garamond', 'EB Garamond 12', 'Liberation Serif', 'Libre Baskerville'];

describe('fontSummary', () => {
  it('keeps the default family equal to the core default it mirrors', () => {
    const rust = readFileSync(
      path.resolve(
        path.dirname(fileURLToPath(import.meta.url)),
        '../../../crates/quire-core/src/model/layout.rs',
      ),
      'utf8',
    );
    const constMatch = /pub const BUNDLED_DEFAULT_FONT: &str = "([^"]+)";/.exec(rust);
    expect(constMatch).not.toBeNull();
    expect(rust).toContain('font_family: BUNDLED_DEFAULT_FONT.to_string()');
    expect(constMatch![1]).toBe(DEFAULT_FONT_FAMILY);
  });

  it('reads the family from a font filename, longest family name first', () => {
    expect(fontFileFamily('EBGaramond-Italic.ttf', FAMILIES)).toBe('EB Garamond');
    expect(fontFileFamily('EBGaramond12-Regular.otf', FAMILIES)).toBe('EB Garamond 12');
    expect(fontFileFamily('libre_baskerville-bold.TTF', FAMILIES)).toBe('Libre Baskerville');
    expect(fontFileFamily('GenBasR.ttf', FAMILIES)).toBeNull();
  });

  it('reports a removal only when it takes the last uploaded face of the family', () => {
    const files = ['EBGaramond-Regular.ttf', 'EBGaramond-Italic.ttf', 'LibreBaskerville-Regular.ttf'];
    expect(removesLastFontFace('EBGaramond-Regular.ttf', 'EB Garamond', files, FAMILIES)).toBe(false);
    expect(
      removesLastFontFace('EBGaramond-Regular.ttf', 'EB Garamond', files.slice(0, 1), FAMILIES),
    ).toBe(true);
    expect(
      removesLastFontFace('LibreBaskerville-Regular.ttf', 'Libre Baskerville', files, FAMILIES),
    ).toBe(true);
    expect(removesLastFontFace('LibreBaskerville-Regular.ttf', 'EB Garamond', files, FAMILIES)).toBe(
      false,
    );
  });

  describe('with the families the core parsed from each file', () => {
    it('guards a file whose name is unlike its family, as body or drop cap font', () => {
      const loaded = ['Liberation Serif', 'Times New Roman'];
      const byFile = { 'times.ttf': ['Times New Roman'] };
      // The filename heuristic alone cannot tie `times.ttf` to "Times New Roman".
      expect(fontFileFamily('times.ttf', loaded)).toBeNull();
      expect(removesLastFontFace('times.ttf', 'Times New Roman', ['times.ttf'], loaded)).toBe(false);
      // AssetsDialog asks once for the body font and once for the drop cap font.
      for (const activeFamily of ['Times New Roman', 'times new roman']) {
        expect(
          removesLastFontFace('times.ttf', activeFamily, ['times.ttf'], loaded, byFile),
        ).toBe(true);
      }
      expect(
        removesLastFontFace('times.ttf', 'Liberation Serif', ['times.ttf'], loaded, byFile),
      ).toBe(false);
    });

    it('guards a renamed file that shares no token with its family', () => {
      const loaded = ['Liberation Serif', 'Zeta Nimbus'];
      const byFile = { 'mystery-font.ttf': ['Zeta Nimbus'] };
      expect(
        removesLastFontFace('mystery-font.ttf', 'Zeta Nimbus', ['mystery-font.ttf'], loaded, byFile),
      ).toBe(true);
      expect(
        removesLastFontFace('mystery-font.ttf', 'EB Garamond', ['mystery-font.ttf'], loaded, byFile),
      ).toBe(false);
    });

    it('keeps the family while another file still carries one of its faces', () => {
      const loaded = ['Liberation Serif', 'Times New Roman'];
      const byFile = { 'times.ttf': ['Times New Roman'], 'timesbd.ttf': ['Times New Roman'] };
      const both = ['times.ttf', 'timesbd.ttf'];
      expect(removesLastFontFace('times.ttf', 'Times New Roman', both, loaded, byFile)).toBe(false);
      expect(removesLastFontFace('timesbd.ttf', 'Times New Roman', both, loaded, byFile)).toBe(false);
      expect(
        removesLastFontFace('timesbd.ttf', 'Times New Roman', ['timesbd.ttf'], loaded, byFile),
      ).toBe(true);
    });

    it('guards each family of a collection that loses its last face', () => {
      const loaded = ['Family A', 'Family B', 'Liberation Serif'];
      const byFile = { 'bundle.ttc': ['Family A', 'Family B'], 'extra.otf': ['Family B'] };
      expect(removesLastFontFace('bundle.ttc', 'Family A', ['bundle.ttc'], loaded, byFile)).toBe(true);
      expect(removesLastFontFace('bundle.ttc', 'Family B', ['bundle.ttc'], loaded, byFile)).toBe(true);
      // `extra.otf` keeps Family B alive, and only Family B.
      const withExtra = ['bundle.ttc', 'extra.otf'];
      expect(removesLastFontFace('bundle.ttc', 'Family A', withExtra, loaded, byFile)).toBe(true);
      expect(removesLastFontFace('bundle.ttc', 'Family B', withExtra, loaded, byFile)).toBe(false);
      expect(removesLastFontFace('extra.otf', 'Family B', withExtra, loaded, byFile)).toBe(false);
    });

    it('trusts the parsed families over a misleading filename', () => {
      const byFile = { 'EBGaramond-Regular.ttf': ['Libre Baskerville'] };
      const files = ['EBGaramond-Regular.ttf'];
      expect(removesLastFontFace(files[0], 'EB Garamond', files, FAMILIES, byFile)).toBe(false);
      expect(removesLastFontFace(files[0], 'Libre Baskerville', files, FAMILIES, byFile)).toBe(true);
    });

    it('falls back to the filename only for a file the core did not report', () => {
      const loaded = [...FAMILIES, 'Times New Roman'];
      const byFile = { 'times.ttf': ['Times New Roman'] };
      const files = ['times.ttf', 'EBGaramond-Regular.ttf', 'EBGaramond-Italic.ttf'];
      expect(removesLastFontFace('EBGaramond-Regular.ttf', 'EB Garamond', files, loaded, byFile)).toBe(
        false,
      );
      expect(
        removesLastFontFace('EBGaramond-Regular.ttf', 'EB Garamond', files.slice(0, 2), loaded, byFile),
      ).toBe(true);
      // An unreported survivor that names the family still counts as a remaining face.
      expect(
        removesLastFontFace(
          'times.ttf',
          'Times New Roman',
          ['times.ttf', 'TimesNewRoman-Bold.ttf'],
          loaded,
          byFile,
        ),
      ).toBe(false);
      expect(removesLastFontFace('EBGaramond-Regular.ttf', 'EB Garamond', files, loaded, {})).toBe(
        false,
      );
    });

    it('never reports the bundled default family, whatever the parsed names say', () => {
      const byFile = { 'serif.ttf': [DEFAULT_FONT_FAMILY] };
      expect(
        removesLastFontFace('serif.ttf', DEFAULT_FONT_FAMILY, ['serif.ttf'], FAMILIES, byFile),
      ).toBe(false);
    });
  });

  it('never reports the bundled default family as losing its last face', () => {
    expect(
      removesLastFontFace(
        'LiberationSerif-Regular.ttf',
        DEFAULT_FONT_FAMILY,
        ['LiberationSerif-Regular.ttf'],
        FAMILIES,
      ),
    ).toBe(false);
  });

  it('summarizes added families and falls back to filename matches on overwrite', () => {
    expect(summarizeRegisteredFamilies(new Set(), ['EB Garamond'], ['a.ttf'], 'a.ttf')).toBe(
      'EB Garamond',
    );
    expect(
      summarizeRegisteredFamilies(
        new Set(FAMILIES),
        FAMILIES,
        ['LibreBaskerville-Regular.ttf'],
        'fonts.zip',
      ),
    ).toBe('Libre Baskerville');
    expect(summarizeRegisteredFamilies(new Set(FAMILIES), FAMILIES, ['x.ttf'], 'x.ttf')).toBe('x.ttf');
  });
});
