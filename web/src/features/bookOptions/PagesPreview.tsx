import type { LayoutSpec, TitlePageLines, TocConfig, TocPreviewEntry } from '@/client/types';
import {
  BENCH_INK_2,
  HitArea,
  LABEL_FONT,
  PAGE_INK,
  PAGE_INK_2,
  PAPER,
  PAPER_ACCENT,
  PAPER_RULE,
  STAGE_W,
} from '@/features/imposeOptions/imposePreviewStage';
import { useAssetObjectUrl } from '@/features/useAssetObjectUrl';
import { useI18n } from '@/i18n';
import { isPreviewLinkActive } from '@/ui';
import { type BookPreviewLink, cutText, wrapTitleLines } from './bookOptionsModel';

export interface PagesPreviewProps {
  layout: LayoutSpec;
  toc: TocConfig;
  tocPreview: readonly TocPreviewEntry[];
  titlePageLines: TitlePageLines | null;
  linked: BookPreviewLink | null;
  /** Stage height in stage units. */
  viewH: number;
}

/** Pages view: Title, Contents, and End leaves in reading order. */
export function PagesPreview({ layout, toc, tocPreview, titlePageLines, linked, viewH }: PagesPreviewProps) {
  const { t } = useI18n();
  const titleArtUrl = useAssetObjectUrl(layout.title_page_asset ?? null, 'pages');
  const endArtUrl = useAssetObjectUrl(layout.end_page_asset ?? null, 'pages');
  const tw = Math.max(60, layout.trim_width_mm);
  const th = Math.max(80, layout.trim_height_mm);
  const rtlBinding = layout.page_direction === 'rtl';
  const rtlText = layout.text_direction === 'rtl';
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
}
