import { useEffect, useRef, useState } from 'react';
import type {
  AddedPage,
  BookPageEntry,
  ContractBounds,
  LayoutSpec,
  PageArtworkFraming,
} from '@/client/types';
import { useElementSize } from '@/features/canvas/canvasHooks';
import {
  applyDragDeltaToOffsets,
  computePreviewPlacement,
  rectoMarginRectPx,
} from '@/features/panels/artworkFraming';
import { useAssetObjectUrl } from '@/features/useAssetObjectUrl';
import { useI18n } from '@/i18n';
import { type PageDesignTarget, useStudioShallow } from '@/state/studioStore';
import {
  QBadge,
  QPreviewStage,
  useDragFrame,
  useMediaQuery,
  useSingleFlightDryRun,
} from '@/ui';
import { BookOpen, PageFrame } from '@/ui/icons';
import {
  type BookPagesTab,
  type BookPagesView,
  pageArtworkMinZoom,
  targetToPreviewPageKind,
  targetToRailId,
} from './bookPagesModel';
import styles from './BookPages.module.css';

type CornerId = 'nw' | 'ne' | 'se' | 'sw';
const CORNERS: readonly { id: CornerId; cursor: string }[] = [
  { id: 'nw', cursor: 'nwse-resize' },
  { id: 'ne', cursor: 'nesw-resize' },
  { id: 'se', cursor: 'nwse-resize' },
  { id: 'sw', cursor: 'nesw-resize' },
];

export interface BookPagesStageProps {
  activeTarget: PageDesignTarget;
  activeEntry: BookPageEntry | null;
  activeAddedPage: AddedPage | null;
  layout: LayoutSpec;
  bounds: ContractBounds;
  assetId: string | null;
  bookImageIds: ReadonlySet<string>;
  framing: PageArtworkFraming;
  rev: number;
  view: BookPagesView;
  onViewChange: (view: BookPagesView) => void;
  activeTab: BookPagesTab;
  exactNumbers: boolean;
  /** Signature bumped when page text/settings commit so core SVG preview refreshes cleanly. */
  renderSignature: string;
  onDraftFraming: (next: Partial<PageArtworkFraming>, boundHit?: 'min' | 'max' | null) => void;
  onCommitFraming: (next: Partial<PageArtworkFraming>) => void;
  onCancelFraming: () => void;
  onStepFraming: (next: Partial<PageArtworkFraming>, boundHit?: 'min' | 'max' | null) => void;
}

function CornerHandle({
  corner,
  x,
  y,
  cursor,
  refused,
  disabled,
  onStart,
  onMove,
  onEnd,
  onCancel,
}: {
  corner: CornerId;
  x: number;
  y: number;
  cursor: string;
  refused: boolean;
  disabled: boolean;
  onStart: (clientX: number, clientY: number) => void;
  onMove: (clientX: number, clientY: number) => void;
  onEnd: () => void;
  onCancel: () => void;
}) {
  const { dragProps } = useDragFrame({
    disabled,
    axis: 'xy',
    onDragStart: (ctx) => onStart(ctx.startX, ctx.startY),
    onDragMove: (ctx) => onMove(ctx.clientX, ctx.clientY),
    onDragEnd: () => onEnd(),
    onDragCancel: () => onCancel(),
  });
  return (
    <div
      className={`${styles.artHandleHit} ${refused ? styles.artHandleRefused : ''}`}
      style={{ left: x, top: y, cursor: disabled ? 'default' : cursor }}
      aria-hidden="true"
      data-testid={`book-pages-handle-${corner}`}
      {...dragProps}
      onPointerDown={(e) => {
        e.stopPropagation();
        dragProps.onPointerDown(e);
      }}
    >
      <span className={styles.artHandleVisual} />
    </div>
  );
}

/**
 * Book Pages live center stage (`bookpages/spec.md` §§2.5, 2.7):
 * Built on shared `QPreviewStage`, `useSingleFlightDryRun`, and `useDragFrame`.
 * Renders core Typst SVG via `previewChapterSvg(..., pageKind, addedPageId)` for text pages
 * and interactive corner-handle + pan framing for pages with artwork.
 */
