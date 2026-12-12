import type { ChapterLabelMode, ChapterLabelWord, LayoutSpec, TextCase } from '@/client/types';

/** Millimetres per typographic point. */
export const PT_MM = 25.4 / 72;

/** Chapter number the preview prints in label lines and option examples. */
export const PREVIEW_CHAPTER_NUMBER = 12;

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
