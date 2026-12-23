import { useCallback, useLayoutEffect, useRef, useState } from 'react';
import type {
  ContractBounds,
  ImageDiagnostic,
} from '@/client/types';
import { CanvasPill, ZoomControls } from '@/features/canvas/CanvasPill';
import {
  centerStageView,
  STAGE_PAD,
  type StageView,
  stageView,
  useElementSize,
  useFitZoom,
} from '@/features/canvas/canvasHooks';
import { useCanvasGestures } from '@/features/canvas/useCanvasGestures';
import {
  applyDragDeltaToOffsets,
  computeImagePreviewFrame,
  type ImagePreviewLayout,
  mockPageSizePx,
  previewCaptionStyle,
  rectoMarginRectPx,
  svgAspectError,
  trimSizePt,
} from '@/features/panels/artworkFraming';
import { useI18n } from '@/i18n';
import {
  DRAG_HIT_TARGET_PX,
  isPreviewLinkActive,
  previewLinkAttrs,
  QBadge,
  QButton,
  QLightbox,
  useDragFrame,
  useMediaQuery,
} from '@/ui';
import { TriangleAlert, ZoomIn } from '@/ui/icons';
import {
  computeBoundaryRect,
  computeCropRect,
  type CropHandleId,
  cropFitSpan,
  cropHandleLayout,
  cropPixelDimensions,
  type ImagePreviewLink,
  imageReadoutFlags,
  type ImageSpecValues,
  type ImageStageView,
  type LiveImageMetrics,
  printDimension,
  resizeCropFromHandle,
} from './illustrationsModel';
import styles from './Illustrations.module.css';

// The short phone figure fits the zoom controls beside the artwork, with the page inset opposite.
const SIDE_TOOLS_WIDTH = 84;
/** Part of each side pad a scrollbar may take before the fitted width itself has to scroll. */
const SCROLLBAR_ROOM = 8;
const NO_PAGE_TURNS = { enabled: false, dir: 'ltr', onPrev: () => {}, onNext: () => {} } as const;

const ALL_HANDLES: readonly {
  id: CropHandleId;
  cursor: string;
  edgeAxis?: 'x' | 'y';
}[] = [
  { id: 'nw', cursor: 'nwse-resize' },
  { id: 'n', cursor: 'ns-resize', edgeAxis: 'y' },
  { id: 'ne', cursor: 'nesw-resize' },
  { id: 'e', cursor: 'ew-resize', edgeAxis: 'x' },
  { id: 'se', cursor: 'nwse-resize' },
  { id: 's', cursor: 'ns-resize', edgeAxis: 'y' },
  { id: 'sw', cursor: 'nesw-resize' },
  { id: 'w', cursor: 'ew-resize', edgeAxis: 'x' },
];

export interface IllustrationsStageToolsProps {
  toneApproximate: boolean;
  showOriginal: boolean;
  onToggleOriginal: () => void;
  unreadable: boolean;
  /** False while no preview image is loaded yet or the file cannot be read. */
  canInspect: boolean;
  onInspect: () => void;
}

/** Stage bar tools: the approximate-tone badge, Compare original, and Inspect original. */
export function IllustrationsStageTools({
  toneApproximate,
  showOriginal,
  onToggleOriginal,
  unreadable,
  canInspect,
  onInspect,
}: IllustrationsStageToolsProps) {
  const { t } = useI18n();
  return (
    <>
      <span className={styles.approxSlot}>
        <span className={styles.toneBadge} style={{ visibility: toneApproximate ? 'visible' : 'hidden' }}>
          <QBadge tone="neutral" title={t('images.toneApproxTip')}>
            {t('images.toneApprox')}
          </QBadge>
        </span>
        <QBadge
          className={styles.scaleBadge}
          testId="image-preview-fidelity"
          tone="neutral"
          title={toneApproximate ? t('images.toneApproxTip') : undefined}
        >
          {t('impose.preview.notToScale')}
        </QBadge>
      </span>
      <QButton
        variant="ghost"
        size="xs"
        active={showOriginal}
        pressed={showOriginal}
        disabled={unreadable}
        title={t('images.compareOriginalTip')}
        testId="image-toggle-original"
        onClick={onToggleOriginal}
      >
        {t('images.compareOriginal')}
      </QButton>
      <QButton
        variant="ghost"
        size="xs"
        icon={<ZoomIn size={14} />}
        disabled={!canInspect}
        ariaLabel={t('images.inspectOriginal')}
        title={t('images.inspectOriginalTip')}
        testId="image-inspect-original"
        onClick={onInspect}
      />
    </>
  );
}

export interface IllustrationsStageProps {
  item: ImageDiagnostic;
  name: string;
  previewUrl: string | null;
  values: ImageSpecValues;
  metrics: LiveImageMetrics;
  bounds: ContractBounds;
  layout: ImagePreviewLayout;
  caption: string;
  hasCaption: boolean;
  filterCss: string;
  view: ImageStageView;
  onViewChange: (view: ImageStageView) => void;
  showOriginal: boolean;
  inspectOpen: boolean;
  onInspectOpenChange: (open: boolean) => void;
  linked: ImagePreviewLink | null;
  stageHandlers: React.HTMLAttributes<HTMLDivElement>;
  onDraftCrop: (next: { zoom?: number; offsetX?: number; offsetY?: number; hitMax?: boolean }) => void;
  onCommitCrop: (next: { zoom?: number; offsetX?: number; offsetY?: number }) => void;
  onCancelCrop: () => void;
  onStepCrop: (next: { zoom: number; offsetX: number; offsetY: number; hitMax: boolean }) => void;
  onActivateLink: (link: ImagePreviewLink) => void;
}

