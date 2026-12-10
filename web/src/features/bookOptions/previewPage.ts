import type { ChapterLabelWord, ContractBounds, LayoutSpec } from '@/client/types';
import type { BookPreviewLink } from './bookOptionsModel';
import type { Mark, MmBox, PreviewNoteKey, PreviewPart } from './previewLinkParts';
import { applyTextCase, PT_MM, type TextMeasure } from './previewType';

/** Text block of one page in spread millimetres. */
export interface TextArea extends MmBox {
  /** The page's left trim edge. */
  pageX: number;
  /** Which side of the block faces the fore-edge. */
  outer: 'left' | 'right';
}

export interface SpreadTexts {
  bookTitle: string;
  /** Verso running head: the author line, or the book title without one. */
  versoHead: string;
  chapterTitle: string;
  partTitle: string | null;
  labelWord: ChapterLabelWord;
  sampleWords: readonly string[];
}

/** Everything a spread view needs, resolved once per render. */
export interface SpreadContext {
  layout: LayoutSpec;
  bounds: ContractBounds['layout'];
  tw: number;
  th: number;
  mt: number;
  mb: number;
  /** Left and right pages of the spread. */
  left: TextArea;
  right: TextArea;
  /** Even (verso) and odd (recto) pages, swapped by a right-bound book. */
  verso: TextArea;
  recto: TextArea;
  rtlText: boolean;
  bodyMm: number;
  leadingMm: number;
  measure: TextMeasure;
  texts: SpreadTexts;
}

/** Fraction of the top margin between the running head and the text block (Typst `header-ascent`). */
const HEADER_ASCENT = 0.28;
/** Fraction of the bottom margin above the folio (Typst `footer-descent`). */
const FOOTER_DESCENT = 0.32;
/** Folio size in pt. */
const FOLIO_PT = 8.5;
/** Smallest share of its size a running head shrinks to before it is clipped. */
const HEAD_MIN_SCALE = 0.85;
/** x-height of the bars standing in for body lines, as a share of the type size. */
const BAR_X_HEIGHT = 0.46;
/** Lines per sample paragraph on a running page. */
const PARAGRAPH_LINES = 9;

export function buildSpreadContext(
  layout: LayoutSpec,
  bounds: ContractBounds['layout'],
  measure: TextMeasure,
  texts: SpreadTexts,
): SpreadContext {
  const tw = Math.max(60, layout.trim_width_mm);
  const th = Math.max(80, layout.trim_height_mm);
  const mi = Math.min(layout.margin_inner_mm, tw * 0.35);
  const mo = Math.min(layout.margin_outer_mm, tw * 0.35);
  const mt = Math.min(layout.margin_top_mm, th * 0.28);
  const mb = Math.min(layout.margin_bottom_mm, th * 0.28);
  const area = (pageX: number, outer: 'left' | 'right'): TextArea => {
    const leftMargin = outer === 'left' ? mo : mi;
    const rightMargin = outer === 'left' ? mi : mo;
    return {
      x: pageX + leftMargin,
      y: mt,
      w: Math.max(20, tw - leftMargin - rightMargin),
      h: Math.max(40, th - mt - mb),
      pageX,
      outer,
    };
  };
  const left = area(0, 'left');
  const right = area(tw, 'right');
  const rtlBinding = layout.page_direction === 'rtl';
  return {
    layout,
    bounds,
    tw,
    th,
    mt,
    mb,
    left,
    right,
    verso: rtlBinding ? right : left,
    recto: rtlBinding ? left : right,
    rtlText: layout.text_direction === 'rtl',
    bodyMm: Math.max(1, layout.font_size_pt) * PT_MM,
    leadingMm: Math.max(1, layout.leading_pt) * PT_MM,
    measure,
    texts,
  };
}

/** Bars for body lines from `fromMm` below the block top down to its foot. */
export function bodyBars(
  ctx: SpreadContext,
  ta: MmBox,
  fromMm: number,
  opts: { firstLine?: number; indentFirst?: boolean; skip?: (baseline: number) => boolean } = {},
): Mark[] {
  const marks: Mark[] = [];
  const xh = ctx.bodyMm * BAR_X_HEIGHT;
  const indentMm = Math.max(0, ctx.layout.indent_em) * ctx.bodyMm;
  let i = opts.firstLine ?? 0;
  for (let b = ta.y + fromMm; b <= ta.y + ta.h + 0.01; b += ctx.leadingMm, i += 1) {
    if (opts.skip?.(b)) {
      i = -1;
      continue;
    }
    const paraStart = i % PARAGRAPH_LINES === 0 && (i > 0 || (opts.indentFirst ?? true));
    const paraEnd = i % PARAGRAPH_LINES === PARAGRAPH_LINES - 1;
    const indent = paraStart ? indentMm : 0;
    const w = (paraEnd ? 0.55 : 1) * (ta.w - indent);
    const x = ctx.rtlText ? ta.x + ta.w - indent - w : ta.x + indent;
    marks.push({ k: 'bar', box: { x, y: b - xh, w, h: xh } });
  }
  return marks;
}

interface HeadResult {
  marks: Mark[];
  parts: PreviewPart[];
  notes: PreviewNoteKey[];
}

