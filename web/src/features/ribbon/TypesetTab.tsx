import { Play, RotateCcw, SlidersHorizontal, Sparkles } from '@/ui/icons';
import { useEffect, useState } from 'react';
import type {
  BookDiagnostics,
  ChapterHeadingStyle,
  ChapterStart,
  FolioPosition,
  LayoutSpec,
  NodeSummary,
  PageDirection,
  StructureReport,
  TextDirection,
  TocConfig,
  TocStyle,
} from '@/client/types';
import { useI18n } from '@/i18n';
import { useOversizeInfo } from '@/features/canvas/OversizeGuidance';
import { useStudio } from '@/state/studioStore';
import {
  QBadge,
  QButton,
  QDialog,
  QInput,
  QNumberInput,
  QSegmentedControl,
  QSelect,
  QSwitch,
  QToolbar,
  QToolbarGroup,
  QToolbarSeparator,
} from '@/ui';
import styles from '@/components/studio.module.css';

const TRIM_PRESETS = [
  { id: 'a5', label: 'A5 (148 × 210 mm)', w: 148, h: 210 },
  { id: 'trade', label: 'Trade 6×9" (152 × 229 mm)', w: 152.4, h: 228.6 },
  { id: 'pocket', label: 'Pocket (110 × 178 mm)', w: 110, h: 178 },
  { id: 'royal', label: 'Royal (156 × 234 mm)', w: 156, h: 234 },
] as const;

type PreviewTab = 'chapter' | 'body' | 'toc';

function hasBookContainers(nodes: NodeSummary[]): boolean {
  return nodes.some((n) => n.children.length > 0);
}

function collectRealTocEntries(
  nodes: NodeSummary[],
  maxDepth: number,
  diagnostics: BookDiagnostics | null,
  level = 1,
  out: Array<{ label: string; page: string; level: number }> = [],
  estPage = { n: 1 },
): Array<{ label: string; page: string; level: number }> {
  for (const node of nodes) {
    if (out.length >= 8) break;
    if (level <= maxDepth) {
      const isContainer = node.children.length > 0;
      const compiled = isContainer
        ? diagnostics?.special_pages?.find(
            (p) => p.kind === 'divider_page' && p.node_id === node.id,
          )
        : diagnostics?.chapters.find((c) => c.node_id === node.id);
      const pageNum = compiled
        ? 'start_page' in compiled
          ? compiled.start_page
          : compiled.page
        : estPage.n;
      out.push({
        label: node.title || `Section ${node.id}`,
        page: String(pageNum),
        level,
      });
      if (!compiled) {
        estPage.n += isContainer
          ? 2
          : Math.max(2, Math.ceil((node.word_count || 250) / 260));
      }
    }
    if (node.children.length > 0 && level < maxDepth) {
      collectRealTocEntries(node.children, maxDepth, diagnostics, level + 1, out, estPage);
    }
  }
  return out;
}

function truncateEllipsis(text: string, maxChars: number): string {
  return text.length > maxChars ? `${text.slice(0, maxChars - 1).trimEnd()}…` : text;
}

