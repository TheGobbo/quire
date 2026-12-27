import type { ReactNode } from 'react';
import type {
  AccentTargets,
  ChapterLabelWord,
  ContractBounds,
  LayoutSpec,
  TitlePageLines,
  TocConfig,
  TocPreviewEntry,
} from '@/client/types';
import type { useI18n } from '@/i18n';
import type { OptionsPreviewRenderContext, OptionsPreviewRenderResult } from '@/ui';
import {
  budgetSchematic,
  clamp,
  createDiagramScale,
  DIAGRAM_BAR,
  DIAGRAM_DIM_PX,
  DIAGRAM_LABEL_PX,
  DIAGRAM_PITCH,
  DiagramBar,
  DiagramBars,
  DiagramBook,
  DiagramBox,
  DiagramFleuron,
  DiagramGhost,
  DiagramPaper,
  DiagramPart,
  DiagramRule,
  DiagramSpine,
  DiagramTag,
  DiagramWord,
  DiagramWordOrBars,
  type DiagramScale,
  type DiagramScaleSpec,
  type DiagramStageBox,
  letterWidth,
  mapSchematic,
  packText,
  softClamp,
} from '@/ui/diagram';
import {
  type BookOptionsFormValues,
  type BookPreviewLink,
  type BookPreviewTab,
  cutText,
  hasInlineChapterGap,
  usesDefaultTocTitle,
  viewForBookLink,
} from './bookOptionsModel';
import {
  applyTextCase,
  chapterLabelText,
  labelLineType,
  labelWordFor,
  measurePreviewText,
  packMeasuredText,
  PREVIEW_CHAPTER_NUMBER,
  PT_MM,
  type TextMeasure,
} from './previewType';
import styles from './BookOptions.module.css';

type Translate = ReturnType<typeof useI18n>['t'];
type Locale = ReturnType<typeof useI18n>['locale'];

export type BookPreviewNoteKey = 'openerFull' | 'inlineFull' | 'titleWide' | 'headWide';

/** Canonical height of one schematic book page in drawing units. */
const PAGE_H = 210;
/** The lines of preceding text in the inline sample, in both measurement and drawing. */
const INLINE_CONTEXT_LINES = 2;
/** Space for a millimetre label and its rule in the ornament gap. */
const DIMENSION_BAND_PX = 80;
/** Room for a margin's dimension line and its longest value, such as 18.125 mm. */
const MARGIN_LABEL_PX = 64;
/** Width of the spine's pointer target, centred on the fold. */
const SPINE_PART_PX = 10;

export interface BookScaleSpecs {
  readonly sink: DiagramScaleSpec;
  readonly inlineGap: DiagramScaleSpec;
  readonly after: DiagramScaleSpec;
  readonly gap: DiagramScaleSpec;
  readonly art: DiagramScaleSpec;
  readonly scene: DiagramScaleSpec;
  readonly dropGap: DiagramScaleSpec;
}

/**
 * Schematic scale specs bound directly to core `ContractBounds['layout']` (zero hardcoded maxes).
 * `lo` is in CSS px (floor readable at any zoom), `hi` is in page drawing units, `max` is core's max.
 */
export function buildBookScaleSpecs(bounds: ContractBounds['layout']): BookScaleSpecs {
  return {
    sink: {
      lo: DIAGRAM_LABEL_PX,
      hi: 44,
      max: bounds.chapter_top_space_mm.max,
      curve: 0.6,
    },
    inlineGap: {
      lo: DIAGRAM_LABEL_PX,
      hi: 40,
      max: bounds.chapter_break_space_mm.max,
      curve: 0.6,
    },
    after: {
      lo: DIAGRAM_LABEL_PX,
      hi: 18,
      max: bounds.chapter_after_space_mm.max,
      curve: 0.7,
    },
    gap: {
      lo: DIAGRAM_LABEL_PX,
      hi: 14,
      max: bounds.chapter_ornament_gap_mm.max,
      curve: 0.6,
    },
    art: {
      lo: DIAGRAM_LABEL_PX,
      hi: 30,
      max: bounds.chapter_heading_ornament_height_mm.max,
      curve: 0.6,
    },
    scene: {
      lo: DIAGRAM_LABEL_PX,
      hi: 30,
      max: bounds.scene_break_height_mm.max,
      curve: 0.7,
    },
    dropGap: {
      lo: DIAGRAM_DIM_PX,
      hi: 14,
      max: bounds.drop_cap_gap_mm.max,
      curve: 0.6,
    },
  };
}

function lerp(a: number, b: number, t: number): number {
  return a + (b - a) * clamp(t, 0, 1);
}

function boundProgress(value: number, bound: { min: number; max: number }): number {
  const span = bound.max - bound.min;
  return span > 0 ? clamp((value - bound.min) / span, 0, 1) : 0;
}

/** States the size with the same precision as the number field that sets it. */
function formatMm(value: number, unit: string, locale: Locale): string {
  return `${new Intl.NumberFormat(locale, { maximumFractionDigits: 3 }).format(value)} ${unit}`;
}

export interface BookPreviewTexts {
  readonly bookTitle: string;
  readonly authorLine: string;
  readonly versoHead: string;
  readonly chapterTitle: string;
  readonly inlineTitle: string;
  readonly partTitle: string | null;
  readonly labelWord: ChapterLabelWord;
  readonly tocHeading: string;
  readonly sampleDropLetter: string;
}

/** Resolves sample strings from the active book's metadata/TOC with localized fallbacks. */
export function resolveBookPreviewTexts(
  layout: BookOptionsFormValues,
  tocPreview: readonly TocPreviewEntry[],
  titlePageLines: TitlePageLines | null,
  defaultChapterLabel: ChapterLabelWord,
  defaultTocTitle: string,
  t: Translate,
): BookPreviewTexts {
  const isChapter = (entry: TocPreviewEntry) => !entry.is_divider && !entry.added_page_id;
  const chapter = tocPreview.find(isChapter);
  const following = hasInlineChapterGap(layout)
    ? tocPreview.find((entry) => entry !== chapter && isChapter(entry))
    : undefined;
  const part = tocPreview.find((e) => e.is_divider);
  const bookTitle = titlePageLines?.title?.trim() || t('bookOpt.previewBookTitle');
  const authorLine = titlePageLines?.author?.trim() || '';
  const sampleText = t('bookOpt.previewSampleText').trim();
  const sampleDropLetter = [...sampleText][0] || 'T';
  return {
    bookTitle,
    authorLine,
    versoHead: authorLine || bookTitle,
    chapterTitle: cutText(chapter?.title || t('bookOpt.previewChapterHeading'), 60),
    inlineTitle: cutText(following?.title || t('bookOpt.previewChapter'), 60),
    partTitle: part ? cutText(part.title, 40) : null,
    labelWord: labelWordFor(layout.chapter_label_text, defaultChapterLabel),
    tocHeading: usesDefaultTocTitle(layout.toc.title) ? defaultTocTitle : layout.toc.title,
    sampleDropLetter,
  };
}

/**
 * Running head string for verso or recto, mirroring core's header snippet.
 * // mirrors crates/quire-core/src/typeset/markup/mod.rs (build_header_snippet)
 */
function runningHeadText(layout: LayoutSpec, texts: BookPreviewTexts, side: 'verso' | 'recto'): string {
  if (side === 'verso') return texts.versoHead;
  if (layout.running_head_recto === 'book') return texts.bookTitle;
  if (layout.running_head_recto === 'part_and_chapter' && texts.partTitle) {
    return `${texts.partTitle} · ${texts.chapterTitle}`;
  }
  return texts.chapterTitle;
}

/**
 * Evaluates chapter and running-head fit using true page dimensions, measured in
 * the preview serif against the real trim size, never from schematic pixel sizes.
 * // mirrors crates/quire-core/src/typeset/markup/mod.rs (build_heading_rules, quire-fit-head)
 */
