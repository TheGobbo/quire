import type { ChapterLabelMode, ChapterLabelWord, LayoutSpec, TextCase } from '@/client/types';

/** Millimetres per typographic point. */
export const PT_MM = 25.4 / 72;

/** The one serif preview measurements and schematic type samples use (book fonts stay in Typst). */
export const PREVIEW_SERIF = "'Liberation Serif', Georgia, 'Times New Roman', serif";

/** Chapter number the preview prints in label lines and option examples. */
export const PREVIEW_CHAPTER_NUMBER = 12;

export interface TypeStyle {
  weight?: number;
  italic?: boolean;
  smallCaps?: boolean;
  /** Letterspacing in em of the type size. */
  trackEm?: number;
}

/** Advance width in mm of `text` set at `sizeMm`, letterspacing included. */
export type TextMeasure = (text: string, sizeMm: number, style?: TypeStyle) => number;

const WIDE_GLYPH_RE =
  /[\u2E80-\u9FFF\uAC00-\uD7AF\uF900-\uFAFF\uFF00-\uFFEF\u{20000}-\u{323AF}\u{2F800}-\u{2FA1F}]/u;
/** Scripts written without inter-word spaces (CJK + Hangul + Extension B+, Thai, Lao, Myanmar, Khmer). */
const UNSPACED_SCRIPT_RE =
  /[\u0E00-\u0E7F\u0E80-\u0EFF\u1000-\u109F\u1780-\u17FF\u2E80-\u9FFF\uAC00-\uD7AF\uF900-\uFAFF\uFF00-\uFFEF\u{20000}-\u{323AF}\u{2F800}-\u{2FA1F}]/u;

function fallbackTextWidthMm(text: string, sizeMm: number, style?: TypeStyle): number {
  const trackEm = style?.trackEm ?? 0;
  let em = 0;
  for (const ch of text) {
    if (WIDE_GLYPH_RE.test(ch)) {
      em += 1.0;
    } else if (/\s/.test(ch)) {
      em += 0.28;
    } else if (ch >= 'A' && ch <= 'Z') {
      em += 0.68;
    } else if (style?.smallCaps) {
      em += 0.56;
    } else {
      em += 0.5;
    }
    em += trackEm;
  }
  return Math.max(0, em * sizeMm);
}

let measureCtx: CanvasRenderingContext2D | null | undefined;

/**
 * Measures `text` in mm using a canvas in the preview serif (`PREVIEW_SERIF`), falling back to a
 * Unicode-aware average advance (Latin + wide CJK glyphs) when no canvas exists (Node/Vitest).
 */
export const measurePreviewText: TextMeasure = (text, sizeMm, style) => {
  if (measureCtx === undefined) {
    try {
      measureCtx =
        typeof document !== 'undefined' &&
        typeof navigator !== 'undefined' &&
        !/jsdom/i.test(navigator.userAgent)
          ? document.createElement('canvas').getContext('2d')
          : null;
    } catch {
      measureCtx = null;
    }
  }
  if (!measureCtx) {
    return fallbackTextWidthMm(text, sizeMm, style);
  }
  const px = 100;
  measureCtx.font = `${style?.italic ? 'italic ' : ''}${style?.weight ?? 400} ${px}px ${PREVIEW_SERIF}`;
  measureCtx.fontVariantCaps = style?.smallCaps ? 'small-caps' : 'normal';
  const tracking = [...text].length * sizeMm * (style?.trackEm ?? 0);
  return (measureCtx.measureText(text).width * sizeMm) / px + tracking;
};

/**
 * Word-wraps `text` measured in the preview serif (`sizeMm`) against `roomMm` (true mm), flagging
 * when any single word (or unspaced CJK run) exceeds the measure (`wide`).
 */