function CropHandle({
  handle,
  inactive,
  cursor,
  disabled,
  onStart,
  onMove,
  onEnd,
  onCancel,
}: {
  handle: CropHandleId;
  inactive: boolean;
  cursor: string;
  disabled: boolean;
  onStart: (handle: CropHandleId) => void;
  onMove: (handle: CropHandleId, dx: number, dy: number) => void;
  onEnd: () => void;
  onCancel: () => void;
}) {
  const { dragProps } = useDragFrame({
    disabled: disabled || inactive,
    axis: 'xy',
    onDragStart: () => onStart(handle),
    onDragMove: (ctx) => onMove(handle, ctx.dx, ctx.dy),
    onDragEnd: () => onEnd(),
    onDragCancel: () => onCancel(),
  });

  const posClass = styles[`cropHandle_${handle}` as keyof typeof styles];

  return (
    <div
      className={`${styles.cropHandleHit} ${posClass} ${inactive ? styles.cropHandleInactive : ''}`}
      style={{ cursor: inactive || disabled ? 'default' : cursor }}
      aria-hidden="true"
      data-testid={`image-crop-handle-${handle}`}
      data-canvas-drag=""
      {...dragProps}
      onPointerDown={(e) => {
        e.stopPropagation();
        dragProps.onPointerDown(e);
      }}
    >
      <span className={styles.cropHandleVisual} />
    </div>
  );
}

/**
 * Illustrations direct-manipulation figure (`illustrations/spec-r2.md` §§2.4–2.5) mounted as the
 * `QOptionsDialog` preview figure: crop frame and handles in Image view, pan in Page view, both
 * on the shared `useDragFrame`.
 */