export function computeBookPreviewNotes(
  view: BookPreviewTab,
  layout: LayoutSpec,
  bounds: ContractBounds['layout'],
  effectiveChapterBreakSpaceMm: number,
  texts: BookPreviewTexts,
  singlePage: boolean,
  measure: TextMeasure = measurePreviewText,
): readonly BookPreviewNoteKey[] {
  if (view === 'pages') return [];

  const trueBlockW = Math.max(20, layout.trim_width_mm - layout.margin_inner_mm - layout.margin_outer_mm);
  const trueBlockH = Math.max(30, layout.trim_height_mm - layout.margin_top_mm - layout.margin_bottom_mm);
  const rtlText = layout.text_direction === 'rtl';
  const notes: BookPreviewNoteKey[] = [];

  const isHeadWide = (side: 'verso' | 'recto'): boolean => {
    if (!layout.running_headers) return false;
    const sizeMm = layout.running_head_size_pt * PT_MM;
    const folioSizeMm = layout.page_number_size_pt * PT_MM;
    // Mirrors `quire-fit-head`: fits down to 85% before clipping at the text-block edge.
    const room = trueBlockW - (layout.page_number_position === 'top_outer' ? 4 * folioSizeMm : 0);
    const text = applyTextCase(runningHeadText(layout, texts, side), layout.running_head_case);
    const width = measure(text, sizeMm, {
      italic: layout.running_head_italic,
      smallCaps: layout.running_head_case === 'small_caps',
      trackEm: rtlText ? 0 : layout.running_head_tracking_em,
    });
    return width * 0.85 > room + 0.05;
  };

  if (view === 'body') {
    if (isHeadWide('verso') || isHeadWide('recto')) notes.push('headWide');
    return notes;
  }

  // Chapter view consequences measured in true mm using the preview serif.
  const same = hasInlineChapterGap(layout);
  const titleTrack = rtlText ? 0 : layout.chapter_title_tracking_em;
  const packTitle = (text: string) => packMeasuredText(
    applyTextCase(text, layout.chapter_title_case),
    layout.chapter_title_size_pt * PT_MM,
    trueBlockW,
    {
      smallCaps: layout.chapter_title_case === 'small_caps',
      trackEm: titleTrack,
    },
    measure,
  );
  const fresh = packTitle(texts.chapterTitle);
  const inline = same ? packTitle(texts.inlineTitle) : null;
  if (fresh.wide || inline?.wide) notes.push('titleWide');

  const hasLabel = layout.chapter_label_mode !== 'none';
  const hasArt = Boolean(layout.chapter_heading_ornament_asset);
  const behind = hasArt && layout.chapter_heading_ornament_position === 'behind';
  const hasRule =
    layout.chapter_heading_style === 'ornamental' &&
    !(hasArt && layout.chapter_heading_ornament_position === 'below');
  const labelInfo = labelLineType(layout, bounds.chapter_title_tracking_em.max);
  const leadingMm = layout.leading_pt * PT_MM;
  const headingHeight = (lines: number) =>
    (hasLabel ? labelInfo.sizePt * PT_MM * 1.4 + layout.chapter_ornament_gap_mm : 0) +
    lines * layout.chapter_title_size_pt * PT_MM * 1.25 +
    (hasArt && !behind ? layout.chapter_heading_ornament_height_mm + layout.chapter_ornament_gap_mm : 0) +
    (hasRule ? 3 : 0) +
    layout.chapter_after_space_mm;

  // An opening needs room for its heading and the first line of body text.
  const roomBeforeText = trueBlockH - leadingMm;
  if (layout.chapter_top_space_mm + headingHeight(fresh.lines) > roomBeforeText) {
    notes.push('openerFull');
  }
  if (inline) {
    const preceding = INLINE_CONTEXT_LINES * leadingMm + effectiveChapterBreakSpaceMm;
    if (preceding + headingHeight(inline.lines) > roomBeforeText) notes.push('inlineFull');
  }

  const showsVersoHead = layout.chapter_start === 'next_page' && !singlePage;
  if ((same && isHeadWide('recto')) || (showsVersoHead && isHeadWide('verso'))) {
    notes.push('headWide');
  }

  return notes;
}

/**
 * Resolves the off-view tab to outline with `data-linked-offview=""` while hovering a control whose
 * linked parts are drawn only on another preview view.
 */
export function resolveBookOffView(
  part: BookPreviewLink,
  currentView: BookPreviewTab,
  values: BookOptionsFormValues,
): BookPreviewTab | null {
  if (part === 'accentRunningHead' || part === 'runningHeaders') {
    if (currentView === 'body') return null;
    if (currentView === 'chapter' && values.chapter_start === 'recto') return 'body';
    if (currentView === 'pages') return 'body';
    return null;
  }
  if (part === 'accentRules') {
    if (currentView === 'pages') return 'chapter';
    if (currentView === 'chapter') {
      const hasChapterRule =
        values.chapter_heading_style === 'ornamental' ||
        Boolean(values.chapter_heading_ornament_asset);
      return hasChapterRule ? null : 'body';
    }
    return null;
  }
  if (part === 'pageNumbers') {
    return currentView === 'pages' ? 'body' : null;
  }
  const owner = viewForBookLink(part, currentView);
  return owner && owner !== currentView ? owner : null;
}

interface SpreadGeometry {
  readonly PW: number;
  readonly single: boolean;
  readonly rtlBook: boolean;
  readonly top: number;
  readonly bottom: number;
  readonly inner: number;
  readonly outer: number;
  readonly BW: number;
  readonly spineX: number;
  readonly versoX: number;
  readonly rectoX: number;
  readonly BOTTOM: number;
  readonly BH: number;
  readonly headH: number;
  readonly headY: number;
  readonly folioY: number;
}

function buildSpreadGeometry(
  layout: LayoutSpec,
  scale: DiagramScale,
  PW: number,
  single: boolean,
  view: BookPreviewTab,
): SpreadGeometry {
  // The body view owns the margins, so each step moves them. The other views keep that
  // height for the heading and the text under it.
  const body = view === 'body';
  const fit = body ? softClamp : clamp;
  const s = PAGE_H / Math.max(60, layout.trim_height_mm);
  const line = scale.u(26);
  const edge = scale.u(8);
  const top = fit(
    layout.margin_top_mm * s,
    layout.running_headers || layout.page_number_position === 'top_outer'
      ? line
      : body ? scale.u(DIAGRAM_LABEL_PX) : edge,
    PAGE_H * 0.26,
  );
  const bottom = fit(
    layout.margin_bottom_mm * s,
    layout.page_number_position === 'none'
      ? body ? scale.u(DIAGRAM_LABEL_PX) : edge
      : line,
    PAGE_H * 0.26,
  );
  const inner = fit(layout.margin_inner_mm * s, edge, PW * 0.28);
  const outer = fit(layout.margin_outer_mm * s, edge, PW * 0.28);
  const BW = Math.max(24, PW - inner - outer);
  const rtlBook = layout.page_direction === 'rtl';

  // Left-to-right binding: verso on left [0..PW], recto on right [PW..2*PW].
  // Right-to-left binding: recto on left [0..PW], verso on right [PW..2*PW].
  let spineX: number;
  let rectoX: number;
  let versoX: number;
  if (single) {
    spineX = rtlBook ? PW : 0;
    rectoX = rtlBook ? outer : inner;
    versoX = 0;
  } else {
    spineX = PW;
    if (rtlBook) {
      rectoX = outer;
      versoX = PW + inner;
    } else {
      versoX = outer;
      rectoX = PW + inner;
    }
  }

  const BOTTOM = PAGE_H - bottom;
  const BH = Math.max(30, BOTTOM - top);
  const headH = scale.u(16);
  const headY = top / 2 - headH / 2;
  const folioY = PAGE_H - bottom / 2 - headH / 2;

  return {
    PW,
    single,
    rtlBook,
    top,
    bottom,
    inner,
    outer,
    BW,
    spineX,
    versoX,
    rectoX,
    BOTTOM,
    BH,
    headH,
    headY,
    folioY,
  };
}

function outerEdge(g: SpreadGeometry, side: 'verso' | 'recto'): 'start' | 'end' {
  const atStart = g.rtlBook ? side === 'recto' : side === 'verso';
  return atStart ? 'start' : 'end';
}

/** Compressed bands and small ornaments can use the outside margin, clear of the other page. */
function makeVerticalDimension(
  box: DiagramStageBox,
  scale: DiagramScale,
  g: SpreadGeometry,
  side: 'verso' | 'recto',
) {
  const width = scale.u(DIMENSION_BAND_PX);
  const spread = g.single ? g.PW : 2 * g.PW;
  const margin = (scale.u(box.w) - spread) / 2 + g.outer;
  const anchor = outerEdge(g, side);
  return (h: number, placement: 'start' | 'end' | 'out', artWidth?: number) => {
    const clipped = h < scale.u(DIAGRAM_LABEL_PX) || (artWidth !== undefined && artWidth < width);
    const outside = placement === 'out' || (clipped && margin >= width);
    return {
      dim: 'v',
      dimPlacement: outside ? 'out' : placement,
      dimAnchor: outside ? anchor : undefined,
    } as const;
  };
}

function isInked(layout: LayoutSpec, target: keyof AccentTargets): boolean {
  return Boolean(layout.accent_color) && layout.accent_targets[target];
}

function headPx(layout: LayoutSpec, bounds: ContractBounds['layout']): number {
  const p = boundProgress(layout.running_head_size_pt, bounds.running_head_size_pt);
  return Math.round(lerp(11, 14, p)) + (layout.running_head_case === 'small_caps' ? 1 : 0);
}

function folioPx(layout: LayoutSpec, bounds: ContractBounds['layout']): number {
  const p = boundProgress(layout.page_number_size_pt, bounds.page_number_size_pt);
  return Number(lerp(9.5, 16, p).toFixed(2));
}

/**
 * Sample printed folio numbers for the schematic Chapter and Body Spread previews so changing
 * Start numbering at (`first_page` vs `first_chapter`/`chapter`) or First number visibly updates
 * the figure.
 */
function previewFolioNumbers(
  layout: LayoutSpec,
  bounds: ContractBounds['layout'],
): {
  readonly opener: number;
  readonly nextVerso: number;
  readonly nextOpener: number;
  readonly inlineOpener: number;
  readonly inlineNext: number;
  readonly bodyVerso: number;
  readonly bodyRecto: number;
} {
  const first = Math.max(
    bounds.page_number_first.min,
    Math.round(layout.page_number_first || bounds.page_number_first.default),
  );
  const blindFront = layout.page_number_start.mode === 'first_page' ? 4 : 0;
  return {
    opener: first + blindFront,
    nextVerso: first + blindFront + 7,
    nextOpener: first + blindFront + 8,
    inlineOpener: first + blindFront + 7,
    inlineNext: first + blindFront + 8,
    bodyVerso: first + blindFront + 19,
    bodyRecto: first + blindFront + 20,
  };
}

