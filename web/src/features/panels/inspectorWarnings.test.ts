import { describe, expect, it } from 'vitest';
import type { ChapterView, WarningCode } from '@/client/types';
import { defaultTranslator } from '@/i18n';
import { makeTestImageDiagnostic } from '@/state/store/testFixtures';
import {
  activeImageWarnings,
  artworkWarningHint,
  extractOpeningLetter,
  imageRoleLabel,
  inferInitialLetter,
  toStructuredList,
  warningActionsFor,
} from './inspectorWarnings';

const t = defaultTranslator.t;

describe('inspectorWarnings', () => {
  it('routes every actionable WarningCode to its target tab, selector, and modal flag', () => {
    const cases: Array<{
      code: WarningCode;
      expectedTabs: string[];
      openImposeOptions?: boolean;
      openAssets?: boolean;
    }> = [
      { code: 'trim_marks_suppressed', expectedTabs: ['impose', 'typeset'] },
      { code: 'pages_scaled_down', expectedTabs: ['typeset', 'impose', 'impose'], openImposeOptions: true },
      { code: 'inner_gutter_narrow', expectedTabs: ['typeset'] },
      { code: 'missing_glyphs', expectedTabs: ['file'], openAssets: true },
      { code: 'creep_excessive', expectedTabs: ['impose'], openImposeOptions: true },
      { code: 'page_range_applied', expectedTabs: ['impose'], openImposeOptions: true },
      { code: 'page_range_invalid', expectedTabs: ['impose'], openImposeOptions: true },
      { code: 'custom_signatures_mismatch', expectedTabs: ['impose'], openImposeOptions: true },
      { code: 'general', expectedTabs: [] },
    ];

    for (const c of cases) {
      const parsed = warningActionsFor({ code: c.code, message: `msg for ${c.code}` }, t);
      expect(parsed.actions.map((a) => a.tab)).toEqual(c.expectedTabs);
      if (c.openImposeOptions) {
        expect(parsed.actions.some((a) => a.openImposeOptions)).toBe(true);
      }
      if (c.openAssets) {
        expect(parsed.actions.some((a) => a.openAssets)).toBe(true);
      }
    }
  });

  it('prefers structured warnings over raw string fallbacks', () => {
    expect(
      toStructuredList([{ code: 'creep_excessive', message: 'Creep high' }], ['fallback']),
    ).toEqual([{ code: 'creep_excessive', message: 'Creep high' }]);

    expect(toStructuredList([], ['plain notice'])).toEqual([
      { code: 'general', message: 'plain notice' },
    ]);
  });

  it('infers woodcut initial letters and extracts the first body letter of a chapter', () => {
    expect(inferInitialLetter('init-a')).toBe('A');
    expect(inferInitialLetter('dropcap_B')).toBe('B');
    expect(inferInitialLetter('C_ornate')).toBe('C');
    expect(inferInitialLetter('1234')).toBeNull();

    const ch: ChapterView = {
      node_id: 1,
      title: 'Chapter 1',
      kind: 'chapter',
      word_count: 10,
      total_blocks: 3,
      blocks: [
        { index: 0, kind: 'heading', text: 'Title' },
        { index: 1, kind: 'image', text: '' },
        { index: 2, kind: 'paragraph', text: '“Once upon a time…”' },
      ],
    };
    expect(extractOpeningLetter(ch)).toBe('O');
    expect(extractOpeningLetter(null)).toBeNull();
  });

  it('activeImageWarnings uses compiled warnings, else illustrations plus layout artwork', () => {
    const lowFigure = makeTestImageDiagnostic({ severity: 'low', effective_dpi: 180 });
    const hiddenFigure = makeTestImageDiagnostic({
      asset_id: 'hidden.png',
      placement: 'hidden',
      severity: 'critical',
    });
    const okFigure = makeTestImageDiagnostic({ asset_id: 'ok.png' });
    const titleArt = makeTestImageDiagnostic({
      role: 'title_page',
      asset_id: 'page-lowres',
      placement: 'full_page_plate',
      severity: 'critical',
      effective_dpi: 16.5,
    });
    const vectorCap = makeTestImageDiagnostic({
      role: 'drop_cap',
      asset_id: 'cap.svg',
      effective_dpi: null,
    });
    const images = [lowFigure, hiddenFigure, okFigure];
    const artwork = [titleArt, vectorCap];

    expect(activeImageWarnings(null, images, artwork, false)).toEqual([lowFigure, titleArt]);
    expect(activeImageWarnings(undefined, images, undefined, false)).toEqual([lowFigure]);

    const compiled = { image_warnings: [titleArt] };
    expect(activeImageWarnings(compiled, images, artwork, false)).toEqual([titleArt]);
    expect(activeImageWarnings({ image_warnings: [] }, images, artwork, false)).toEqual([]);

    expect(activeImageWarnings(compiled, images, artwork, true)).toEqual([]);
    expect(activeImageWarnings(null, images, artwork, true)).toEqual([]);
  });

  it('imageRoleLabel names layout artwork and leaves illustrations unlabeled', () => {
    expect(imageRoleLabel('illustration', t)).toBeNull();
    expect(imageRoleLabel(undefined, t)).toBeNull();
    for (const role of ['title_page', 'divider_page', 'end_page', 'scene_break', 'drop_cap'] as const) {
      const label = imageRoleLabel(role, t);
      expect(label).toBeTruthy();
      expect(label).not.toMatch(/^images\./);
    }
  });

  it('artworkWarningHint gives role-specific advice and leaves illustrations to their note', () => {
    const at = (role: Parameters<typeof imageRoleLabel>[0], severity: 'low' | 'critical') =>
      artworkWarningHint(makeTestImageDiagnostic({ role, severity, effective_dpi: 96.4 }), t);
    expect(at('illustration', 'critical')).toBeNull();
    expect(at('title_page', 'critical')).toBe(t('images.dpiHintCriticalFixed'));
    expect(at('end_page', 'low')).toBe(t('images.dpiHintLowFixed'));
    expect(at('scene_break', 'critical')).toBe(t('assets.ornamentDpiTip', { dpi: 96 }));
    expect(at('drop_cap', 'low')).toBe(t('assets.initialDpiTip', { dpi: 96 }));
  });
});
