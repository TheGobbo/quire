import { describe, expect, it } from 'vitest';
import type { ChapterView, WarningCode } from '@/client/types';
import { defaultTranslator } from '@/i18n';
import {
  extractOpeningLetter,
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
});
