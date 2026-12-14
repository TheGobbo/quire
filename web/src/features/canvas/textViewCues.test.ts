import { describe, expect, it } from 'vitest';
import type { ChapterView, StructuredWarning } from '@/client/types';
import {
  chapterHasCjk,
  findRichInlineKinds,
  findTouchedPlainSpans,
  hasCjkMissingGlyphWarning,
  shouldShowBrowserCjkHint,
} from './textViewCues';

describe('findRichInlineKinds', () => {
  it('counts footnotes, ruby, and line breaks including nested spans', () => {
    expect(findRichInlineKinds(null)).toEqual({ footnote: 0, ruby: 0, lineBreak: 0 });
    expect(
      findRichInlineKinds([
        { type: 'text', data: 'Hello ' },
        { type: 'strong', data: [{ type: 'emphasis', data: [{ type: 'text', data: 'world' }] }] },
      ]),
    ).toEqual({ footnote: 0, ruby: 0, lineBreak: 0 });

    expect(
      findRichInlineKinds([
        { type: 'strong', data: [{ type: 'line_break' }] },
        { type: 'emphasis', data: [{ type: 'ruby', data: { base: '漢字', annotation: 'かんじ' } }] },
        { type: 'footnote', data: [{ type: 'text', data: 'Note' }] },
      ]),
    ).toEqual({ footnote: 1, ruby: 1, lineBreak: 1 });

    expect(
      findRichInlineKinds([
        { type: 'footnote', data: [{ type: 'line_break' }] },
        { type: 'footnote', data: [{ type: 'text', data: 'Second' }] },
      ]),
    ).toEqual({ footnote: 2, ruby: 0, lineBreak: 1 });
  });
});

describe('findTouchedPlainSpans', () => {
  it('detects overlapped plain inline spans in UTF-16 coordinates and ignores untouched edits', () => {
    const spans = [
      { kind: 'ruby' as const, start: 6, end: 8, annotation: 'かんじ' },
      { kind: 'footnote' as const, start: 12, end: 12 },
    ];
    expect(findTouchedPlainSpans('Hello 漢字 end.', 'Hello 漢字 end.', spans)).toEqual([]);
    expect(findTouchedPlainSpans('Hello 漢字 end.', 'Hi 漢字 end.', spans)).toEqual([]);
    expect(findTouchedPlainSpans('Hello 漢字 end.', 'Hello X end.', spans)).toEqual([spans[0]]);
    expect(findTouchedPlainSpans('Hello 漢字 end.', 'Hello 漢字 end!', spans)).toEqual([spans[1]]);
  });
});