function renderRunningHead(
  key: string,
  layout: LayoutSpec,
  bounds: ContractBounds['layout'],
  texts: BookPreviewTexts,
  scale: DiagramScale,
  g: SpreadGeometry,
  side: 'verso' | 'recto',
  x: number,
  testId: string,
): ReactNode {
  if (!layout.running_headers) return null;
  const topOuter = layout.page_number_position === 'top_outer';
  const folioReserve = topOuter ? scale.u(26) : 0;
  const px = headPx(layout, bounds);
  const text = applyTextCase(runningHeadText(layout, texts, side), layout.running_head_case);
  const inked = isInked(layout, 'running_head');
  const trackEm = layout.text_direction === 'rtl' ? 0 : layout.running_head_tracking_em;
  return (
    <DiagramWord
      key={key}
      text={text}
      l={x + folioReserve}
      t={g.headY}
      w={Math.max(12, g.BW - folioReserve * 2)}
      h={g.headH}
      align="center"
      caps={layout.running_head_case}
      italic={layout.running_head_italic}
      inked={inked}
      quiet
      clip
      fsPx={px}
      lhPx={Math.round(px * 1.3)}
      trackEm={trackEm}
      testId={testId}
      dataAttrs={{ 'data-ink': inked ? (layout.accent_color ?? 'black') : 'black' }}
    />
  );
}

/**
 * Renders a page number folio. On a chapter opening page, `top_outer` drops to `bottom_center`.
 * Returns `null` when page numbers are disabled (`none`).
 * // mirrors crates/quire-core/src/typeset/markup/mod.rs (build_footer_snippet)
 */
function renderFolio(
  key: string,
  layout: LayoutSpec,
  bounds: ContractBounds['layout'],
  g: SpreadGeometry,
  side: 'verso' | 'recto',
  x: number,
  num: number,
  opener: boolean,
  testId?: string,
): ReactNode {
  if (layout.page_number_position === 'none') return null;
  const pos =
    opener && layout.page_number_position === 'top_outer'
      ? 'bottom_center'
      : layout.page_number_position;
  const top = pos === 'top_outer';
  const outer = pos !== 'bottom_center';
  const align = outer ? outerEdge(g, side) : 'center';
  const px = folioPx(layout, bounds);
  return (
    <DiagramWord
      key={key}
      text={String(num)}
      l={x}
      t={top ? g.headY : g.folioY}
      w={g.BW}
      h={g.headH}
      align={align}
      fsPx={px}
      lhPx={Number((px * 1.3).toFixed(2))}
      quiet
      testId={testId}
      dataAttrs={{ 'data-size-pt': String(layout.page_number_size_pt) }}
    />
  );
}

function renderFolioPart(
  key: string,
  layout: LayoutSpec,
  scale: DiagramScale,
  g: SpreadGeometry,
  side: 'verso' | 'recto',
  x: number,
  opener: boolean,
  linked: boolean,
  onClick: (() => void) | undefined,
): ReactNode {
  if (layout.page_number_position === 'none') return null;
  const pos =
    opener && layout.page_number_position === 'top_outer'
      ? 'bottom_center'
      : layout.page_number_position;
  const top = pos === 'top_outer';
  const w = scale.u(26);
  const l =
    pos === 'bottom_center'
      ? x + g.BW / 2 - w / 2
      : outerEdge(g, side) === 'start'
        ? x - scale.u(4)
        : x + g.BW - w + scale.u(4);
  return (
    <DiagramPart
      key={key}
      part="pageNumbers"
      l={l}
      t={(top ? g.headY : g.folioY) - scale.u(2)}
      w={w}
      h={g.headH + scale.u(4)}
      linked={linked}
      onClick={onClick}
    />
  );
}

function renderHeadingArt(
  key: string,
  l: number,
  t: number,
  w: number,
  h: number,
  layout: LayoutSpec,
  headingArtUrl: string | null,
  align: 'center' | 'start' | 'end',
  behind: boolean,
): ReactNode {
  const inked = isInked(layout, 'rules');
  const pos = layout.chapter_heading_ornament_position;
  const opacity = behind ? layout.chapter_heading_ornament_opacity : undefined;
  return (
    <DiagramBox
      key={key}
      l={l}
      t={t}
      w={w}
      h={h}
      variant="art"
      inked={inked}
      opacity={opacity}
      testId="book-preview-heading-ornament"
      dataAttrs={{
        'data-position': pos,
        'data-align': align,
        'data-opacity': behind ? String(layout.chapter_heading_ornament_opacity) : undefined,
        'data-ink': inked ? (layout.accent_color ?? 'black') : 'black',
      }}
    >
      <DiagramFleuron
        imgSrc={headingArtUrl}
        imgTestId="book-preview-heading-ornament-img"
        align={align}
      />
    </DiagramBox>
  );
}

interface RenderChapterArgs {
  ctx: OptionsPreviewRenderContext<BookOptionsFormValues, BookPreviewLink, BookPreviewTab>;
  bounds: ContractBounds['layout'];
  specs: BookScaleSpecs;
  effectiveChapterBreakSpaceMm: number;
  texts: BookPreviewTexts;
  scale: DiagramScale;
  g: SpreadGeometry;
  headingArtUrl: string | null;
  headingAspect: number | null;
  notes: readonly BookPreviewNoteKey[];
  t: Translate;
  locale: Locale;
}

/** The continued chapter shows how its gap separates the heading from the preceding text. */
function renderInlineChapter(
  { ctx, bounds, specs, effectiveChapterBreakSpaceMm, texts, scale, g, notes, t, locale }: RenderChapterArgs,
  align: 'start' | 'end' | 'center',
  titlePx: number,
): ReactNode {
  const layout = ctx.values;
  const rtl = layout.text_direction === 'rtl';
  const { rectoX: x, BW } = g;
  const gapY = g.top + INLINE_CONTEXT_LINES * DIAGRAM_PITCH;
  const gap = scale.scaled(specs.inlineGap, effectiveChapterBreakSpaceMm);
  const titleY = gapY + gap;
  const titleH = scale.u(Math.round(titlePx * 1.25) + 4);
  const bodyY = titleY + titleH + scale.scaled(specs.after, layout.chapter_after_space_mm);
  return (
    <>
      {renderRunningHead(
        'recto-head', layout, bounds, texts, scale, g, 'recto', x,
        g.rtlBook ? 'book-preview-running-header-left' : 'book-preview-running-header-right',
      )}
      <DiagramBars
        l={x}
        t={g.top}
        w={BW}
        lines={INLINE_CONTEXT_LINES}
        paras={[INLINE_CONTEXT_LINES]}
        noIndentFirst
        rtl={rtl}
      />
      <DiagramPart
        part="inlineGap chapterStart"
        l={x}
        t={gapY}
        w={BW}
        h={gap}
        linked={ctx.isLinked(['inlineGap', 'chapterStart'])}
        dim="v"
        dimPlacement="start"
        dimValue={formatMm(effectiveChapterBreakSpaceMm, t('unit.mm'), locale)}
        onClick={ctx.partClick('inlineGap')}
      />
      <DiagramWordOrBars
        scale={scale}
        text={texts.inlineTitle}
        l={x}
        t={titleY}
        w={BW}
        h={titleH}
        maxPx={titlePx}
        align={align}
        caps={layout.chapter_title_case}
        trackEm={rtl ? 0 : layout.chapter_title_tracking_em}
        inked={isInked(layout, 'headings')}
        testId="book-preview-inline-title"
      />
      {!notes.includes('inlineFull') && (
        <DiagramBars
          l={x}
          t={bodyY}
          w={BW}
          lines={Math.max(0, Math.floor((g.BOTTOM - bodyY) / DIAGRAM_PITCH))}
          paras={[6, 7, 6]}
          noIndentFirst
          rtl={rtl}
        />
      )}
      {renderFolio('recto-folio', layout, bounds, g, 'recto', x, previewFolioNumbers(layout, bounds).inlineNext, false, 'book-preview-folio-recto')}
    </>
  );
}

/** The smallest readable heading, for stages too short for the usual one. */
const SMALL_TITLE_PX = 12;
const SMALL_LABEL_PX = 11;
const SMALL_LABEL_LH_PX = 12;

/**
 * Chapter opener diagram (`Chapter` view): mirrors core's chapter stack (sink/inline gap, label,
 * title, ornament above/below/behind, ornamental rule, space below, drop cap, lead-in, folios).
 * // mirrors crates/quire-core/src/typeset/markup/mod.rs (build_heading_rules chapter stack)
 */
