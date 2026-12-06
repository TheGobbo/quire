import { useCallback, useMemo, useRef, useState } from 'react';
import type {
  ContractBounds,
  ImageDiagnostic,
} from '@/client/types';
import { fitScale, useElementSize, useFitZoom } from '@/features/canvas/canvasHooks';
import {
  applyDragDeltaToOffsets,
  computeImagePreviewFrame,
  type ImagePreviewLayout,
  mockPageSizePx,
  previewCaptionStyle,
  rectoMarginRectPx,
  rotationDegrees,
  trimSizePt,
} from '@/features/panels/artworkFraming';
import { shortAssetName } from '@/features/panels/assetNames';
import { useI18n } from '@/i18n';
import {
  isPreviewLinkActive,
  previewLinkAttrs,
  QBadge,
  QButton,
  QLightbox,
  QPreviewStage,
  useDragFrame,
  useMediaQuery,
} from '@/ui';
import {
  Image as ImageIcon,
  Maximize,
  MoveHorizontal,
  PageFrame,
  ZoomIn,
  ZoomOut,
} from '@/ui/icons';
import {
  computeBoundaryRect,
  computeCropRect,
  type CropHandleId,
  cropPixelDimensions,
  type ImagePreviewLink,
  type ImageSpecValues,
  type ImageStageView,
  type LiveImageMetrics,
  resizeCropFromHandle,
} from './illustrationsModel';
import styles from './Illustrations.module.css';

const PAGE_STAGE_PAD = { top: 16, inline: 16, bottom: 52 };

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