/**
 * Running head of a body page: verso prints the author line, recto what `running_head_recto`
 * picks. A head wider than the block shrinks to 85% and is then clipped at the block edge.
 * // mirrors crates/quire-core/src/typeset/markup/mod.rs (build_header_snippet, quire-fit-head)
 */
export function runningHead(ctx: SpreadContext, ta: TextArea, isVerso: boolean): HeadResult {
  const l = ctx.layout;
  if (!l.running_headers) return { marks: [], parts: [], notes: [] };
  const { texts } = ctx;
  const raw = isVerso
    ? texts.versoHead
    : l.running_head_recto === 'book'
      ? texts.bookTitle
      : l.running_head_recto === 'part_and_chapter' && texts.partTitle
        ? `${texts.partTitle} · ${texts.chapterTitle}`
        : texts.chapterTitle;
  const text = applyTextCase(raw, l.running_head_case);
  const type = {
    italic: l.running_head_italic,
    smallCaps: l.running_head_case === 'small_caps',
    trackEm: ctx.rtlText ? 0 : l.running_head_tracking_em,
  };
  const fullSize = l.running_head_size_pt * PT_MM;
  const fullW = ctx.measure(text, fullSize, type);
  const scale = fullW > ta.w ? Math.max(HEAD_MIN_SCALE, ta.w / fullW) : 1;
  const size = fullSize * scale;
  const w = Math.min(ta.w, fullW * scale);
  const clipped = fullW * scale > ta.w + 0.01;
  const baseline = ctx.mt * (1 - HEADER_ASCENT);
  // With the folio at the top outer corner, the head moves to the inner edge beside it.
  const towardOuter = l.page_number_position !== 'top_outer';
  const alignLeft = towardOuter ? ta.outer === 'left' : ta.outer === 'right';
  const x = alignLeft ? ta.x : ta.x + ta.w - w;
  const box = { x, y: baseline - size * 0.75, w, h: size };
  return {
    marks: [
      {
        k: 'group',
        testId: ta === ctx.left ? 'book-preview-running-header-left' : 'book-preview-running-header-right',
        clip: { x: ta.x, y: baseline - size * 1.2, w: ta.w, h: size * 1.6 },
        children: [
          {
            k: 'text',
            x: alignLeft ? ta.x : ta.x + ta.w,
            y: baseline,
            text,
            sizeMm: size,
            type,
            ink: { accent: 'running_head' },
            anchor: alignLeft ? 'start' : 'end',
          },
        ],
      },
    ],
    parts: [{ link: 'runningHeaders', kind: 'ring', box, accent: 'running_head' }],
    notes: clipped ? ['headWide'] : [],
  };
}

/**
 * Folio of a page. A page that opens a chapter carries a top-outer folio at the bottom centre.
 * // mirrors crates/quire-core/src/typeset/markup/mod.rs (build_footer_snippet)
 */
export function folio(
  ctx: SpreadContext,
  ta: TextArea,
  n: number,
  chapterOpening: boolean,
): { marks: Mark[]; parts: PreviewPart[] } {
  const pos =
    chapterOpening && ctx.layout.page_number_position === 'top_outer'
      ? 'bottom_center'
      : ctx.layout.page_number_position;
  const size = FOLIO_PT * PT_MM;
  const y =
    pos === 'top_outer'
      ? ctx.mt * (1 - HEADER_ASCENT)
      : ctx.th - ctx.mb * (1 - FOOTER_DESCENT) + size * 0.75;
  const anchor = pos === 'bottom_center' ? 'middle' : ta.outer === 'left' ? 'start' : 'end';
  const x = pos === 'bottom_center' ? ta.x + ta.w / 2 : ta.outer === 'left' ? ta.x : ta.x + ta.w;
  const text = String(n);
  const w = ctx.measure(text, size);
  const bx = anchor === 'middle' ? x - w / 2 : anchor === 'start' ? x : x - w;
  return {
    marks: [{ k: 'text', x, y, text, sizeMm: size, ink: 'ink', anchor }],
    parts: [{ link: 'pageNumbers', kind: 'ring', box: { x: bx, y: y - size * 0.75, w, h: size } }],
  };
}

/** A full running page: dotted block, body bars, running head, and folio. */
export function runningPage(
  ctx: SpreadContext,
  ta: TextArea,
  isVerso: boolean,
  n: number,
  opts: { link?: BookPreviewLink; skip?: (baseline: number) => boolean } = {},
): HeadResult {
  const head = runningHead(ctx, ta, isVerso);
  const fol = folio(ctx, ta, n, false);
  const parts: PreviewPart[] = [...head.parts, ...fol.parts];
  if (opts.link) parts.push({ link: opts.link, kind: 'page', box: pageBox(ctx, ta) });
  parts.push({ link: 'textFlow', kind: 'ring', box: ta });
  return {
    marks: [
      { k: 'dotted', box: ta },
      ...bodyBars(ctx, ta, ctx.bodyMm * 0.8, { skip: opts.skip }),
      ...head.marks,
      ...fol.marks,
    ],
    parts,
    notes: head.notes,
  };
}

/** The trimmed page a text area sits on. */
export function pageBox(ctx: SpreadContext, ta: TextArea): MmBox {
  return { x: ta.pageX, y: 0, w: ctx.tw, h: ctx.th };
}