function renderChapterDiagram(args: RenderChapterArgs): ReactNode {
  const { ctx, bounds, specs, texts, scale, g, headingArtUrl, headingAspect, notes, t, locale } = args;
  const layout = ctx.values;
  const rtlText = layout.text_direction === 'rtl';
  const same = hasInlineChapterGap(layout);
  const leftHeading = layout.chapter_heading_style === 'left';
  const headingAlign: 'center' | 'start' | 'end' = leftHeading ? (rtlText ? 'end' : 'start') : 'center';
  const hasArt = Boolean(layout.chapter_heading_ornament_asset);
  const artPos = layout.chapter_heading_ornament_position;
  const behind = hasArt && artPos === 'behind';
  const hasLabel = layout.chapter_label_mode !== 'none';
  const hasRule = layout.chapter_heading_style === 'ornamental' && !(hasArt && artPos === 'below');
  const unitMm = t('unit.mm');

  const inkLinks = (target: keyof AccentTargets, base: readonly BookPreviewLink[]): readonly BookPreviewLink[] =>
    layout.accent_targets[target] ? [...base, 'accentInk'] : base;

  const { BW } = g;
  // Same page shows both openings in reading order, even on the compact sheet.
  const openerX = same ? g.versoX : g.rectoX;
  const openerSide = same ? 'verso' : 'recto';
  const dimension = makeVerticalDimension(ctx.box, scale, g, openerSide);
  const gapWidth = scale.u(DIMENSION_BAND_PX);
  const P = DIAGRAM_PITCH;

  // Title typography: readable floor -> ceiling, preserving true-page wrapping behavior.
  const tfloor = ctx.phone ? 12 : 13;
  const tceil = ctx.phone ? 18 : 24;
  let tpx = Math.round(lerp(tfloor, tceil, boundProgress(layout.chapter_title_size_pt, bounds.chapter_title_size_pt)));
  const titleDisplay = applyTextCase(texts.chapterTitle, layout.chapter_title_case);
  const titleTrackTrue = rtlText ? 0 : layout.chapter_title_tracking_em;
  const trueBlockW = Math.max(20, layout.trim_width_mm - layout.margin_inner_mm - layout.margin_outer_mm);
  const trueTitle = packMeasuredText(titleDisplay, layout.chapter_title_size_pt * PT_MM, trueBlockW, {
    smallCaps: layout.chapter_title_case === 'small_caps',
    trackEm: titleTrackTrue,
  });
  let ttrack = titleTrackTrue;
  const packTitle = () =>
    packText(
      titleDisplay,
      letterWidth(tpx, { caps: layout.chapter_title_case, track: ttrack }),
      BW * scale.pz,
    );
  let tm = packTitle();
  const isBroken = () => tm.wide && !trueTitle.wide;
  while ((tm.lines > 3 || isBroken()) && tpx > tfloor) {
    tpx -= 1;
    tm = packTitle();
  }
  while (isBroken() && ttrack > 0) {
    ttrack = Math.max(0, Math.round((ttrack - 0.05) * 100) / 100);
    tm = packTitle();
  }
  const sinkRaw = scale.scaled(specs.sink, layout.chapter_top_space_mm);
  const artRaw = hasArt ? scale.scaled(specs.art, layout.chapter_heading_ornament_height_mm) : 0;
  const gap1Raw = hasLabel ? scale.scaled(specs.gap, layout.chapter_ornament_gap_mm) : 0;
  const gap2Raw = hasArt && !behind ? scale.scaled(specs.gap, layout.chapter_ornament_gap_mm) : 0;
  const afterRaw = scale.scaled(specs.after, layout.chapter_after_space_mm);

  const openerFull = notes.includes('openerFull');
  const capLines = layout.drop_cap.mode === 'none' ? 0 : layout.drop_cap.lines;
  const minLines = Math.max(ctx.phone ? 3 : 5, capLines + 1);

  // The heading at the current title size. `small` also draws the label and the rule closer.
  const fitHeading = (small: boolean, titleLines = Infinity) => {
    const tlh = Math.round(tpx * (small ? 1.15 : 1.25));
    const maxTitleLines = clamp(Math.floor((g.BH * scale.pz * 0.34) / tlh), 2, 5);
    const drawnTitleLines = Math.min(tm.lines, maxTitleLines, titleLines);
    const titleH = scale.u(tlh * drawnTitleLines) + (small ? 0 : scale.u(4));
    const labelH = hasLabel ? scale.u(small ? SMALL_LABEL_LH_PX : 18) : 0;
    const ruleH = hasRule ? scale.u(small ? 5 : 10) : 0;
    const fixed = labelH + titleH + ruleH;
    const [sinkD, artD, gap1D, gap2D, afterD] = budgetSchematic(
      [
        { d: sinkRaw, lo: scale.u(specs.sink.lo) },
        { d: artRaw, lo: scale.u(specs.art.lo) },
        { d: gap1Raw, lo: scale.u(specs.gap.lo) },
        { d: gap2Raw, lo: scale.u(specs.gap.lo) },
        { d: afterRaw, lo: scale.u(specs.after.lo) },
      ],
      g.BH - fixed - minLines * P,
    ).sizes;
    const gaps = [sinkD, artD, gap1D, gap2D, afterD].filter((d) => d > 0);
    const totalGaps = gaps.reduce((sum, d) => sum + d, 0);
    const filled = totalGaps > 0 ? clamp((g.BH - fixed) / totalGaps, 0, 1) : 1;
    // Where the text starts with the gaps at `by` of their size. Art behind the heading takes only
    // the height that shows past it.
    const textTop = (by: number) => {
      const heading = fixed + (gap1D + gap2D) * by;
      if (!behind) return (sinkD + artD + afterD) * by + heading;
      const artTop = Math.max(0, sinkD * by + (heading - artD * by) / 2);
      return Math.max(sinkD * by + heading, artTop + artD * by) + afterD * by;
    };
    // Give up a little of each gap where that makes room for one line of text, but never more than
    // half, and never so much that a part becomes too thin to see or press.
    const lineFits = (by: number) => textTop(by) <= g.BH - P * 1.001;
    const thinnest = Math.max(filled / 2, scale.u(titleLines === 1 ? 3 : 4) / Math.min(...gaps));
    let k = filled;
    if (!openerFull && !lineFits(filled) && thinnest < filled && lineFits(thinnest)) {
      while (!lineFits(k)) k = Math.max(thinnest, k - 0.01);
    }
    return {
      small, tlh, drawnTitleLines, titleH, labelH, ruleH, showsText: lineFits(k),
      sinkD: sinkD * k, artD: artD * k, gap1D: gap1D * k, gap2D: gap2D * k, afterD: afterD * k,
    };
  };

  // On a short phone stage the heading alone can fill the page. Draw it smaller there, down to one
  // title line, so the opening text still shows.
  let heading = fitHeading(false);
  if (!openerFull && !heading.showsText) {
    const drawn = { tpx, tm };
    let smaller = fitHeading(true);
    while (!smaller.showsText && tpx > SMALL_TITLE_PX) {
      tpx -= 1;
      tm = packTitle();
      smaller = fitHeading(true);
    }
    if (!smaller.showsText) smaller = fitHeading(true, 1);
    if (smaller.showsText) heading = smaller;
    else ({ tpx, tm } = drawn);
  }
  const { tlh, drawnTitleLines, titleH, labelH, ruleH, sinkD, artD, gap1D, gap2D, afterD } = heading;

  let turn = 0;
  const nextDimSide = (): 'start' | 'end' => (leftHeading || turn++ % 2 === 1 ? 'end' : 'start');

  const elements: ReactNode[] = [];
  const parts: ReactNode[] = [];

  if (!same && !g.single) {
    if (layout.chapter_start === 'recto') {
      elements.push(
        <DiagramTag
          key="blank-verso"
          text={t('bookOpt.previewBlankVerso')}
          l={g.versoX}
          t={PAGE_H / 2 - scale.u(8)}
          w={BW}
          h={scale.u(16)}
        />,
      );
    } else {
      elements.push(
        renderRunningHead(
          'verso-head', layout, bounds, texts, scale, g, 'verso', g.versoX,
          g.rtlBook ? 'book-preview-running-header-right' : 'book-preview-running-header-left',
        ),
        <DiagramBars
          key="verso-bars"
          l={g.versoX}
          t={g.top}
          w={BW}
          lines={Math.min(8, Math.floor(g.BH / P))}
          paras={[5, 3]}
          rtl={rtlText}
        />,
        renderFolio('verso-folio', layout, bounds, g, 'verso', g.versoX, previewFolioNumbers(layout, bounds).nextVerso, false, 'book-preview-folio-verso'),
      );
    }
  }

  if (!same) {
    const rectoPageX = g.single || g.rtlBook ? 0 : g.PW;
    parts.push(
      <DiagramPart
        key="part-chapter-start"
        part="chapterStart"
        l={rectoPageX + scale.u(5)}
        t={scale.u(5)}
        w={g.PW - scale.u(10)}
        h={PAGE_H - scale.u(10)}
        linked={ctx.isLinked('chapterStart')}
        onClick={ctx.partClick('chapterStart')}
      />,
    );
  }

  if (sinkD > 0) {
    parts.push(
      <DiagramPart
        key="part-sink"
        part="chapterSink"
        l={openerX}
        t={g.top}
        w={BW}
        h={sinkD}
        linked={ctx.isLinked('chapterSink')}
        {...dimension(sinkD, nextDimSide())}
        dimValue={formatMm(layout.chapter_top_space_mm, unitMm, locale)}
        onClick={ctx.partClick('chapterSink')}
      />,
    );
  }
  let y = g.top + sinkD;

  // Heading stack: optional art above, label line, chapter title, optional ornamental rule / art below, or art behind.
  const artAspect = headingAspect ?? 3;
  const aw = Math.min(BW, artD * artAspect);
  const artAlign: 'center' | 'start' | 'end' = behind ? 'center' : headingAlign;
  const ax =
    artAlign === 'start' ? openerX : artAlign === 'end' ? openerX + BW - aw : openerX + (BW - aw) / 2;
  const headingTop = y;
  const artLinked = ctx.isLinked(inkLinks('rules', ['chapterHeadingOrnament', 'accentRules']));

  const pushArtPart = (ay: number, isBehind: boolean) => {
    parts.push(
      <DiagramPart
        key="part-heading-art"
        part="chapterHeadingOrnament accentRules"
        l={ax}
        t={ay}
        w={aw}
        h={artD}
        linked={artLinked}
        {...dimension(artD, isBehind ? 'out' : nextDimSide(), aw)}
        dimValue={formatMm(layout.chapter_heading_ornament_height_mm, unitMm, locale)}
        onClick={ctx.partClick('chapterHeadingOrnament')}
      />,
    );
  };

  if (hasArt && artPos === 'above') {
    elements.push(renderHeadingArt('art-above', ax, y, aw, artD, layout, headingArtUrl, artAlign, false));
    pushArtPart(y, false);
    y += artD;
    if (gap2D > 0) {
      parts.push(
        <DiagramPart
          key="part-gap-above"
          part="chapterGap"
          l={openerX + (BW - gapWidth) / 2}
          t={y}
          w={gapWidth}
          h={gap2D}
          linked={ctx.isLinked('chapterGap')}
          {...dimension(gap2D, nextDimSide())}
          dimValue={formatMm(layout.chapter_ornament_gap_mm, unitMm, locale)}
          onClick={ctx.partClick('chapterGap')}
        />,
      );
    }
    y += gap2D;
  }

  const textStackTop = y;
  const boxW = Math.min(BW, scale.u(ctx.phone ? 84 : 110));
  const boxX =
    headingAlign === 'start'
      ? openerX - scale.u(3)
      : headingAlign === 'end'
        ? openerX + BW - boxW + scale.u(3)
        : openerX + BW / 2 - boxW / 2;
  const headingsInked = isInked(layout, 'headings');
  const headingElements: ReactNode[] = [];

  if (hasLabel) {
    const labelInfo = labelLineType(layout, bounds.chapter_title_tracking_em.max);
    const rawLabel =
      chapterLabelText(layout.chapter_label_mode, texts.labelWord, PREVIEW_CHAPTER_NUMBER) ?? '';
    const displayLabel = applyTextCase(rawLabel, labelInfo.textCase);
    headingElements.push(
      <DiagramWord
        key="chapter-label"
        text={displayLabel}
        l={openerX}
        t={y}
        w={BW}
        h={labelH}
        align={headingAlign}
        caps={labelInfo.textCase}
        // The usual label is drawn without its tracking, and a small one has no room for it.
        trackEm={rtlText || heading.small ? 0 : labelInfo.trackEm}
        fsPx={heading.small ? SMALL_LABEL_PX : undefined}
        lhPx={heading.small ? SMALL_LABEL_LH_PX : undefined}
        inked={headingsInked}
        quiet
        clip
        testId="book-preview-chapter-label"
        dataAttrs={{ 'data-ink': headingsInked ? (layout.accent_color ?? 'black') : 'black' }}
      />,
    );
    parts.push(
      <DiagramPart
        key="part-label"
        part="chapterLabel"
        l={boxX}
        t={y}
        w={boxW}
        h={labelH}
        linked={ctx.isLinked(inkLinks('headings', ['chapterLabel', 'accentHeadings']))}
        onClick={ctx.partClick('chapterLabel')}
      />,
    );
    y += labelH;
    if (gap1D > 0) {
      parts.push(
        <DiagramPart
          key="part-gap-label"
          part="chapterGap"
          l={openerX + (BW - gapWidth) / 2}
          t={y}
          w={gapWidth}
          h={gap1D}
          linked={ctx.isLinked('chapterGap')}
          {...dimension(gap1D, nextDimSide())}
          dimValue={formatMm(layout.chapter_ornament_gap_mm, unitMm, locale)}
          onClick={ctx.partClick('chapterGap')}
        />,
      );
    }
    y += gap1D;
  }

  const tw = drawnTitleLines > 1 ? BW : Math.min(BW, Math.max(boxW, scale.u(tm.need) + scale.u(20)));
  const tx =
    headingAlign === 'start'
      ? openerX - scale.u(3)
      : headingAlign === 'end'
        ? openerX + BW - tw + scale.u(3)
        : openerX + BW / 2 - tw / 2;

  // A wrapping title on one line would break after its first words, so cut it at the edge instead.
  const cutTitle = drawnTitleLines < Math.min(tm.lines, 2);
  headingElements.push(
    <DiagramWord
      key="chapter-title"
      text={titleDisplay}
      l={openerX}
      t={y}
      w={BW}
      h={titleH}
      size="title"
      align={headingAlign}
      caps={layout.chapter_title_case}
      inked={headingsInked}
      wrap={!cutTitle}
      clip={cutTitle}
      fsPx={tpx}
      lhPx={tlh}
      trackEm={ttrack}
      lines={drawnTitleLines}
      testId="book-preview-chapter-title"
      dataAttrs={{
        'data-ink': headingsInked ? (layout.accent_color ?? 'black') : 'black',
        'data-size-px': String(tpx),
        'data-case': layout.chapter_title_case,
      }}
    />,
  );
  parts.push(
    <DiagramPart
      key="part-title"
      part="chapterTitle accentHeadings"
      l={tx}
      t={y}
      w={Math.min(tw, BW + scale.u(6))}
      h={titleH}
      linked={ctx.isLinked(inkLinks('headings', ['chapterTitle', 'accentHeadings']))}
      onClick={ctx.partClick('chapterTitle')}
    />,
  );
  y += titleH;
  const textStackBottom = y;

  // Non-overlapping text heading box for geometric assertions (ornament above/below vs heading text).
  elements.push(
    <DiagramBox
      key="chapter-heading-box"
      l={openerX}
      t={textStackTop}
      w={BW}
      h={Math.max(1, textStackBottom - textStackTop)}
      testId="book-preview-chapter-heading"
    />,
    ...headingElements,
  );

  if (hasRule) {
    elements.push(
      <DiagramRule
        key="heading-rule"
        l={openerX + BW / 2 - 16}
        t={y + ruleH / 2}
        w={32}
        tone={isInked(layout, 'rules') ? 'inked' : 'default'}
        testId="book-preview-heading-rule"
      />,
    );
    y += ruleH;
  }

  if (hasArt && artPos === 'below') {
    if (gap2D > 0) {
      parts.push(
        <DiagramPart
          key="part-gap-below"
          part="chapterGap"
          l={openerX + (BW - gapWidth) / 2}
          t={y}
          w={gapWidth}
          h={gap2D}
          linked={ctx.isLinked('chapterGap')}
          {...dimension(gap2D, nextDimSide())}
          dimValue={formatMm(layout.chapter_ornament_gap_mm, unitMm, locale)}
          onClick={ctx.partClick('chapterGap')}
        />,
      );
    }
    y += gap2D;
    elements.push(renderHeadingArt('art-below', ax, y, aw, artD, layout, headingArtUrl, artAlign, false));
    pushArtPart(y, false);
    y += artD;
  }

  if (behind) {
    const by = Math.max(g.top, (textStackTop + y) / 2 - artD / 2);
    elements.unshift(renderHeadingArt('art-behind', ax, by, aw, artD, layout, headingArtUrl, artAlign, true));
    pushArtPart(by, true);
    y = Math.max(y, by + artD);
  }

  parts.unshift(
    <DiagramPart
      key="part-heading"
      part="chapterHeading"
      l={openerX - scale.u(3)}
      t={headingTop - scale.u(2)}
      w={BW + scale.u(6)}
      h={Math.max(1, y - headingTop + scale.u(4))}
      linked={ctx.isLinked('chapterHeading')}
      onClick={ctx.partClick('chapterHeading')}
    />,
  );

  if (afterD > 0) {
    parts.push(
      <DiagramPart
        key="part-after"
        part="chapterAfter"
        l={openerX}
        t={y}
        w={BW}
        h={afterD}
        linked={ctx.isLinked('chapterAfter')}
        {...dimension(afterD, 'end')}
        dimValue={formatMm(layout.chapter_after_space_mm, unitMm, locale)}
        onClick={ctx.partClick('chapterAfter')}
      />,
    );
  }
  y += afterD;

  // Opening paragraph: drop cap, lead-in, and schematic text bars (absent when true opener overflows).
  const openLines = openerFull ? 0 : Math.max(0, Math.floor((g.BOTTOM - y) / P));
  if (openLines > 0) {
    const openingChildren: ReactNode[] = [];
    let capW = 0;
    let gapW = 0;
    let skip: { lines: number; width: number } | undefined;

    if (layout.drop_cap.mode !== 'none' && openLines >= 2) {
      const shownCap = Math.min(layout.drop_cap.lines, openLines);
      const capH = shownCap * P - (P - DIAGRAM_BAR);
      capW = Math.min(BW * 0.36, capH * 0.94);
      gapW = scale.scaled(specs.dropGap, layout.drop_cap.gap_mm);
      const cy = y + (P - DIAGRAM_BAR) / 2;
      const capX = rtlText ? openerX + BW - capW : openerX;
      skip = { lines: shownCap, width: capW + gapW };
      const dropInked = isInked(layout, 'drop_cap');

      if (layout.drop_cap.mode === 'woodcut_images') {
        openingChildren.push(
          <DiagramBox key="cap-woodcut" l={capX} t={cy} w={capW} h={capH} variant="image" />,
        );
      }
      openingChildren.push(
        <DiagramWord
          key="cap-letter"
          text={texts.sampleDropLetter}
          l={capX}
          t={cy}
          w={capW}
          h={capH}
          size="cap"
          inked={dropInked}
          testId="book-preview-drop-cap"
          dataAttrs={{
            'data-mode': layout.drop_cap.mode,
            'data-lines': String(shownCap),
            'data-ink': dropInked ? (layout.accent_color ?? 'black') : 'black',
          }}
        />,
      );
      const dropLinked = ctx.isLinked(inkLinks('drop_cap', ['dropCap', 'accentDropCap']));
      parts.push(
        <DiagramPart
          key="part-drop-cap"
          part="dropCap accentDropCap"
          l={capX - scale.u(2)}
          t={cy - scale.u(2)}
          w={capW + scale.u(2)}
          h={capH + scale.u(4)}
          linked={dropLinked}
          onClick={ctx.partClick('dropCap')}
        />,
      );
      if (gapW > 0) {
        const gapX = rtlText ? capX - gapW : capX + capW;
        parts.push(
          <DiagramPart
            key="part-drop-gap"
            part="dropCap"
            l={gapX}
            t={cy}
            w={gapW}
            h={capH}
            linked={dropLinked}
            dim="h"
            dimPlacement="in"
            dimAnchor={rtlText ? 'end' : 'start'}
            dimValue={formatMm(layout.drop_cap.gap_mm, unitMm, locale)}
            onClick={ctx.partClick('dropCap')}
          />,
        );
      }
    }

    let firstLineStyle:
      | { readonly width: number; readonly tone: 'ink' | 'strong'; readonly bar: number }
      | undefined;
    if (layout.opening_lead_in !== 'none') {
      const room = Math.max(8, BW - capW - gapW);
      const lw =
        layout.opening_lead_in === 'first_line'
          ? room
          : mapSchematic(layout.opening_lead_in_words, {
              lo: Math.min(room * 0.2, 14),
              hi: Math.max(14, room - 8),
              max: bounds.opening_lead_in_words.max,
              curve: 1,
            });
      firstLineStyle = {
        width: lw,
        tone: layout.opening_lead_in_style === 'bold_uppercase' ? 'strong' : 'ink',
        bar:
          layout.opening_lead_in_style === 'small_caps'
            ? 2.6
            : layout.opening_lead_in_style === 'bold_uppercase'
              ? 4
              : DIAGRAM_BAR,
      };
      const lx = rtlText ? openerX + BW - capW - gapW - lw : openerX + capW + gapW;
      parts.push(
        <DiagramPart
          key="part-lead-in"
          part="leadIn"
          l={lx - scale.u(2)}
          t={y}
          w={lw + scale.u(4)}
          h={P}
          linked={ctx.isLinked('leadIn')}
          onClick={ctx.partClick('leadIn')}
          testId="book-preview-lead-in"
          dataAttrs={{
            'data-lead-mode': layout.opening_lead_in,
            'data-lead-style': layout.opening_lead_in_style,
            'data-lead-words': String(layout.opening_lead_in_words),
          }}
        />,
      );
    }

    openingChildren.push(
      <DiagramBars
        key="opening-bars"
        l={openerX}
        t={y}
        w={BW}
        lines={openLines}
        paras={[Math.min(openLines, 6), 5, 6]}
        noIndentFirst
        rtl={rtlText}
        skip={skip}
        first={firstLineStyle}
      />,
    );

    elements.push(
      <div
        key="opening-group"
        style={{ display: 'contents' }}
        data-testid="book-preview-opening-group"
        data-shift-y={String(Math.round(y * 100) / 100)}
      >
        {openingChildren}
      </div>,
    );
  }

  const chapterFolios = previewFolioNumbers(layout, bounds);
  const openerFolioNum = same
    ? chapterFolios.inlineOpener
    : layout.chapter_start === 'next_page'
      ? chapterFolios.nextOpener
      : chapterFolios.opener;
  elements.push(
    renderFolio(
      'opener-folio',
      layout,
      bounds,
      g,
      openerSide,
      openerX,
      openerFolioNum,
      true,
      'book-preview-folio-opener',
    ),
  );
  parts.push(
    renderFolioPart(
      'part-opener-folio',
      layout,
      scale,
      g,
      openerSide,
      openerX,
      true,
      ctx.isLinked('pageNumbers'),
      ctx.partClick('pageNumbers'),
    ),
  );

  return (
    <>
      {same && renderInlineChapter(args, headingAlign, tpx)}
      {elements}
      {parts}
    </>
  );
}