export interface IllustrationsStageProps {
  item: ImageDiagnostic;
  previewUrl: string | null;
  pendingUrl: boolean;
  values: ImageSpecValues;
  metrics: LiveImageMetrics;
  bounds: ContractBounds;
  layout: ImagePreviewLayout;
  caption: string;
  hasCaption: boolean;
  filterCss: string;
  toneApproximate: boolean;
  view: ImageStageView;
  onViewChange: (view: ImageStageView) => void;
  showOriginal: boolean;
  onToggleOriginal: () => void;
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
  onMove: (handle: CropHandleId, clientX: number, clientY: number) => void;
  onEnd: () => void;
  onCancel: () => void;
}) {
  const { dragProps } = useDragFrame({
    disabled: disabled || inactive,
    axis: 'xy',
    onDragStart: () => onStart(handle),
    onDragMove: (ctx) => onMove(handle, ctx.clientX, ctx.clientY),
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
 * Fixed-height Illustrations stage (`illustrations/spec-r2.md` §§2.4–2.5) built on shared
 * `QPreviewStage` and `useDragFrame`.
 */
export function IllustrationsStage({
  item,
  previewUrl,
  pendingUrl,
  values,
  metrics,
  bounds,
  layout,
  caption,
  hasCaption,
  filterCss,
  toneApproximate,
  view,
  onViewChange,
  showOriginal,
  onToggleOriginal,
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
  const zoomState = useFitZoom();
  const [stageRef, stageSize] = useElementSize();
  const [loadedSize, setLoadedSize] = useState<{ url: string; w: number; h: number } | null>(null);
  const [liveAnnouncement, setLiveAnnouncement] = useState('');
  const [hitMaxRefusal, setHitMaxRefusal] = useState(false);

  const imgBoxRef = useRef<HTMLDivElement | null>(null);
  const [lastPreviewUrl, setLastPreviewUrl] = useState<string | null>(previewUrl);
  if (previewUrl && previewUrl !== lastPreviewUrl) {
    setLastPreviewUrl(previewUrl);
  }
  const shownUrl = previewUrl ?? lastPreviewUrl;

  const isSvg = item.mime.toLowerCase() === 'image/svg+xml';
  const isUnreadable = !isSvg && (item.width_px == null || item.height_px == null);
  const isHidden = values.placement === 'hidden';
  const zoomBounds = bounds.image.zoom;
  const offsetBounds = bounds.image.offset_x;

  const naturalSize = loadedSize && loadedSize.url === shownUrl ? loadedSize : null;
  const srcW = naturalSize?.w ?? item.width_px ?? 4;
  const srcH = naturalSize?.h ?? item.height_px ?? 3;
  const swapped = values.rotation === 'deg90' || values.rotation === 'deg270';
  const rotW = swapped ? srcH : srcW;
  const rotH = swapped ? srcW : srcH;

  // Page view geometry
  const pagePt = trimSizePt(layout);
  const scale = fitScale(stageSize, pagePt, PAGE_STAGE_PAD, zoomState.zoom, zoomState.mode);
  const baseScale = fitScale(stageSize, pagePt, PAGE_STAGE_PAD, 1, 'spread');
  const relativeZoom = baseScale > 0 ? scale / baseScale : 1;
  const { mockW, mockH } = mockPageSizePx(scale, layout);
  const marginRect = rectoMarginRectPx(mockW, mockH, layout);
  const effectiveVisualWidthPct =
    values.placement === 'full_page_plate' ? 100 : Math.max(5, Math.min(100, metrics.printedPct));

  const controlsFrame = computeImagePreviewFrame({
    placement: values.placement,
    layout,
    mockW,
    mockH,
    marginRect,
    srcW,
    srcH,
    visualWidthPct: effectiveVisualWidthPct,
    caption: hasCaption ? caption : null,
    rotation: showOriginal ? 'deg0' : values.rotation,
    plateFit: showOriginal ? 'margins' : values.plateFit,
    zoom: showOriginal ? 1 : values.zoom,
    offsetX: showOriginal ? 0 : values.offsetX,
    offsetY: showOriginal ? 0 : values.offsetY,
  });

  // Asked outline on Page view when held
  const askedFrame =
    values.placement !== 'inline' ||
    metrics.heldBy === 'none' ||
    metrics.askedPct <= metrics.printedPct + 0.4
      ? null
      : (() => {
          const w = Math.min(marginRect.width, marginRect.width * (metrics.askedPct / 100));
          const aspect = rotH / Math.max(1e-3, rotW);
          const h = Math.min(marginRect.height, w * aspect);
          return { w, h };
        })();

  // Image view fitted box geometry (spec 2.4 & phone/spec.md §2.10)
  const imageBox = useMemo(() => {
    const stageW = stageSize.width || 560;
    const horizPad = stageW < 520 ? 48 : isCoarse ? 232 : 224;
    const availW = Math.max(120, stageW - horizPad);
    const availH = Math.max(120, (stageSize.height || 440) - (stageW < 520 ? 52 : isCoarse ? 88 : 68));
    const aspect = rotW / Math.max(1e-3, rotH);
    let w = availW;
    let h = w / aspect;
    if (h > availH) {
      h = availH;
      w = h * aspect;
    }
    return {
      w: Math.max(48, Math.round(w * relativeZoom)),
      h: Math.max(48, Math.round(h * relativeZoom)),
    };
  }, [stageSize.width, stageSize.height, isCoarse, rotW, rotH, relativeZoom]);

  const crop = computeCropRect({
    placement: values.placement,
    plateFit: values.plateFit,
    rotation: values.rotation,
    srcW,
    srcH,
    frameW: controlsFrame.frameW,
    frameH: controlsFrame.frameH,
    zoom: values.zoom,
    offsetX: values.offsetX,
    offsetY: values.offsetY,
    minZoom: zoomBounds.min,
  });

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
      placement: values.placement,
      plateFit: values.plateFit,
      rotation: values.rotation,
      srcW,
      srcH,
      frameW: controlsFrame.frameW,
      frameH: controlsFrame.frameH,
      zoom: nextZoom,
      offsetX: nextOx,
      offsetY: nextOy,
      minZoom: zoomBounds.min,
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
      const roomX = (1 - start.crop.width) * imageBox.w;
      const roomY = (1 - start.crop.height) * imageBox.h;
      const clampOff = (v: number) =>
        Math.round(Math.max(offsetBounds.min, Math.min(offsetBounds.max, v)) * 100) / 100;
      const nextOx = roomX > 1 ? clampOff(start.offsetX + (2 * ctx.dx) / roomX) : start.offsetX;
      const nextOy = roomY > 1 ? clampOff(start.offsetY + (2 * ctx.dy) / roomY) : start.offsetY;
      latestDraftRef.current = { zoom: start.zoom, offsetX: nextOx, offsetY: nextOy };
      onDraftCrop({ offsetX: nextOx, offsetY: nextOy });
    },
    onDragEnd: () => {
      const d = latestDraftRef.current;
      dragStartRef.current = null;
      onCommitCrop({ offsetX: d.offsetX, offsetY: d.offsetY });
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
      const nextOx = crop.canMoveX ? clampOff(values.offsetX + dx * step) : values.offsetX;
      const nextOy = crop.canMoveY ? clampOff(values.offsetY + dy * step) : values.offsetY;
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
  const handleResizeStart = useCallback(() => {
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
  }, [values.zoom, values.offsetX, values.offsetY, crop]);

  const handleResizeMove = useCallback(
    (handle: CropHandleId, clientX: number, clientY: number) => {
      const start = dragStartRef.current;
      const box = imgBoxRef.current?.getBoundingClientRect();
      if (!start || !box || box.width <= 0 || box.height <= 0) return;
      const pointerNormX = (clientX - box.left) / box.width;
      const pointerNormY = (clientY - box.top) / box.height;
      const res = resizeCropFromHandle({
        handle,
        startCrop: start.crop,
        pointerNormX,
        pointerNormY,
        boxW: box.width,
        boxH: box.height,
        zCap: metrics.zCap,
        zoomBounds,
        offsetBounds,
      });
      setHitMaxRefusal(res.hitMax);
      latestDraftRef.current = { zoom: res.zoom, offsetX: res.offsetX, offsetY: res.offsetY };
      onDraftCrop({ zoom: res.zoom, offsetX: res.offsetX, offsetY: res.offsetY, hitMax: res.hitMax });
    },
    [metrics.zCap, zoomBounds, offsetBounds, onDraftCrop],
  );

  const handleResizeEnd = useCallback(() => {
    const d = latestDraftRef.current;
    dragStartRef.current = null;
    setHitMaxRefusal(d.zoom >= zoomBounds.max - 1e-4);
    onCommitCrop({ zoom: d.zoom, offsetX: d.offsetX, offsetY: d.offsetY });
  }, [onCommitCrop, zoomBounds.max]);

  const handleResizeCancel = useCallback(() => {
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
      const next = applyDragDeltaToOffsets({
        startOffsetX: start.ox,
        startOffsetY: start.oy,
        deltaPxX: ctx.dx,
        deltaPxY: ctx.dy,
        panRangeX: controlsFrame.placement.panRangeX,
        panRangeY: controlsFrame.placement.panRangeY,
      });
      pagePanLatestRef.current = { ox: next.offsetX, oy: next.offsetY };
      onDraftCrop({ offsetX: next.offsetX, offsetY: next.offsetY });
    },
    onDragEnd: () => {
      const d = pagePanLatestRef.current;
      pagePanStartRef.current = null;
      if (pagePanMovedRef.current) {
        onCommitCrop({ offsetX: d.ox, offsetY: d.oy });
      }
    },
    onDragCancel: () => {
      pagePanStartRef.current = null;
      onCancelCrop();
    },
  });

  const capDpi = metrics.capMark?.dpi ?? null;
  const showAtMaxOutline = hitMaxRefusal || values.zoom >= zoomBounds.max - 1e-4;
  const pageAlignJustify =
    values.alignment === 'left'
      ? 'flex-start'
      : values.alignment === 'right'
        ? 'flex-end'
        : 'center';

  const imgRotDeg = rotationDegrees(showOriginal ? 'deg0' : values.rotation);

  // Page inset size (84px wide by trim aspect)
  const insetW = 84;
  const insetH = Math.round((insetW * layout.trim_height_mm) / Math.max(10, layout.trim_width_mm));
  const insetMargin = rectoMarginRectPx(insetW, insetH, layout);
  const insetImgW =
    values.placement === 'full_page_plate'
      ? values.plateFit === 'margins'
        ? insetMargin.width
        : insetW
      : Math.max(8, insetMargin.width * (effectiveVisualWidthPct / 100));
  const insetImgH =
    values.placement === 'full_page_plate'
      ? values.plateFit === 'margins'
        ? insetMargin.height
        : insetH
      : Math.min(insetMargin.height * 0.65, insetImgW * (rotH / Math.max(1e-3, rotW)));

  return (
    <div className={styles.stageColumn}>
      <QPreviewStage<ImageStageView>
        testId="image-preview-stage"
        stageTestId="image-stage-surface"
        className={styles.stagePane}
        stageClassName={styles.stageSurface}
        pending={pendingUrl}
        pendingLabel={t('common.loading')}
        stageProps={stageHandlers}
        viewSwitch={{
          value: view,
          onChange: onViewChange,
          ariaLabel: t('impose.preview.tabsLabel'),
          testId: 'image-stage-view-switch',
          options: [
            { value: 'image', label: t('images.viewImage'), icon: <ImageIcon size={13} /> },
            { value: 'page', label: t('images.viewPage'), icon: <PageFrame size={13} /> },
          ],
        }}
        headerEnd={
          <>
            <span
              className={styles.approxSlot}
              style={{ visibility: toneApproximate ? 'visible' : 'hidden' }}
            >
              <QBadge tone="neutral" title={t('images.toneApproxTip')}>
                {t('images.toneApprox')}
              </QBadge>
            </span>
            <QButton
              variant="ghost"
              size="xs"
              active={showOriginal}
              pressed={showOriginal}
              disabled={isUnreadable}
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
              disabled={!shownUrl || isUnreadable}
              ariaLabel={t('images.inspectOriginal')}
              title={t('images.inspectOriginalTip')}
              testId="image-inspect-original"
              onClick={() => onInspectOpenChange(true)}
            />
          </>
        }
      >
        <div ref={stageRef} className={styles.stageInner}>
          {view === 'image' ? (
            <div className={styles.imageViewWrap}>
              {isUnreadable || !shownUrl ? (
                <div className={styles.unreadableFrame} data-testid="image-unreadable-frame">
                  <span>{item.mime || t('images.unreadable')}</span>
                </div>
              ) : (
                <div
                  ref={imgBoxRef}
                  className={styles.imageCropCanvas}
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
                    alt={shortAssetName(item.asset_id)}
                    draggable={false}
                    className={styles.cropSourceImg}
                    style={{
                      width: swapped ? imageBox.h : imageBox.w,
                      height: swapped ? imageBox.w : imageBox.h,
                      left: swapped ? (imageBox.w - imageBox.h) / 2 : 0,
                      top: swapped ? (imageBox.h - imageBox.w) / 2 : 0,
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
                        <mask id="il-crop-dim-mask">
                          <rect x="0" y="0" width={imageBox.w} height={imageBox.h} fill="var(--q-bg-paper)" />
                          <rect
                            x={crop.left * imageBox.w}
                            y={crop.top * imageBox.h}
                            width={crop.width * imageBox.w}
                            height={crop.height * imageBox.h}
                            fill="var(--q-ink-primary)"
                            fillOpacity="0"
                          />
                        </mask>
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
                            stroke="var(--q-guide-nonprint)"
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

                  {/* Boundary DPI numeral chip */}
                  {boundary && capDpi !== null && (
                    <span
                      className={`${styles.boundaryNumeral} q-mono`}
                      style={{
                        left: Math.min(imageBox.w - 36, Math.max(4, boundary.left * imageBox.w + 8)),
                        top:
                          (boundary.top + boundary.height) * imageBox.h + 18 < imageBox.h
                            ? (boundary.top + boundary.height) * imageBox.h + 2
                            : Math.max(4, (boundary.top + boundary.height) * imageBox.h - 18),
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
                      data-q-tip={t('images.cropFrameTip')}
                      data-testid="image-crop-frame"
                      data-refused={showAtMaxOutline ? '' : undefined}
                      data-link-accent={isPreviewLinkActive(linked, 'crop') ? '' : undefined}
                      className={`${styles.cropFrame} ${
                        crop.canMoveX || crop.canMoveY ? styles.cropFrameMovable : ''
                      } ${cropDragging ? styles.cropFrameDragging : ''}`}
                      style={{
                        left: `${crop.left * 100}%`,
                        top: `${crop.top * 100}%`,
                        width: `${crop.width * 100}%`,
                        height: `${crop.height * 100}%`,
                        opacity: isHidden ? 0.4 : 1,
                      }}
                      {...previewLinkAttrs('crop')}
                      {...cropDragProps}
                    >
                      {ALL_HANDLES.map((h) => {
                        // On touch/phone screens, hide edge midpoint handles when the side is too short
                        // for 36px hit targets without overlapping the corner handles (§2.10).
                        if (isCoarse && h.edgeAxis === 'x' && crop.height * imageBox.h < 108) {
                          return null;
                        }
                        if (isCoarse && h.edgeAxis === 'y' && crop.width * imageBox.w < 108) {
                          return null;
                        }
                        const inactive =
                          (h.edgeAxis === 'x' && !crop.clipsX) ||
                          (h.edgeAxis === 'y' && !crop.clipsY);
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

              {/* Live Page inset thumbnail button */}
              <button
                type="button"
                className={styles.pageInsetBtn}
                style={{ width: insetW, height: insetH }}
                aria-label={t('images.viewPage')}
                title={t('images.viewPage')}
                data-testid="image-page-inset"
                onClick={() => onViewChange('page')}
              >
                <div
                  className={styles.pageInsetMargin}
                  style={{
                    left: insetMargin.left,
                    top: insetMargin.top,
                    width: insetMargin.width,
                    height: insetMargin.height,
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
                      style={{
                        width: Math.min(insetMargin.width, insetImgW),
                        height: Math.max(8, insetImgH),
                        opacity: isHidden ? 0.25 : 1,
                      }}
                    >
                      {shownUrl && !isUnreadable && (
                        <img
                          src={shownUrl}
                          alt=""
                          style={{
                            filter: showOriginal ? 'none' : filterCss,
                            transform: imgRotDeg ? `rotate(${imgRotDeg}deg)` : undefined,
                          }}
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
            </div>
          ) : (
            /* Page View */
            <div className={styles.pageViewWrap}>
              <div
                className={styles.mockPaper}
                style={{ width: mockW, height: mockH }}
                data-testid="image-page-preview"
                data-placement={values.placement}
                data-plate-fit={values.plateFit}
                data-link-accent={
                  isPreviewLinkActive(linked, 'placement') ||
                  (values.placement === 'full_page_plate' &&
                    values.plateFit !== 'margins' &&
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
                      values.placement === 'full_page_plate' && values.plateFit === 'margins'
                        ? 0.5
                        : 0.28,
                  }}
                  data-link-accent={
                    values.placement === 'full_page_plate' &&
                    values.plateFit === 'margins' &&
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
                      left: values.plateFit === 'margins' ? marginRect.left : 0,
                      top: values.plateFit === 'margins' ? marginRect.top : 0,
                      width: controlsFrame.frameW,
                      height: controlsFrame.frameH,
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
                      {...(canPanPage ? pagePanProps : {})}
                      onClick={() => {
                        if (!pagePanMovedRef.current) onActivateLink('crop');
                      }}
                    >
                      {isUnreadable || !shownUrl ? (
                        <div className={styles.unreadableFrame}>
                          <span>{item.mime || t('images.unreadable')}</span>
                        </div>
                      ) : (
                        <img
                          src={shownUrl}
                          alt={shortAssetName(item.asset_id)}
                          draggable={false}
                          className={styles.framedImg}
                          style={{
                            width: controlsFrame.placement.preW,
                            height: controlsFrame.placement.preH,
                            left: controlsFrame.placement.left,
                            top: controlsFrame.placement.top,
                            transform: controlsFrame.placement.deg
                              ? `rotate(${controlsFrame.placement.deg}deg)`
                              : undefined,
                            filter: showOriginal ? 'none' : filterCss,
                          }}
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
                      <div className={styles.inlineFigureStack}>
                        {/* Dotted asked outline when held */}
                        {askedFrame && !showOriginal && !isHidden && (
                          <div
                            className={styles.askedOutline}
                            style={{
                              width: askedFrame.w,
                              height: askedFrame.h,
                              left:
                                values.alignment === 'left'
                                  ? 0
                                  : values.alignment === 'right'
                                    ? controlsFrame.frameW - askedFrame.w
                                    : (controlsFrame.frameW - askedFrame.w) / 2,
                            }}
                            data-q-tip={t('images.askedTip', {
                              asked: Math.round(metrics.askedPct),
                              real: Math.round(metrics.printedPct),
                            })}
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
                          {...(canPanPage ? pagePanProps : {})}
                          onClick={() => {
                            if (!pagePanMovedRef.current) onActivateLink('crop');
                          }}
                        >
                          {isUnreadable || !shownUrl ? (
                            <div className={styles.unreadableFrame}>
                              <span>{item.mime || t('images.unreadable')}</span>
                            </div>
                          ) : (
                            <img
                              src={shownUrl}
                              alt={shortAssetName(item.asset_id)}
                              draggable={false}
                              className={styles.framedImg}
                              style={{
                                width: controlsFrame.placement.preW,
                                height: controlsFrame.placement.preH,
                                left: controlsFrame.placement.left,
                                top: controlsFrame.placement.top,
                                transform: controlsFrame.placement.deg
                                  ? `rotate(${controlsFrame.placement.deg}deg)`
                                  : undefined,
                                filter: showOriginal ? 'none' : filterCss,
                              }}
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

          {/* Shared canvas zoom pill */}
          <div
            className={styles.zoomPill}
            role="toolbar"
            aria-label={t('canvas.pillLabel')}
            data-testid="image-preview-zoom-pill"
          >
            <QButton
              variant="ghost"
              size="xs"
              icon={<ZoomOut size={13} />}
              ariaLabel={t('canvas.zoomOut')}
              title={t('canvas.zoomOut')}
              onClick={zoomState.zoomOut}
            />
            <span className={`${styles.zoomReadout} q-mono`}>
              {Math.round(relativeZoom * 100)}%
            </span>
            <QButton
              variant="ghost"
              size="xs"
              icon={<ZoomIn size={13} />}
              ariaLabel={t('canvas.zoomIn')}
              title={t('canvas.zoomIn')}
              onClick={zoomState.zoomIn}
            />
            <span className={styles.pillDivider} aria-hidden="true" />
            <QButton
              variant="ghost"
              size="xs"
              active={zoomState.mode === 'spread'}
              pressed={zoomState.mode === 'spread'}
              icon={<Maximize size={13} />}
              ariaLabel={t('canvas.zoomFitLabel')}
              title={t('canvas.zoomFitLabel')}
              onClick={zoomState.zoomFit}
            />
            <QButton
              variant="ghost"
              size="xs"
              active={zoomState.mode === 'width'}
              pressed={zoomState.mode === 'width'}
              icon={<MoveHorizontal size={13} />}
              ariaLabel={t('canvas.zoomFitWidth')}
              title={t('canvas.zoomFitWidth')}
              onClick={zoomState.zoomWidth}
            />
          </div>

          <span className="q-sr-only" role="status" aria-live="polite">
            {liveAnnouncement}
          </span>
        </div>
      </QPreviewStage>

      {inspectOpen && shownUrl && (
        <QLightbox
          open={inspectOpen}
          onOpenChange={onInspectOpenChange}
          title={shortAssetName(item.asset_id)}
          closeLabel={t('common.close')}
          testId="image-inspect-lightbox"
        >
          <div className={styles.lightboxBody}>
            <img
              src={shownUrl}
              alt={shortAssetName(item.asset_id)}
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
    </div>
  );
}
