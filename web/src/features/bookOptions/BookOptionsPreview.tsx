import { useEffect, useId, useMemo, useState } from 'react';
import type {
  ContractBounds,
  LayoutSpec,
  TitlePageLines,
  TocConfig,
  TocPreviewEntry,
} from '@/client/types';
import optStyles from '@/features/ribbon/OptionsDialog.module.css';
import {
  BENCH_INK_2,
  DottedBlock,
  glide,
  HitArea,
  LABEL_FONT,
  PAGE_INK,
  PAGE_INK_2,
  PAPER,
  PAPER_ACCENT,
  PAPER_RULE,
  SolidBlock,
  STAGE_W,
} from '@/features/ribbon/imposePreviewStage';
import { useAssetObjectUrl } from '@/features/useAssetObjectUrl';
import { useI18n } from '@/i18n';
import {
  isPreviewLinkActive,
  matchesMedia,
  QButton,
  QPreviewStage,
  useMediaQuery,
} from '@/ui';
import { BookOpen, ChevronDown, ChevronUp, FileText, StackedPages } from '@/ui/icons';
import {
  type BookPreviewLink,
  type BookPreviewTab,
  cutText,
  exaggeratedDropCapGap,
  squeezeSink,
  viewForBookLink,
  wrapTitleLines,
} from './bookOptionsModel';
import styles from './BookOptions.module.css';

const STAGE_PAD = 8;
const PITCH_MM = 6;
const RULE_INSET_MM = 4;
const HEADING_W_MM = 64;
const HEADING_H_MM = 9;
const TAIL_BLOCK_H_MM = 40;
const ORNAMENT_RULE_W_MM = 24;
const FOLIO_INSET_MM = 4;
const BREAK_SPLIT_MM = 62;

interface TextArea {
  x: number;
  y: number;
  w: number;
  h: number;
  outerX: number;
  innerX: number;
}

function pageTextArea(
  pageLeft: number,
  isLeftSide: boolean,
  tw: number,
  th: number,
  mi: number,
  mo: number,
  mt: number,
  mb: number,
): TextArea {
  const leftMargin = isLeftSide ? mo : mi;
  const rightMargin = isLeftSide ? mi : mo;
  const x = pageLeft + leftMargin;
  const w = Math.max(20, tw - leftMargin - rightMargin);
  const y = mt;
  const h = Math.max(40, th - mt - mb);
  const outerX = isLeftSide ? x : x + w;
  const innerX = isLeftSide ? x + w : x;
  return { x, y, w, h, outerX, innerX };
}

export interface BookOptionsPreviewProps {
  layout: LayoutSpec;
  toc: TocConfig;
  tocPreview: readonly TocPreviewEntry[];
  bounds: ContractBounds['layout'];
  effectiveChapterBreakSpaceMm: number;
  titlePageLines: TitlePageLines | null;
  pending: boolean;
  mode: BookPreviewTab;
  onModeChange: (mode: BookPreviewTab) => void;
  linked: BookPreviewLink | null;
  hoverLink: BookPreviewLink | null;
  stageHandlers: React.HTMLAttributes<HTMLDivElement>;
}

/**
 * Live flat-paper Book Options preview (`QPreviewStage`):
 * 3 views (`Chapter`, `Body Spread`, `Pages`), 16 two-way links, zero chip row, zero dim.
 */
