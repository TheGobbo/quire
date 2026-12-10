import type { Mark, MmBox, PreviewNoteKey, PreviewPart, PreviewViewModel } from './previewLinkParts';
import {
  bodyBars,
  folio,
  pageBox,
  runningHead,
  runningPage,
  type SpreadContext,
  type TextArea,
} from './previewPage';
import {
  applyTextCase,
  chapterLabelText,
  labelLineType,
  leadInType,
  PREVIEW_CAP_HEIGHT,
  PREVIEW_CHAPTER_NUMBER,
  PT_MM,
  setOpeningLines,
  wrapWords,
} from './previewType';

export interface HeadingArt {
  /** Width over height of the ornament image; `null` until it loads (drawn square). */
  aspect: number | null;
}

/** Paragraph leading of a multi-line chapter title, in em (Typst `par.leading` default). */
const TITLE_LEADING_EM = 0.65;
/** Lines of the previous chapter shown above a Same page opener. */
const TAIL_LINES = 3;
/** Length of the Ornamental heading rule in mm. */
const HEADING_RULE_MM = 28;
/** Stroke of the Ornamental heading rule in pt. */
const HEADING_RULE_PT = 0.45;

/**
 * Chapter view: the page a chapter opens on, with its facing page.
 *
 * The opener is set with the core's stack: label, title, then art and rule, separated by the
 * heading gap, each line box running from cap height to baseline. Type is real where a Book
 * Options setting styles it (label, title, opening lines, lead-in, running heads); other prose is
 * drawn as bars.
 * // mirrors crates/quire-core/src/typeset/markup/mod.rs (build_heading_rules chapter stack)
 */