describe('Browser WASM CJK fallback hint', () => {
  const makeChapter = (
    title: string,
    text: string,
    markup?: string,
  ): Pick<ChapterView, 'node_id' | 'title' | 'blocks'> => ({
    node_id: 1,
    title,
    blocks: [{ index: 0, kind: 'paragraph', text, markup }],
  });

  const cjkWarning: StructuredWarning = {
    code: 'missing_glyphs',
    message: "2 distinct character(s) have no glyph in loaded fonts (e.g. '漢' (U+6F22))",
    informational: false,
    detail: { kind: 'missing_glyphs', distinct_count: 2, samples: '漢字' },
  };
  const arabicWarning: StructuredWarning = {
    code: 'missing_glyphs',
    message: "2 distinct character(s) have no glyph in loaded fonts (e.g. 'م' (U+0645))",
    informational: false,
    detail: { kind: 'missing_glyphs', distinct_count: 2, samples: 'مرحبا' },
  };
  const cappedNonCjkSamplesWarning: StructuredWarning = {
    code: 'missing_glyphs',
    message: '9 distinct character(s) have no glyph in loaded fonts',
    informational: false,
    detail: { kind: 'missing_glyphs', distinct_count: 9, samples: 'αβγδεζ' },
  };

  it('detects CJK scripts including Han, Kana, Hangul, and Ext-B surrogate pairs', () => {
    expect(chapterHasCjk(makeChapter('Chapter 1', 'Plain English text.'))).toBe(false);
    expect(chapterHasCjk(makeChapter('第一章', 'Plain English text.'))).toBe(true);
    expect(chapterHasCjk(makeChapter('Ch 1', '日本語のテキスト'))).toBe(true);
    expect(chapterHasCjk(makeChapter('Ch 1', '한국어 텍스트'))).toBe(true);
    expect(chapterHasCjk(makeChapter('Ch 1', 'base', '<ruby>base<rt>かな</rt></ruby>'))).toBe(true);
    // CJK Unified Ideographs Extension B (U+20000).
    expect(chapterHasCjk(makeChapter('Ch 1', 'Ext-B: \u{20000}'))).toBe(true);
  });

  it('reads typed missing_glyphs detail samples and handles the 6-sample truncation cap', () => {
    expect(hasCjkMissingGlyphWarning([cjkWarning])).toBe(true);
    expect(hasCjkMissingGlyphWarning([arabicWarning])).toBe(false);
    // Mixed-script warnings with >6 distinct missing glyphs may truncate CJK out of `samples`.
    expect(hasCjkMissingGlyphWarning([cappedNonCjkSamplesWarning])).toBe(true);
    expect(hasCjkMissingGlyphWarning([{ code: 'general', message: '漢字', informational: false }])).toBe(false);
    expect(
      hasCjkMissingGlyphWarning([
        {
          code: 'general',
          message:
            "chapter-heading font 'Cinzel' lacks 2 distinct character(s) used in headings (e.g. '漢' (U+6F22)); those glyphs fall back to the body font",
          informational: false,
          detail: {
            kind: 'chapter_heading_font_missing_glyphs',
            font_family: 'Cinzel',
            count: 2,
            samples: "'漢' (U+6F22)",
          },
        },
      ]),
    ).toBe(false);
    expect(hasCjkMissingGlyphWarning([])).toBe(false);
  });

  it('shows only in browser_wasm when this chapter has CJK and engine confirms missing CJK glyphs', () => {
    expect(
      shouldShowBrowserCjkHint({
        runtimeMode: 'browser_wasm',
        canTypeset: true,
        chapterHasCjk: true,
        chapterPreviewWarnings: [cjkWarning],
        compiledWarnings: null,
      }),
    ).toBe(true);

    // Local Native discovers system fonts and never shows the browser-only hint.
    expect(
      shouldShowBrowserCjkHint({
        runtimeMode: 'local_native',
        canTypeset: true,
        chapterHasCjk: true,
        chapterPreviewWarnings: [cjkWarning],
        compiledWarnings: [cjkWarning],
      }),
    ).toBe(false);

    // Non-CJK chapter stays quiet even when whole-book diagnostics have a CJK warning.
    expect(
      shouldShowBrowserCjkHint({
        runtimeMode: 'browser_wasm',
        canTypeset: true,
        chapterHasCjk: false,
        chapterPreviewWarnings: null,
        compiledWarnings: [cjkWarning],
      }),
    ).toBe(false);

    // Non-CJK missing glyph (e.g. Arabic) must not trigger the CJK hint on a covered CJK chapter.
    expect(
      shouldShowBrowserCjkHint({
        runtimeMode: 'browser_wasm',
        canTypeset: true,
        chapterHasCjk: true,
        chapterPreviewWarnings: [arabicWarning],
        compiledWarnings: [arabicWarning],
      }),
    ).toBe(false);

    // Chapter preview with zero warnings (e.g. embedded EPUB CJK font) suppresses stale compiled warnings.
    expect(
      shouldShowBrowserCjkHint({
        runtimeMode: 'browser_wasm',
        canTypeset: true,
        chapterHasCjk: true,
        chapterPreviewWarnings: [],
        compiledWarnings: [cjkWarning],
      }),
    ).toBe(false);

    // Switching CJK chapters inside Text view keeps the hint via volumePreviewWarnings before compile.
    expect(
      shouldShowBrowserCjkHint({
        runtimeMode: 'browser_wasm',
        canTypeset: true,
        chapterHasCjk: true,
        chapterPreviewWarnings: null,
        compiledWarnings: null,
        volumePreviewWarnings: [cjkWarning],
      }),
    ).toBe(true);

    // No engine warning check yet: stay silent rather than falsely alarming embedded-font EPUBs.
    expect(
      shouldShowBrowserCjkHint({
        runtimeMode: 'browser_wasm',
        canTypeset: true,
        chapterHasCjk: true,
        chapterPreviewWarnings: null,
        compiledWarnings: null,
        volumePreviewWarnings: null,
      }),
    ).toBe(false);
  });
});
