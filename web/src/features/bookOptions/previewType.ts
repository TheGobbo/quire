import type {
  ChapterLabelMode,
  ChapterLabelWord,
  LayoutSpec,
  OpeningLeadInStyle,
  TextCase,
} from '@/client/types';

/** Millimetres per typographic point. */
export const PT_MM = 25.4 / 72;

/** Cap height of the preview serif (Liberation Serif) as a fraction of its size. */
export const PREVIEW_CAP_HEIGHT = 0.66;

/** The one serif every preview type sample is set in; the book's fonts are not loaded here. */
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

/** Average advance of the preview serif, used where no canvas can measure (tests, SSR). */
const FALLBACK_ADVANCE_EM = 0.5;

function trackingMm(text: string, sizeMm: number, style?: TypeStyle): number {
  return [...text].length * sizeMm * (style?.trackEm ?? 0);
}

let measureCtx: CanvasRenderingContext2D | null | undefined;

/** Measures with a canvas in the preview serif; falls back to an average advance without one. */
export const measurePreviewText: TextMeasure = (text, sizeMm, style) => {
  if (measureCtx === undefined) {
    // jsdom has no canvas and logs an error on `getContext`, so unit tests use the fallback.
    try {
      measureCtx =
        typeof document !== 'undefined' && typeof navigator !== 'undefined' && !/jsdom/i.test(navigator.userAgent)
          ? document.createElement('canvas').getContext('2d')
          : null;
    } catch {
      measureCtx = null;
    }
  }
  if (!measureCtx) {
    return [...text].length * sizeMm * FALLBACK_ADVANCE_EM + trackingMm(text, sizeMm, style);
  }
  // Measure large and scale back so hinting at tiny sizes does not skew the widths.
  const px = 100;
  measureCtx.font = `${style?.italic ? 'italic ' : ''}${style?.weight ?? 400} ${px}px ${PREVIEW_SERIF}`;
  measureCtx.fontVariantCaps = style?.smallCaps ? 'small-caps' : 'normal';
  return (measureCtx.measureText(text).width * sizeMm) / px + trackingMm(text, sizeMm, style);
};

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
export function labelWordFor(typed: string | null | undefined, bookWord: ChapterLabelWord): ChapterLabelWord {
  const text = typed?.trim();
  return text ? { before: `${text} `, after: '' } : bookWord;
}

/** The label line a mode prints for chapter `n`, or `null` when the mode prints none. */
export function chapterLabelText(mode: ChapterLabelMode, word: ChapterLabelWord, n: number): string | null {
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

/** Case and type style of the opening lead-in words. */
export function leadInType(style: OpeningLeadInStyle): { textCase: TextCase; type: TypeStyle } {
  switch (style) {
    case 'small_caps':
      return { textCase: 'as_written', type: { smallCaps: true } };
    case 'uppercase':
      return { textCase: 'uppercase', type: {} };
    case 'bold_uppercase':
      return { textCase: 'uppercase', type: { weight: 700 } };
  }
}

/** Greedy word wrap at `maxW`; a word wider than the measure gets a line of its own. */
export function wrapWords(
  text: string,
  maxW: number,
  sizeMm: number,
  measure: TextMeasure,
  style?: TypeStyle,
): string[] {
  const words = text.trim().split(/\s+/).filter(Boolean);
  const lines: string[] = [];
  let cur = '';
  for (const w of words) {
    const next = cur ? `${cur} ${w}` : w;
    if (!cur || measure(next, sizeMm, style) <= maxW) {
      cur = next;
    } else {
      lines.push(cur);
      cur = w;
    }
  }
  if (cur) lines.push(cur);
  return lines;
}

export interface SetWord {
  text: string;
  width: number;
  lead: boolean;
}

export interface SetLine {
  words: SetWord[];
  /** Start of the line in mm from the text block's start edge. */
  indent: number;
  /** Measure the line is justified to, in mm. */
  width: number;
}

export interface OpeningLinesInput {
  words: readonly string[];
  lineCount: number;
  measureMm: number;
  sizeMm: number;
  /** Lines beside the drop cap and how far they are indented. */
  capLines: number;
  capIndentMm: number;
  /** `0` styles the whole first line; `n` styles the first `n` words; `null` styles none. */
  leadWords: number | null;
  leadCase: TextCase;
  leadType: TypeStyle;
  measure: TextMeasure;
}

/** Sets the opening lines word by word, styling the lead-in and indenting beside the drop cap. */
export function setOpeningLines(input: OpeningLinesInput): SetLine[] {
  const { words, measure, sizeMm } = input;
  const space = measure(' ', sizeMm);
  const lines: SetLine[] = [];
  let wi = 0;
  for (let li = 0; li < input.lineCount && wi < words.length; li += 1) {
    const indent = li < input.capLines ? input.capIndentMm : 0;
    const avail = Math.max(4, input.measureMm - indent);
    const set: SetWord[] = [];
    let used = 0;
    while (wi < words.length) {
      const lead =
        input.leadWords !== null && (input.leadWords === 0 ? li === 0 : wi < input.leadWords);
      const text = lead ? applyTextCase(words[wi], input.leadCase) : words[wi];
      const width = measure(text, sizeMm, lead ? input.leadType : undefined);
      const need = used + (set.length ? space : 0) + width;
      if (set.length && need > avail) break;
      set.push({ text, width, lead });
      used = need;
      wi += 1;
    }
    lines.push({ words: set, indent, width: avail });
  }
  return lines;
}
