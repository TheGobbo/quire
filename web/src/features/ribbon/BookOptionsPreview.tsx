import { ChevronDown, ChevronUp } from '@/ui/icons';
import { useRef, useState } from 'react';
import type {
  LayoutSpec,
  NodeSummary,
  StructureReport,
  TocConfig,
  TocPreviewEntry,
} from '@/client/types';
import studioStyles from '@/components/studio.module.css';
import styles from './OptionsDialog.module.css';
import { useAssetObjectUrl } from '@/features/useAssetObjectUrl';
import { type MessageKey, useI18n } from '@/i18n';
import {
  matchesMedia,
  QBadge,
  QButton,
  QSegmentedControl,
  useHorizontalScrollEdges,
  useMediaQuery,
} from '@/ui';

export type BookPreviewTab = 'chapter' | 'body' | 'toc';

/** The preview's body face: the app's serif stack, the closest stand-in for the book font. */
const SERIF = 'var(--q-font-serif)';

const TOC_STYLE_SHORT_KEYS: Record<string, MessageKey> = {
  classic: 'bookOpt.tocStyleShortClassic',
  clean: 'bookOpt.tocStyleShortClean',
  compact: 'bookOpt.tocStyleShortCompact',
};

export function hasBookContainers(nodes: NodeSummary[]): boolean {
  return nodes.some((n) => n.children.length > 0);
}

function truncateEllipsis(text: string, maxChars: number): string {
  return text.length > maxChars ? `${text.slice(0, maxChars - 1).trimEnd()}…` : text;
}

function wrapSvgTitle(title: string, fallback: string, maxCharsPerLine = 16): string[] {
  const words = title.trim().split(/\s+/).filter(Boolean);
  if (words.length === 0) return [fallback];
  const lines: string[] = [];
  let cur = '';
  for (const w of words) {
    const next = cur ? `${cur} ${w}` : w;
    if (next.length <= maxCharsPerLine || !cur) {
      cur = next;
    } else {
      lines.push(cur);
      cur = w;
      if (lines.length === 2) break;
    }
  }
  if (cur && lines.length < 3) lines.push(cur);
  return lines.map((l) => truncateEllipsis(l, maxCharsPerLine + 2));
}

/**
 * Large, high-contrast live Spread & Table-of-Contents preview inside Book Options.
 * TOC entries, the first chapter's title, and its folios come from the core's `toc_preview`
 * (exact once compiled, estimated before). The page drawings themselves are schematic.
 */