/**
 * The parts of the spread Page & Paper's fields own: the four page margins as bands around the text
 * block of both facing pages, each text block for the text direction, and the spine for the
 * binding direction. Only the recto carries a margin's true value: side by side at the spine, two
 * labels would collide.
 */
function renderPagePaperParts(
  ctx: RenderBodyArgs['ctx'],
  scale: DiagramScale,
  g: SpreadGeometry,
  unitMm: string,
  locale: Locale,
): ReactNode {
  const layout = ctx.values;
  const blockH = g.BOTTOM - g.top;
  // On a small spread, a label inside the page would cover the running head or the page number.
  const roomBeside = (scale.u(ctx.box.w) - 2 * g.PW) / 2 >= scale.u(MARGIN_LABEL_PX);
  const pages = (['verso', 'recto'] as const).flatMap((side) => {
    const x = side === 'verso' ? g.versoX : g.rectoX;
    const outerAtStart = outerEdge(g, side) === 'start';
    const innerAnchor = outerAtStart ? 'end' : 'start';
    const outerAnchor = outerAtStart ? 'start' : 'end';
    const pageX = outerAtStart ? x - g.outer : x - g.inner;
    const before = { l: pageX, w: x - pageX };
    const after = { l: x + g.BW, w: pageX + g.PW - x - g.BW };
    const beside = { t: g.top, h: blockH, dim: 'h', dimPlacement: 'base' } as const;
    const across = {
      l: pageX,
      w: g.PW,
      dim: 'v',
      dimPlacement: roomBeside ? 'out' : innerAnchor,
      dimAnchor: roomBeside ? outerAnchor : undefined,
    } as const;
    const bands = [
      {
        part: 'marginInner',
        mm: layout.margin_inner_mm,
        ...beside,
        ...(outerAtStart ? after : before),
        dimAnchor: innerAnchor,
      },
      {
        part: 'marginOuter',
        mm: layout.margin_outer_mm,
        ...beside,
        ...(outerAtStart ? before : after),
        dimAnchor: outerAnchor,
      },
      { part: 'marginTop', mm: layout.margin_top_mm, ...across, t: 0, h: g.top },
      { part: 'marginBottom', mm: layout.margin_bottom_mm, ...across, t: g.BOTTOM, h: g.bottom },
    ] as const;
    return [
      ...bands.map(({ mm, ...band }) => (
        <DiagramPart
          key={`part-${side}-${band.part}`}
          {...band}
          linked={ctx.isLinked(band.part)}
          dimValue={side === 'recto' ? formatMm(mm, unitMm, locale) : undefined}
          onClick={ctx.partClick(band.part)}
        />
      )),
      <DiagramPart
        key={`part-${side}-textFlow`}
        part="textFlow"
        l={x}
        t={g.top}
        w={g.BW}
        h={blockH}
        linked={ctx.isLinked('textFlow')}
        onClick={ctx.partClick('textFlow')}
      />,
    ];
  });
  return [
    ...pages,
    <DiagramPart
      key="part-binding"
      part="binding"
      l={g.spineX - scale.u(SPINE_PART_PX) / 2}
      t={0}
      w={scale.u(SPINE_PART_PX)}
      h={PAGE_H}
      linked={ctx.isLinked('binding')}
      onClick={ctx.partClick('binding')}
    />,
  ];
}