export function layoutChapterView(
  ctx: SpreadContext,
  inlineGapMm: number,
  art: HeadingArt,
  blankVersoLabel: string,
): PreviewViewModel {
  const { layout: l, bounds, measure, texts } = ctx;
  const marks: Mark[] = [];
  const parts: PreviewPart[] = [];
  const notes: PreviewNoteKey[] = [];

  const isSame = l.chapter_start === 'same_page';
  const isNext = l.chapter_start === 'next_page';
  const ta: TextArea = isNext ? ctx.verso : ctx.recto;
  const openFolio = ta === ctx.verso ? 12 : 13;
  const facing = ta === ctx.verso ? ctx.recto : ctx.verso;

  // Facing page.
  if (l.chapter_start === 'recto') {
    marks.push({ k: 'uiLabel', x: facing.pageX + ctx.tw / 2, y: ctx.th / 2, text: blankVersoLabel });
    parts.push({ link: 'chapterStart', kind: 'page', box: pageBox(ctx, facing) });
  } else {
    const page = runningPage(ctx, facing, facing === ctx.verso, facing === ctx.verso ? 12 : 13, {
      link: isNext ? 'chapterStart' : undefined,
    });
    marks.push(...page.marks);
    parts.push(...page.parts);
    notes.push(...page.notes);
  }
  marks.push({ k: 'dotted', box: ta });

  // Space above the heading: the sink on a fresh page, or the previous chapter's tail plus the
  // inline gap on a Same page opener.
  let shift: number;
  if (isSame) {
    const tailH = TAIL_LINES * ctx.leadingMm;
    marks.push(
      ...bodyBars(ctx, { ...ta, h: tailH }, ctx.bodyMm * 0.8, { firstLine: 5, indentFirst: false }),
    );
    parts.push({ link: 'chapterStart', kind: 'ring', box: { x: ta.x, y: ta.y, w: ta.w, h: tailH } });
    const head = runningHead(ctx, ta, ta === ctx.verso);
    marks.push(...head.marks);
    parts.push(...head.parts);
    notes.push(...head.notes);
    parts.push({ link: 'inlineGap', kind: 'band', box: { x: ta.x, y: ta.y + tailH, w: ta.w, h: inlineGapMm } });
    shift = tailH + inlineGapMm;
  } else {
    const sink = Math.max(0, l.chapter_top_space_mm);
    parts.push({ link: 'chapterSink', kind: 'band', box: { x: ta.x, y: ta.y, w: ta.w, h: sink } });
    shift = sink;
  }

  // Heading stack, laid out from the block top; the opening group glides it down by `shift`.
  const clamp = (v: number, b: { min: number; max: number }) => Math.min(b.max, Math.max(b.min, v));
  const gap = clamp(l.chapter_ornament_gap_mm, bounds.chapter_ornament_gap_mm);
  const after = clamp(l.chapter_after_space_mm, bounds.chapter_after_space_mm);
  const leftAligned = l.chapter_heading_style === 'left';
  const align: 'start' | 'center' | 'end' = leftAligned ? (ctx.rtlText ? 'end' : 'start') : 'center';
  const xFor = (w: number, a = align) =>
    a === 'start' ? ta.x : a === 'end' ? ta.x + ta.w - w : ta.x + (ta.w - w) / 2;
  const top = ta.y;

  const hasArt = Boolean(l.chapter_heading_ornament_asset);
  const artPos = l.chapter_heading_ornament_position;
  const artH = clamp(l.chapter_heading_ornament_height_mm, bounds.chapter_heading_ornament_height_mm);
  const aspect = art.aspect && art.aspect > 0 ? art.aspect : 1;
  const [artW, artDrawH] = artH * aspect <= ta.w ? [artH * aspect, artH] : [ta.w, ta.w / aspect];
  const behind = hasArt && artPos === 'behind';

  const stack: Mark[] = [];
  const gapBands: MmBox[] = [];
  let y = 0;
  let artBox: MmBox | null = null;

  if (hasArt && artPos === 'above') {
    artBox = { x: xFor(artW), y: top + y, w: artW, h: artDrawH };
    y += artDrawH;
    gapBands.push({ x: ta.x, y: top + y, w: ta.w, h: gap });
    y += gap;
  }

  const titleSizeMm = l.chapter_title_size_pt * PT_MM;
  const zeroTrack = ctx.rtlText;
  const labelType = labelLineType(l, bounds.chapter_title_tracking_em.max);
  const label = chapterLabelText(l.chapter_label_mode, texts.labelWord, PREVIEW_CHAPTER_NUMBER);
  let labelBox: MmBox | null = null;
  if (label) {
    const sizeMm = labelType.sizePt * PT_MM;
    const type = { smallCaps: labelType.textCase === 'small_caps', trackEm: zeroTrack ? 0 : labelType.trackEm };
    const text = applyTextCase(label, labelType.textCase);
    const w = measure(text, sizeMm, type) - (type.trackEm * sizeMm);
    const capH = sizeMm * PREVIEW_CAP_HEIGHT;
    stack.push({ k: 'text', x: xFor(w), y: top + y + capH, text, sizeMm, type, ink: { accent: 'headings' } });
    labelBox = { x: xFor(w), y: top + y, w, h: capH };
    y += capH;
    gapBands.push({ x: ta.x, y: top + y, w: ta.w, h: gap });
    y += gap;
  }

  const titleType = {
    weight: leftAligned ? 600 : 400,
    smallCaps: l.chapter_title_case === 'small_caps',
    trackEm: zeroTrack ? 0 : l.chapter_title_tracking_em,
  };
  const titleText = applyTextCase(texts.chapterTitle, l.chapter_title_case);
  const titleCapH = titleSizeMm * PREVIEW_CAP_HEIGHT;
  let titleBox: MmBox | null = null;
  const titleLines = wrapWords(titleText, ta.w, titleSizeMm, measure, titleType);
  titleLines.forEach((line, i) => {
    if (i > 0) y += titleSizeMm * TITLE_LEADING_EM;
    const w = measure(line, titleSizeMm, titleType) - titleType.trackEm * titleSizeMm;
    if (w > ta.w + 0.5) notes.push('titleWide');
    const x = xFor(w);
    stack.push({ k: 'text', x, y: top + y + titleCapH, text: line, sizeMm: titleSizeMm, type: titleType, ink: { accent: 'headings' } });
    const b = { x, y: top + y, w, h: titleCapH };
    titleBox = titleBox
      ? {
          x: Math.min(titleBox.x, b.x),
          y: titleBox.y,
          w: Math.max(titleBox.x + titleBox.w, b.x + b.w) - Math.min(titleBox.x, b.x),
          h: b.y + b.h - titleBox.y,
        }
      : b;
    y += titleCapH;
  });

  const showRule = l.chapter_heading_style === 'ornamental' && !(hasArt && artPos === 'below');
  if (hasArt && artPos === 'below') {
    gapBands.push({ x: ta.x, y: top + y, w: ta.w, h: gap });
    y += gap;
    artBox = { x: xFor(artW), y: top + y, w: artW, h: artDrawH };
    y += artDrawH;
  }
  let ruleBox: MmBox | null = null;
  if (showRule) {
    gapBands.push({ x: ta.x, y: top + y, w: ta.w, h: gap });
    y += gap;
    const x1 = xFor(HEADING_RULE_MM);
    stack.push({
      k: 'rule',
      x1,
      x2: x1 + HEADING_RULE_MM,
      y: top + y,
      widthMm: HEADING_RULE_PT * PT_MM,
      ink: { accent: 'rules' },
      testId: 'book-preview-heading-rule',
    });
    ruleBox = { x: x1, y: top + y - 0.8, w: HEADING_RULE_MM, h: 1.6 };
  }

  // Art behind the heading sits centred in a box as tall as the taller of the stack and the art.
  let stackH = y;
  if (behind) {
    const boxH = Math.max(stackH, artDrawH);
    const lift = (boxH - stackH) / 2;
    if (lift > 0) {
      for (const m of stack) {
        if (m.k === 'text') m.y += lift;
        if (m.k === 'rule') m.y += lift;
      }
      for (const b of [labelBox, titleBox, ruleBox, ...gapBands]) if (b) b.y += lift;
    }
    artBox = { x: ta.x + (ta.w - artW) / 2, y: top + (boxH - artDrawH) / 2, w: artW, h: artDrawH };
    stackH = boxH;
  }

  const headingMarks: Mark[] = [];
  if (hasArt && artBox) {
    headingMarks.push({
      k: 'group',
      testId: 'book-preview-heading-ornament',
      data: { position: artPos, align: behind ? 'center' : align },
      children: [
        {
          k: 'art',
          role: 'heading',
          box: artBox,
          opacity: behind ? clamp(l.chapter_heading_ornament_opacity, bounds.chapter_heading_ornament_opacity) : 1,
          align: behind ? 'center' : align,
        },
      ],
    });
  }
  headingMarks.push({ k: 'group', testId: 'book-preview-chapter-heading', children: stack });

  // Opening paragraph, set in type beside the drop cap; bars below.
  const firstLineTop = top + stackH + after;
  const bodyCap = ctx.bodyMm * PREVIEW_CAP_HEIGHT;
  const b1 = firstLineTop + bodyCap;
  const drop = l.drop_cap;
  const capLines = drop.mode === 'none' ? 0 : drop.lines;
  const capTop = b1 - bodyCap;
  const capBase = b1 + (Math.max(capLines, 1) - 1) * ctx.leadingMm;
  const capH = capBase - capTop;
  const words = [...texts.sampleWords];
  const opening: Mark[] = [];
  let capIndent = 0;
  let capBox: MmBox | null = null;
  if (drop.mode !== 'none' && words.length > 0) {
    const chars = [...words[0]];
    const letter = chars[0] ?? '';
    words[0] = chars.slice(1).join('');
    if (drop.mode === 'typographic') {
      const sizeMm = capH / PREVIEW_CAP_HEIGHT;
      const capW = measure(letter, sizeMm);
      const x = ctx.rtlText ? ta.x + ta.w - capW : ta.x;
      opening.push({
        k: 'group',
        testId: 'book-preview-drop-cap',
        children: [{ k: 'text', x, y: capBase, text: letter, sizeMm, ink: { accent: 'drop_cap' } }],
      });
      capBox = { x, y: capTop, w: capW, h: capH };
      capIndent = capW + drop.gap_mm;
    } else {
      const x = ctx.rtlText ? ta.x + ta.w - capH : ta.x;
      opening.push({
        k: 'group',
        testId: 'book-preview-drop-cap',
        children: [{ k: 'woodcut', box: { x, y: capTop, w: capH, h: capH }, letter }],
      });
      capBox = { x, y: capTop, w: capH, h: capH };
      capIndent = capH + drop.gap_mm;
    }
  }
  const lead = leadInType(l.opening_lead_in_style);
  const lineCount = Math.max(capLines, 1) + 2;
  const lines = setOpeningLines({
    words,
    lineCount,
    measureMm: ta.w,
    sizeMm: ctx.bodyMm,
    capLines,
    capIndentMm: capIndent,
    leadWords:
      l.opening_lead_in === 'none' ? null : l.opening_lead_in === 'first_line' ? 0 : l.opening_lead_in_words,
    leadCase: lead.textCase,
    leadType: lead.type,
    measure,
  });
  let leadBox: MmBox | null = null;
  // When the sample runs out, its last line is ragged and the bars below open a new paragraph.
  const usedWords = lines.reduce((n, line) => n + line.words.length, 0);
  const paragraphEnds = usedWords >= words.length;
  lines.forEach((line, li) => {
    const base = b1 + li * ctx.leadingMm;
    const x0 = ctx.rtlText ? ta.x : ta.x + line.indent;
    opening.push({
      k: 'line',
      x: x0,
      y: base,
      width: line.width,
      sizeMm: ctx.bodyMm,
      words: line.words,
      leadType: lead.type,
      last: paragraphEnds && li === lines.length - 1,
    });
    const used = line.words.reduce((sum, w) => sum + w.width, 0);
    const gapW = line.words.length > 1 ? (line.width - used) / (line.words.length - 1) : 0;
    let x = x0;
    for (const w of line.words) {
      if (w.lead) {
        const b = { x, y: base - ctx.bodyMm * 0.72, w: w.width, h: ctx.bodyMm * 0.9 };
        leadBox = leadBox
          ? {
              x: Math.min(leadBox.x, b.x),
              y: leadBox.y,
              w: Math.max(leadBox.x + leadBox.w, b.x + b.w) - Math.min(leadBox.x, b.x),
              h: b.y + b.h - leadBox.y,
            }
          : b;
      }
      x += w.width + gapW;
    }
  });
  const barsFrom = b1 + lines.length * ctx.leadingMm - top;
  opening.push(
    ...bodyBars(ctx, ta, barsFrom, paragraphEnds ? {} : { firstLine: lines.length, indentFirst: false }),
  );

  const clip = { x: ta.pageX, y: 0, w: ctx.tw, h: ta.y + ta.h + 1.5 };
  marks.push({
    k: 'group',
    clip,
    glideY: shift,
    testId: 'book-preview-opening-group',
    data: { 'shift-y': Math.round(shift * 100) / 100 },
    children: [...headingMarks, ...opening],
  });

  if (shift + firstLineTop - top + bodyCap > ta.h) notes.push('openerFull');

  // Linked parts inside the gliding group.
  const g = (p: PreviewPart): PreviewPart => ({ ...p, glideY: shift });
  const headingBox = {
    x: ta.x,
    y: top,
    w: ta.w,
    h: Math.max(stackH, 2),
  };
  parts.push(g({ link: 'chapterHeading', kind: 'ring', box: headingBox }));
  if (labelBox) parts.push(g({ link: 'chapterLabel', kind: 'ring', box: labelBox, accent: 'headings' }));
  if (titleBox) parts.push(g({ link: 'chapterTitle', kind: 'ring', box: titleBox, accent: 'headings' }));
  if (ruleBox) parts.push(g({ link: 'accentRules', kind: 'ring', box: ruleBox, accent: 'rules', noHit: true }));
  if (artBox) parts.push(g({ link: 'chapterHeadingOrnament', kind: 'ring', box: artBox }));
  for (const band of gapBands) parts.push(g({ link: 'chapterGap', kind: 'band', box: band, noHit: true }));
  parts.push(g({ link: 'chapterAfter', kind: 'band', box: { x: ta.x, y: top + stackH, w: ta.w, h: after } }));
  if (capBox) {
    parts.push(g({ link: 'dropCap', kind: 'ring', box: capBox, accent: drop.mode === 'typographic' ? 'drop_cap' : undefined }));
  } else {
    const side = 2 * ctx.leadingMm + bodyCap;
    parts.push(g({ link: 'dropCap', kind: 'ghost', box: { x: ctx.rtlText ? ta.x + ta.w - side : ta.x, y: capTop, w: side, h: side } }));
  }
  const firstLineBox = { x: ta.x, y: b1 - ctx.bodyMm * 0.72, w: ta.w, h: ctx.bodyMm * 0.9 };
  parts.push(g(leadBox ? { link: 'leadIn', kind: 'ring', box: leadBox } : { link: 'leadIn', kind: 'ghost', box: firstLineBox }));
  parts.push(g({ link: 'textFlow', kind: 'ring', box: { x: ta.x, y: capTop, w: ta.w, h: lineCount * ctx.leadingMm }, noHit: true }));

  const fol = folio(ctx, ta, openFolio, !isSame);
  marks.push(...fol.marks);
  parts.push(...fol.parts);

  return {
    marks,
    parts,
    capGuides:
      capBox && drop.mode !== 'none'
        ? {
            capTop,
            baseline: capBase,
            x: ta.x,
            w: ta.w,
            gapX: ctx.rtlText ? ta.x + ta.w - capIndent : ta.x + capIndent - drop.gap_mm,
            gapW: drop.gap_mm,
            glideY: shift,
          }
        : null,
    notes: [...new Set(notes)],
  };
}