function wrapSvgTitle(title: string, maxCharsPerLine = 16): string[] {
  const words = title.trim().split(/\s+/).filter(Boolean);
  if (words.length === 0) return ['Untitled Book'];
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
 * Renders real chapters/folios from the open book, mirrors for RTL, and uses crisp dark book
 * ink on cream paper so every change is legible at a glance.
 */
function BookOptionsPreview({
  layout,
  toc,
  structure,
  diagnostics,
  mode,
  onModeChange,
}: {
  layout: LayoutSpec;
  toc: TocConfig;
  structure: StructureReport | null;
  diagnostics: BookDiagnostics | null;
  mode: PreviewTab;
  onModeChange: (next: PreviewTab) => void;
}) {
  const { t } = useI18n();
  const { client } = useStudio();
  const [ornamentEntry, setOrnamentEntry] = useState<{ id: string; url: string } | null>(null);
  const [titleArtEntry, setTitleArtEntry] = useState<{ id: string; url: string } | null>(null);

  useEffect(() => {
    const assetId = layout.scene_break_asset;
    if (!client || !assetId) return;
    let cancelled = false;
    let objUrl: string | null = null;
    client
      .getAssetBytes(assetId, 'ornaments')
      .then((bin) => {
        if (cancelled) return;
        objUrl = URL.createObjectURL(new Blob([bin.bytes as BlobPart], { type: bin.mime }));
        setOrnamentEntry({ id: assetId, url: objUrl });
      })
      .catch(() => {
        if (!cancelled) setOrnamentEntry(null);
      });
    return () => {
      cancelled = true;
      if (objUrl) URL.revokeObjectURL(objUrl);
    };
  }, [client, layout.scene_break_asset]);

  useEffect(() => {
    const assetId = layout.title_page_asset;
    if (!client || !assetId) return;
    let cancelled = false;
    let objUrl: string | null = null;
    client
      .getAssetBytes(assetId, 'pages')
      .then((bin) => {
        if (cancelled) return;
        objUrl = URL.createObjectURL(new Blob([bin.bytes as BlobPart], { type: bin.mime }));
        setTitleArtEntry({ id: assetId, url: objUrl });
      })
      .catch(() => {
        if (!cancelled) setTitleArtEntry(null);
      });
    return () => {
      cancelled = true;
      if (objUrl) URL.revokeObjectURL(objUrl);
    };
  }, [client, layout.title_page_asset]);

  const ornamentUrl =
    layout.scene_break_asset && ornamentEntry?.id === layout.scene_break_asset
      ? ornamentEntry.url
      : null;
  const titleArtUrl =
    layout.title_page_asset && titleArtEntry?.id === layout.title_page_asset
      ? titleArtEntry.url
      : null;

  const isPageRtl = layout.page_direction === 'rtl';
  const isTextRtl = layout.text_direction === 'rtl';
  const showVersoBlank = layout.chapter_start === 'recto';
  const showPrevTail = layout.chapter_start === 'same_page';
  const chapterOnLeft = isPageRtl ? true : !showVersoBlank && !showPrevTail;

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

  const PAPER = '#fbf8f1';
  const PAPER_STROKE = '#c9bfb0';
  const INK = '#1d1a16';
  const INK_SUB = '#5b5349';
  const INK_FAINT = '#9e9589';
  const ACCENT = '#9c3626';
  const RULE = '#d8cfc2';

  const authorHeader = truncateEllipsis(
    structure?.authors?.[0] || structure?.title || 'Author Name',
    22,
  );
  const chapterHeader = truncateEllipsis(structure?.title || 'Chapter I', 22);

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
          fontFamily="Georgia, serif"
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
        fontFamily="Georgia, serif"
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
  ) => {
    const x = side === 'left' ? 14 : 196;
    const isOuterLeft = side === 'left';
    const isEven = pageNum % 2 === 0;
    const isTopOuter = layout.folio_position === 'top_outer';
    const folioX =
      layout.folio_position === 'bottom_center'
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
        ? `"${layout.drop_cap.font_family}", Georgia, serif`
        : 'Georgia, serif';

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
            fontFamily="Georgia, serif"
          >
            blank verso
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
                  fontFamily="Georgia, serif"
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
              fontFamily="Georgia, serif"
            >
              {pageNum}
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
                  fontFamily="Georgia, serif"
                >
                  Chapter I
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
                          fill="#f0e5d4"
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
                          fontFamily="Georgia, serif"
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
    const realEntries = structure
      ? collectRealTocEntries(structure.tree, toc.depth, diagnostics)
      : [];
    const entries =
      realEntries.length > 0
        ? realEntries
        : [{ label: 'Chapter I', page: '1', level: 1 }];

    const rowStep = toc.style === 'compact' ? 17 : 22;
    const tocHeading = toc.title.trim() || 'Contents';
    const titleLines = wrapSvgTitle(structure?.title || 'Untitled Book', 15);
    const titleStartY = 122 - (titleLines.length - 1) * 8;
    const titlePageX = isPageRtl ? 196 : 14;
    const tocPageX = isPageRtl ? 14 : 196;

    return (
      <g>
        <rect x={titlePageX} y={10} width={168} height={244} rx={3} fill={PAPER} stroke={PAPER_STROKE} strokeWidth={1.2} />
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
                  fontFamily="Georgia, serif"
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
                fontFamily="Georgia, serif"
              >
                Title Page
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
            fontFamily="Georgia, serif"
          >
            Title page off
          </text>
        )}

        <rect x={tocPageX} y={10} width={168} height={244} rx={3} fill={PAPER} stroke={PAPER_STROKE} strokeWidth={1.2} />
        <text
          x={tocPageX + 84}
          y={42}
          textAnchor="middle"
          fontSize={13}
          fontWeight={700}
          fill={INK}
          fontFamily="Georgia, serif"
        >
          {truncateEllipsis(tocHeading, 22)}
        </text>
        <line x1={tocPageX + 26} y1={50} x2={tocPageX + 142} y2={50} stroke={RULE} strokeWidth={0.9} />

        {!toc.enabled ? (
          <text x={tocPageX + 84} y={136} textAnchor="middle" fontSize={11} fill={INK_FAINT} fontStyle="italic" fontFamily="Georgia, serif">
            Table of Contents is off
          </text>
        ) : (
          entries.map((entry, idx) => {
            const y = 72 + idx * rowStep;
            if (y > 236) return null;
            const indent = (entry.level - 1) * 10;
            const isPart = entry.level === 1 && entries.some((e) => e.level > 1);
            const fontSize = toc.style === 'compact' ? 8.1 : isPart ? 9.1 : 8.6;
            const label = truncateEllipsis(entry.label, 21 - Math.floor(indent / 4));
            const labelX = isTextRtl ? tocPageX + 154 - indent : tocPageX + 14 + indent;
            const pageX = isTextRtl ? tocPageX + 14 : tocPageX + 154;
            const leaderStart = isTextRtl ? tocPageX + 28 : labelX + Math.min(96, label.length * 4.5 + 4);
            const leaderEnd = isTextRtl ? labelX - Math.min(96, label.length * 4.5 + 4) : tocPageX + 138;
            return (
              <g key={`${entry.label}-${idx}`}>
                <text
                  x={labelX}
                  y={y}
                  textAnchor={isTextRtl ? 'end' : 'start'}
                  fontSize={fontSize}
                  fontWeight={isPart ? 700 : 400}
                  fill={isPart ? INK : INK_SUB}
                  fontFamily="Georgia, serif"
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
                  fontFamily="Georgia, serif"
                >
                  {entry.page}
                </text>
              </g>
            );
          })
        )}
        <line x1={189} y1={10} x2={189} y2={254} stroke="#8f8578" strokeWidth={1.4} />
      </g>
    );
  };

  const leftPageNum = isPageRtl ? 3 : 2;
  const rightPageNum = isPageRtl ? 2 : 3;
  const bodyLeftNum = isPageRtl ? 5 : 4;
  const bodyRightNum = isPageRtl ? 4 : 5;
  const leftIsBlank = showVersoBlank && !isPageRtl;
  const rightIsBlank = showVersoBlank && isPageRtl;

  return (
    <div className={styles.bookOptPreviewPane} data-testid="book-options-preview">
      <div className={styles.bookOptPreviewHeader}>
        <span className={styles.bookOptPreviewLabel}>Live Preview</span>
        <QSegmentedControl<PreviewTab>
          ariaLabel="Book preview mode"
          value={mode}
          testId="book-options-preview-mode"
          onChange={onModeChange}
          options={[
            { value: 'chapter', label: 'Chapter', testId: 'book-preview-chapter' },
            { value: 'body', label: 'Body Spread', testId: 'book-preview-body' },
            { value: 'toc', label: 'TOC', testId: 'book-preview-toc' },
          ]}
        />
      </div>

      <div className={styles.bookOptPreviewStage}>
        <svg
          viewBox="0 0 378 264"
          className={styles.bookOptSvgLarge}
          role="img"
          aria-label={t('bookOpt.previewLabel')}
        >
          {mode === 'toc' ? (
            renderTocPreview()
          ) : mode === 'body' ? (
            <>
              {renderSpreadPage('left', bodyLeftNum, false, false, false)}
              {renderSpreadPage('right', bodyRightNum, false, false, true)}
              <line x1={189} y1={10} x2={189} y2={254} stroke="#8f8578" strokeWidth={1.4} />
            </>
          ) : (
            <>
              {renderSpreadPage('left', leftPageNum, chapterOnLeft && !leftIsBlank, leftIsBlank)}
              {renderSpreadPage('right', rightPageNum, !chapterOnLeft && !rightIsBlank, rightIsBlank)}
              <line x1={189} y1={10} x2={189} y2={254} stroke="#8f8578" strokeWidth={1.4} />
            </>
          )}
        </svg>
      </div>

      <div className={styles.bookOptChips}>
        <QBadge tone="neutral">
          {isPageRtl ? 'Binding: RTL' : 'Binding: LTR'}
          {layout.text_direction !== layout.page_direction
            ? ` · Text: ${layout.text_direction.toUpperCase()}`
            : ''}
        </QBadge>
        {layout.running_headers && <QBadge tone="neutral">Headers on</QBadge>}
        {layout.include_title_page && <QBadge tone="accent">{t('typeset.titlePage')}</QBadge>}
        {layout.include_end_page && <QBadge tone="accent">End page</QBadge>}
        {toc.enabled && (
          <QBadge tone="accent">
            TOC · {toc.style} · L{toc.depth}
          </QBadge>
        )}
        {layout.drop_cap.mode !== 'none' && (
          <QBadge tone="ok">
            {layout.drop_cap.mode === 'woodcut_images' ? 'Woodcut' : 'Drop cap'} ·{' '}
            {layout.drop_cap.lines}L
          </QBadge>
        )}
      </div>
    </div>
  );
}