export function packMeasuredText(
  text: string,
  sizeMm: number,
  roomMm: number,
  style?: TypeStyle,
  measure: TextMeasure = measurePreviewText,
): { readonly lines: number; readonly wide: boolean; readonly widthMm: number } {
  const trimmed = text.trim();
  if (!trimmed) return { lines: 1, wide: false, widthMm: 0 };
  const totalWidth = measure(trimmed, sizeMm, style);
  if (!(roomMm > 0)) return { lines: 1, wide: true, widthMm: totalWidth };
  const words = trimmed.split(/\s+/).filter(Boolean);
  const spaceW = measure(' ', sizeMm, style);

  let lines = 1;
  let cur = 0;
  let wide = false;
  for (const word of words) {
    const ww = measure(word, sizeMm, style);
    if (ww > roomMm + 0.05) {
      // Unspaced scripts (CJK, Thai, Lao, Myanmar, Khmer) wrap between glyphs rather than
      // overflowing a single "word", unless a single glyph itself exceeds the block.
      const hasUnspacedScript = UNSPACED_SCRIPT_RE.test(word);
      if (hasUnspacedScript) {
        for (const ch of word) {
          const cw = measure(ch, sizeMm, style);
          if (cw > roomMm + 0.05) wide = true;
          if (cur > 0 && cur + cw > roomMm + 0.05) {
            lines += 1;
            cur = cw;
          } else {
            cur += cw;
          }
        }
      } else {
        wide = true;
        if (cur > 0) lines += 1;
        lines += Math.max(1, Math.ceil(ww / roomMm)) - 1;
        cur = ww % roomMm;
      }
      continue;
    }
    if (cur > 0 && cur + spaceW + ww > roomMm + 0.05) {
      lines += 1;
      cur = ww;
    } else {
      cur += (cur > 0 ? spaceW : 0) + ww;
    }
  }
  return { lines, wide, widthMm: totalWidth };
}

/** Text as printed for a case setting; small caps keep the letters and set the style. */
export function applyTextCase(text: string, textCase: TextCase): string {
  return textCase === 'uppercase' ? text.toLocaleUpperCase() : text;
}

export function romanNumeral(n: number): string {
  const table: ReadonlyArray<[string, number]> = [
    ['M', 1000],
    ['CM', 900],
    ['D', 500],
    ['CD', 400],
    ['C', 100],
    ['XC', 90],
    ['L', 50],
    ['XL', 40],
    ['X', 10],
    ['IX', 9],
    ['V', 5],
    ['IV', 4],
    ['I', 1],
  ];
  let rest = Math.max(0, Math.floor(n));
  let out = '';
  for (const [glyphs, value] of table) {
    while (rest >= value) {
      out += glyphs;
      rest -= value;
    }
  }
  return out;
}

/**
 * The words around the label numeral: the typed label text with one space, or the book
 * language's word from core when nothing is typed.
 * // mirrors crates/quire-core/src/model/work.rs (ChapterLabelWord::custom)
 */
export function labelWordFor(
  typed: string | null | undefined,
  bookWord: ChapterLabelWord,
): ChapterLabelWord {
  const text = typed?.trim();
  return text ? { before: `${text} `, after: '' } : bookWord;
}

/** The label line a mode prints for chapter `n`, or `null` when the mode prints none. */
export function chapterLabelText(
  mode: ChapterLabelMode,
  word: ChapterLabelWord,
  n: number,
): string | null {
  switch (mode) {
    case 'none':
      return null;
    case 'number':
      return String(n);
    case 'roman':
      return romanNumeral(n);
    case 'labeled_number':
      return `${word.before}${n}${word.after}`;
    case 'labeled_roman':
      return `${word.before}${romanNumeral(n)}${word.after}`;
  }
}

/** Whether a label mode prints the label word. */
export function labelModeUsesWord(mode: ChapterLabelMode): boolean {
  return mode === 'labeled_number' || mode === 'labeled_roman';
}

export interface LabelLineType {
  sizePt: number;
  textCase: TextCase;
  trackEm: number;
}

/**
 * Size, case, and tracking of the chapter label line, derived from the title settings.
 * // mirrors crates/quire-core/src/typeset/markup/mod.rs (build_heading_rules label_elem)
 */
export function labelLineType(layout: LayoutSpec, maxTrackEm: number): LabelLineType {
  return {
    sizePt: Math.min(11, Math.max(8, layout.chapter_title_size_pt * 0.52)),
    textCase: layout.chapter_title_case === 'small_caps' ? 'small_caps' : 'uppercase',
    trackEm: Math.min(maxTrackEm, layout.chapter_title_tracking_em + 0.12),
  };
}