export function BookOptionsPreview({
  layout,
  toc,
  tocPreview,
  structure,
  mode,
  onModeChange,
}: {
  layout: LayoutSpec;
  toc: TocConfig;
  tocPreview: TocPreviewEntry[];
  structure: StructureReport | null;
  mode: BookPreviewTab;
  onModeChange: (next: BookPreviewTab) => void;
}) {
  const { t } = useI18n();
  const chipsRef = useRef<HTMLDivElement | null>(null);
  const chipEdges = useHorizontalScrollEdges(
    chipsRef,
    `${layout.page_direction}:${layout.text_direction}:${layout.running_headers}:${layout.include_title_page}:${layout.include_end_page}:${toc.enabled}:${toc.style}:${toc.depth}:${layout.drop_cap.mode}`,
  );
  const ornamentUrl = useAssetObjectUrl(layout.scene_break_asset, 'ornaments');
  const titleArtUrl = useAssetObjectUrl(layout.title_page_asset, 'pages');

  const isPageRtl = layout.page_direction === 'rtl';
  const isTextRtl = layout.text_direction === 'rtl';
  const showPrevTail = layout.chapter_start === 'same_page';
  const pageLabel = (page: number, exact: boolean) =>
    exact ? String(page) : t('bookOpt.previewPageEst', { page });
  const tocEntries = tocPreview.slice(0, 8);
  const isTocExact = tocPreview.length > 0 && tocPreview.every((e) => e.exact);
  const firstChapter = tocPreview.find((e) => !e.is_divider);
  const chapterHeading = firstChapter
    ? truncateEllipsis(firstChapter.title, 20)
    : t('bookOpt.previewChapterHeading');

  const ornamentHeightMm = layout.scene_break_height_mm ?? 10;
  const ornamentSvgH = Math.max(
    8,
    Math.min(48, (ornamentHeightMm / Math.max(80, layout.trim_height_mm)) * 244),
  );

  const headingAlign =
    layout.chapter_heading_style === 'left'
      ? isTextRtl
        ? 'end'
        : 'start'
      : 'middle';
  const headingX = (pageX: number) =>
    layout.chapter_heading_style === 'left'
      ? isTextRtl
        ? pageX + 148
        : pageX + 20
      : pageX + 84;

  // Map chapter_top_space_mm (0..60) visibly onto page Y (48..92).
  const topOffset = Math.round(Math.max(0, Math.min(44, layout.chapter_top_space_mm * 0.9)));
  const breakOffset = Math.round(Math.max(4, Math.min(26, layout.chapter_break_space_mm * 0.9)));

  const PAPER = 'var(--q-bg-paper)';
  const PAPER_TINT = 'var(--q-paper-tint)';
  const PAPER_STROKE = 'var(--q-paper-border)';
  const INK = 'var(--q-paper-ink)';
  const INK_SUB = 'var(--q-paper-ink-secondary)';
  const INK_FAINT = 'var(--q-paper-ink-muted)';
  const ACCENT = 'var(--q-accent-fill)';
  const RULE = 'var(--q-paper-rule)';
  const SPINE = 'var(--q-paper-spine)';

  const authorHeader = truncateEllipsis(
    structure?.authors?.[0] || structure?.title || t('bookOpt.previewAuthor'),
    22,
  );
  const chapterHeader = truncateEllipsis(
    structure?.title || t('bookOpt.previewChapterHeading'),
    22,
  );

  const renderSceneBreak = (pageX: number, centerY: number) => {
    if (layout.scene_break_asset) {
      if (ornamentUrl) {
        return (
          <image
            href={ornamentUrl}
            x={pageX + 24}
            y={centerY - ornamentSvgH / 2}
            width={120}
            height={ornamentSvgH}
            preserveAspectRatio="xMidYMid meet"
            data-testid="book-preview-ornament-img"
          />
        );
      }
      return (
        <text
          x={pageX + 84}
          y={centerY + 3}
          textAnchor="middle"
          fontSize={9.5}
          fill={ACCENT}
          fontFamily={SERIF}
        >
          ✦ {truncateEllipsis(layout.scene_break_asset, 14)} ✦
        </text>
      );
    }
    return (
      <text
        x={pageX + 84}
        y={centerY + 4}
        textAnchor="middle"
        fontSize={12}
        fill={ACCENT}
        fontFamily={SERIF}
      >
        {layout.scene_break_glyph.trim() || '* * *'}
      </text>
    );
  };

  const renderSpreadPage = (
    side: 'left' | 'right',
    pageNum: number,
    hasChapter: boolean,
    isBlank: boolean,
    showBodyBreak = false,
    folio = String(pageNum),
  ) => {
    const x = side === 'left' ? 14 : 196;
    const isOuterLeft = side === 'left';
    const isEven = pageNum % 2 === 0;
    const isTopOuter = layout.page_number_position === 'top_outer';
    const folioX =
      layout.page_number_position === 'bottom_center'
        ? x + 84
        : isOuterLeft
          ? x + 22
          : x + 146;
    const folioY = isTopOuter && !hasChapter ? 30 : 244;
    const headerAlign: 'start' | 'end' = isOuterLeft ? 'start' : 'end';
    const headerTextX = isTopOuter
      ? isOuterLeft
        ? x + 146
        : x + 22
      : isOuterLeft
        ? x + 20
        : x + 148;
    const headerAnchor: 'start' | 'end' = isTopOuter
      ? isOuterLeft
        ? 'end'
        : 'start'
      : headerAlign;
    const titleY = showPrevTail ? 64 + breakOffset : 48 + topOffset;
    const bodyY = titleY + (layout.chapter_heading_style === 'ornamental' ? 24 : 16);
    const hasDropCap = layout.drop_cap.mode !== 'none';
    const dcLines =
      layout.drop_cap.mode === 'none' ? 0 : Math.max(2, Math.min(5, layout.drop_cap.lines));
    const dcGapPx =
      layout.drop_cap.mode === 'none'
        ? 0
        : Math.round(Math.max(2, Math.min(20, layout.drop_cap.gap_mm * 2.5)));
    const dcFont =
      layout.drop_cap.mode === 'typographic' && layout.drop_cap.font_family
        ? `"${layout.drop_cap.font_family}", ${SERIF}`
        : SERIF;

    return (
      <g key={`${side}-${pageNum}`}>
        <rect
          x={x}
          y={10}
          width={168}
          height={244}
          rx={3}
          fill={PAPER}
          stroke={PAPER_STROKE}
          strokeWidth={1.2}
        />
        {isBlank ? (
          <text
            x={x + 84}
            y={134}
            textAnchor="middle"
            fontSize={12}
            fill={INK_FAINT}
            fontStyle="italic"
            fontFamily={SERIF}
          >
            {t('bookOpt.previewBlankVerso')}
          </text>
        ) : (
          <>
            {layout.running_headers && !hasChapter && (
              <g data-testid={`book-preview-running-header-${side}`}>
                <text
                  x={headerTextX}
                  y={30}
                  textAnchor={headerAnchor}
                  fontSize={8.2}
                  fontStyle="italic"
                  fill={INK_SUB}
                  fontFamily={SERIF}
                >
                  {isEven ? authorHeader : chapterHeader}
                </text>
                <line x1={x + 20} y1={36} x2={x + 148} y2={36} stroke={RULE} strokeWidth={0.8} />
              </g>
            )}

            <text
              x={isTopOuter && hasChapter ? x + 84 : folioX}
              y={folioY}
              textAnchor="middle"
              fontSize={10}
              fontWeight={600}
              fill={INK}
              fontFamily={SERIF}
            >
              {folio}
            </text>

            {hasChapter ? (
              <>
                {showPrevTail && (
                  <g fill={INK_FAINT} opacity={0.6}>
                    <rect x={x + 20} y={44} width={128} height={3.5} rx={1.5} />
                    <rect x={x + 20} y={53} width={88} height={3.5} rx={1.5} />
                  </g>
                )}

                <text
                  x={headingX(x)}
                  y={titleY}
                  textAnchor={headingAlign}
                  fontSize={14}
                  fontWeight={700}
                  fill={INK}
                  fontFamily={SERIF}
                >
                  {chapterHeading}
                </text>

                {layout.chapter_heading_style === 'ornamental' && (
                  <g>
                    <line x1={x + 48} y1={titleY + 8} x2={x + 76} y2={titleY + 8} stroke={ACCENT} strokeWidth={1.1} />
                    <circle cx={x + 84} cy={titleY + 8} r={2} fill={ACCENT} />
                    <line x1={x + 92} y1={titleY + 8} x2={x + 120} y2={titleY + 8} stroke={ACCENT} strokeWidth={1.1} />
                  </g>
                )}

                {hasDropCap ? (
                  <>
                    {layout.drop_cap.mode === 'woodcut_images' ? (
                      <g>
                        <rect
                          x={x + 20}
                          y={bodyY}
                          width={dcLines * 10}
                          height={dcLines * 10}
                          rx={2}
                          fill={PAPER_TINT}
                          stroke={ACCENT}
                          strokeWidth={1.4}
                        />
                        <text
                          x={x + 20 + dcLines * 5}
                          y={bodyY + dcLines * 6.7}
                          textAnchor="middle"
                          fontSize={dcLines * 6}
                          fontWeight={700}
                          fill={ACCENT}
                          fontFamily={SERIF}
                        >
                          O
                        </text>
                      </g>
                    ) : (
                      <text
                        x={x + 20}
                        y={bodyY + dcLines * 9.5}
                        fontSize={dcLines * 11.5}
                        fontWeight={700}
                        fill={ACCENT}
                        fontFamily={dcFont}
                      >
                        O
                      </text>
                    )}
                    <g fill={INK_SUB} opacity={0.78}>
                      {Array.from({ length: Math.min(5, dcLines + 2) }, (_, idx) => {
                        const beside = idx < dcLines;
                        const dx = beside ? dcLines * 10 + dcGapPx : 0;
                        const y = bodyY + 4 + idx * 10;
                        if (y > 218) return null;
                        return (
                          <rect
                            key={idx}
                            x={x + 20 + dx}
                            y={y}
                            width={Math.max(36, 128 - dx - (idx === dcLines + 1 ? 26 : 0))}
                            height={3.8}
                            rx={1.5}
                          />
                        );
                      })}
                    </g>
                  </>
                ) : (
                  <g fill={INK_SUB} opacity={0.78}>
                    {[0, 1, 2, 3].map((idx) => {
                      const y = bodyY + 4 + idx * 10;
                      if (y > 218) return null;
                      return (
                        <rect
                          key={idx}
                          x={x + (idx === 0 ? 30 : 20)}
                          y={y}
                          width={idx === 0 ? 118 : idx === 3 ? 96 : 128}
                          height={3.8}
                          rx={1.5}
                        />
                      );
                    })}
                  </g>
                )}

                {bodyY + 62 + ornamentSvgH / 2 < 224 && (
                  <>
                    {renderSceneBreak(x, bodyY + 62)}
                    <g fill={INK_SUB} opacity={0.74}>
                      {bodyY + 68 + ornamentSvgH / 2 < 222 && (
                        <rect
                          x={x + 20}
                          y={bodyY + 68 + ornamentSvgH / 2}
                          width={128}
                          height={3.8}
                          rx={1.5}
                        />
                      )}
                      {bodyY + 78 + ornamentSvgH / 2 < 226 && (
                        <rect
                          x={x + 20}
                          y={bodyY + 78 + ornamentSvgH / 2}
                          width={116}
                          height={3.8}
                          rx={1.5}
                        />
                      )}
                    </g>
                  </>
                )}
              </>
            ) : showBodyBreak ? (
              <>
                <g fill={INK_SUB} opacity={0.78}>
                  {[0, 1, 2, 3].map((row) => (
                    <rect
                      key={row}
                      x={x + (row === 0 ? 30 : 20)}
                      y={52 + row * 11}
                      width={row === 0 ? 118 : row === 3 ? 92 : 128}
                      height={3.8}
                      rx={1.5}
                    />
                  ))}
                </g>
                {renderSceneBreak(x, 128)}
                <g fill={INK_SUB} opacity={0.78}>
                  {[0, 1, 2, 3].map((row) => {
                    const y = Math.max(146, 134 + ornamentSvgH / 2) + row * 11;
                    if (y > 224) return null;
                    return (
                      <rect
                        key={row}
                        x={x + 20}
                        y={y}
                        width={row === 3 ? 86 : 128}
                        height={3.8}
                        rx={1.5}
                      />
                    );
                  })}
                </g>
              </>
            ) : (
              <g fill={INK_SUB} opacity={0.76}>
                {[0, 1, 2, 3, 4, 6, 7, 8, 9, 10, 11].map((row) => (
                  <rect
                    key={row}
                    x={x + (row === 0 || row === 6 ? 30 : 20)}
                    y={52 + row * 12}
                    width={row === 0 || row === 6 ? 118 : row === 4 || row === 11 ? 84 : 128}
                    height={3.8}
                    rx={1.5}
                  />
                ))}
              </g>
            )}
          </>
        )}
      </g>
    );
  };

  const renderTocPreview = () => {
    const entries =
      tocEntries.length > 0
        ? tocEntries.map((e) => ({
            label: e.title,
            page: pageLabel(e.page, e.exact),
            level: e.level,
            isPart: e.is_divider,
          }))
        : [{ label: t('bookOpt.previewChapterHeading'), page: '1', level: 1, isPart: false }];

    const rowStep = toc.style === 'compact' ? 17 : 22;
    const tocHeading = toc.title.trim() || t('bookOpt.previewTocHeading');
    const untitled = t('app.untitled');
    const titleLines = wrapSvgTitle(structure?.title || untitled, untitled, 15);
    const titleStartY = 122 - (titleLines.length - 1) * 8;
    const titlePageX = isPageRtl ? 196 : 14;
    const tocPageX = isPageRtl ? 14 : 196;

    return (
      <g>
        <rect
          x={titlePageX}
          y={10}
          width={168}
          height={244}
          rx={3}
          fill={PAPER}
          stroke={PAPER_STROKE}
          strokeWidth={1.2}
        />
        {layout.include_title_page ? (
          titleArtUrl ? (
            <image
              href={titleArtUrl}
              x={titlePageX + 2}
              y={12}
              width={164}
              height={240}
              preserveAspectRatio="xMidYMid meet"
            />
          ) : (
            <>
              {titleLines.map((line, i) => (
                <text
                  key={i}
                  x={titlePageX + 84}
                  y={titleStartY + i * 16}
                  textAnchor="middle"
                  fontSize={11.5}
                  fontWeight={700}
                  fill={INK}
                  fontFamily={SERIF}
                >
                  {line}
                </text>
              ))}
              <line
                x1={titlePageX + 54}
                y1={titleStartY + titleLines.length * 16 + 2}
                x2={titlePageX + 114}
                y2={titleStartY + titleLines.length * 16 + 2}
                stroke={RULE}
                strokeWidth={1}
              />
              <text
                x={titlePageX + 84}
                y={titleStartY + titleLines.length * 16 + 18}
                textAnchor="middle"
                fontSize={9}
                fill={INK_SUB}
                fontStyle="italic"
                fontFamily={SERIF}
              >
                {t('bookOpt.previewTitlePage')}
              </text>
            </>
          )
        ) : (
          <text
            x={titlePageX + 84}
            y={136}
            textAnchor="middle"
            fontSize={10.5}
            fill={INK_FAINT}
            fontStyle="italic"
            fontFamily={SERIF}
          >
            {t('bookOpt.previewTitleOff')}
          </text>
        )}

        <rect
          x={tocPageX}
          y={10}
          width={168}
          height={244}
          rx={3}
          fill={PAPER}
          stroke={PAPER_STROKE}
          strokeWidth={1.2}
        />
        <text
          x={tocPageX + 84}
          y={42}
          textAnchor="middle"
          fontSize={13}
          fontWeight={700}
          fill={INK}
          fontFamily={SERIF}
        >
          {truncateEllipsis(tocHeading, 22)}
        </text>
        <line x1={tocPageX + 26} y1={50} x2={tocPageX + 142} y2={50} stroke={RULE} strokeWidth={0.9} />

        {!toc.enabled ? (
          <text
            x={tocPageX + 84}
            y={136}
            textAnchor="middle"
            fontSize={11}
            fill={INK_FAINT}
            fontStyle="italic"
            fontFamily={SERIF}
          >
            {t('bookOpt.previewTocOff')}
          </text>
        ) : (
          entries.map((entry, idx) => {
            const y = 72 + idx * rowStep;
            if (y > 236) return null;
            const indent = (entry.level - 1) * 10;
            const isPart = entry.isPart;
            const fontSize = toc.style === 'compact' ? 8.1 : isPart ? 9.1 : 8.6;
            const label = truncateEllipsis(entry.label, 21 - Math.floor(indent / 4));
            const labelX = isTextRtl ? tocPageX + 154 - indent : tocPageX + 14 + indent;
            const pageX = isTextRtl ? tocPageX + 14 : tocPageX + 154;
            const leaderStart = isTextRtl
              ? tocPageX + 28
              : labelX + Math.min(96, label.length * 4.5 + 4);
            const leaderEnd = isTextRtl
              ? labelX - Math.min(96, label.length * 4.5 + 4)
              : tocPageX + 138;
            return (
              <g key={`${entry.label}-${idx}`}>
                <text
                  x={labelX}
                  y={y}
                  textAnchor={isTextRtl ? 'end' : 'start'}
                  fontSize={fontSize}
                  fontWeight={isPart ? 700 : 400}
                  fill={isPart ? INK : INK_SUB}
                  fontFamily={SERIF}
                >
                  {label}
                </text>
                {toc.style === 'classic' && leaderEnd - leaderStart > 8 && (
                  <line
                    x1={leaderStart}
                    y1={y - 2}
                    x2={leaderEnd}
                    y2={y - 2}
                    stroke={INK_FAINT}
                    strokeWidth={0.9}
                    strokeDasharray="1.5 3"
                  />
                )}
                <text
                  x={pageX}
                  y={y}
                  textAnchor={isTextRtl ? 'start' : 'end'}
                  fontSize={fontSize}
                  fontWeight={600}
                  fill={ACCENT}
                  fontFamily={SERIF}
                >
                  {entry.page}
                </text>
              </g>
            );
          })
        )}
        <line x1={189} y1={10} x2={189} y2={254} stroke={SPINE} strokeWidth={1.4} />
      </g>
    );
  };

  // The opening spread holds the first chapter's start page. An odd start is the recto, with
  // the verso before it (blank under a recto start or when the chapter opens the book). An even
  // start is the verso, with the next page beside it.
  const chPage = firstChapter?.page ?? 3;
  const chExact = firstChapter?.exact ?? true;
  const chapterIsRecto = chPage % 2 === 1;
  const versoNum = chapterIsRecto ? chPage - 1 : chPage;
  const rectoNum = chapterIsRecto ? chPage : chPage + 1;
  const verso = {
    num: versoNum,
    chapter: !chapterIsRecto,
    blank: chapterIsRecto && (layout.chapter_start === 'recto' || versoNum < 1),
    folio: pageLabel(versoNum, chExact),
  };
  const recto = {
    num: rectoNum,
    chapter: chapterIsRecto,
    blank: false,
    folio: pageLabel(rectoNum, chExact),
  };
  // A left-bound book puts the verso on the left, a right-bound book on the right.
  const [leftPage, rightPage] = isPageRtl ? [recto, verso] : [verso, recto];
  const bodyLeftNum = isPageRtl ? 5 : 4;
  const bodyRightNum = isPageRtl ? 4 : 5;
  const narrowPreview = useMediaQuery('(max-width: 900px)');
  const [collapsed, setCollapsed] = useState(() => matchesMedia('(max-height: 500px)'));
  const isCollapsed = narrowPreview && collapsed;

  return (
    <div
      className={styles.bookOptPreviewPane}
      data-testid="book-options-preview"
      data-collapsed={isCollapsed ? 'true' : undefined}
      data-agent-watch=""
    >
      <div className={styles.bookOptPreviewHeader}>
        <span className={styles.bookOptPreviewTitle}>
          <span className={styles.bookOptPreviewLabel}>{t('bookOpt.livePreview')}</span>
          {mode !== 'toc' ? (
            <QBadge
              tone="neutral"
              testId="book-options-preview-fidelity"
              title={t('bookOpt.previewSchematicTip')}
            >
              {t('bookOpt.previewSchematic')}
            </QBadge>
          ) : (
            toc.enabled &&
            !isTocExact && (
              <QBadge
                tone="neutral"
                testId="book-options-preview-fidelity"
                title={t('bookOpt.previewEstimatedTip')}
              >
                {t('bookOpt.previewEstimated')}
              </QBadge>
            )
          )}
        </span>
        <QSegmentedControl<BookPreviewTab>
          ariaLabel={t('bookOpt.previewModeAria')}
          value={mode}
          testId="book-options-preview-mode"
          onChange={onModeChange}
          options={[
            { value: 'chapter', label: t('bookOpt.previewChapter'), testId: 'book-preview-chapter' },
            { value: 'body', label: t('bookOpt.previewBody'), testId: 'book-preview-body' },
            { value: 'toc', label: t('bookOpt.previewToc'), testId: 'book-preview-toc' },
          ]}
        />
        {narrowPreview && (
          <QButton
            variant="ghost"
            size="xs"
            icon={isCollapsed ? <ChevronDown size={14} /> : <ChevronUp size={14} />}
            ariaLabel={isCollapsed ? t('bookOpt.showPreview') : t('bookOpt.hidePreview')}
            title={isCollapsed ? t('bookOpt.showPreview') : t('bookOpt.hidePreview')}
            pressed={!isCollapsed}
            testId="btn-toggle-options-preview"
            className={styles.bookOptPreviewToggle}
            onClick={() => setCollapsed((v) => !v)}
          />
        )}
      </div>

      <div className={styles.bookOptPreviewStage}>
        <svg
          viewBox="0 0 378 264"
          className={styles.bookOptSvgLarge}
          role="img"
          aria-label={t('bookOpt.previewLabel')}
        >
          <g style={{ filter: 'var(--q-paper-filter)' }}>
            {mode === 'toc' ? (
              renderTocPreview()
            ) : mode === 'body' ? (
              <>
                {renderSpreadPage('left', bodyLeftNum, false, false, false)}
                {renderSpreadPage('right', bodyRightNum, false, false, true)}
                <line x1={189} y1={10} x2={189} y2={254} stroke={SPINE} strokeWidth={1.4} />
              </>
            ) : (
              <>
                {renderSpreadPage(
                  'left',
                  leftPage.num,
                  leftPage.chapter,
                  leftPage.blank,
                  false,
                  leftPage.folio,
                )}
                {renderSpreadPage(
                  'right',
                  rightPage.num,
                  rightPage.chapter,
                  rightPage.blank,
                  false,
                  rightPage.folio,
                )}
                <line x1={189} y1={10} x2={189} y2={254} stroke={SPINE} strokeWidth={1.4} />
              </>
            )}
          </g>
        </svg>
      </div>

      <div
        ref={chipsRef}
        className={studioStyles.bookOptChips}
        data-q-preview-chips=""
        data-scroll-start={chipEdges.canScrollStart ? '' : undefined}
        data-scroll-end={chipEdges.canScrollEnd ? '' : undefined}
      >
        <QBadge tone="neutral">
          {isPageRtl ? t('bookOpt.chipBindingRtl') : t('bookOpt.chipBindingLtr')}
          {layout.text_direction !== layout.page_direction
            ? ` · ${t('bookOpt.chipTextDir', { dir: layout.text_direction.toUpperCase() })}`
            : ''}
        </QBadge>
        {layout.running_headers && <QBadge tone="neutral">{t('bookOpt.chipHeadersOn')}</QBadge>}
        {layout.include_title_page && <QBadge tone="accent">{t('typeset.titlePage')}</QBadge>}
        {layout.include_end_page && <QBadge tone="accent">{t('bookOpt.chipEndPage')}</QBadge>}
        {toc.enabled && (
          <QBadge tone="accent">
            {t('bookOpt.chipToc', {
              style: TOC_STYLE_SHORT_KEYS[toc.style] ? t(TOC_STYLE_SHORT_KEYS[toc.style]) : toc.style,
              depth: toc.depth,
            })}
          </QBadge>
        )}
        {layout.drop_cap.mode !== 'none' && (
          <QBadge tone="ok">
            {layout.drop_cap.mode === 'woodcut_images'
              ? t('bookOpt.chipWoodcut')
              : t('bookOpt.chipDropCap')}{' '}
            · {t('bookOpt.chipDropCapLines', { lines: layout.drop_cap.lines })}
          </QBadge>
        )}
      </div>
    </div>
  );
}