interface RenderBodyArgs {
  ctx: OptionsPreviewRenderContext<BookOptionsFormValues, BookPreviewLink, BookPreviewTab>;
  pagePaperParts: boolean;
  bounds: ContractBounds['layout'];
  specs: BookScaleSpecs;
  texts: BookPreviewTexts;
  scale: DiagramScale;
  g: SpreadGeometry;
  sceneArtUrl: string | null;
  sceneAspect: number | null;
  t: Translate;
  locale: Locale;
}

/** Body spread diagram (`Body Spread` view): margins, running heads, folios, and scene break. */
function renderBodyDiagram({
  ctx,
  pagePaperParts,
  bounds,
  specs,
  texts,
  scale,
  g,
  sceneArtUrl,
  sceneAspect,
  t,
  locale,
}: RenderBodyArgs): ReactNode {
  const layout = ctx.values;
  const rtlText = layout.text_direction === 'rtl';
  const { BW, rectoX: RX, versoX: VX } = g;
  const P = DIAGRAM_PITCH;
  const lines = Math.floor(g.BH / P);
  const unitMm = t('unit.mm');

  const inkLinks = (target: keyof AccentTargets, base: readonly BookPreviewLink[]): readonly BookPreviewLink[] =>
    layout.accent_targets[target] ? [...base, 'accentInk'] : base;

  const isGlyph = !layout.scene_break_asset;
  const sceneH = isGlyph
    ? 0
    : Math.min(
        scale.scaled(specs.scene, layout.scene_break_height_mm ?? bounds.scene_break_height_mm.default),
        Math.max(P, g.BH - 8 * P),
      );
  const breakH = isGlyph
    ? Math.max(P, Math.ceil(scale.u(20) / P) * P)
    : Math.ceil((sceneH + scale.u(8)) / P) * P;
  const before = Math.max(2, Math.min(7, Math.floor((lines - breakH / P) / 2)));
  const by = g.top + before * P;
  const after = Math.max(0, Math.floor((g.BOTTOM - by - breakH) / P));

  const rulesInked = isInked(layout, 'rules');
  const sceneLinked = ctx.isLinked(inkLinks('rules', ['sceneBreak', 'accentRules']));
  const headsLinked = ctx.isLinked(inkLinks('running_head', ['runningHeaders', 'accentRunningHead']));
  const folioLinked = ctx.isLinked('pageNumbers');
  const headReserve = layout.page_number_position === 'top_outer' ? scale.u(26) : 0;

  let sceneEl: ReactNode;
  let scenePart: ReactNode;
  if (isGlyph) {
    const gw = Math.min(BW, scale.u(ctx.phone ? 84 : 110));
    sceneEl = (
      <DiagramWord
        key="scene-glyph"
        text={layout.scene_break_glyph || '* * *'}
        l={RX + BW / 2 - gw / 2}
        t={by}
        w={gw}
        h={breakH}
        inked={rulesInked}
        clip
        testId="book-preview-scene-break"
      />
    );
    scenePart = (
      <DiagramPart
        key="part-scene"
        part="sceneBreak accentRules"
        l={RX + BW / 2 - gw / 2}
        t={by + scale.u(1)}
        w={gw}
        h={Math.max(1, breakH - scale.u(2))}
        linked={sceneLinked}
        onClick={ctx.partClick('sceneBreak')}
      />
    );
  } else {
    const dimension = makeVerticalDimension(ctx.box, scale, g, 'recto');
    const sw = Math.min(BW, sceneH * (sceneAspect ?? 3));
    const sy = by + (breakH - sceneH) / 2;
    sceneEl = (
      <DiagramBox
        key="scene-art"
        l={RX + (BW - sw) / 2}
        t={sy}
        w={sw}
        h={sceneH}
        variant="art"
        inked={rulesInked}
        testId="book-preview-scene-break"
      >
        <DiagramFleuron imgSrc={sceneArtUrl} imgTestId="book-preview-ornament-img" />
      </DiagramBox>
    );
    scenePart = (
      <DiagramPart
        key="part-scene"
        part="sceneBreak accentRules"
        l={RX + (BW - sw) / 2}
        t={sy}
        w={sw}
        h={sceneH}
        linked={sceneLinked}
        {...dimension(sceneH, 'start', sw)}
        dimValue={formatMm(
          layout.scene_break_height_mm ?? bounds.scene_break_height_mm.default,
          unitMm,
          locale,
        )}
        onClick={ctx.partClick('sceneBreak')}
      />
    );
  }

  return (
    <>
      {renderRunningHead(
        'body-verso-head',
        layout,
        bounds,
        texts,
        scale,
        g,
        'verso',
        VX,
        g.rtlBook ? 'book-preview-running-header-right' : 'book-preview-running-header-left',
      )}
      {renderRunningHead(
        'body-recto-head',
        layout,
        bounds,
        texts,
        scale,
        g,
        'recto',
        RX,
        g.rtlBook ? 'book-preview-running-header-left' : 'book-preview-running-header-right',
      )}
      <DiagramBars l={VX} t={g.top} w={BW} lines={lines} paras={[6, 7, 6]} rtl={rtlText} />
      <DiagramBars l={RX} t={g.top} w={BW} lines={before} paras={[3, 4]} noIndentFirst rtl={rtlText} />
      {sceneEl}
      <DiagramBars
        l={RX}
        t={by + breakH}
        w={BW}
        lines={after}
        paras={[5, 6]}
        noIndentFirst
        rtl={rtlText}
      />
      {renderFolio('body-verso-folio', layout, bounds, g, 'verso', VX, previewFolioNumbers(layout, bounds).bodyVerso, false, 'book-preview-folio-verso')}
      {renderFolio('body-recto-folio', layout, bounds, g, 'recto', RX, previewFolioNumbers(layout, bounds).bodyRecto, false, 'book-preview-folio-recto')}

      {pagePaperParts && renderPagePaperParts(ctx, scale, g, unitMm, locale)}
      {layout.running_headers && (
        <>
          <DiagramPart
            part="runningHeaders accentRunningHead"
            l={VX + headReserve}
            t={g.headY - scale.u(2)}
            w={Math.max(12, BW - headReserve * 2)}
            h={g.headH + scale.u(4)}
            linked={headsLinked}
            onClick={ctx.partClick('runningHeaders')}
          />
          <DiagramPart
            part="runningHeaders accentRunningHead"
            l={RX + headReserve}
            t={g.headY - scale.u(2)}
            w={Math.max(12, BW - headReserve * 2)}
            h={g.headH + scale.u(4)}
            linked={headsLinked}
            onClick={ctx.partClick('runningHeaders')}
          />
        </>
      )}
      {scenePart}
      {renderFolioPart('part-body-verso-folio', layout, scale, g, 'verso', VX, false, folioLinked, ctx.partClick('pageNumbers'),
      )}
      {renderFolioPart('part-body-recto-folio', layout, scale, g, 'recto', RX, false, folioLinked, ctx.partClick('pageNumbers'),
      )}
    </>
  );
}