export function BookPagesStage({
  activeTarget,
  activeEntry,
  activeAddedPage,
  layout,
  bounds,
  assetId,
  bookImageIds,
  framing,
  rev,
  view,
  onViewChange,
  activeTab,
  exactNumbers,
  renderSignature,
  onDraftFraming,
  onCommitFraming,
  onCancelFraming,
  onStepFraming,
}: BookPagesStageProps) {
  const { t, formatNumber } = useI18n();
  const isCoarse = useMediaQuery('(pointer: coarse)');
  const { client, activeVolumeId, projectGen } = useStudioShallow((s) => ({
    client: s.client,
    activeVolumeId: s.activeVolumeId,
    projectGen: s.projectGen,
  }));

  const [stageRef, stageSize] = useElementSize();
  const [loadedSize, setLoadedSize] = useState<{ url: string; w: number; h: number } | null>(null);
  const [refusedBound, setRefusedBound] = useState(false);
  const paperElRef = useRef<HTMLDivElement | null>(null);
  const [svgCache, setSvgCache] = useState<Record<string, string>>({});

  const isBlankLeaf = activeAddedPage?.kind === 'blank_leaf' && !assetId;
  const pageOff = activeEntry ? !activeEntry.enabled || Boolean(activeEntry.inactive_reason) : false;
  const isRtl = layout.page_direction === 'rtl';

  const assetCategory = assetId && !bookImageIds.has(assetId) ? ('pages' as const) : undefined;
  const artworkUrl = useAssetObjectUrl(assetId, assetCategory, rev);

  // Core Typst single-page SVG preview (when no artwork and not a blank leaf)
  const pageCacheKey = `${projectGen}:${activeVolumeId}:${targetToRailId(activeTarget)}:${renderSignature}`;
  const svgRunner = useSingleFlightDryRun<{ key: string; target: PageDesignTarget }, string | null>({
    generation: projectGen,
    execute: async ({ key, target }) => {
      if (!client) return null;
      const pageKind = targetToPreviewPageKind(target);
      const nodeId = target.kind === 'divider_page' ? target.nodeId : undefined;
      const addedPageId = target.kind === 'added_page' ? target.id : undefined;
      const preview = await client.previewChapterSvg(
        activeVolumeId,
        nodeId,
        1,
        0,
        true,
        pageKind,
        addedPageId,
      );
      const svg = preview.svgs?.[0] ?? null;
      if (svg) {
        setSvgCache((prev) => ({ ...prev, [key]: svg }));
      }
      return svg;
    },
  });

  const cachedSvg = svgCache[pageCacheKey] ?? svgRunner.data ?? null;

  useEffect(() => {
    if (assetId || isBlankLeaf) {
      svgRunner.cancel();
      return;
    }
    if (pageCacheKey in svgCache) return;
    svgRunner.run({ key: pageCacheKey, target: activeTarget });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [pageCacheKey, assetId, isBlankLeaf]);

  // Fixed paper scale from stage size (spec 2.5)
  const trimW = Math.max(40, layout.trim_width_mm);
  const trimH = Math.max(40, layout.trim_height_mm);
  const stageW = stageSize.width || 560;
  const stageH = stageSize.height || 460;
  const pxPerMm =
    view === 'page'
      ? Math.max(
          0.6,
          Math.floor(Math.min((stageW - 32) / trimW, (stageH - 68) / trimH) * 20) / 20,
        )
      : Math.max(
          0.5,
          Math.floor(Math.min((stageW - 32) / (2 * trimW), (stageH - 90) / trimH) * 20) / 20,
        );
  const paperW = Math.round(trimW * pxPerMm);
  const paperH = Math.round(trimH * pxPerMm);
  const marginRect = rectoMarginRectPx(paperW, paperH, layout);

  const paBounds = bounds.page_artwork;
  const minZoom = pageArtworkMinZoom(framing.fit, paBounds);
  const maxZoom = paBounds.zoom.max;
  const offsetMin = paBounds.offset_x.min;
  const offsetMax = paBounds.offset_x.max;

  const natural = loadedSize && loadedSize.url === artworkUrl ? loadedSize : null;
  const frameRect =
    framing.fit === 'margins'
      ? { left: marginRect.left, top: marginRect.top, width: marginRect.width, height: marginRect.height }
      : { left: 0, top: 0, width: paperW, height: paperH };

  const placement = computePreviewPlacement({
    srcW: natural?.w ?? 4,
    srcH: natural?.h ?? 3,
    frameW: frameRect.width,
    frameH: frameRect.height,
    fit: framing.fit,
    rotation: framing.rotation,
    zoom: framing.zoom,
    minZoom,
    offsetX: framing.offset_x,
    offsetY: framing.offset_y,
  });

  const framingActive = Boolean(assetId && activeTab === 'artwork' && view === 'page');

  // Artwork body pan + keyboard via shared useDragFrame (DA-10)
  const panStartRef = useRef<{ ox: number; oy: number } | null>(null);
  const panLatestRef = useRef<{ ox: number; oy: number }>({
    ox: framing.offset_x,
    oy: framing.offset_y,
  });

  const { dragging: bodyDragging, dragProps: bodyDragProps } = useDragFrame({
    disabled: !framingActive,
    axis: 'xy',
    onDragStart: () => {
      panStartRef.current = { ox: framing.offset_x, oy: framing.offset_y };
      panLatestRef.current = { ox: framing.offset_x, oy: framing.offset_y };
    },
    onDragMove: (ctx) => {
      const start = panStartRef.current;
      if (!start) return;
      const next = applyDragDeltaToOffsets({
        startOffsetX: start.ox,
        startOffsetY: start.oy,
        deltaPxX: ctx.dx,
        deltaPxY: ctx.dy,
        panRangeX: placement.panRangeX,
        panRangeY: placement.panRangeY,
      });
      panLatestRef.current = { ox: next.offsetX, oy: next.offsetY };
      onDraftFraming({ offset_x: next.offsetX, offset_y: next.offsetY }, null);
    },
    onDragEnd: () => {
      const d = panLatestRef.current;
      panStartRef.current = null;
      onCommitFraming({ offset_x: d.ox, offset_y: d.oy });
    },
    onDragCancel: () => {
      panStartRef.current = null;
      setRefusedBound(false);
      onCancelFraming();
    },
    onStep: (dx, dy, { coarse }) => {
      const step = (offsetMax - offsetMin) * (coarse ? 0.1 : 0.01);
      const clamp = (v: number) =>
        Math.round(Math.max(offsetMin, Math.min(offsetMax, v)) * 100) / 100;
      const nextOx = placement.canPanX ? clamp(framing.offset_x + dx * step) : framing.offset_x;
      const nextOy = placement.canPanY ? clamp(framing.offset_y + dy * step) : framing.offset_y;
      setRefusedBound(false);
      onStepFraming({ offset_x: nextOx, offset_y: nextOy }, null);
    },
    onResize: (delta, { coarse }) => {
      const step = coarse ? 0.1 : 0.01;
      const raw = framing.zoom + delta * step;
      const hit: 'min' | 'max' | null =
        raw <= minZoom + 1e-4 ? 'min' : raw >= maxZoom - 1e-4 ? 'max' : null;
      const nextZoom = Math.round(Math.max(minZoom, Math.min(maxZoom, raw)) * 100) / 100;
      setRefusedBound(hit !== null);
      onStepFraming({ zoom: nextZoom }, hit);
    },
  });

  // Corner handle scaling about artwork center
  const scaleStartRef = useRef<{
    startZoom: number;
    centerX: number;
    centerY: number;
    d0: number;
  } | null>(null);
  const scaleLatestRef = useRef<number>(framing.zoom);

  const handleCornerStart = (clientX: number, clientY: number) => {
    const paperRect = paperElRef.current?.getBoundingClientRect();
    if (!paperRect) return;
    const cx = paperRect.left + frameRect.left + placement.dx + placement.visW * 0.5;
    const cy = paperRect.top + frameRect.top + placement.dy + placement.visH * 0.5;
    const d0 = Math.max(12, Math.hypot(clientX - cx, clientY - cy));
    scaleStartRef.current = { startZoom: framing.zoom, centerX: cx, centerY: cy, d0 };
    scaleLatestRef.current = framing.zoom;
  };

  const handleCornerMove = (clientX: number, clientY: number) => {
    const s = scaleStartRef.current;
    if (!s) return;
    const d = Math.hypot(clientX - s.centerX, clientY - s.centerY);
    const raw = s.startZoom * (d / s.d0);
    const hit: 'min' | 'max' | null =
      raw <= minZoom + 1e-4 ? 'min' : raw >= maxZoom - 1e-4 ? 'max' : null;
    const nextZoom = Math.round(Math.max(minZoom, Math.min(maxZoom, raw)) * 100) / 100;
    setRefusedBound(hit !== null);
    scaleLatestRef.current = nextZoom;
    onDraftFraming({ zoom: nextZoom }, hit);
  };

  const handleCornerEnd = () => {
    const z = scaleLatestRef.current;
    scaleStartRef.current = null;
    setRefusedBound(false);
    onCommitFraming({ zoom: z });
  };

  const handleCornerCancel = () => {
    scaleStartRef.current = null;
    setRefusedBound(false);
    onCancelFraming();
  };

  // Artwork box relative to paper top-left
  const artBox = {
    left: frameRect.left + placement.dx,
    top: frameRect.top + placement.dy,
    width: placement.visW,
    height: placement.visH,
  };

  // Pin handles 10px inside stage edges when artwork extends past paper
  const pinX = (val: number) => Math.max(-24, Math.min(paperW + 24, val));
  const pinY = (val: number) => Math.max(-24, Math.min(paperH + 24, val));
  const cornerCoords: Record<CornerId, { x: number; y: number }> = {
    nw: { x: pinX(artBox.left), y: pinY(artBox.top) },
    ne: { x: pinX(artBox.left + artBox.width), y: pinY(artBox.top) },
    se: { x: pinX(artBox.left + artBox.width), y: pinY(artBox.top + artBox.height) },
    sw: { x: pinX(artBox.left), y: pinY(artBox.top + artBox.height) },
  };

  const renderPaperContent = () => (
    <div
      ref={paperElRef}
      className={styles.paper}
      style={{ width: paperW, height: paperH }}
      data-testid="book-pages-stage-paper"
    >
      <div className={styles.paperContent} style={{ opacity: pageOff ? 0.35 : 1 }}>
        {assetId && artworkUrl ? (
          <div
            className={styles.paperArtClip}
            style={{
              left: frameRect.left,
              top: frameRect.top,
              width: frameRect.width,
              height: frameRect.height,
            }}
          >
            <img
              src={artworkUrl}
              alt=""
              draggable={false}
              className={styles.paperArtImg}
              style={{
                width: placement.preW,
                height: placement.preH,
                left: placement.left,
                top: placement.top,
                transform: placement.deg ? `rotate(${placement.deg}deg)` : undefined,
              }}
              onLoad={(e) => {
                const img = e.currentTarget;
                if (img.naturalWidth > 0 && img.naturalHeight > 0) {
                  setLoadedSize({ url: artworkUrl, w: img.naturalWidth, h: img.naturalHeight });
                }
              }}
            />
          </div>
        ) : isBlankLeaf ? (
          <div className={styles.blankLeafStageLabel}>{t('pageDesign.kind.blank_leaf')}</div>
        ) : cachedSvg ? (
          <div
            className={styles.svgPageHost}
            // Core-generated Typst SVG (the one sanctioned SVG sink in Studio)
            dangerouslySetInnerHTML={{ __html: cachedSvg }}
          />
        ) : null}
      </div>

      {/* Margin guide */}
      <div
        className={styles.paperMarginGuide}
        style={{
          left: marginRect.left,
          top: marginRect.top,
          width: marginRect.width,
          height: marginRect.height,
          opacity: assetId && framing.fit === 'margins' ? 0.55 : 0.28,
        }}
        aria-hidden="true"
      />

      {/* Interactive artwork frame + 4 corner handles (only on Artwork tab in Page view) */}
      {framingActive && artworkUrl && (
        <>
          <div
            role="group"
            tabIndex={0}
            aria-label={t('pageDesign.frameLabel')}
            data-q-tip={t('pageDesign.frameTip')}
            data-refused={refusedBound ? '' : undefined}
            data-testid="book-pages-artwork-frame"
            className={`${styles.artFrameBox} ${
              placement.canPan ? styles.artFrameMovable : ''
            } ${bodyDragging ? styles.artFrameDragging : ''}`}
            style={{
              left: artBox.left,
              top: artBox.top,
              width: artBox.width,
              height: artBox.height,
            }}
            {...bodyDragProps}
          />
          {CORNERS.map((c) => (
            <CornerHandle
              key={c.id}
              corner={c.id}
              x={cornerCoords[c.id].x}
              y={cornerCoords[c.id].y}
              cursor={c.cursor}
              refused={refusedBound}
              disabled={!framingActive}
              onStart={handleCornerStart}
              onMove={handleCornerMove}
              onEnd={handleCornerEnd}
              onCancel={handleCornerCancel}
            />
          ))}
        </>
      )}
    </div>
  );

  // Determine spread placement (odd = recto = right in LTR, left in RTL)
  const pageNum = activeEntry?.page ?? 1;
  const isOdd = pageNum % 2 === 1;
  const selectedOnRight = isRtl ? !isOdd : isOdd;
  const facing = activeEntry?.facing ?? 'none';
  const facingPageNum = selectedOnRight ? pageNum - 1 : pageNum + 1;

  const captionStr = [
    activeEntry?.page != null
      ? `${activeEntry.exact ? '' : '~'}${t('canvas.pageNum', { page: activeEntry.page })}`
      : null,
    t('pageDesign.trimSize', {
      width: formatNumber(trimW, 0),
      height: formatNumber(trimH, 0),
    }),
  ]
    .filter(Boolean)
    .join(' · ');

  const renderFacingStandIn = () => {
    if (facing === 'none') return null;
    return (
      <div className={styles.spreadSide}>
        <div
          className={styles.paper}
          style={{ width: paperW, height: paperH }}
          aria-hidden="true"
        >
          {facing === 'text' && (
            <div
              className={styles.standInLines}
              style={{
                left: marginRect.left,
                top: marginRect.top,
                width: marginRect.width,
                height: marginRect.height,
              }}
            >
              {Array.from({ length: 14 }, (_, i) => (
                <span key={i} style={{ width: i === 13 ? '58%' : '100%' }} />
              ))}
            </div>
          )}
        </div>
        <span className={`${styles.pageCaption} q-mono`}>
          {facing === 'blank' && facingPageNum > 0
            ? t('canvas.pageNumBlank', { page: facingPageNum })
            : facingPageNum > 0
              ? t('canvas.pageNum', { page: facingPageNum })
              : ''}
        </span>
      </div>
    );
  };

  return (
    <div className={styles.stageCol}>
      <QPreviewStage<BookPagesView>
        testId="book-pages-stage"
        stageTestId="book-pages-stage-surface"
        className={styles.stagePane}
        stageClassName={styles.stageSurface}
        pending={svgRunner.pending}
        pendingLabel={t('common.loading')}
        cornerExtra={
          pageOff ? (
            <QBadge tone="neutral" testId="book-pages-not-printed-badge">
              {t('pageDesign.notPrinted')}
            </QBadge>
          ) : undefined
        }
        viewSwitch={{
          value: view,
          onChange: onViewChange,
          ariaLabel: t('impose.preview.tabsLabel'),
          testId: 'book-pages-view-switch',
          options: [
            { value: 'page', label: t('images.viewPage'), icon: <PageFrame size={13} /> },
            { value: 'spread', label: t('topbar.viewSpread'), icon: <BookOpen size={13} /> },
          ],
        }}
        headerEnd={
          <span
            className={styles.estimatedSlot}
            style={{ visibility: exactNumbers ? 'hidden' : 'visible' }}
          >
            <QBadge tone="neutral" title={t('bookOpt.previewEstimatedTip')}>
              {t('bookOpt.previewEstimated')}
            </QBadge>
          </span>
        }
      >
        <div
          ref={stageRef}
          className={styles.stageInner}
          style={{ padding: isCoarse ? 12 : 16 }}
        >
          {view === 'page' ? (
            <div className={styles.singlePageWrap}>
              {renderPaperContent()}
              <span className={`${styles.pageCaption} q-mono`}>{captionStr}</span>
            </div>
          ) : (
            <div className={styles.spreadWrap} data-testid="book-pages-spread-view">
              {selectedOnRight ? (
                <>
                  {renderFacingStandIn()}
                  {facing !== 'none' && <span className={styles.spreadSpine} aria-hidden="true" />}
                  <div className={styles.spreadSide}>
                    {renderPaperContent()}
                    <span className={`${styles.pageCaption} q-mono`}>
                      {activeEntry?.page != null
                        ? `${activeEntry.exact ? '' : '~'}${t('canvas.pageNum', { page: activeEntry.page })}`
                        : ''}
                    </span>
                  </div>
                </>
              ) : (
                <>
                  <div className={styles.spreadSide}>
                    {renderPaperContent()}
                    <span className={`${styles.pageCaption} q-mono`}>
                      {activeEntry?.page != null
                        ? `${activeEntry.exact ? '' : '~'}${t('canvas.pageNum', { page: activeEntry.page })}`
                        : ''}
                    </span>
                  </div>
                  {facing !== 'none' && <span className={styles.spreadSpine} aria-hidden="true" />}
                  {renderFacingStandIn()}
                </>
              )}
            </div>
          )}
        </div>
      </QPreviewStage>
    </div>
  );
}