export function IllustrationsStage({
  item,
  name,
  previewUrl,
  values,
  metrics,
  bounds,
  layout,
  caption,
  hasCaption,
  filterCss,
  view,
  onViewChange,
  showOriginal,
  inspectOpen,
  onInspectOpenChange,
  linked,
  stageHandlers,
  onDraftCrop,
  onCommitCrop,
  onCancelCrop,
  onStepCrop,
  onActivateLink,
}: IllustrationsStageProps) {
  const { t, formatNumber } = useI18n();
  const isCoarse = useMediaQuery('(pointer: coarse)');
  const handleSize = DRAG_HIT_TARGET_PX[isCoarse ? 'coarse' : 'fine'];
  const zoomState = useFitZoom();
  const [stageRef, stageSize] = useElementSize();
  const viewportRef = useRef<HTMLDivElement | null>(null);
  const lastViewport = useRef<{ figure: string; view: StageView } | null>(null);
  const [loadedSize, setLoadedSize] = useState<{ url: string; w: number; h: number } | null>(null);
  const [liveAnnouncement, setLiveAnnouncement] = useState('');
  const [hitMaxRefusal, setHitMaxRefusal] = useState(false);

  const [lastPreviewUrl, setLastPreviewUrl] = useState<string | null>(previewUrl);
  if (previewUrl && previewUrl !== lastPreviewUrl) {
    setLastPreviewUrl(previewUrl);
  }
  const shownUrl = previewUrl ?? lastPreviewUrl;

  const { isSvg, isUnreadable, isHidden } = imageReadoutFlags(item);
  const fallback = item.raster_overflow
    ? <TriangleAlert size={18} aria-hidden="true" />
    : <span>{isUnreadable ? t('images.unreadable') : item.mime}</span>;
  const zoomBounds = bounds.image.zoom;
  const offsetBounds = bounds.image.offset_x;

  const naturalSize = loadedSize && loadedSize.url === shownUrl ? loadedSize : null;
  const srcW = item.width_px ?? item.limits?.svg_viewport?.[0] ?? naturalSize?.w ?? 4;
  const srcH = item.height_px ?? item.limits?.svg_viewport?.[1] ?? naturalSize?.h ?? 3;
  const aspectError = svgAspectError(item.limits?.svg_viewport);
  const swapped = !showOriginal && (values.rotation === 'deg90' || values.rotation === 'deg270');
  const rotW = swapped ? srcH : srcW;
  const rotH = swapped ? srcW : srcH;

  const stageW = stageSize.width || 560;
  const stageH = stageSize.height || 440;
  // A fitted figure must clear the zoom bar, DPI notice and page inset at either pointer size.
  const sideTools = stageH < 200 && stageW >= 260;
  // The crop's own fit leaves room for its handles, so beside the tools it can take the full height.
  const sideToolsGap = view === 'image' ? 0 : 4;
  const topSpace = sideTools ? sideToolsGap : view === 'image' ? 32 : 26;
  const bottomSpace = sideTools ? sideToolsGap : STAGE_PAD.bottom;
  const availableHeight = Math.max(1, stageH - topSpace - bottomSpace);
  const pagePt = trimSizePt(layout);
  const insetW = Math.min(
    SIDE_TOOLS_WIDTH,
    Math.round(stageW / 5),
    Math.floor((availableHeight * pagePt.width) / pagePt.height),
  );
  const toolsSpace = SIDE_TOOLS_WIDTH + 4;
  const endSpace = view === 'image' ? insetW + 8 : sideTools ? toolsSpace : 16;
  const startSpace = sideTools ? toolsSpace : endSpace;
  const availableWidth = Math.max(1, stageW - startSpace - endSpace);
  const pageWidthScale = availableWidth / pagePt.width;
  const pageFitScale = Math.min(pageWidthScale, availableHeight / pagePt.height);
  // Viewport zoom enlarges the figure on screen. Print scale is `values.zoom`, and neither moves the other.
  const fillWidth = zoomState.mode === 'width';
  const scale = view === 'image'
    ? pageFitScale
    : fillWidth ? pageWidthScale : pageFitScale * zoomState.zoom;
  const { mockW, mockH } = mockPageSizePx(scale, layout);
  const marginRect = rectoMarginRectPx(mockW, mockH, layout);
  const plateFit = showOriginal ? 'margins' : values.plateFit;
  const pageBox = values.placement === 'full_page_plate' && plateFit !== 'margins'
    ? { left: 0, top: 0, width: mockW, height: mockH }
    : marginRect;
  const controlsFrame = computeImagePreviewFrame({
    placement: values.placement,
    layout,
    mockW,
    mockH,
    marginRect,
    srcW,
    srcH,
    aspectError,
    visualWidthPct: metrics.printedPct,
    plateFrame: showOriginal ? undefined : metrics.plateFrame,
    caption: hasCaption ? caption : null,
    rotation: showOriginal ? 'deg0' : values.rotation,
    plateFit,
    zoom: showOriginal ? 1 : values.zoom,
    offsetX: showOriginal ? 0 : values.offsetX,
    offsetY: showOriginal ? 0 : values.offsetY,
  });

  // Compare widths along the printed frame. A scaled-up copy of a tall source
  // would cover the caption and run off the bottom of the paper.
  const askedWidth = values.placement === 'inline' && !showOriginal && metrics.heldBy !== 'none'
    ? marginRect.width * (metrics.askedPct / 100)
    : null;
  const askedTip = askedWidth === null ? undefined : t('images.askedTip', {
    asked: printDimension(metrics.askedPct, formatNumber),
    real: printDimension(metrics.printedPct, formatNumber),
  });

  const insetScale = insetW / mockW;
  const insetH = mockH * insetScale;
  const cropSettings = {
    placement: values.placement,
    plateFit: values.plateFit,
    rotation: values.rotation,
    srcW,
    srcH,
    aspectError,
    layout,
    plateFrame: metrics.plateFrame,
    caption: hasCaption ? caption : null,
    zoom: values.zoom,
    offsetX: values.offsetX,
    offsetY: values.offsetY,
    minZoom: zoomBounds.min,
  };
  const crop = computeCropRect(cropSettings);
  const imageWidthScale = cropFitSpan(availableWidth, handleSize, crop.ratioX, zoomBounds.max) / rotW;
  const imageFitScale = Math.min(
    imageWidthScale,
    cropFitSpan(availableHeight, handleSize, crop.ratioY, zoomBounds.max) / rotH,
  );
  const imageScale = fillWidth ? imageWidthScale : imageFitScale * zoomState.zoom;
  const imageBox = { w: rotW * imageScale, h: rotH * imageScale };
  const handles = cropHandleLayout(crop, imageBox, handleSize, {
    width: Math.max(availableWidth, imageBox.w + handleSize),
    height: Math.max(availableHeight, imageBox.h + handleSize),
  });
  const relativeZoom = view === 'image' ? imageScale / imageFitScale : scale / pageFitScale;
  // Paint subpixel strips as a single hairline. Preserve the physical dimensions
  // above for all readouts, anchors and pointer deltas.
  const shortSide = view === 'page'
    ? Math.min(controlsFrame.placement.visW, controlsFrame.placement.visH)
    : Math.min(imageBox.w * (showOriginal ? 1 : crop.width), imageBox.h * (showOriginal ? 1 : crop.height));

  const boundary =
    showOriginal || isHidden || isUnreadable || isSvg
      ? null
      : computeBoundaryRect({
          zCap: metrics.zCap,
          crop,
          placement: values.placement,
          capToNaturalSize: values.capToNaturalSize,
          zoomMin: zoomBounds.min,
          zoomMax: zoomBounds.max,
        });

  const cropPastBoundary =
    boundary !== null &&
    (crop.width < boundary.width - 0.005 || crop.height < boundary.height - 0.005);

  // Refs for drag sessions
  const dragStartRef = useRef<{
    zoom: number;
    offsetX: number;
    offsetY: number;
    crop: typeof crop;
  } | null>(null);
  const latestDraftRef = useRef<{ zoom: number; offsetX: number; offsetY: number }>({
    zoom: values.zoom,
    offsetX: values.offsetX,
    offsetY: values.offsetY,
  });

  const announceCrop = (nextZoom: number, nextOx: number, nextOy: number) => {
    const nextCrop = computeCropRect({
      ...cropSettings,
      zoom: nextZoom,
      offsetX: nextOx,
      offsetY: nextOy,
    });
    const px = cropPixelDimensions(item, values.rotation, nextCrop);
    if (!px) return;
    setLiveAnnouncement(
      t('images.cropValue', { pct: Math.round(nextCrop.width * 100) }),
    );
  };

  // Crop body drag & keyboard manipulation via shared useDragFrame (DA-10)
  const cropDisabled = showOriginal || isHidden || isUnreadable;
  const { dragging: cropDragging, dragProps: cropDragProps } = useDragFrame({
    disabled: cropDisabled,
    axis: 'xy',
    onDragStart: () => {
      dragStartRef.current = {
        zoom: values.zoom,
        offsetX: values.offsetX,
        offsetY: values.offsetY,
        crop,
      };
      latestDraftRef.current = {
        zoom: values.zoom,
        offsetX: values.offsetX,
        offsetY: values.offsetY,
      };
    },
    onDragMove: (ctx) => {
      const start = dragStartRef.current;
      if (!start) return;
      const next = applyDragDeltaToOffsets({
        startOffsetX: start.offsetX,
        startOffsetY: start.offsetY,
        deltaPxX: ctx.dx,
        deltaPxY: ctx.dy,
        panRangeX: start.crop.canMoveX ? (1 - start.crop.width) * imageBox.w : 0,
        panRangeY: start.crop.canMoveY ? (1 - start.crop.height) * imageBox.h : 0,
      });
      const last = latestDraftRef.current;
      if (next.offsetX === last.offsetX && next.offsetY === last.offsetY) return;
      latestDraftRef.current = { zoom: start.zoom, ...next };
      onDraftCrop(next);
    },
    onDragEnd: () => {
      const d = latestDraftRef.current;
      const start = dragStartRef.current;
      dragStartRef.current = null;
      if (start && start.offsetX === d.offsetX && start.offsetY === d.offsetY) onCancelCrop();
      else onCommitCrop({ offsetX: d.offsetX, offsetY: d.offsetY });
    },
    onDragCancel: () => {
      dragStartRef.current = null;
      setHitMaxRefusal(false);
      onCancelCrop();
    },
    onStep: (dx, dy, { coarse }) => {
      const range = offsetBounds.max - offsetBounds.min;
      const step = range * (coarse ? 0.1 : 0.01);
      const clampOff = (v: number) =>
        Math.round(Math.max(offsetBounds.min, Math.min(offsetBounds.max, v)) * 100) / 100;
      const nextOx = dx && crop.canMoveX ? clampOff(values.offsetX + dx * step) : values.offsetX;
      const nextOy = dy && crop.canMoveY ? clampOff(values.offsetY + dy * step) : values.offsetY;
      if (nextOx === values.offsetX && nextOy === values.offsetY) return;
      setHitMaxRefusal(false);
      onStepCrop({ zoom: values.zoom, offsetX: nextOx, offsetY: nextOy, hitMax: false });
      announceCrop(values.zoom, nextOx, nextOy);
    },
    onResize: (delta, { coarse }) => {
      // + enlarges frame (decreases zoom), - shrinks frame (increases zoom) per spec 2.5
      const zRange = zoomBounds.max - zoomBounds.min;
      const zStep = zRange * (coarse ? 0.1 : 0.01);
      const rawZoom = values.zoom - delta * zStep;
      const hitMax = rawZoom >= zoomBounds.max - 1e-4;
      const nextZoom = Math.round(Math.max(zoomBounds.min, Math.min(zoomBounds.max, rawZoom)) * 1000) / 1000;
      setHitMaxRefusal(hitMax);
      onStepCrop({ zoom: nextZoom, offsetX: values.offsetX, offsetY: values.offsetY, hitMax });
      announceCrop(nextZoom, values.offsetX, values.offsetY);
    },
  });

  // Handle drag callbacks
  const [resizing, setResizing] = useState<CropHandleId | null>(null);
  const handleResizeStart = (handle: CropHandleId) => {
    setResizing(handle);
    dragStartRef.current = {
      zoom: values.zoom,
      offsetX: values.offsetX,
      offsetY: values.offsetY,
      crop,
    };
    latestDraftRef.current = {
      zoom: values.zoom,
      offsetX: values.offsetX,
      offsetY: values.offsetY,
    };
  };

  const handleResizeMove = useCallback(
    (handle: CropHandleId, dx: number, dy: number) => {
      const start = dragStartRef.current;
      if (!start) return;
      // Start at the true crop edge, including when the user grabs a large
      // touch target a little outside the picture.
      const { left, top, width, height } = start.crop;
      const pointerNormX = left + (handle.includes('e') ? width : 0) + dx / imageBox.w;
      const pointerNormY = top + (handle.includes('s') ? height : 0) + dy / imageBox.h;
      const res = resizeCropFromHandle({
        handle,
        startCrop: start.crop,
        pointerNormX,
        pointerNormY,
        boxW: imageBox.w,
        boxH: imageBox.h,
        zCap: metrics.zCap,
        zoomBounds,
        offsetBounds,
      });
      setHitMaxRefusal(res.hitMax);
      latestDraftRef.current = { zoom: res.zoom, offsetX: res.offsetX, offsetY: res.offsetY };
      onDraftCrop({ zoom: res.zoom, offsetX: res.offsetX, offsetY: res.offsetY, hitMax: res.hitMax });
    },
    [imageBox.w, imageBox.h, metrics.zCap, zoomBounds, offsetBounds, onDraftCrop],
  );

  const handleResizeEnd = useCallback(() => {
    setResizing(null);
    const d = latestDraftRef.current;
    dragStartRef.current = null;
    setHitMaxRefusal(d.zoom >= zoomBounds.max - 1e-4);
    onCommitCrop({ zoom: d.zoom, offsetX: d.offsetX, offsetY: d.offsetY });
  }, [onCommitCrop, zoomBounds.max]);

  const handleResizeCancel = useCallback(() => {
    setResizing(null);
    dragStartRef.current = null;
    setHitMaxRefusal(false);
    onCancelCrop();
  }, [onCancelCrop]);

  // Page view pan drag via shared useDragFrame (DA-10)
  const pagePanMovedRef = useRef(false);
  const pagePanStartRef = useRef<{ ox: number; oy: number } | null>(null);
  const pagePanLatestRef = useRef<{ ox: number; oy: number }>({
    ox: values.offsetX,
    oy: values.offsetY,
  });
  const canPanPage =
    !showOriginal && !isHidden && !isUnreadable && controlsFrame.placement.canPan;

  const { dragging: pagePanning, dragProps: pagePanProps } = useDragFrame({
    disabled: !canPanPage,
    axis: 'xy',
    onDragStart: () => {
      pagePanMovedRef.current = false;
      pagePanStartRef.current = { ox: values.offsetX, oy: values.offsetY };
      pagePanLatestRef.current = { ox: values.offsetX, oy: values.offsetY };
    },
    onDragMove: (ctx) => {
      const start = pagePanStartRef.current;
      if (!start) return;
      if (Math.hypot(ctx.dx, ctx.dy) >= 2) pagePanMovedRef.current = true;
      if (!pagePanMovedRef.current) return;
      const next = applyDragDeltaToOffsets({
        startOffsetX: start.ox,
        startOffsetY: start.oy,
        deltaPxX: ctx.dx,
        deltaPxY: ctx.dy,
        panRangeX: controlsFrame.placement.panRangeX,
        panRangeY: controlsFrame.placement.panRangeY,
      });
      const last = pagePanLatestRef.current;
      if (next.offsetX === last.ox && next.offsetY === last.oy) return;
      pagePanLatestRef.current = { ox: next.offsetX, oy: next.offsetY };
      onDraftCrop({ offsetX: next.offsetX, offsetY: next.offsetY });
    },
    onDragEnd: () => {
      const d = pagePanLatestRef.current;
      const start = pagePanStartRef.current;
      pagePanStartRef.current = null;
      if (!pagePanMovedRef.current) return;
      if (start && start.ox === d.ox && start.oy === d.oy) onCancelCrop();
      else onCommitCrop({ offsetX: d.ox, offsetY: d.oy });
    },
    onDragCancel: () => {
      pagePanStartRef.current = null;
      onCancelCrop();
    },
  });

  const capDpi = metrics.capMark?.dpi ?? null;
  const guideBelow = crop.top < 1 - crop.top - crop.height;
  const guideRoom = (guideBelow ? 1 - crop.top - crop.height : crop.top) * imageBox.h;
  const showAtMaxOutline = hitMaxRefusal || values.zoom >= zoomBounds.max - 1e-4;
  const pageAlignJustify =
    values.alignment === 'left'
      ? 'flex-start'
      : values.alignment === 'right'
        ? 'flex-end'
        : 'center';

  // CSS centres the painted image and frame, including the one-pixel minimum.
  // Apply only the displacement from centre so rotation never clips a hairline.
  const { placement } = controlsFrame;
  const imgRotDeg = placement.deg;
  const framedStyle = (factor = 1): React.CSSProperties => ({
    width: placement.preW * factor,
    height: placement.preH * factor,
    left: `calc(50% + ${(placement.dx - placement.panRangeX / 2) * factor}px)`,
    top: `calc(50% + ${(placement.dy - placement.panRangeY / 2) * factor}px)`,
    transform: imgRotDeg ? `rotate(${imgRotDeg}deg)` : undefined,
    filter: showOriginal ? 'none' : filterCss,
  });

  // Zooming and rotating keep the point in the middle of the viewport. A new figure starts centred.
  const figure = `${view}:${item.asset_id}`;
  const [figureW, figureH] = view === 'image' ? [imageBox.w, imageBox.h] : [mockW, mockH];
  useLayoutEffect(() => {
    const el = viewportRef.current;
    if (!el) return;
    const last = lastViewport.current;
    const held = last?.figure === figure && last.view.overflowing ? last.view : undefined;
    centerStageView(el, held);
    lastViewport.current = { figure, view: stageView(el) };
  }, [figure, figureW, figureH, stageW, stageH]);

  useCanvasGestures(viewportRef, { zoom: zoomState, relative: relativeZoom, ...NO_PAGE_TURNS });

  const insetImgW = controlsFrame.frameW * insetScale;
  const insetImgH = controlsFrame.frameH * insetScale;

  // The fitted sizes already leave room for the handles. A stepped zoom outgrows them, so its pads
  // grow for the handles to scroll clear of the tools and the page inset.
  const handleRoom = view === 'image' && zoomState.mode === 'stepped' && relativeZoom > 1
    ? handleSize / 2 + SCROLLBAR_ROOM
    : 0;
  const contentPad: React.CSSProperties = {
    paddingBlock: `${Math.max(topSpace, handleRoom)}px ${Math.max(bottomSpace, handleRoom)}px`,
    paddingInline: `${startSpace - SCROLLBAR_ROOM + handleRoom}px ${endSpace - SCROLLBAR_ROOM + handleRoom}px`,
  };
  // Keep the fitted page's gutters scrollable from the first zoom step. Otherwise
  // a page that still fits along one axis recentres there instead of following the pointer.
  if (view === 'page' && zoomState.mode === 'stepped' && relativeZoom > 1) {
    const blockGap = (availableHeight - pagePt.height * pageFitScale) / 2;
    contentPad.paddingBlock = `${topSpace + blockGap}px ${bottomSpace + blockGap}px`;
    contentPad.paddingInline = (stageW - pagePt.width * pageFitScale) / 2;
  }
  // A crop that already shows the whole picture has nowhere to move, so a press pans the viewport.
  const cropMovable = !cropDisabled && (crop.canMoveX || crop.canMoveY);

  return (
    <>
      <div
        ref={stageRef}
        className={styles.stageInner}
        data-side-tools={sideTools || undefined}
        data-hairline={(!isUnreadable && shortSide < 1) || undefined}
        {...stageHandlers}
      >
        <div
          ref={viewportRef}
          className={styles.viewport}
          data-testid="image-viewport"
          onScroll={(e) => {
            lastViewport.current = { figure, view: stageView(e.currentTarget) };
          }}
        >
          {view === 'image' ? (
            <div className={styles.viewportContent} style={contentPad}>
              {isUnreadable || !shownUrl ? (
                <div className={styles.unreadableFrame} data-testid="image-unreadable-frame">
                  {fallback}
                </div>
              ) : (
                <div
                  className={styles.imageCropCanvas}
                  data-canvas-page="image"
                  style={{
                    width: imageBox.w,
                    height: imageBox.h,
                    opacity: isHidden ? 0.22 : 1,
                  }}
                  {...previewLinkAttrs('rotation')}
                  data-link-accent={
                    isPreviewLinkActive(linked, 'rotation') || isPreviewLinkActive(linked, 'tone')
                      ? ''
                      : undefined
                  }
                >
                  {/* Rotated raster/vector image */}
                  <img
                    src={shownUrl}
                    alt={name}
                    draggable={false}
                    className={styles.cropSourceImg}
                    style={{
                      width: swapped ? imageBox.h : imageBox.w,
                      height: swapped ? imageBox.w : imageBox.h,
                      transform: imgRotDeg ? `rotate(${imgRotDeg}deg)` : undefined,
                      filter: showOriginal ? 'none' : filterCss,
                    }}
                    onLoad={(e) => {
                      const img = e.currentTarget;
                      if (img.naturalWidth > 0 && img.naturalHeight > 0 && shownUrl) {
                        setLoadedSize({
                          url: shownUrl,
                          w: img.naturalWidth,
                          h: img.naturalHeight,
                        });
                      }
                    }}
                  />

                  {/* Dim mask outside crop frame + hatched/danger band when crop passes boundary */}
                  {!showOriginal && (
                    <svg
                      className={styles.cropOverlaySvg}
                      viewBox={`0 0 ${imageBox.w} ${imageBox.h}`}
                      aria-hidden="true"
                    >
                      <defs>
                        <pattern
                          id="il-crop-hatch"
                          width="8"
                          height="8"
                          patternUnits="userSpaceOnUse"
                          patternTransform="rotate(45)"
                        >
                          <rect
                            x="0"
                            y="0"
                            width="3"
                            height="8"
                            fill="var(--q-ink-muted)"
                            fillOpacity="0.4"
                          />
                        </pattern>
                      </defs>

                      {/* 4 dim rectangles around crop frame (avoids mask color issues) */}
                      {(crop.width < 0.999 || crop.height < 0.999) && (
                        <>
                          <rect
                            x={0}
                            y={0}
                            width={imageBox.w}
                            height={Math.max(0, crop.top * imageBox.h)}
                            fill="var(--q-bg-workbench)"
                            fillOpacity="0.6"
                          />
                          <rect
                            x={0}
                            y={(crop.top + crop.height) * imageBox.h}
                            width={imageBox.w}
                            height={Math.max(0, (1 - crop.top - crop.height) * imageBox.h)}
                            fill="var(--q-bg-workbench)"
                            fillOpacity="0.6"
                          />
                          <rect
                            x={0}
                            y={crop.top * imageBox.h}
                            width={Math.max(0, crop.left * imageBox.w)}
                            height={crop.height * imageBox.h}
                            fill="var(--q-bg-workbench)"
                            fillOpacity="0.6"
                          />
                          <rect
                            x={(crop.left + crop.width) * imageBox.w}
                            y={crop.top * imageBox.h}
                            width={Math.max(0, (1 - crop.left - crop.width) * imageBox.w)}
                            height={crop.height * imageBox.h}
                            fill="var(--q-bg-workbench)"
                            fillOpacity="0.6"
                          />
                        </>
                      )}

                      {/* Band between crop frame and dotted boundary when crop passes boundary */}
                      {boundary && cropPastBoundary && (
                        <path
                          fillRule="evenodd"
                          d={`M ${boundary.left * imageBox.w} ${boundary.top * imageBox.h} h ${boundary.width * imageBox.w} v ${boundary.height * imageBox.h} h ${-boundary.width * imageBox.w} Z M ${crop.left * imageBox.w} ${crop.top * imageBox.h} h ${crop.width * imageBox.w} v ${crop.height * imageBox.h} h ${-crop.width * imageBox.w} Z`}
                          fill={
                            values.placement === 'inline' && values.capToNaturalSize
                              ? 'url(#il-crop-hatch)'
                              : 'var(--q-danger)'
                          }
                          fillOpacity={
                            values.placement === 'inline' && values.capToNaturalSize ? 1 : 0.45
                          }
                        />
                      )}

                      {/* Dotted 150 DPI boundary with casing */}
                      {boundary && (
                        <g
                          {...previewLinkAttrs('cap')}
                          data-link-accent={
                            isPreviewLinkActive(linked, 'cap') || isPreviewLinkActive(linked, 'width')
                              ? ''
                              : undefined
                          }
                        >
                          <rect
                            x={boundary.left * imageBox.w + 1}
                            y={boundary.top * imageBox.h + 1}
                            width={Math.max(0, boundary.width * imageBox.w - 2)}
                            height={Math.max(0, boundary.height * imageBox.h - 2)}
                            fill="none"
                            stroke="var(--q-figure-casing)"
                            strokeWidth="2.75"
                            strokeDasharray="1.5 3.2"
                            strokeLinecap="round"
                          />
                          <rect
                            x={boundary.left * imageBox.w + 1}
                            y={boundary.top * imageBox.h + 1}
                            width={Math.max(0, boundary.width * imageBox.w - 2)}
                            height={Math.max(0, boundary.height * imageBox.h - 2)}
                            fill="none"
                            stroke={
                              isPreviewLinkActive(linked, 'cap') || isPreviewLinkActive(linked, 'width')
                                ? 'var(--q-figure-accent)'
                                : 'var(--q-guide-nonprint)'
                            }
                            strokeWidth={
                              isPreviewLinkActive(linked, 'cap') || isPreviewLinkActive(linked, 'width')
                                ? '2.2'
                                : '1.25'
                            }
                            strokeDasharray="1.5 3.2"
                            strokeLinecap="round"
                          />
                        </g>
                      )}
                    </svg>
                  )}

                  {/* Leave the illustration and its handles clear on a narrow stage. */}
                  {boundary && capDpi !== null && imageBox.w >= handleSize && guideRoom >= handleSize && (
                    <span
                      className={`${styles.boundaryNumeral} q-mono`}
                      style={{
                        left: `${(boundary.left + boundary.width / 2) * 100}%`,
                        top: guideBelow ? `${(boundary.top + boundary.height) * 100}%` : `${boundary.top * 100}%`,
                        transform: guideBelow ? 'translate(-50%, -100%)' : 'translateX(-50%)',
                      }}
                    >
                      {capDpi}
                    </span>
                  )}

                  {/* Focusable direct-manipulation crop frame */}
                  {!showOriginal && (
                    <div
                      role="group"
                      tabIndex={cropDisabled ? -1 : 0}
                      aria-label={t('images.cropFrame')}
                      data-q-tip={t(isCoarse ? 'images.cropFrameTouchTip' : 'images.cropFrameTip')}
                      data-testid="image-crop-frame"
                      data-refused={showAtMaxOutline ? '' : undefined}
                      data-link-accent={isPreviewLinkActive(linked, 'crop') ? '' : undefined}
                      className={`${styles.cropFrame} ${
                        cropMovable ? styles.cropFrameMovable : ''
                      } ${cropDragging ? styles.cropFrameDragging : ''}`}
                      style={{
                        '--crop-hit': `${handleSize}px`,
                        '--pan-x': `${handles.axis === 'x' ? handles.shift : 0}px`,
                        '--pan-y': `${handles.axis === 'y' ? handles.shift : 0}px`,
                        '--grip-start': `${handles.shift - handles.spread}px`,
                        '--grip-end': `${handles.shift + handles.spread}px`,
                        left: `${(crop.left + crop.width / 2) * 100}%`,
                        top: `${(crop.top + crop.height / 2) * 100}%`,
                        width: `${crop.width * 100}%`,
                        height: `${crop.height * 100}%`,
                        opacity: isHidden ? 0.4 : 1,
                      } as React.CSSProperties}
                      {...previewLinkAttrs('crop')}
                      {...cropDragProps}
                      data-canvas-drag={cropMovable ? '' : undefined}
                      onPointerDown={cropMovable ? cropDragProps.onPointerDown : undefined}
                    >
                      {ALL_HANDLES.map((h) => {
                        // Keep the captured handle mounted until pointer release or cancellation.
                        if (h.id !== resizing && !handles.visible(h.edgeAxis)) return null;
                        const inactive =
                          (h.edgeAxis === 'x' && !crop.canResizeX) ||
                          (h.edgeAxis === 'y' && !crop.canResizeY);
                        return (
                          <CropHandle
                            key={h.id}
                            handle={h.id}
                            cursor={h.cursor}
                            inactive={inactive}
                            disabled={cropDisabled}
                            onStart={handleResizeStart}
                            onMove={handleResizeMove}
                            onEnd={handleResizeEnd}
                            onCancel={handleResizeCancel}
                          />
                        );
                      })}
                    </div>
                  )}

                  {isHidden && (
                    <span className={styles.hiddenPill} data-testid="image-hidden-pill">
                      {t('images.hiddenLabel')}
                    </span>
                  )}
                </div>
              )}
            </div>
          ) : (
            /* Page View */
            <div className={styles.viewportContent} style={contentPad}>
              <div
                className={styles.mockPaper}
                style={{ width: mockW, height: mockH }}
                data-canvas-page="page"
                data-testid="image-page-preview"
                data-placement={values.placement}
                data-plate-fit={plateFit}
                data-link-accent={
                  isPreviewLinkActive(linked, 'placement') ||
                  (values.placement === 'full_page_plate' &&
                    plateFit !== 'margins' &&
                    isPreviewLinkActive(linked, 'fit'))
                    ? ''
                    : undefined
                }
                {...previewLinkAttrs('placement')}
                onClick={(e) => {
                  if (e.target === e.currentTarget) onActivateLink('placement');
                }}
              >
                {/* Margin guide */}
                <div
                  className={styles.pageMarginGuide}
                  style={{
                    left: marginRect.left,
                    top: marginRect.top,
                    width: marginRect.width,
                    height: marginRect.height,
                    opacity:
                      values.placement === 'full_page_plate' && plateFit === 'margins'
                        ? 0.5
                        : 0.28,
                  }}
                  data-link-accent={
                    values.placement === 'full_page_plate' &&
                    plateFit === 'margins' &&
                    isPreviewLinkActive(linked, 'fit')
                      ? ''
                      : undefined
                  }
                  {...previewLinkAttrs('fit')}
                />

                {values.placement === 'full_page_plate' ? (
                  <div
                    className={styles.plateContainer}
                    style={{
                      left: pageBox.left,
                      top: pageBox.top,
                      width: controlsFrame.frameW,
                      height: pageBox.height,
                    }}
                  >
                    <div
                      className={`${styles.pageImageFrame} ${
                        canPanPage ? styles.pageImagePannable : ''
                      } ${pagePanning ? styles.pageImagePanning : ''}`}
                      style={{
                        width: controlsFrame.frameW,
                        height: controlsFrame.frameH,
                      }}
                      data-q-tip={canPanPage ? t('images.dragToPanHint') : undefined}
                      data-link-accent={
                        isPreviewLinkActive(linked, 'crop') ||
                        isPreviewLinkActive(linked, 'tone') ||
                        isPreviewLinkActive(linked, 'rotation')
                          ? ''
                          : undefined
                      }
                      {...previewLinkAttrs('crop')}
                      {...(canPanPage ? { ...pagePanProps, 'data-canvas-drag': '' } : {})}
                      onClick={() => {
                        if (!pagePanMovedRef.current) onActivateLink('crop');
                      }}
                    >
                      {isUnreadable || !shownUrl ? (
                        <div className={styles.unreadableFrame}>
                          {fallback}
                        </div>
                      ) : (
                        <img
                          src={shownUrl}
                          alt={name}
                          draggable={false}
                          className={styles.framedImg}
                          style={framedStyle()}
                        />
                      )}
                    </div>
                    {hasCaption && (
                      <div
                        className={styles.pageCaption}
                        style={{
                          ...previewCaptionStyle(scale, layout),
                          marginTop: Math.max(
                            2,
                            2.5 * (mockH / Math.max(1, layout.trim_height_mm)),
                          ),
                        }}
                        data-testid="image-preview-caption"
                        data-link-accent={isPreviewLinkActive(linked, 'caption') ? '' : undefined}
                        {...previewLinkAttrs('caption')}
                        onClick={() => onActivateLink('caption')}
                      >
                        {caption}
                      </div>
                    )}
                  </div>
                ) : (
                  /* Inline or Hidden page layout */
                  <div
                    className={styles.inlineTextBlock}
                    style={{
                      left: marginRect.left,
                      top: marginRect.top,
                      width: marginRect.width,
                      height: marginRect.height,
                    }}
                  >
                    <div className={styles.mockTextLines} aria-hidden="true">
                      <span />
                      <span />
                      <span />
                      <span style={{ width: '62%' }} />
                    </div>

                    <div
                      className={styles.inlineFigureRow}
                      style={{ justifyContent: pageAlignJustify }}
                    >
                      <div className={styles.inlineFigureStack} style={{ width: controlsFrame.frameW }}>
                        {/* Dotted asked outline when held */}
                        {askedWidth !== null && (
                          <div
                            className={styles.askedOutline}
                            role="img"
                            aria-label={askedTip}
                            data-testid="image-requested-width"
                            data-q-tip={askedTip}
                            style={{
                              width: askedWidth,
                              height: controlsFrame.frameH,
                              left:
                                values.alignment === 'left'
                                  ? 0
                                  : values.alignment === 'right'
                                    ? controlsFrame.frameW - askedWidth
                                    : (controlsFrame.frameW - askedWidth) / 2,
                            }}
                            {...previewLinkAttrs('width')}
                            onClick={() => onActivateLink('width')}
                            data-link-accent={
                              isPreviewLinkActive(linked, 'width') ||
                              isPreviewLinkActive(linked, 'cap')
                                ? ''
                                : undefined
                            }
                          />
                        )}

                        <div
                          className={`${styles.pageImageFrame} ${
                            canPanPage ? styles.pageImagePannable : ''
                          } ${pagePanning ? styles.pageImagePanning : ''}`}
                          style={{
                            width: controlsFrame.frameW,
                            height: controlsFrame.frameH,
                            opacity: isHidden ? 0.22 : 1,
                          }}
                          data-q-tip={canPanPage ? t('images.dragToPanHint') : undefined}
                          data-link-accent={
                            isPreviewLinkActive(linked, 'align') ||
                            isPreviewLinkActive(linked, 'width') ||
                            isPreviewLinkActive(linked, 'crop') ||
                            isPreviewLinkActive(linked, 'tone')
                              ? ''
                              : undefined
                          }
                          {...previewLinkAttrs('crop')}
                          {...(canPanPage ? { ...pagePanProps, 'data-canvas-drag': '' } : {})}
                          onClick={() => {
                            if (!pagePanMovedRef.current) onActivateLink('crop');
                          }}
                        >
                          {isUnreadable || !shownUrl ? (
                            <div className={styles.unreadableFrame}>
                              {fallback}
                            </div>
                          ) : (
                            <img
                              src={shownUrl}
                              alt={name}
                              draggable={false}
                              className={styles.framedImg}
                              style={framedStyle()}
                            />
                          )}
                        </div>

                        {hasCaption && (
                          <div
                            className={styles.pageCaption}
                            style={{
                              ...previewCaptionStyle(scale, layout),
                              maxWidth: marginRect.width,
                              marginTop: Math.max(
                                2,
                                1.8 * (mockH / Math.max(1, layout.trim_height_mm)),
                              ),
                            }}
                            data-testid="image-preview-caption"
                            data-link-accent={isPreviewLinkActive(linked, 'caption') ? '' : undefined}
                            {...previewLinkAttrs('caption')}
                            onClick={() => onActivateLink('caption')}
                          >
                            {caption}
                          </div>
                        )}
                      </div>
                    </div>

                    <div className={styles.mockTextLines} aria-hidden="true">
                      <span />
                      <span />
                      <span />
                      <span style={{ width: '62%' }} />
                    </div>

                    {isHidden && (
                      <span className={styles.hiddenPill} data-testid="image-hidden-pill">
                        {t('images.hiddenLabel')}
                      </span>
                    )}
                  </div>
                )}
              </div>
            </div>
          )}
        </div>

        {/* Live Page inset thumbnail button */}
        {view === 'image' && (
          <button
            type="button"
            className={styles.pageInsetBtn}
            style={{
              width: insetW,
              height: insetH,
              top: topSpace + (availableHeight - insetH) / 2,
            }}
            aria-label={t('images.viewPage')}
            title={t('images.viewPage')}
            data-testid="image-page-inset"
            onClick={() => onViewChange('page')}
          >
            <div
              className={styles.pageInsetMargin}
              style={{
                left: pageBox.left * insetScale,
                top: pageBox.top * insetScale,
                width: pageBox.width * insetScale,
                height: pageBox.height * insetScale,
              }}
            >
              {values.placement === 'inline' && (
                <div className={styles.pageInsetBars}>
                  <span />
                  <span />
                  <span style={{ width: '62%' }} />
                </div>
              )}
              <div
                className={styles.pageInsetImgRow}
                style={{ justifyContent: pageAlignJustify }}
              >
                <div
                  className={styles.pageInsetImgBox}
                  data-q-image-crop=""
                  style={{
                    width: insetImgW,
                    height: insetImgH,
                    opacity: isHidden ? 0.25 : 1,
                  }}
                >
                  {shownUrl && !isUnreadable && (
                    <img
                      src={shownUrl}
                      alt=""
                      style={framedStyle(insetScale)}
                    />
                  )}
                </div>
              </div>
              {hasCaption && <span className={styles.pageInsetCaptionBar} />}
              {values.placement === 'inline' && (
                <div className={styles.pageInsetBars}>
                  <span />
                  <span />
                  <span style={{ width: '62%' }} />
                </div>
              )}
            </div>
          </button>
        )}

        <CanvasPill
          testId="image-preview-zoom-pill"
          ariaLabel={t('canvas.pillLabel')}
          side={sideTools}
        >
          <ZoomControls
            zoomState={zoomState}
            shown={relativeZoom}
            relative={relativeZoom}
            fitLabel={t('canvas.zoomFitLabel')}
            fitWidth
          />
        </CanvasPill>

        <span className="q-sr-only" role="status" aria-live="polite">
          {liveAnnouncement}
        </span>
      </div>

      {inspectOpen && shownUrl && (
        <QLightbox
          open={inspectOpen}
          onOpenChange={onInspectOpenChange}
          title={name}
          closeLabel={t('common.close')}
          testId="image-inspect-lightbox"
        >
          <div className={styles.lightboxBody}>
            <img
              src={shownUrl}
              alt={name}
              className={styles.lightboxImg}
              style={{
                filter: showOriginal ? 'none' : filterCss,
                transform: imgRotDeg ? `rotate(${imgRotDeg}deg)` : undefined,
              }}
            />
            {item.width_px != null && item.height_px != null && (
              <div className={`${styles.lightboxMeta} q-mono`}>
                {t('images.pixelSize', {
                  width: formatNumber(item.width_px, 0),
                  height: formatNumber(item.height_px, 0),
                })}
              </div>
            )}
          </div>
        </QLightbox>
      )}
    </>
  );
}