/**
 * Miniature TOC rows inside the `Pages` diagram (Classic dotted leaders vs Clean vs Compact).
 * // mirrors crates/quire-core/src/typeset/toc.rs (TocStyle::Classic dotted leaders, depth)
 */
function renderTocRows(
  toc: TocConfig,
  scale: DiagramScale,
  x: number,
  y: number,
  w: number,
  maxY: number,
  rtlText: boolean,
  hidePageNumbers: boolean,
): ReactNode {
  const compact = toc.style === 'compact';
  const pitch = Math.max(compact ? 7 : 9.5, scale.u(compact ? 7 : 9));
  const depth = toc.depth;
  const rows: number[] = [];
  for (let i = 0; i < 5; i += 1) {
    rows.push(0);
    if (depth >= 2 && i % 2 === 0) rows.push(1);
    if (depth >= 3 && i === 2) rows.push(2);
  }
  const nodes: ReactNode[] = [];
  rows.forEach((lvl, i) => {
    const yy = y + i * pitch;
    if (yy > maxY) return;
    const ind = lvl * 8;
    const tw = Math.max(10, (w - 30) * (0.5 + 0.11 * ((i * 5) % 4)) - ind);
    const barH = lvl ? 2.6 : 3.2;
    const textX = rtlText ? x + w - ind - tw : x + ind;
    nodes.push(
      <DiagramBar key={`t-${i}`} l={textX} t={yy} w={tw} h={barH} tone={lvl ? 'rule' : 'ink'} />,
    );
    if (!hidePageNumbers) {
      if (toc.style === 'classic') {
        const dotW = Math.max(4, w - ind - tw - 14);
        const dotX = rtlText ? x + 11 : x + ind + tw + 3;
        nodes.push(<DiagramRule key={`d-${i}`} l={dotX} t={yy + 2.4} w={dotW} tone="dots" />);
      }
      const pageW = compact ? 6 : 8;
      const pageX = compact
        ? rtlText
          ? textX - 4 - pageW
          : textX + tw + 4
        : rtlText
          ? x
          : x + w - pageW;
      nodes.push(<DiagramBar key={`p-${i}`} l={pageX} t={yy} w={pageW} h={barH} tone="shade" />);
    }
  });
  return <>{nodes}</>;
}

interface PagesDiagramArgs {
  ctx: OptionsPreviewRenderContext<BookOptionsFormValues, BookPreviewLink, BookPreviewTab>;
  texts: BookPreviewTexts;
  PW: number;
  t: Translate;
}