export function TypesetTab() {
  const { t } = useI18n();
  const {
    structure,
    volumeSettings,
    localAssets,
    compileState,
    diagnostics,
    tourStep,
    bookOptionsOpen,
    setBookOptionsOpen,
    setAssetsOpen,
    setPageDesignTarget,
    updateTypography,
    compileActiveVolume,
  } = useStudio();
  const oversize = useOversizeInfo() !== null;
  const [customTrimForced, setCustomTrimForced] = useState(false);
  const [previewMode, setPreviewMode] = useState<PreviewTab>('chapter');
  const bookHasGroups = Boolean(structure && hasBookContainers(structure.tree));

  const layout = volumeSettings?.layout;
  const toc = volumeSettings?.toc;
  const disabled = !layout;

  const fontFamilies = Array.from(
    new Set([
      ...(structure?.loaded_font_families ?? []),
      ...(localAssets?.loaded_font_families ?? []),
      layout?.font_family ?? 'Liberation Serif',
    ]),
  ).sort();

  const matchedTrimPreset =
    TRIM_PRESETS.find(
      (p) =>
        layout &&
        Math.abs(p.w - layout.trim_width_mm) < 0.6 &&
        Math.abs(p.h - layout.trim_height_mm) < 0.6,
    )?.id ?? 'custom';
  const currentTrimPreset = customTrimForced ? 'custom' : matchedTrimPreset;

  return (
    <>
      <QToolbar ariaLabel={t('ribbon.tab.typeset')} testId="ribbon-panel-typeset">
        <QToolbarGroup label={t('typeset.group.page')} disabled={disabled}>
          <div className={styles.ribbonCol}>
            <QSelect
              compact
              ariaLabel={t('typeset.trimPreset')}
              title={t('tip.trimPreset')}
              value={currentTrimPreset}
              disabled={disabled}
              testId="select-trim-preset"
              minWidth={136}
              options={[
                ...TRIM_PRESETS.map((p) => ({ value: p.id, label: p.label })),
                { value: 'custom', label: 'Custom mm' },
              ]}
              onChange={(id) => {
                if (id === 'custom') {
                  setCustomTrimForced(true);
                  return;
                }
                setCustomTrimForced(false);
                const p = TRIM_PRESETS.find((x) => x.id === id);
                if (p) {
                  void updateTypography({ trim_width_mm: p.w, trim_height_mm: p.h });
                }
              }}
            />
            {currentTrimPreset === 'custom' && (
              <div className={styles.ribbonRow}>
                <QNumberInput
                  ariaLabel={t('typeset.trimWidth')}
                  title={t('tip.trimWidth')}
                  value={layout?.trim_width_mm ?? 148}
                  min={50}
                  max={500}
                  step={1}
                  unit="W"
                  width={40}
                  disabled={disabled}
                  testId="input-trim-width"
                  onChange={(v) => void updateTypography({ trim_width_mm: v })}
                />
                <QNumberInput
                  ariaLabel={t('typeset.trimHeight')}
                  title={t('tip.trimHeight')}
                  value={layout?.trim_height_mm ?? 210}
                  min={50}
                  max={600}
                  step={1}
                  unit="H"
                  width={40}
                  disabled={disabled}
                  testId="input-trim-height"
                  onChange={(v) => void updateTypography({ trim_height_mm: v })}
                />
              </div>
            )}
          </div>

          <div className={styles.ribbonCol}>
            <div className={styles.ribbonRow}>
              <QNumberInput
                ariaLabel={t('typeset.marginInner')}
                title={t('tip.marginInner')}
                value={layout?.margin_inner_mm ?? 18}
                min={4}
                max={60}
                step={0.5}
                unit="In"
                width={36}
                disabled={disabled}
                testId="input-margin-inner"
                onChange={(v) => void updateTypography({ margin_inner_mm: v })}
              />
              <QNumberInput
                ariaLabel={t('typeset.marginOuter')}
                title={t('tip.marginOuter')}
                value={layout?.margin_outer_mm ?? 14}
                min={4}
                max={60}
                step={0.5}
                unit="Out"
                width={36}
                disabled={disabled}
                testId="input-margin-outer"
                onChange={(v) => void updateTypography({ margin_outer_mm: v })}
              />
            </div>
            <div className={styles.ribbonRow}>
              <QNumberInput
                ariaLabel={t('typeset.marginTop')}
                title={t('tip.marginTop')}
                value={layout?.margin_top_mm ?? 16}
                min={4}
                max={60}
                step={0.5}
                unit="Top"
                width={36}
                disabled={disabled}
                testId="input-margin-top"
                onChange={(v) => void updateTypography({ margin_top_mm: v })}
              />
              <QNumberInput
                ariaLabel={t('typeset.marginBottom')}
                title={t('tip.marginBottom')}
                value={layout?.margin_bottom_mm ?? 18}
                min={4}
                max={60}
                step={0.5}
                unit="Bot"
                width={36}
                disabled={disabled}
                testId="input-margin-bottom"
                onChange={(v) => void updateTypography({ margin_bottom_mm: v })}
              />
            </div>
          </div>
        </QToolbarGroup>

        <QToolbarSeparator />

        <QToolbarGroup label={t('typeset.group.type')} disabled={disabled}>
          <div className={styles.ribbonCol}>
            <QSelect
              compact
              ariaLabel={t('typeset.fontFamily')}
              title={t('tip.fontFamily')}
              value={layout?.font_family ?? 'Liberation Serif'}
              disabled={disabled}
              testId="select-font-family"
              minWidth={134}
              options={fontFamilies.map((f) => ({ value: f, label: f }))}
              onChange={(font_family) => void updateTypography({ font_family })}
            />
            <div className={styles.ribbonRow}>
              <QNumberInput
                ariaLabel={t('typeset.fontSize')}
                title={t('tip.fontSize')}
                value={layout?.font_size_pt ?? 10}
                min={6}
                max={24}
                step={0.5}
                unit="pt"
                width={36}
                disabled={disabled}
                testId="input-font-size"
                onChange={(font_size_pt) => {
                  const currentLeading = layout?.leading_pt ?? 13.5;
                  if (font_size_pt > currentLeading) {
                    const scaled = Math.min(36, Math.round(font_size_pt * 1.35 * 2) / 2);
                    void updateTypography({
                      font_size_pt,
                      leading_pt: Math.max(font_size_pt, scaled),
                    });
                  } else if (currentLeading > font_size_pt * 4) {
                    void updateTypography({
                      font_size_pt,
                      leading_pt: Math.max(font_size_pt, Math.round(font_size_pt * 1.35 * 2) / 2),
                    });
                  } else {
                    void updateTypography({ font_size_pt });
                  }
                }}
              />
              <QNumberInput
                ariaLabel={t('typeset.leading')}
                title={t('tip.leading')}
                value={layout?.leading_pt ?? 13.5}
                min={8}
                max={36}
                step={0.5}
                unit="ld"
                width={36}
                disabled={disabled}
                testId="input-leading"
                onChange={(leading_pt) => void updateTypography({ leading_pt })}
              />
              <QNumberInput
                ariaLabel={t('typeset.indent')}
                title={t('tip.indent')}
                value={layout?.indent_em ?? 1.2}
                min={0}
                max={5}
                step={0.2}
                unit="em"
                width={34}
                disabled={disabled}
                testId="input-indent"
                onChange={(indent_em) => void updateTypography({ indent_em })}
              />
            </div>
          </div>
        </QToolbarGroup>

        <QToolbarSeparator />

        <QToolbarGroup label={t('typeset.group.paragraph')} disabled={disabled}>
          <div className={styles.ribbonStack}>
            <QSwitch
              label={t('typeset.justify')}
              title={t('tip.justify')}
              checked={layout?.justify ?? true}
              disabled={disabled}
              testId="switch-justify"
              onChange={(justify) => void updateTypography({ justify })}
            />
            <QSwitch
              label={t('typeset.hyphenate')}
              title={t('tip.hyphenate')}
              checked={layout?.hyphenate ?? true}
              disabled={disabled}
              testId="switch-hyphenate"
              onChange={(hyphenate) => void updateTypography({ hyphenate })}
            />
            <QSwitch
              label={t('typeset.widowControl')}
              title={t('tip.widowControl')}
              checked={layout?.widow_orphan_control ?? true}
              disabled={disabled}
              testId="switch-widow-control"
              onChange={(widow_orphan_control) => void updateTypography({ widow_orphan_control })}
            />
          </div>
        </QToolbarGroup>

        <QToolbarSeparator />

        <QToolbarGroup label={t('typeset.group.book')} disabled={disabled}>
          <QButton
            variant="ribbon"
            icon={<SlidersHorizontal size={17} />}
            title={t('tip.bookOptions')}
            disabled={disabled}
            testId="btn-more-typeset-options"
            onClick={() => setBookOptionsOpen(true)}
          >
            {t('typeset.bookOptions')}
          </QButton>
        </QToolbarGroup>

        <QToolbarSeparator />

        <QToolbarGroup label={t('typeset.group.compile')} disabled={disabled} pinned>
          <QButton
            variant={diagnostics || tourStep !== null || oversize ? 'ribbon' : 'ribbonPrimary'}
            icon={<Play size={15} />}
            title={t('tip.compileBook')}
            disabled={disabled}
            busy={compileState === 'compiling'}
            testId="ribbon-compile-book"
            onClick={compileActiveVolume}
          >
            {compileState === 'compiling' ? t('typeset.compiling') : t('typeset.compileBook')}
          </QButton>
        </QToolbarGroup>
      </QToolbar>

      {/* Book Options: spacious 2-column studio with large live Spread + TOC preview. */}
      <QDialog
        open={bookOptionsOpen}
        onOpenChange={setBookOptionsOpen}
        title={t('typeset.bookOptionsTitle')}
        size="xl"
        testId="typeset-craft-dialog"
        footer={
          <div className={styles.dialogFooterSpread}>
            <QButton
              variant="ghost"
              size="sm"
              icon={<RotateCcw size={13} />}
              testId="book-options-reset"
              onClick={() =>
                void updateTypography({
                  chapter_start: 'recto',
                  chapter_heading_style: 'centered',
                  page_direction: 'ltr',
                  text_direction: 'ltr',
                  folio_position: 'bottom_center',
                  scene_break_glyph: '* * *',
                  scene_break_asset: null,
                  scene_break_height_mm: 10,
                  chapter_top_space_mm: 14,
                  chapter_break_space_mm: 12,
                  drop_cap: { mode: 'none' },
                  running_headers: true,
                  include_title_page: true,
                  include_end_page: false,
                  toc: {
                    enabled: false,
                    title: 'Contents',
                    style: 'classic',
                    depth: bookHasGroups ? 2 : 1,
                  },
                })
              }
            >
              {t('bookOpt.resetDefaults')}
            </QButton>
            <QButton
              variant="primary"
              size="sm"
              ariaLabel="Close Book Options"
              onClick={() => setBookOptionsOpen(false)}
            >
              {t('common.close')}
            </QButton>
          </div>
        }
      >
        {layout && toc && (
          <div className={styles.bookOptLayout}>
            <div className={styles.bookOptControls}>
              <div>
                <div className={styles.optSectionTitle}>Page & Chapter Layout</div>
                <div className={styles.formGrid}>
                  <QSelect<ChapterStart>
                    label={t('typeset.chapterStart')}
                    title={t('bookOpt.chapterStartHint')}
                    value={layout.chapter_start}
                    testId="select-chapter-start"
                    options={[
                      { value: 'recto', label: t('typeset.chapterStartRecto') },
                      { value: 'next_page', label: t('typeset.chapterStartNext') },
                      { value: 'same_page', label: t('typeset.chapterStartSame') },
                    ]}
                    onChange={(chapter_start) => {
                      setPreviewMode('chapter');
                      void updateTypography({ chapter_start });
                    }}
                  />

                  <QSelect<ChapterHeadingStyle>
                    label={t('typeset.headingStyle')}
                    title={t('bookOpt.headingHint')}
                    value={layout.chapter_heading_style}
                    testId="select-heading-style"
                    onChange={(chapter_heading_style) => {
                      setPreviewMode('chapter');
                      void updateTypography({ chapter_heading_style });
                    }}
                    options={[
                      { value: 'centered', label: t('typeset.headingCentered') },
                      { value: 'left', label: t('typeset.headingLeft') },
                      { value: 'ornamental', label: t('typeset.headingOrnamental') },
                    ]}
                  />

                  <QSelect<PageDirection>
                    label={t('typeset.direction')}
                    title={t('bookOpt.directionHint')}
                    value={layout.page_direction}
                    testId="select-page-direction"
                    options={[
                      { value: 'ltr', label: t('typeset.dirLtr') },
                      { value: 'rtl', label: t('typeset.dirRtl') },
                    ]}
                    onChange={(page_direction) => {
                      void updateTypography({ page_direction });
                    }}
                  />

                  <QSelect<TextDirection>
                    label={t('typeset.textDirection')}
                    title={t('bookOpt.textDirHint')}
                    value={layout.text_direction}
                    testId="select-text-direction"
                    options={[
                      { value: 'ltr', label: t('typeset.textLtr') },
                      { value: 'rtl', label: t('typeset.textRtl') },
                    ]}
                    onChange={(text_direction) => {
                      void updateTypography({ text_direction });
                    }}
                  />

                  <QSelect<FolioPosition>
                    label={t('typeset.folioPosition')}
                    title={t('bookOpt.folioHint')}
                    value={layout.folio_position}
                    testId="select-folio-position"
                    options={[
                      { value: 'bottom_center', label: t('typeset.folioBottomCenter') },
                      { value: 'bottom_outer', label: t('typeset.folioBottomOuter') },
                      { value: 'top_outer', label: t('typeset.folioTopOuter') },
                    ]}
                    onChange={(folio_position) => {
                      setPreviewMode('body');
                      void updateTypography({ folio_position });
                    }}
                  />

                  <QNumberInput
                    label={t('typeset.chapterTopSpace')}
                    title={t('bookOpt.chapterTopSpaceHint')}
                    value={layout.chapter_top_space_mm}
                    min={0}
                    max={80}
                    step={2}
                    unit="mm"
                    testId="input-chapter-top-space"
                    onChange={(chapter_top_space_mm) => {
                      setPreviewMode('chapter');
                      void updateTypography({ chapter_top_space_mm });
                    }}
                  />

                  {layout.chapter_start === 'same_page' && (
                    <QNumberInput
                      label={t('typeset.chapterBreakSpace')}
                      title={t('bookOpt.chapterBreakSpaceHint')}
                      value={layout.chapter_break_space_mm}
                      min={0}
                      max={60}
                      step={2}
                      unit="mm"
                      testId="input-chapter-break-space"
                      onChange={(chapter_break_space_mm) => {
                        setPreviewMode('chapter');
                        void updateTypography({ chapter_break_space_mm });
                      }}
                    />
                  )}
                </div>
              </div>

              <div className={styles.bookOptSection}>
                <div className={styles.optSectionTitle}>Drop Caps & Scene Breaks</div>
                <div className={styles.formGrid} style={{ alignItems: 'flex-start' }}>
                  <QSelect<'none' | 'typographic' | 'woodcut'>
                    label={t('typeset.dropCap')}
                    title={t('bookOpt.dropCapHint')}
                    testId="select-drop-cap"
                    value={
                      layout.drop_cap.mode === 'woodcut_images'
                        ? 'woodcut'
                        : layout.drop_cap.mode === 'typographic'
                          ? 'typographic'
                          : 'none'
                    }
                    onChange={(mode) => {
                      setPreviewMode('chapter');
                      if (mode === 'woodcut') {
                        const byLetter: Record<string, string> = {};
                        for (const id of localAssets?.initials ?? []) {
                          const match = /(?:^|[-_])([a-zA-Z])$/.exec(id) ?? /^([a-zA-Z])/.exec(id);
                          if (match) byLetter[match[1].toUpperCase()] = id;
                        }
                        void updateTypography({
                          drop_cap: {
                            mode: 'woodcut_images',
                            assets_by_letter: byLetter,
                            lines: 3,
                            gap_mm: 2.0,
                          },
                        });
                        return;
                      }
                      void updateTypography({
                        drop_cap:
                          mode === 'typographic'
                            ? { mode: 'typographic', lines: 3, gap_mm: 2.0 }
                            : { mode: 'none' },
                      });
                    }}
                    options={[
                      { value: 'none', label: t('typeset.dropCapNone') },
                      { value: 'typographic', label: t('typeset.dropCapTypographic') },
                      ...((localAssets?.initials.length ?? 0) > 0
                        ? [{ value: 'woodcut' as const, label: t('typeset.dropCapWoodcut') }]
                        : []),
                    ]}
                  />

                  {layout.drop_cap.mode !== 'none' && (
                    <div className={styles.formRow} style={{ alignItems: 'flex-start' }}>
                      <QNumberInput
                        label="Lines"
                        title="Number of body text lines spanned by the drop cap (2–5)"
                        value={layout.drop_cap.lines}
                        min={2}
                        max={5}
                        step={1}
                        width={46}
                        testId="input-drop-cap-lines"
                        onChange={(lines) => {
                          setPreviewMode('chapter');
                          if (layout.drop_cap.mode === 'none') return;
                          void updateTypography({
                            drop_cap: { ...layout.drop_cap, lines },
                          });
                        }}
                      />
                      <QNumberInput
                        label="Gap"
                        title="Horizontal spacing between the drop cap and adjacent body text"
                        value={layout.drop_cap.gap_mm}
                        min={0}
                        max={8}
                        step={0.5}
                        unit="mm"
                        width={52}
                        testId="input-drop-cap-gap"
                        onChange={(gap_mm) => {
                          setPreviewMode('chapter');
                          if (layout.drop_cap.mode === 'none') return;
                          void updateTypography({
                            drop_cap: { ...layout.drop_cap, gap_mm },
                          });
                        }}
                      />
                    </div>
                  )}
                </div>

                {layout.drop_cap.mode === 'typographic' && (
                  <QSelect
                    label="Drop cap font"
                    title="Optional display font for typographic drop caps"
                    value={layout.drop_cap.font_family ?? '__body__'}
                    onChange={(val) => {
                      if (layout.drop_cap.mode !== 'typographic') return;
                      void updateTypography({
                        drop_cap: {
                          ...layout.drop_cap,
                          font_family: val === '__body__' ? null : val,
                        },
                      });
                    }}
                    options={[
                      { value: '__body__', label: 'Match body font' },
                      ...fontFamilies.map((f) => ({ value: f, label: f })),
                    ]}
                  />
                )}

                <div className={styles.formGrid} style={{ alignItems: 'flex-start' }}>
                  {localAssets && localAssets.ornaments.length > 0 && (
                    <QSelect
                      label="Scene-break ornament"
                      title={t('bookOpt.ornamentHint')}
                      testId="select-scene-break-ornament"
                      value={layout.scene_break_asset ?? '__none__'}
                      onChange={(val) => {
                        setPreviewMode('body');
                        void updateTypography({
                          scene_break_asset: val === '__none__' ? null : val,
                        });
                      }}
                      options={[
                        { value: '__none__', label: 'Text glyph (* * *)' },
                        ...localAssets.ornaments.map((id) => ({ value: id, label: id })),
                      ]}
                    />
                  )}

                  {layout.scene_break_asset ? (
                    <QNumberInput
                      label="Ornament height"
                      title="Printed height of the scene-break ornament image in mm (4–35 mm; default 10 mm)"
                      value={layout.scene_break_height_mm ?? 10}
                      min={4}
                      max={35}
                      step={1}
                      unit="mm"
                      testId="input-scene-break-height"
                      onChange={(scene_break_height_mm) => {
                        setPreviewMode('body');
                        void updateTypography({ scene_break_height_mm });
                      }}
                    />
                  ) : (
                    <QInput
                      label={t('typeset.sceneBreak')}
                      title={t('bookOpt.sceneBreakHint')}
                      value={layout.scene_break_glyph}
                      onChange={(scene_break_glyph) => {
                        setPreviewMode('body');
                        void updateTypography({ scene_break_glyph }, false);
                      }}
                    />
                  )}
                </div>

                <div className={styles.bookOptAssetsBanner}>
                  <span>{t('bookOpt.customAssetsBanner')}</span>
                  <QButton
                    variant="secondary"
                    size="xs"
                    icon={<Sparkles size={12} />}
                    testId="book-options-open-assets"
                    onClick={() => {
                      setBookOptionsOpen(false);
                      setAssetsOpen(true);
                    }}
                  >
                    {t('bookOpt.manageAssets')}
                  </QButton>
                </div>
              </div>

              <div className={styles.bookOptSection}>
                <div className={styles.optSectionTitle}>Running Chrome, Front & Back Pages</div>
                <div className={styles.formRow}>
                  <QSwitch
                    label={t('typeset.runningHeaders')}
                    title={t('bookOpt.headersHint')}
                    checked={layout.running_headers}
                    testId="switch-headers"
                    onChange={(running_headers) => {
                      setPreviewMode('body');
                      void updateTypography({ running_headers });
                    }}
                  />
                  <QSwitch
                    label={t('typeset.titlePage')}
                    title={t('bookOpt.titlePageHint')}
                    checked={layout.include_title_page}
                    testId="switch-title-page"
                    onChange={(include_title_page) => {
                      setPreviewMode('toc');
                      void updateTypography({ include_title_page });
                    }}
                  />
                  <QSwitch
                    label={t('typeset.toc')}
                    title={t('bookOpt.tocHint')}
                    checked={toc.enabled}
                    testId="switch-toc-enabled"
                    onChange={(enabled) => {
                      setPreviewMode(enabled ? 'toc' : 'chapter');
                      const nextToc: Partial<TocConfig> = { enabled };
                      if (enabled && bookHasGroups && toc.depth === 1) {
                        nextToc.depth = 2;
                      }
                      void updateTypography({ toc: nextToc });
                    }}
                  />
                  <QSwitch
                    label="End-of-Volume page"
                    title="Append a closing page on a fresh recto page after the last chapter (e.g. End of Book 1)"
                    checked={Boolean(layout.include_end_page)}
                    testId="switch-end-page"
                    onChange={(include_end_page) => {
                      void updateTypography({ include_end_page });
                    }}
                  />
                </div>

                <div>
                  <QButton
                    variant="secondary"
                    size="xs"
                    icon={<Sparkles size={12} />}
                    title="Edit text or attach external full-page artwork (PNG, JPEG, SVG) for Title, Book Divider, or End-of-Volume pages"
                    testId="book-options-customize-pages"
                    onClick={() => {
                      setBookOptionsOpen(false);
                      setPageDesignTarget({ kind: 'title_page' });
                    }}
                  >
                    Customize Title, Divider & End Pages…
                  </QButton>
                </div>

                {toc.enabled && (
                  <div className={styles.formGrid}>
                    <QInput
                      label={t('typeset.tocTitle')}
                      title="Heading printed above Table of Contents"
                      value={toc.title}
                      testId="input-toc-title"
                      onChange={(title) => {
                        setPreviewMode('toc');
                        void updateTypography({ toc: { title } }, false);
                      }}
                    />
                    <QSelect<TocStyle>
                      label={t('typeset.tocStyle')}
                      title="Visual style of Table of Contents entries"
                      value={toc.style}
                      testId="select-toc-style"
                      onChange={(style) => {
                        setPreviewMode('toc');
                        void updateTypography({ toc: { style } });
                      }}
                      options={[
                        { value: 'classic', label: 'Classic (leaders)' },
                        { value: 'clean', label: 'Clean' },
                        { value: 'compact', label: 'Compact' },
                      ]}
                    />
                    <QSelect<string>
                      label={t('typeset.tocDepth')}
                      title="Heading hierarchy levels listed in the Table of Contents (Level 1 entries print bold when depth ≥ 2 in grouped books)"
                      value={String(toc.depth)}
                      testId="select-toc-depth"
                      onChange={(val) => {
                        setPreviewMode('toc');
                        void updateTypography({ toc: { depth: Number(val) } });
                      }}
                      options={
                        bookHasGroups
                          ? [
                              { value: '1', label: '1 — Books / Parts only' },
                              { value: '2', label: '2 — Books & Chapters (recommended)' },
                              { value: '3', label: '3 — Books, Chapters & Subsections' },
                            ]
                          : [
                              { value: '1', label: '1 — Chapters' },
                              { value: '2', label: '2 — Chapters & Subsections' },
                              { value: '3', label: '3 — All headings (up to L3)' },
                            ]
                      }
                    />
                  </div>
                )}
              </div>
            </div>

            <BookOptionsPreview
              layout={layout}
              toc={toc}
              structure={structure}
              diagnostics={diagnostics}
              mode={previewMode}
              onModeChange={setPreviewMode}
            />
          </div>
        )}
      </QDialog>
    </>
  );
}