export function BookOptionsPreview({
  layout,
  toc,
  tocPreview,
  bounds,
  effectiveChapterBreakSpaceMm,
  titlePageLines,
  pending,
  mode,
  onModeChange,
  linked,
  hoverLink,
  stageHandlers,
}: BookOptionsPreviewProps) {
  const { t } = useI18n();
  const clipUid = useId().replace(/:/g, '');
  const narrowPreview = useMediaQuery('(max-width: 900px)');
  const [collapsed, setCollapsed] = useState(() => matchesMedia('(max-height: 500px)'));
  const isCollapsed = narrowPreview && collapsed;

  const ornamentUrl = useAssetObjectUrl(layout.scene_break_asset ?? null, 'ornaments');
  const headingOrnamentUrl = useAssetObjectUrl(
    layout.chapter_heading_ornament_asset ?? null,
    'ornaments',
  );
  const [headingOrnMeta, setHeadingOrnMeta] = useState<{ url: string; ratio: number } | null>(
    null,
  );
  useEffect(() => {
    if (!headingOrnamentUrl) return;
    let cancelled = false;
    const img = new Image();
    img.onload = () => {
      if (cancelled) return;
      if (img.naturalWidth > 0 && img.naturalHeight > 0) {
        setHeadingOrnMeta({
          url: headingOrnamentUrl,
          ratio: img.naturalWidth / img.naturalHeight,
        });
      }
    };
    img.src = headingOrnamentUrl;
    return () => {
      cancelled = true;
    };
  }, [headingOrnamentUrl]);
  const headingOrnAspect =
    headingOrnMeta && headingOrnMeta.url === headingOrnamentUrl ? headingOrnMeta.ratio : null;
  const titleArtUrl = useAssetObjectUrl(layout.title_page_asset ?? null, 'pages');
  const endArtUrl = useAssetObjectUrl(layout.end_page_asset ?? null, 'pages');

  const tw = Math.max(60, layout.trim_width_mm);
  const th = Math.max(80, layout.trim_height_mm);
  const spreadW = 2 * tw;
  const s = (STAGE_W - 2 * STAGE_PAD) / spreadW;
  const viewH = th * s + 2 * STAGE_PAD;
  const sx = (mm: number) => STAGE_PAD + mm * s;
  const sy = (mm: number) => STAGE_PAD + mm * s;

  const mi = Math.min(layout.margin_inner_mm, tw * 0.35);
  const mo = Math.min(layout.margin_outer_mm, tw * 0.35);
  const mt = Math.min(layout.margin_top_mm, th * 0.28);
  const mb = Math.min(layout.margin_bottom_mm, th * 0.28);

  const rtlBinding = layout.page_direction === 'rtl';
  const rtlText = layout.text_direction === 'rtl';

  // Left half is verso (even, p. 12) when LTR-bound; recto (odd, p. 13) when RTL-bound.
  const leftTA = pageTextArea(0, true, tw, th, mi, mo, mt, mb);
  const rightTA = pageTextArea(tw, false, tw, th, mi, mo, mt, mb);
  const versoTA = rtlBinding ? rightTA : leftTA;
  const rectoTA = rtlBinding ? leftTA : rightTA;
  const versoLeftEdge = rtlBinding ? tw : 0;

  const firstChapterTitle = useMemo(() => {
    const ch = tocPreview.find((e) => !e.is_divider && !e.added_page_id);
    return cutText(ch?.title || t('bookOpt.previewChapterHeading'), 20);
  }, [tocPreview, t]);

  const tocHasEstimates = tocPreview.length === 0 || tocPreview.some((e) => !e.exact);
  const notToScaleTip = tocHasEstimates
    ? `${t('bookOpt.previewSchematicTip')} ${t('bookOpt.previewEstimatedTip')}`
    : t('bookOpt.previewSchematicTip');

  // If the user hovers a control whose part lives on another view, outline that view switch item.
  const offViewLinkedTab = useMemo<BookPreviewTab | null>(() => {
    if (!hoverLink) return null;
    const owner = viewForBookLink(hoverLink, mode, toc.enabled);
    return owner && owner !== mode ? owner : null;
  }, [hoverLink, mode, toc.enabled]);

  // Helper: draw a running page header line and folio.
  // mirrors crates/quire-core/src/typeset/markup/mod.rs (chapter-opening header suppression & top-outer folio move)
  const renderHeaderAndFolio = (
    ta: TextArea,
    isVerso: boolean,
    isChapterOpening: boolean,
    folioNum: number,
  ) => {
    const showHeader = layout.running_headers && !isChapterOpening;
    const headerLen = isVerso ? 34 : 44;
    const headerY = Math.max(4, mt - 6);
    const headerIsOuter = layout.page_number_position !== 'top_outer';
    const headerOnLeft = headerIsOuter ? ta.outerX === ta.x : ta.innerX === ta.x;
    const hx1 = headerOnLeft ? ta.x : ta.x + ta.w - headerLen;
    const hx2 = headerOnLeft ? ta.x + headerLen : ta.x + ta.w;

    const effectivePos =
      isChapterOpening && layout.page_number_position === 'top_outer'
        ? 'bottom_center'
        : layout.page_number_position;
    const folioY = effectivePos === 'top_outer' ? headerY : Math.min(th - 4, th - mb + 9);
    const folioX =
      effectivePos === 'bottom_center'
        ? ta.x + ta.w / 2
        : ta.outerX === ta.x
          ? ta.x + FOLIO_INSET_MM
          : ta.x + ta.w - FOLIO_INSET_MM;
    const folioAnchor =
      effectivePos === 'bottom_center' ? 'middle' : ta.outerX === ta.x ? 'start' : 'end';

    const headerLinked = isPreviewLinkActive(linked, 'runningHeaders');
    const folioLinked = isPreviewLinkActive(linked, 'pageNumbers');
    const headerTestId =
      ta === leftTA ? 'book-preview-running-header-left' : 'book-preview-running-header-right';

    return (
      <>
        {showHeader && (
          <g data-link="runningHeaders" data-testid={headerTestId}>
            <line
              x1={sx(hx1)}
              y1={sy(headerY)}
              x2={sx(hx2)}
              y2={sy(headerY)}
              stroke={headerLinked ? PAPER_ACCENT : PAGE_INK_2}
              strokeWidth={headerLinked ? 1.8 : 1.2}
              strokeLinecap="round"
            />
            <HitArea
              r={{
                x: sx(hx1) - 2,
                y: sy(headerY) - 6,
                w: (hx2 - hx1) * s + 4,
                h: 12,
              }}
              band={8}
              inside
            />
          </g>
        )}
        <g data-link="pageNumbers">
          <text
            x={sx(folioX)}
            y={sy(folioY)}
            textAnchor={folioAnchor}
            dominantBaseline="central"
            fontFamily={LABEL_FONT}
            fontSize={7}
            fontWeight={600}
            fill={folioLinked ? PAPER_ACCENT : PAGE_INK}
          >
            {folioNum}
          </text>
          <HitArea
            r={{ x: sx(folioX) - 10, y: sy(folioY) - 7, w: 20, h: 14 }}
            band={6}
            inside
          />
        </g>
      </>
    );
  };

  const renderRunningPage = (ta: TextArea, isVerso: boolean, folioNum: number, link?: BookPreviewLink) => {
    const r = { x: sx(ta.x), y: sy(ta.y), w: ta.w * s, h: ta.h * s };
    const isLinked = link ? isPreviewLinkActive(linked, link) : false;
    return (
      <g>
        <DottedBlock r={r} />
        {link ? (
          <g data-link={link}>
            <SolidBlock r={r} linked={isLinked} />
            <HitArea r={r} band={10} inside />
          </g>
        ) : (
          <SolidBlock r={r} linked={false} />
        )}
        {renderHeaderAndFolio(ta, isVerso, false, folioNum)}
      </g>
    );
  };

  // Opening chapter group `O` (used on Chapter view)
  const renderChapterView = () => {
    const isSamePage = layout.chapter_start === 'same_page';
    const isNextPage = layout.chapter_start === 'next_page';
    const openingTA = isNextPage ? versoTA : rectoTA;
    const openingIsVerso = isNextPage;
    const openingFolio = isNextPage ? 12 : 13;

    const sinkRoom = Math.max(24, openingTA.h - 60);
    const maxSink = bounds.chapter_top_space_mm.max;
    const maxInline = bounds.chapter_break_space_mm.max;

    const bandStartMm = isSamePage ? TAIL_BLOCK_H_MM : 0;
    const bandHeightMm = isSamePage
      ? squeezeSink(effectiveChapterBreakSpaceMm, maxInline, Math.max(12, sinkRoom - TAIL_BLOCK_H_MM))
      : squeezeSink(layout.chapter_top_space_mm, maxSink, sinkRoom);
    const shiftMm = bandStartMm + bandHeightMm;

    const activeBandLink: BookPreviewLink = isSamePage ? 'inlineGap' : 'chapterSink';
    const bandLinked = isPreviewLinkActive(linked, activeBandLink);
    const headingLinked = isPreviewLinkActive(linked, 'chapterHeading', [activeBandLink]);
    const headingOrnLinked = isPreviewLinkActive(linked, 'chapterHeadingOrnament', [
      activeBandLink,
    ]);
    const bodyLinked = isPreviewLinkActive(linked, activeBandLink);
    const dropCapLinked = isPreviewLinkActive(linked, 'dropCap');
    const textFlowLinked = isPreviewLinkActive(linked, 'textFlow');

    const hasHeadingOrnament = Boolean(layout.chapter_heading_ornament_asset);
    const headingOrnPos = layout.chapter_heading_ornament_position ?? 'below';
    const headingOrnH = hasHeadingOrnament
      ? Math.min(
          bounds.chapter_heading_ornament_height_mm.max,
          Math.max(
            bounds.chapter_heading_ornament_height_mm.min,
            layout.chapter_heading_ornament_height_mm ??
              bounds.chapter_heading_ornament_height_mm.default,
          ),
        )
      : 0;
    const headingOrnGapMm = 2.5;
    const showOrnamentalRule =
      layout.chapter_heading_style === 'ornamental' &&
      !(hasHeadingOrnament && headingOrnPos === 'below');

    const isLeftHeading = layout.chapter_heading_style === 'left';
    const headingW = Math.min(HEADING_W_MM, openingTA.w - 4);
    const headingXMm = isLeftHeading
      ? rtlText
        ? openingTA.w - headingW
        : 0
      : (openingTA.w - headingW) / 2;
    const ornMaxWMm = Math.max(16, openingTA.w - 4);
    // Fit ornament aspect ratio inside (ornMaxWMm x headingOrnH), mirroring Typst fit_contain_f64.
    // Computing exact box width ensures SVG blobs (whose inner preserveAspectRatio defaults to
    // xMidYMid) align flush start under Left heading style and keep the hover highlight tight.
    let ornDrawWMm = ornMaxWMm;
    let ornDrawHMm = headingOrnH;
    if (hasHeadingOrnament && headingOrnAspect && headingOrnAspect > 0) {
      const wAtH = headingOrnH * headingOrnAspect;
      if (wAtH <= ornMaxWMm) {
        ornDrawWMm = wAtH;
        ornDrawHMm = headingOrnH;
      } else {
        ornDrawWMm = ornMaxWMm;
        ornDrawHMm = ornMaxWMm / headingOrnAspect;
      }
    }
    const titleYMm =
      hasHeadingOrnament && headingOrnPos === 'above' ? ornDrawHMm + headingOrnGapMm : 0;
    const ornYMm = headingOrnPos === 'above' ? 0 : HEADING_H_MM + headingOrnGapMm;
    const ruleYMm = titleYMm + HEADING_H_MM + 3;
    const bodyTopMm = hasHeadingOrnament
      ? headingOrnPos === 'above'
        ? titleYMm + HEADING_H_MM + (showOrnamentalRule ? 12 : 8)
        : ornYMm + ornDrawHMm + 8
      : HEADING_H_MM + (showOrnamentalRule ? 12 : 8);

    const ornBoxXMm = isLeftHeading
      ? rtlText
        ? openingTA.w - ornDrawWMm
        : 0
      : (openingTA.w - ornDrawWMm) / 2;
    const ornPreserveAspect = isLeftHeading
      ? rtlText
        ? 'xMaxYMid meet'
        : 'xMinYMid meet'
      : 'xMidYMid meet';
    const ornPlaceholderW = Math.min(36, ornMaxWMm);
    const ornPlaceholderXMm = isLeftHeading
      ? rtlText
        ? openingTA.w - ornPlaceholderW
        : 0
      : (openingTA.w - ornPlaceholderW) / 2;
    const taBox = {
      x: sx(openingTA.x),
      y: sy(openingTA.y),
      w: openingTA.w * s,
      h: openingTA.h * s,
    };

    const clipId = `bo-open-clip-${clipUid}`;
    const bandClipId = `bo-band-clip-${clipUid}`;

    const dropMode = layout.drop_cap.mode;
    const dropLines = dropMode === 'none' ? 0 : layout.drop_cap.lines;
    const dropGapMm = dropMode === 'none' ? 0 : layout.drop_cap.gap_mm;
    const capSideMm = dropMode === 'none' ? 0 : dropLines * PITCH_MM - 2;
    const capRoomMm = Math.max(8, openingTA.w - 2 * RULE_INSET_MM - capSideMm - 24);
    const drawnCapGapMm = dropMode === 'none' ? 0 : exaggeratedDropCapGap(dropGapMm, capRoomMm);

    const ruleCount = dropMode === 'none' ? 5 : dropLines + 2;
    const ruleLines = Array.from({ length: ruleCount }, (_, i) => {
      const yMm = bodyTopMm + 5 + i * PITCH_MM;
      const isLast = i === ruleCount - 1;
      const besideCap = dropMode !== 'none' && i < dropLines;
      const startPad = RULE_INSET_MM + (besideCap ? capSideMm + drawnCapGapMm : 0);
      const fullSpan = Math.max(8, openingTA.w - startPad - RULE_INSET_MM);
      const span = isLast ? fullSpan * 0.6 : fullSpan;
      const x1Mm = rtlText ? openingTA.w - startPad - span : startPad;
      const x2Mm = rtlText ? openingTA.w - startPad : startPad + span;
      return { yMm, x1Mm, x2Mm };
    });

    const capBoxXMm = rtlText
      ? openingTA.w - RULE_INSET_MM - capSideMm
      : RULE_INSET_MM;
    const capBoxYMm = bodyTopMm + 2;

    const dimXMm = rtlText ? openingTA.x + openingTA.w - 9 : openingTA.x + 9;
    const bandTopY = sy(openingTA.y + bandStartMm);
    const bandH = bandHeightMm * s;

    return (
      <g>
        {/* Facing page */}
        {layout.chapter_start === 'recto' && (
          <g data-link="chapterStart">
            <text
              x={sx(versoLeftEdge + tw / 2)}
              y={sy(th / 2)}
              textAnchor="middle"
              dominantBaseline="central"
              fontFamily={LABEL_FONT}
              fontSize={8}
              fontWeight={500}
              fill={isPreviewLinkActive(linked, 'chapterStart') ? PAPER_ACCENT : PAGE_INK_2}
            >
              {t('bookOpt.previewBlankVerso')}
            </text>
            <HitArea
              r={{ x: sx(versoLeftEdge), y: sy(0), w: tw * s, h: th * s }}
              band={8}
              inside
            />
          </g>
        )}
        {isNextPage && renderRunningPage(rectoTA, false, 13, 'chapterStart')}
        {isSamePage && renderRunningPage(versoTA, true, 12)}

        {/* Opening page */}
        <DottedBlock r={taBox} />

        {isSamePage && (
          <g data-link="chapterStart">
            <SolidBlock
              r={{ x: taBox.x, y: taBox.y, w: taBox.w, h: TAIL_BLOCK_H_MM * s }}
              linked={isPreviewLinkActive(linked, 'chapterStart')}
            />
            {[0, 1].map((idx) => {
              const ly = sy(openingTA.y + TAIL_BLOCK_H_MM - 10 + idx * PITCH_MM);
              const full = openingTA.w - 2 * RULE_INSET_MM;
              const len = idx === 1 ? full * 0.6 : full;
              const x1 = rtlText ? openingTA.x + openingTA.w - RULE_INSET_MM - len : openingTA.x + RULE_INSET_MM;
              const x2 = x1 + len;
              return (
                <line
                  key={idx}
                  x1={sx(x1)}
                  y1={ly}
                  x2={sx(x2)}
                  y2={ly}
                  stroke={textFlowLinked ? PAPER_ACCENT : PAGE_INK_2}
                  strokeWidth={1.2}
                />
              );
            })}
            <HitArea r={{ x: taBox.x, y: taBox.y, w: taBox.w, h: TAIL_BLOCK_H_MM * s }} band={8} inside />
          </g>
        )}

        <defs>
          <clipPath id={clipId}>
            <rect x={taBox.x - 1} y={taBox.y - 1} width={taBox.w + 2} height={taBox.h + 2} />
          </clipPath>
          <clipPath id={bandClipId}>
            <rect
              x={taBox.x - 1}
              y={bandTopY}
              width={taBox.w + 2}
              height={Math.max(0, taBox.y + taBox.h - bandTopY)}
            />
          </clipPath>
        </defs>

        {/* Sink / inline-gap band (drawn only while linked, gliding smoothly with O) */}
        <g data-link={activeBandLink}>
          {bandLinked && bandHeightMm > 0 && (
            <g clipPath={`url(#${bandClipId})`}>
              <g className={styles.previewGlide} style={glide(0, bandH)}>
                <rect
                  x={taBox.x}
                  y={bandTopY - bandH}
                  width={taBox.w}
                  height={bandH}
                  fill={PAPER_ACCENT}
                  fillOpacity={0.13}
                />
                <line
                  x1={sx(dimXMm)}
                  y1={bandTopY - bandH}
                  x2={sx(dimXMm)}
                  y2={bandTopY}
                  stroke={PAPER_ACCENT}
                  strokeWidth={1.3}
                />
                <line
                  x1={sx(dimXMm) - 3.5}
                  y1={bandTopY - bandH}
                  x2={sx(dimXMm) + 3.5}
                  y2={bandTopY - bandH}
                  stroke={PAPER_ACCENT}
                  strokeWidth={1.3}
                />
                <line
                  x1={sx(dimXMm) - 3.5}
                  y1={bandTopY}
                  x2={sx(dimXMm) + 3.5}
                  y2={bandTopY}
                  stroke={PAPER_ACCENT}
                  strokeWidth={1.3}
                />
              </g>
            </g>
          )}
          <HitArea
            r={{ x: taBox.x, y: bandTopY, w: taBox.w, h: Math.max(8, bandH) }}
            band={8}
            inside
          />
        </g>

        {/* Clipped gliding chapter-opening group O */}
        <g clipPath={`url(#${clipId})`}>
          <g
            className={styles.previewGlide}
            style={glide(0, shiftMm * s)}
            data-testid="book-preview-opening-group"
            data-shift-y={Math.round(shiftMm * s * 100) / 100}
          >
            {/* Chapter heading ornament (above or below title) */}
            {hasHeadingOrnament && (
              <g
                data-link="chapterHeadingOrnament"
                data-testid="book-preview-heading-ornament"
                data-position={headingOrnPos}
                data-align={isLeftHeading ? (rtlText ? 'end' : 'start') : 'center'}
              >
                {headingOrnamentUrl ? (
                  <image
                    href={headingOrnamentUrl}
                    x={sx(openingTA.x + ornBoxXMm)}
                    y={sy(openingTA.y + ornYMm)}
                    width={ornDrawWMm * s}
                    height={ornDrawHMm * s}
                    preserveAspectRatio={ornPreserveAspect}
                    data-testid="book-preview-heading-ornament-img"
                  />
                ) : (
                  <DottedBlock
                    r={{
                      x: sx(openingTA.x + ornPlaceholderXMm),
                      y: sy(openingTA.y + ornYMm),
                      w: ornPlaceholderW * s,
                      h: ornDrawHMm * s,
                    }}
                    stroke={headingOrnLinked ? PAPER_ACCENT : PAGE_INK_2}
                  />
                )}
                {headingOrnLinked && (
                  <rect
                    x={sx(openingTA.x + (headingOrnamentUrl ? ornBoxXMm : ornPlaceholderXMm)) - 2}
                    y={sy(openingTA.y + ornYMm) - 2}
                    width={(headingOrnamentUrl ? ornDrawWMm : ornPlaceholderW) * s + 4}
                    height={Math.max(10, ornDrawHMm * s + 4)}
                    fill="none"
                    stroke={PAPER_ACCENT}
                    strokeWidth={1.4}
                    strokeDasharray="3 2"
                  />
                )}
                <HitArea
                  r={{
                    x: sx(openingTA.x + (headingOrnamentUrl ? ornBoxXMm : ornPlaceholderXMm)),
                    y: sy(openingTA.y + ornYMm),
                    w: (headingOrnamentUrl ? ornDrawWMm : ornPlaceholderW) * s,
                    h: Math.max(10, ornDrawHMm * s),
                  }}
                  band={6}
                  inside
                />
              </g>
            )}

            {/* Heading box */}
            <g data-link="chapterHeading" data-testid="book-preview-chapter-heading">
              <SolidBlock
                r={{
                  x: sx(openingTA.x + headingXMm),
                  y: sy(openingTA.y + titleYMm),
                  w: headingW * s,
                  h: HEADING_H_MM * s,
                }}
                linked={headingLinked}
              />
              <text
                x={sx(openingTA.x + headingXMm + headingW / 2)}
                y={sy(openingTA.y + titleYMm + HEADING_H_MM / 2)}
                textAnchor="middle"
                dominantBaseline="central"
                fontFamily={LABEL_FONT}
                fontSize={6.5}
                fontWeight={600}
                fill={headingLinked ? PAPER_ACCENT : PAGE_INK}
              >
                {firstChapterTitle}
              </text>
              {showOrnamentalRule && (
                <line
                  x1={sx(openingTA.x + openingTA.w / 2 - ORNAMENT_RULE_W_MM / 2)}
                  y1={sy(openingTA.y + ruleYMm)}
                  x2={sx(openingTA.x + openingTA.w / 2 + ORNAMENT_RULE_W_MM / 2)}
                  y2={sy(openingTA.y + ruleYMm)}
                  stroke={headingLinked ? PAPER_ACCENT : PAGE_INK}
                  strokeWidth={1.2}
                  data-testid="book-preview-heading-rule"
                />
              )}
              <HitArea
                r={{
                  x: sx(openingTA.x + headingXMm),
                  y: sy(openingTA.y + titleYMm),
                  w: headingW * s,
                  h: (HEADING_H_MM + (showOrnamentalRule ? 6 : 0)) * s,
                }}
                band={6}
                inside
              />
            </g>

            {/* Body block */}
            <g data-link={activeBandLink}>
              <SolidBlock
                r={{
                  x: taBox.x,
                  y: sy(openingTA.y + bodyTopMm),
                  w: taBox.w,
                  h: taBox.h,
                }}
                linked={bodyLinked}
              />
            </g>

            {/* Drop cap box (or invisible hit area on rule 1 when None) */}
            <g data-link="dropCap">
              {dropMode === 'none' ? (
                <HitArea
                  r={{
                    x: sx(
                      openingTA.x +
                        (rtlText ? openingTA.w - RULE_INSET_MM - 16 : RULE_INSET_MM),
                    ),
                    y: sy(openingTA.y + bodyTopMm + 2),
                    w: 16 * s,
                    h: 16 * s,
                  }}
                  band={8}
                  inside
                />
              ) : (
                <>
                  <SolidBlock
                    r={{
                      x: sx(openingTA.x + capBoxXMm),
                      y: sy(openingTA.y + capBoxYMm),
                      w: capSideMm * s,
                      h: capSideMm * s,
                    }}
                    linked={dropCapLinked}
                    testId="book-preview-drop-cap"
                  />
                  {dropMode === 'woodcut_images' && (
                    <SolidBlock
                      r={{
                        x: sx(openingTA.x + capBoxXMm + 1.2),
                        y: sy(openingTA.y + capBoxYMm + 1.2),
                        w: Math.max(2, (capSideMm - 2.4) * s),
                        h: Math.max(2, (capSideMm - 2.4) * s),
                      }}
                      linked={dropCapLinked}
                      testId="book-preview-drop-cap-woodcut"
                    />
                  )}
                  <HitArea
                    r={{
                      x: sx(openingTA.x + capBoxXMm),
                      y: sy(openingTA.y + capBoxYMm),
                      w: capSideMm * s,
                      h: capSideMm * s,
                    }}
                    band={8}
                    inside
                  />
                </>
              )}
            </g>

            {/* Opening paragraph rules */}
            <g data-link="textFlow">
              {ruleLines.map((rl, idx) => (
                <line
                  key={idx}
                  x1={sx(openingTA.x + rl.x1Mm)}
                  y1={sy(openingTA.y + rl.yMm)}
                  x2={sx(openingTA.x + rl.x2Mm)}
                  y2={sy(openingTA.y + rl.yMm)}
                  stroke={
                    textFlowLinked || (dropMode === 'none' && idx === 0 && dropCapLinked)
                      ? PAPER_ACCENT
                      : PAGE_INK
                  }
                  strokeWidth={textFlowLinked ? 1.5 : 1.2}
                />
              ))}
              <HitArea
                r={{
                  x: sx(openingTA.x + RULE_INSET_MM),
                  y: sy(openingTA.y + bodyTopMm + 2),
                  w: (openingTA.w - 2 * RULE_INSET_MM) * s,
                  h: (ruleCount * PITCH_MM + 6) * s,
                }}
                band={6}
                inside
              />
            </g>
          </g>
        </g>

        {/* Static closing line along TA bottom so clipped block always closes cleanly */}
        <line
          x1={taBox.x}
          y1={taBox.y + taBox.h}
          x2={taBox.x + taBox.w}
          y2={taBox.y + taBox.h}
          stroke={bodyLinked ? PAPER_ACCENT : PAGE_INK}
          strokeWidth={bodyLinked ? 1.6 : 1.1}
        />

        {renderHeaderAndFolio(openingTA, openingIsVerso, !isSamePage, openingFolio)}
      </g>
    );
  };

  // Body Spread view
  const renderBodySpreadView = () => {
    const rBox = { x: sx(rectoTA.x), y: sy(rectoTA.y), w: rectoTA.w * s, h: rectoTA.h * s };
    const clipId = `bo-body-clip-${clipUid}`;
    const hasOrnament = Boolean(layout.scene_break_asset);
    const ornH = layout.scene_break_height_mm ?? bounds.scene_break_height_mm.default;
    const zoneH = hasOrnament ? ornH + 8 : 16;
    const zoneTopMm = rectoTA.y + BREAK_SPLIT_MM;
    const blockBShiftMm = BREAK_SPLIT_MM + zoneH;
    const sbLinked = isPreviewLinkActive(linked, 'sceneBreak');
    const tfLinked = isPreviewLinkActive(linked, 'textFlow');

    const drawPair = (topMm: number, shortSecond: boolean) =>
      [0, 1].map((idx) => {
        const full = rectoTA.w - 2 * RULE_INSET_MM;
        const len = shortSecond && idx === 1 ? full * 0.6 : full;
        const x1 = rtlText
          ? rectoTA.x + rectoTA.w - RULE_INSET_MM - len
          : rectoTA.x + RULE_INSET_MM;
        return (
          <line
            key={idx}
            x1={sx(x1)}
            y1={sy(topMm + idx * PITCH_MM)}
            x2={sx(x1 + len)}
            y2={sy(topMm + idx * PITCH_MM)}
            stroke={tfLinked ? PAPER_ACCENT : PAGE_INK}
            strokeWidth={tfLinked ? 1.5 : 1.2}
          />
        );
      });

    return (
      <g>
        {renderRunningPage(versoTA, true, 12)}

        {/* Recto page with Block A, Scene Break zone, and gliding Block B */}
        <DottedBlock r={rBox} />
        <SolidBlock
          r={{ x: rBox.x, y: rBox.y, w: rBox.w, h: BREAK_SPLIT_MM * s }}
          linked={false}
        />
        <g data-link="textFlow">{drawPair(rectoTA.y + BREAK_SPLIT_MM - 12, true)}</g>

        {/* Scene break zone */}
        <g data-link="sceneBreak">
          {hasOrnament ? (
            ornamentUrl ? (
              <image
                href={ornamentUrl}
                x={sx(rectoTA.x + rectoTA.w / 2 - Math.min(100, rectoTA.w - 8) / 2)}
                y={sy(zoneTopMm + (zoneH - ornH) / 2)}
                width={Math.min(100, rectoTA.w - 8) * s}
                height={ornH * s}
                preserveAspectRatio="xMidYMid meet"
                data-testid="book-preview-ornament-img"
              />
            ) : (
              <DottedBlock
                r={{
                  x: sx(rectoTA.x + rectoTA.w / 2 - 20),
                  y: sy(zoneTopMm + (zoneH - ornH) / 2),
                  w: 40 * s,
                  h: ornH * s,
                }}
                stroke={sbLinked ? PAPER_ACCENT : PAGE_INK_2}
              />
            )
          ) : (
            layout.scene_break_glyph.trim().length > 0 && (
              <text
                x={sx(rectoTA.x + rectoTA.w / 2)}
                y={sy(zoneTopMm + zoneH / 2)}
                textAnchor="middle"
                dominantBaseline="central"
                fontFamily={LABEL_FONT}
                fontSize={9}
                fontWeight={500}
                fill={sbLinked ? PAPER_ACCENT : PAGE_INK}
              >
                {layout.scene_break_glyph.trim()}
              </text>
            )
          )}
          {sbLinked && (
            <rect
              x={rBox.x + 2}
              y={sy(zoneTopMm) + 1}
              width={rBox.w - 4}
              height={Math.max(10, zoneH * s - 2)}
              fill="none"
              stroke={PAPER_ACCENT}
              strokeWidth={1.4}
              strokeDasharray="3 2"
            />
          )}
          <HitArea
            r={{ x: rBox.x, y: sy(zoneTopMm), w: rBox.w, h: Math.max(12, zoneH * s) }}
            band={8}
            inside
          />
        </g>

        <defs>
          <clipPath id={clipId}>
            <rect x={rBox.x - 1} y={rBox.y - 1} width={rBox.w + 2} height={rBox.h + 2} />
          </clipPath>
        </defs>
        <g clipPath={`url(#${clipId})`}>
          <g className={styles.previewGlide} style={glide(0, blockBShiftMm * s)}>
            <SolidBlock r={{ x: rBox.x, y: rBox.y, w: rBox.w, h: rBox.h }} linked={false} />
            <g data-link="textFlow">{drawPair(rectoTA.y + 6, false)}</g>
          </g>
        </g>
        <line
          x1={rBox.x}
          y1={rBox.y + rBox.h}
          x2={rBox.x + rBox.w}
          y2={rBox.y + rBox.h}
          stroke={PAGE_INK}
          strokeWidth={1.1}
        />

        {renderHeaderAndFolio(rectoTA, false, false, 13)}
      </g>
    );
  };

  // Pages view (Title, Contents, End leaves in reading order)
  const renderPagesView = () => {
    const aspect = tw / th;
    const contentsH = Math.max(120, viewH - 32.8);
    const contentsW = Math.min(STAGE_W * 0.48, contentsH * aspect);
    const sideH = contentsH * 0.497;
    const sideW = contentsW * 0.497;
    const gap = 10;
    const totalW = sideW + gap + contentsW + gap + sideW;
    const startX = (STAGE_W - totalW) / 2;
    const contentsY = (viewH - contentsH) / 2;
    const sideY = (viewH - sideH) / 2;

    const firstX = startX;
    const midX = startX + sideW + gap;
    const lastX = midX + contentsW + gap;
    const titleX = rtlBinding ? lastX : firstX;
    const endX = rtlBinding ? firstX : lastX;

    const bindingLinked = isPreviewLinkActive(linked, 'binding');
    const titleLinked = isPreviewLinkActive(linked, 'titlePage', ['binding']);
    const tocLinked = isPreviewLinkActive(linked, 'toc', ['binding']);
    const tocTitleLinked = isPreviewLinkActive(linked, 'tocTitle');
    const tocEntriesLinked = isPreviewLinkActive(linked, 'tocStyle', ['tocDepth', 'textFlow']);
    const endLinked = isPreviewLinkActive(linked, 'endPage', ['binding']);

    const renderLeafShell = (
      x: number,
      y: number,
      w: number,
      h: number,
      on: boolean,
      offLabel: string,
      isAccented: boolean,
    ) =>
      on ? (
        <rect
          x={x}
          y={y}
          width={w}
          height={h}
          rx={2}
          fill={PAPER}
          stroke={isAccented ? PAPER_ACCENT : PAPER_RULE}
          strokeWidth={isAccented ? 1.6 : 1.1}
        />
      ) : (
        <>
          <rect
            x={x}
            y={y}
            width={w}
            height={h}
            rx={2}
            fill="none"
            stroke={isAccented ? PAPER_ACCENT : BENCH_INK_2}
            strokeWidth={1.4}
            strokeDasharray="0.1 3.2"
            strokeLinecap="round"
          />
          <text
            x={x + w / 2}
            y={y + h / 2}
            textAnchor="middle"
            dominantBaseline="central"
            fontFamily={LABEL_FONT}
            fontSize={7.5}
            fontWeight={500}
            fill={isAccented ? PAPER_ACCENT : BENCH_INK_2}
          >
            {offLabel}
          </text>
        </>
      );

    // Title leaf content
    const resolvedTitle = titlePageLines?.title || t('typeset.titlePage');
    const wrappedTitle = wrapTitleLines(resolvedTitle, 14, 3);
    const titleSubtitle = titlePageLines?.subtitle ? cutText(titlePageLines.subtitle, 22) : null;
    const titleAuthor = titlePageLines?.author ? cutText(titlePageLines.author, 20) : null;

    // Contents leaf entries
    // mirrors crates/quire-core/src/typeset/markup/mod.rs (TOC Classic & Compact dotted leaders vs Clean)
    const compactToc = toc.style === 'compact';
    const hasLeaders = toc.style !== 'clean';
    const maxRows = compactToc ? 10 : 8;
    const rowPitch = compactToc ? 17 : 22;
    const rowFontSize = compactToc ? 8.1 : 8.6;
    const hasOverflow = tocPreview.length > maxRows;
    const shownEntries = hasOverflow ? tocPreview.slice(0, maxRows - 1) : tocPreview.slice(0, maxRows);
    const overflowCount = tocPreview.length - shownEntries.length;

    const endLabel = cutText(layout.end_page_title?.trim() || t('bookOpt.endPageLabel'), 16);

    return (
      <g>
        {/* Title leaf */}
        <g data-link="titlePage">
          {renderLeafShell(
            titleX,
            sideY,
            sideW,
            sideH,
            layout.include_title_page,
            t('typeset.titlePage'),
            titleLinked || bindingLinked,
          )}
          {layout.include_title_page &&
            (layout.title_page_asset && titleArtUrl ? (
              <image
                href={titleArtUrl}
                x={titleX + 2}
                y={sideY + 2}
                width={sideW - 4}
                height={sideH - 4}
                preserveAspectRatio="xMidYMid meet"
                data-testid="book-preview-title-art"
              />
            ) : (
              <g>
                {wrappedTitle.map((line, i) => (
                  <text
                    key={i}
                    x={titleX + sideW / 2}
                    y={sideY + sideH * 0.36 + (i - (wrappedTitle.length - 1) / 2) * 10}
                    textAnchor="middle"
                    dominantBaseline="central"
                    fontFamily={LABEL_FONT}
                    fontSize={8}
                    fontWeight={600}
                    fill={titleLinked ? PAPER_ACCENT : PAGE_INK}
                  >
                    {line}
                  </text>
                ))}
                {titleSubtitle && (
                  <text
                    x={titleX + sideW / 2}
                    y={sideY + sideH * 0.57}
                    textAnchor="middle"
                    dominantBaseline="central"
                    fontFamily={LABEL_FONT}
                    fontSize={6.5}
                    fill={PAGE_INK_2}
                  >
                    {titleSubtitle}
                  </text>
                )}
                <line
                  x1={titleX + sideW / 2 - 12}
                  y1={sideY + sideH * 0.66}
                  x2={titleX + sideW / 2 + 12}
                  y2={sideY + sideH * 0.66}
                  stroke={PAPER_RULE}
                  strokeWidth={1}
                />
                {titleAuthor && (
                  <text
                    x={titleX + sideW / 2}
                    y={sideY + sideH * 0.77}
                    textAnchor="middle"
                    dominantBaseline="central"
                    fontFamily={LABEL_FONT}
                    fontSize={7}
                    fill={PAGE_INK_2}
                  >
                    {titleAuthor}
                  </text>
                )}
              </g>
            ))}
          <HitArea r={{ x: titleX, y: sideY, w: sideW, h: sideH }} band={6} inside />
        </g>

        {/* Contents leaf */}
        <g data-link="toc" data-testid="book-preview-toc-leaf">
          {renderLeafShell(
            midX,
            contentsY,
            contentsW,
            contentsH,
            toc.enabled,
            t('typeset.toc'),
            tocLinked || bindingLinked,
          )}
          {toc.enabled ? (
            <>
              <g data-link="tocTitle">
                <text
                  x={midX + contentsW / 2}
                  y={contentsY + 22}
                  textAnchor="middle"
                  dominantBaseline="central"
                  fontFamily={LABEL_FONT}
                  fontSize={9}
                  fontWeight={600}
                  fill={tocTitleLinked ? PAPER_ACCENT : PAGE_INK}
                >
                  {cutText(toc.title.trim() || t('bookOpt.previewTocHeading'), 22)}
                </text>
                <line
                  x1={midX + 20}
                  y1={contentsY + 30}
                  x2={midX + contentsW - 20}
                  y2={contentsY + 30}
                  stroke={tocTitleLinked ? PAPER_ACCENT : PAPER_RULE}
                  strokeWidth={1}
                />
                <HitArea r={{ x: midX + 6, y: contentsY + 8, w: contentsW - 12, h: 28 }} band={6} inside />
              </g>
              <g data-link="tocStyle">
                {shownEntries.map((entry, idx) => {
                  const y = contentsY + 48 + idx * rowPitch;
                  const indent = Math.max(0, entry.level - 1) * 10;
                  const titleXPos = rtlText ? midX + contentsW - 14 - indent : midX + 14 + indent;
                  const pageXPos = rtlText ? midX + 14 : midX + contentsW - 14;
                  const titleText = cutText(entry.title, 24);
                  const pageText = entry.exact
                    ? String(entry.page)
                    : t('bookOpt.previewPageEst', { page: entry.page });
                  const approxTitleW = Math.min(contentsW - 46 - indent, titleText.length * rowFontSize * 0.52);
                  const leaderStart = rtlText ? pageXPos + 16 : titleXPos + approxTitleW + 4;
                  const leaderEnd = rtlText ? titleXPos - approxTitleW - 4 : pageXPos - 16;

                  return (
                    <g key={`${entry.node_id}-${idx}`}>
                      <text
                        x={titleXPos}
                        y={y}
                        textAnchor={rtlText ? 'end' : 'start'}
                        dominantBaseline="central"
                        fontFamily={LABEL_FONT}
                        fontSize={rowFontSize}
                        fontWeight={entry.is_divider ? 700 : 400}
                        fill={tocEntriesLinked ? PAPER_ACCENT : PAGE_INK}
                      >
                        {titleText}
                      </text>
                      {hasLeaders && leaderEnd > leaderStart + 6 && (
                        <line
                          x1={leaderStart}
                          y1={y + 2}
                          x2={leaderEnd}
                          y2={y + 2}
                          stroke={tocEntriesLinked ? PAPER_ACCENT : PAGE_INK_2}
                          strokeWidth={1.1}
                          strokeDasharray="0.1 3.2"
                          strokeLinecap="round"
                        />
                      )}
                      <text
                        x={pageXPos}
                        y={y}
                        textAnchor={rtlText ? 'start' : 'end'}
                        dominantBaseline="central"
                        fontFamily={LABEL_FONT}
                        fontSize={rowFontSize}
                        fontWeight={600}
                        fill={tocEntriesLinked ? PAPER_ACCENT : PAGE_INK}
                      >
                        {pageText}
                      </text>
                    </g>
                  );
                })}
                {hasOverflow && (
                  <text
                    x={midX + contentsW / 2}
                    y={contentsY + 48 + shownEntries.length * rowPitch}
                    textAnchor="middle"
                    dominantBaseline="central"
                    fontFamily={LABEL_FONT}
                    fontSize={rowFontSize}
                    fill={PAGE_INK_2}
                  >
                    {t('bookOpt.previewMoreEntries', { count: overflowCount })}
                  </text>
                )}
                <HitArea
                  r={{ x: midX + 6, y: contentsY + 38, w: contentsW - 12, h: contentsH - 44 }}
                  band={6}
                  inside
                />
              </g>
            </>
          ) : (
            <HitArea r={{ x: midX, y: contentsY, w: contentsW, h: contentsH }} band={6} inside />
          )}
        </g>

        {/* End leaf */}
        <g data-link="endPage">
          {renderLeafShell(
            endX,
            sideY,
            sideW,
            sideH,
            Boolean(layout.include_end_page),
            t('bookOpt.endPageLabel'),
            endLinked || bindingLinked,
          )}
          {layout.include_end_page &&
            (layout.end_page_asset && endArtUrl ? (
              <image
                href={endArtUrl}
                x={endX + 2}
                y={sideY + 2}
                width={sideW - 4}
                height={sideH - 4}
                preserveAspectRatio="xMidYMid meet"
                data-testid="book-preview-end-art"
              />
            ) : (
              <g>
                <text
                  x={endX + sideW / 2}
                  y={sideY + sideH * 0.46}
                  textAnchor="middle"
                  dominantBaseline="central"
                  fontFamily={LABEL_FONT}
                  fontSize={7}
                  fill={endLinked ? PAPER_ACCENT : PAGE_INK_2}
                >
                  {endLabel}
                </text>
                <line
                  x1={endX + sideW / 2 - 12}
                  y1={sideY + sideH * 0.56}
                  x2={endX + sideW / 2 + 12}
                  y2={sideY + sideH * 0.56}
                  stroke={PAPER_RULE}
                  strokeWidth={1}
                />
              </g>
            ))}
          <HitArea r={{ x: endX, y: sideY, w: sideW, h: sideH }} band={6} inside />
        </g>
      </g>
    );
  };

  const notToScaleChip = (
    <span
      className={styles.notToScaleChip}
      role="note"
      tabIndex={0}
      data-q-tip={notToScaleTip}
      data-testid="book-options-preview-fidelity"
    >
      {t('impose.preview.notToScale')}
    </span>
  );

  return (
    <QPreviewStage<BookPreviewTab>
      className={optStyles.bookOptPreviewPane}
      stageClassName={styles.bookOptPreviewStage}
      testId="book-options-preview"
      stageTestId="book-options-preview-stage"
      pending={pending}
      pendingLabel={t('status.updating')}
      collapsed={isCollapsed}
      cornerExtra={narrowPreview ? notToScaleChip : undefined}
      stageProps={{
        ...stageHandlers,
        'data-active-link': linked ?? undefined,
      } as React.HTMLAttributes<HTMLDivElement>}
      viewSwitch={{
        value: mode,
        onChange: onModeChange,
        ariaLabel: t('bookOpt.previewModeAria'),
        testId: 'book-preview-mode',
        linkedValue: offViewLinkedTab,
        options: [
          {
            value: 'chapter',
            label: t('bookOpt.previewChapter'),
            icon: <FileText size={15} />,
            testId: 'book-preview-chapter',
          },
          {
            value: 'body',
            label: t('bookOpt.previewBody'),
            icon: <BookOpen size={15} />,
            testId: 'book-preview-body',
          },
          {
            value: 'pages',
            label: t('bookOpt.previewPages'),
            icon: <StackedPages size={15} />,
            testId: 'book-preview-toc',
          },
        ],
      }}
      headerEnd={
        <>
          {!narrowPreview && notToScaleChip}
          {narrowPreview && (
            <QButton
              variant="ghost"
              size="xs"
              icon={isCollapsed ? <ChevronDown size={14} /> : <ChevronUp size={14} />}
              ariaLabel={isCollapsed ? t('bookOpt.showPreview') : t('bookOpt.hidePreview')}
              title={isCollapsed ? t('bookOpt.showPreview') : t('bookOpt.hidePreview')}
              pressed={!isCollapsed}
              testId="btn-toggle-options-preview"
              className={optStyles.bookOptPreviewToggle}
              onClick={() => setCollapsed((v) => !v)}
            />
          )}
        </>
      }
    >
      <svg
        viewBox={`0 0 ${STAGE_W} ${viewH}`}
        className={styles.previewSvg}
        role="img"
        aria-label={t('bookOpt.previewLabel')}
        data-testid="book-options-preview-svg"
        data-mode={mode}
      >
        {mode !== 'pages' ? (
          <>
            {/* Open-book flat paper surface & fold */}
            <g data-link="binding">
              <rect
                x={STAGE_PAD}
                y={STAGE_PAD}
                width={spreadW * s}
                height={th * s}
                rx={2}
                fill={PAPER}
                stroke={isPreviewLinkActive(linked, 'binding') ? PAPER_ACCENT : PAPER_RULE}
                strokeWidth={isPreviewLinkActive(linked, 'binding') ? 1.6 : 1.1}
              />
              <line
                x1={sx(tw)}
                y1={STAGE_PAD - 4}
                x2={sx(tw)}
                y2={STAGE_PAD + th * s + 4}
                stroke={PAPER_ACCENT}
                strokeWidth={1.1}
                strokeDasharray="4 2.5"
                aria-hidden="true"
              />
              <HitArea
                r={{ x: sx(tw) - 7, y: STAGE_PAD, w: 14, h: th * s }}
                band={6}
                inside
              />
            </g>
            {mode === 'chapter' ? renderChapterView() : renderBodySpreadView()}
          </>
        ) : (
          renderPagesView()
        )}
      </svg>
    </QPreviewStage>
  );
}