/** Book pages sequence diagram (`Pages` view): Title, Contents, Chapter, End in binding order. */
function renderPagesDiagram({ ctx, texts, PW, t }: PagesDiagramArgs): ReactNode {
  const layout = ctx.values;
  const toc = layout.toc;
  const rtlBook = layout.page_direction === 'rtl';
  const rtlText = layout.text_direction === 'rtl';

  // The chapter page shows where the text starts; no Book Options field sets it.
  interface PageCard {
    readonly id: 'titlePage' | 'toc' | 'textFlow' | 'endPage';
    readonly link: { readonly part: string; readonly links: readonly BookPreviewLink[]; readonly primary: BookPreviewLink } | null;
    readonly on: boolean;
    readonly name: string;
  }

  const list: PageCard[] = [
    {
      id: 'titlePage',
      link: { part: 'titlePage', links: ['titlePage'], primary: 'titlePage' },
      on: layout.include_title_page,
      name: t('typeset.titlePage'),
    },
    {
      id: 'toc',
      link: { part: 'toc tocTitle tocStyle tocDepth', links: ['toc', 'tocTitle', 'tocStyle', 'tocDepth'], primary: 'toc' },
      on: toc.enabled,
      name: t('typeset.toc'),
    },
    {
      id: 'textFlow',
      link: null,
      on: true,
      name: t('bookOpt.previewChapter'),
    },
    {
      id: 'endPage',
      link: { part: 'endPage', links: ['endPage'], primary: 'endPage' },
      on: Boolean(layout.include_end_page),
      name: t('bookOpt.endPageLabel'),
    },
  ];
  if (rtlBook) list.reverse();

  const gap = Math.max(22, PW * 0.14);
  let best: { cols: number; rows: number; W: number; nameH: number; scale: DiagramScale } | null = null;
  for (const cols of [4, 2] as const) {
    const rows = list.length / cols;
    const W = cols * PW + (cols - 1) * gap;
    let nameH = 14;
    let sc = createDiagramScale(ctx.box, W, rows * (PAGE_H + nameH));
    for (let round = 0; round < 3; round += 1) {
      nameH = sc.u(34);
      sc = createDiagramScale(ctx.box, W, rows * (PAGE_H + nameH));
    }
    if (!best || sc.pz > best.scale.pz * 1.1) {
      best = { cols, rows, W, nameH, scale: sc };
    }
  }
  const { cols, rows, W, nameH, scale } = best!;
  const g = buildSpreadGeometry(layout, scale, PW, true, 'pages');
  const headingsInked = isInked(layout, 'headings');
  const rulesInked = isInked(layout, 'rules');

  const offSuffix = ` · ${t('pageDesign.off')}`;
  const estNamePx = (p: PageCard) => (p.name.length + (p.on ? 0 : offSuffix.length)) * 6.2;
  const turns = list.some((p) => estNamePx(p) > (PW + gap) * scale.pz - 8);

  return (
    <DiagramBook
      scale={scale}
      w={W}
      h={rows * (PAGE_H + nameH)}
      bookInk={layout.accent_color}
      ariaLabel={t('bookOpt.previewLabel')}
    >
      {list.map((card, i) => {
        const x = (i % cols) * (PW + gap);
        const y0 = Math.floor(i / cols) * (PAGE_H + nameH);
        const bx = x + (rtlBook ? g.outer : g.inner);
        const BW = g.BW;

        let inner: ReactNode = null;
        if (card.on) {
          if (card.id === 'titlePage') {
            inner = (
              <>
                <DiagramWordOrBars
                  scale={scale}
                  text={texts.bookTitle}
                  l={x + scale.u(5)}
                  t={y0 + 52}
                  w={PW - scale.u(10)}
                  h={scale.u(38)}
                  maxPx={15}
                  maxLines={2}
                  inked={headingsInked}
                />
                <DiagramRule
                  l={x + PW / 2 - 14}
                  t={y0 + 52 + scale.u(38) + 5}
                  w={28}
                  tone={rulesInked ? 'inked' : 'default'}
                />
                {texts.authorLine && (
                  <DiagramWordOrBars
                    scale={scale}
                    text={texts.authorLine}
                    l={x + scale.u(5)}
                    t={y0 + 52 + scale.u(38) + 9}
                    w={PW - scale.u(10)}
                    h={scale.u(16)}
                    maxPx={12}
                    maxLines={1}
                    quiet
                    barTone="rule"
                  />
                )}
              </>
            );
          } else if (card.id === 'toc') {
            inner = (
              <>
                <DiagramWordOrBars
                  scale={scale}
                  text={texts.tocHeading}
                  l={x + scale.u(5)}
                  t={y0 + g.top}
                  w={PW - scale.u(10)}
                  h={scale.u(19)}
                  maxPx={15}
                  maxLines={1}
                  inked={headingsInked}
                  testId="book-preview-toc-heading"
                />
                {renderTocRows(toc, scale, bx, y0 + g.top + scale.u(19) + 8, BW, y0 + g.BOTTOM - 6, rtlText, layout.page_number_position === 'none')}
              </>
            );
          } else if (card.id === 'textFlow') {
            const ty = g.top + 10 + scale.u(19) + 6;
            const bodyLines = Math.max(0, Math.floor((g.BOTTOM - ty) / DIAGRAM_PITCH));
            inner = (
              <>
                <DiagramWordOrBars
                  scale={scale}
                  text={texts.chapterTitle}
                  l={x + scale.u(5)}
                  t={y0 + g.top + 10}
                  w={PW - scale.u(10)}
                  h={scale.u(19)}
                  maxPx={15}
                  maxLines={1}
                  inked={headingsInked}
                />
                <DiagramBars
                  l={bx}
                  t={y0 + ty}
                  w={BW}
                  lines={bodyLines}
                  paras={[5, 4, 4]}
                  noIndentFirst
                  rtl={rtlText}
                />
              </>
            );
          } else {
            inner = (
              <DiagramWordOrBars
                scale={scale}
                text={t('bookOpt.endPageLabel')}
                l={x + scale.u(5)}
                t={y0 + 84}
                w={PW - scale.u(10)}
                h={scale.u(19)}
                maxPx={15}
                maxLines={1}
                italic
              />
            );
          }
        }

        const low = turns && i % 2 === 1;
        const nw = turns
          ? PW + gap + PW * 0.9
          : estNamePx(card) > PW * scale.pz - 4
            ? PW + gap - 4
            : PW;
        const nx = Math.max(0, Math.min(W - nw, x + PW / 2 - nw / 2));
        const tagAlign = nx === 0 && turns ? 'start' : nx === W - nw && turns ? 'end' : 'center';

        return (
          <div key={card.id} style={{ display: 'contents' }}>
            {card.on ? (
              <>
                <DiagramPaper l={x} t={y0} w={PW} h={PAGE_H} />
                {inner}
                <DiagramSpine l={rtlBook ? x + PW : x} t={y0} h={PAGE_H} />
              </>
            ) : (
              <DiagramGhost l={x} t={y0} w={PW} h={PAGE_H} />
            )}
            {card.link && (
              <DiagramPart
                part={card.link.part}
                l={x}
                t={y0}
                w={PW}
                h={PAGE_H}
                linked={ctx.isLinked(card.link.links)}
                onClick={ctx.partClick(card.link.primary)}
              />
            )}
            {card.id === 'toc' && card.on && (
              <DiagramPart
                part="tocTitle"
                l={x + scale.u(4)}
                t={y0 + g.top - scale.u(2)}
                w={PW - scale.u(8)}
                h={scale.u(23)}
                linked={ctx.isLinked('tocTitle')}
                onClick={ctx.partClick('tocTitle')}
              />
            )}
            <DiagramTag
              text={`${card.name}${card.on ? '' : offSuffix}`}
              l={nx}
              t={y0 + PAGE_H + scale.u(low ? 18 : 3)}
              w={nw}
              h={scale.u(15)}
              align={tagAlign}
              bench
            />
          </div>
        );
      })}
    </DiagramBook>
  );
}

export interface BookOptionsPreviewRendererInput {
  ctx: OptionsPreviewRenderContext<BookOptionsFormValues, BookPreviewLink, BookPreviewTab>;
  bounds: ContractBounds['layout'];
  effectiveChapterBreakSpaceMm: number;
  defaultChapterLabel: ChapterLabelWord;
  defaultTocTitle: string;
  titlePageLines: TitlePageLines | null;
  tocPreview: readonly TocPreviewEntry[];
  headingArtUrl: string | null;
  headingAspect: number | null;
  sceneArtUrl: string | null;
  sceneAspect: number | null;
  /** The body spread draws the margins, text blocks and spine as linked parts (Page & Paper owns them). */
  pagePaperParts?: boolean;
  t: Translate;
  locale: Locale;
}

/**
 * Pure renderer passed to `QOptionsDialog`'s `preview.render`: produces the schematic Book Options
 * diagram (`Chapter`, `Body Spread`, or `Pages`), true-mm warning notes, and "Not to scale" badge.
 */
export function renderBookOptionsPreview({
  ctx,
  bounds,
  effectiveChapterBreakSpaceMm,
  defaultChapterLabel,
  defaultTocTitle,
  titlePageLines,
  tocPreview,
  headingArtUrl,
  headingAspect,
  sceneArtUrl,
  sceneAspect,
  pagePaperParts = false,
  t,
  locale,
}: BookOptionsPreviewRendererInput): OptionsPreviewRenderResult {
  const layout = ctx.values;
  const specs = buildBookScaleSpecs(bounds);
  const texts = resolveBookPreviewTexts(
    layout,
    tocPreview,
    titlePageLines,
    defaultChapterLabel,
    defaultTocTitle,
    t,
  );
  const ratio = clamp(layout.trim_width_mm / Math.max(60, layout.trim_height_mm), 0.5, 1.42);
  const PW = Math.round(PAGE_H * ratio);

  const tocHasEstimates = tocPreview.length === 0 || tocPreview.some((e) => !e.exact);
  const notToScaleTip = tocHasEstimates
    ? `${t('bookOpt.previewSchematicTip')} ${t('bookOpt.previewEstimatedTip')}`
    : t('bookOpt.previewSchematicTip');

  if (ctx.view === 'pages') {
    return {
      figure: renderPagesDiagram({ ctx, texts, PW, t }),
      notToScale: true,
      notToScaleLabel: t('impose.preview.notToScale'),
      notToScaleTip,
      notToScaleTestId: 'book-options-preview-fidelity',
    };
  }

  const box: DiagramStageBox = ctx.box;
  const single =
    ctx.view === 'chapter' &&
    !hasInlineChapterGap(layout) &&
    ctx.phone &&
    PW * 2 * box.h > PAGE_H * box.w * 1.15;
  const W = single ? PW : PW * 2;
  const scale = createDiagramScale(box, W, PAGE_H);
  const g = buildSpreadGeometry(layout, scale, PW, single, ctx.view);

  const notes = computeBookPreviewNotes(
    ctx.view,
    layout,
    bounds,
    effectiveChapterBreakSpaceMm,
    texts,
    single,
  );

  const noteLabels: Record<BookPreviewNoteKey, string> = {
    openerFull: t('bookOpt.previewNoteOpenerFull'),
    inlineFull: t('bookOpt.previewNoteInlineFull'),
    titleWide: t('bookOpt.previewNoteTitleWide'),
    headWide: t('bookOpt.previewNoteHeadWide'),
  };

  const figure = (
    <DiagramBook
      scale={scale}
      w={W}
      h={PAGE_H}
      bookInk={layout.accent_color}
      ariaLabel={t('bookOpt.previewLabel')}
    >
      <DiagramPaper l={0} t={0} w={W} h={PAGE_H} />
      <DiagramSpine l={g.spineX} t={0} h={PAGE_H} />
      {ctx.view === 'body'
        ? renderBodyDiagram({
            ctx,
            pagePaperParts,
            bounds,
            specs,
            texts,
            scale,
            g,
            sceneArtUrl,
            sceneAspect,
            t,
            locale,
          })
        : renderChapterDiagram({
            ctx,
            bounds,
            specs,
            effectiveChapterBreakSpaceMm,
            texts,
            scale,
            g,
            headingArtUrl,
            headingAspect,
            notes,
            t,
            locale,
          })}
    </DiagramBook>
  );

  const noteNode =
    notes.length > 0 ? (
      <div className={styles.previewNotes} data-testid="book-preview-notes">
        {notes.map((key) => (
          <span
            key={key}
            className={styles.previewNoteItem}
            role="note"
            tabIndex={0}
            data-q-tip={t('bookOpt.previewNoteTip')}
            data-testid={`book-preview-note-${key}`}
          >
            {noteLabels[key]}
          </span>
        ))}
      </div>
    ) : undefined;

  return {
    figure,
    note: noteNode,
    notToScale: true,
    notToScaleLabel: t('impose.preview.notToScale'),
    notToScaleTip,
    notToScaleTestId: 'book-options-preview-fidelity',
  };
}
