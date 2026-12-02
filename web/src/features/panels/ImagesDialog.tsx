import { BookOpen, Download, FileText, RotateCcw, RotateCw, Upload, ZoomIn } from '@/ui/icons';
import { type PointerEvent as ReactPointerEvent, useEffect, useMemo, useRef, useState } from 'react';
import type {
  ImageAlignment,
  ImageDiagnostic,
  ImagePlacement,
  ImageRotation,
  ImageSpecPatch,
  PageArtworkFit,
} from '@/client/types';
import studioStyles from '@/components/studio.module.css';
import {
  applyDragDeltaToOffsets,
  computePreviewPlacement,
  plateFrameHeightMm,
  rectoMarginRectPx,
  rotationDegrees,
  stepRotation,
} from './artworkFraming';
import { pickIllustrationTargetNodeId, shortAssetName } from './assetNames';
import { dpiSeverityLabel, imageWarningHint } from './inspectorWarnings';
import styles from './ImagesDialog.module.css';
import { CanvasPill, ZoomControls } from '@/features/canvas/CanvasPill';
import { fitScale, useElementSize, useFitZoom } from '@/features/canvas/canvasHooks';
import { useAssetObjectUrl } from '@/features/useAssetObjectUrl';
import { useDirtyGuard, useDirtyState, useReportDirty } from '@/features/useDirtyGuard';
import { useI18n } from '@/i18n';
import { useStudio } from '@/state/studioStore';
import {
  QBadge,
  QButton,
  QCheckbox,
  QDialog,
  QInput,
  QLightbox,
  QScrollCue,
  QSegmentedControl,
  QSlider,
  QSwitch,
  useVerticalScrollEdges,
} from '@/ui';

/** `ImageSpec::default().width_percent` in quire-core. */
const DEFAULT_WIDTH_PERCENT = 85;

function formatOffsetPct(value: number): string {
  const pct = Math.round(value * 100) || 0;
  return pct > 0 ? `+${pct}%` : `${pct}%`;
}

function FilmstripItem({
  item,
  selected,
  onSelect,
}: {
  item: ImageDiagnostic;
  selected: boolean;
  onSelect: () => void;
}) {
  const { t } = useI18n();
  const thumbUrl = useAssetObjectUrl(item.asset_id);
  const tone = item.severity === 'critical' ? 'danger' : item.severity === 'low' ? 'warn' : 'ok';

  return (
    <button
      type="button"
      className={`${styles.imageRailItem} ${selected ? styles.imageRailItemActive : ''}`}
      data-testid={`image-card-${item.asset_id}`}
      onClick={onSelect}
    >
      <span className={styles.imageRailThumbFrame}>
        {thumbUrl ? (
          <img
            src={thumbUrl}
            alt={item.caption_override || item.source_caption || shortAssetName(item.asset_id)}
            loading="lazy"
            decoding="async"
            className={styles.imageRailThumb}
            style={{
              filter: item.grayscale
                ? `grayscale(1) contrast(${item.contrast}) brightness(${1 + item.brightness})`
                : `contrast(${item.contrast}) brightness(${1 + item.brightness})`,
              transform: `rotate(${rotationDegrees(item.rotation)}deg)`,
            }}
          />
        ) : (
          <span className={styles.imageRailThumb} aria-hidden="true" />
        )}
      </span>
      <span className={styles.imageRailMeta}>
        <span className={styles.imageRailName} title={item.asset_id}>
          {shortAssetName(item.asset_id)}
        </span>
        <span className={styles.imageRailSub}>
          {item.placement === 'hidden' ? (
            <QBadge tone="neutral" testId={`image-dpi-${item.asset_id}`}>
              {t('images.placementHidden')}
            </QBadge>
          ) : (
            <>
              <QBadge tone={tone} testId={`image-dpi-${item.asset_id}`}>
                {item.effective_dpi != null
                  ? t('images.dpiValue', { dpi: Math.floor(item.effective_dpi) })
                  : item.severity === 'ok' && item.mime.toLowerCase() === 'image/svg+xml'
                    ? t('images.vector')
                    : dpiSeverityLabel(item.severity, t)}
              </QBadge>
              {item.placement === 'full_page_plate' && <span>{t('images.placementPlateShort')}</span>}
            </>
          )}
        </span>
      </span>
    </button>
  );
}

function ImageInspectorPane({
  item,
  onDirtyChange,
  requestCloseAnd,
}: {
  item: ImageDiagnostic;
  onDirtyChange: (dirty: boolean) => void;
  requestCloseAnd: (afterClose: () => void) => void;
}) {
  const { t, formatNumber } = useI18n();
  const {
    configureImage,
    replaceBookAsset,
    downloadBookAsset,
    showImageInView,
    structure,
    activeVolumeId,
    structuralBusy,
    volumeSettings,
  } = useStudio();
  const previewUrl = useAssetObjectUrl(item.asset_id);
  const replaceInputRef = useRef<HTMLInputElement | null>(null);

  const targetNodeId = useMemo(() => {
    const activeVol = structure?.volumes.find((v) => v.volume_id === activeVolumeId);
    const activeIds = new Set(activeVol?.node_ids ?? []);
    return pickIllustrationTargetNodeId(item, activeIds);
  }, [item, structure, activeVolumeId]);

  // Instant local drafts keep sliders buttery 60fps; commits coalesce onto the engine.
  const [draftWidth, setDraftWidth] = useState<number | null>(null);
  const [draftContrast, setDraftContrast] = useState<number | null>(null);
  const [draftBrightness, setDraftBrightness] = useState<number | null>(null);
  const [draftZoom, setDraftZoom] = useState<number | null>(null);
  const [draftOffsetX, setDraftOffsetX] = useState<number | null>(null);
  const [draftOffsetY, setDraftOffsetY] = useState<number | null>(null);
  const [captionDraft, setCaptionDraft] = useState<string | null>(null);
  const [showOriginal, setShowOriginal] = useState(false);
  const [inspectOpen, setInspectOpen] = useState(false);
  const [inspectActualSize, setInspectActualSize] = useState(false);
  const [loadedSize, setLoadedSize] = useState<{ url: string; w: number; h: number } | null>(null);
  const [isDraggingPan, setIsDraggingPan] = useState(false);
  const [controlsEl, setControlsEl] = useState<HTMLDivElement | null>(null);
  const { canScrollBottom: hasMoreControls } = useVerticalScrollEdges(controlsEl);
  const zoomState = useFitZoom();
  const [stageRef, stageSize] = useElementSize();

  const commitTimerRef = useRef<number | null>(null);
  const pendingPatchRef = useRef<ImageSpecPatch>({});
  // Bumped on every slider move and on reset: a commit that resolves after newer input must not
  // clear the drafts, or the thumb would jump back to the older engine value mid-drag.
  const editSeqRef = useRef(0);
  const assetIdRef = useRef(item.asset_id);
  const configureImageRef = useRef(configureImage);
  const frameBoxRef = useRef<HTMLDivElement | null>(null);
  const pointerOriginRef = useRef<{ pointerId: number; x: number; y: number } | null>(null);
  const dragStateRef = useRef<{
    pointerId: number;
    startClientX: number;
    startClientY: number;
    startOffsetX: number;
    startOffsetY: number;
    panRangeX: number;
    panRangeY: number;
    lastOffsetX: number;
    lastOffsetY: number;
    moved: boolean;
  } | null>(null);
  const suppressNextClickRef = useRef(false);

  useEffect(() => {
    if (!isDraggingPan) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key !== 'Escape') return;
      e.preventDefault();
      e.stopImmediatePropagation();
      const drag = dragStateRef.current;
      dragStateRef.current = null;
      pointerOriginRef.current = null;
      // Suppress the click that fires when the user releases the mouse button after Escape.
      suppressNextClickRef.current = true;
      setIsDraggingPan(false);
      if (drag && frameBoxRef.current?.hasPointerCapture?.(drag.pointerId)) {
        frameBoxRef.current.releasePointerCapture(drag.pointerId);
      }
      setDraftOffsetX(null);
      setDraftOffsetY(null);
    };
    window.addEventListener('keydown', onKeyDown, true);
    return () => window.removeEventListener('keydown', onKeyDown, true);
  }, [isDraggingPan]);

  useEffect(() => {
    assetIdRef.current = item.asset_id;
    configureImageRef.current = configureImage;
  }, [item.asset_id, configureImage]);

  // The pane is keyed on the asset and unmounts when the dialog closes, so this one cleanup
  // covers switching images and closing: the last slider value is sent, never dropped.
  useEffect(() => {
    return () => {
      if (commitTimerRef.current === null) return;
      window.clearTimeout(commitTimerRef.current);
      commitTimerRef.current = null;
      const toSend = pendingPatchRef.current;
      pendingPatchRef.current = {};
      if (Object.keys(toSend).length > 0) {
        void configureImageRef.current(assetIdRef.current, toSend);
      }
    };
  }, []);

  const clearSliderDrafts = () => {
    setDraftWidth(null);
    setDraftContrast(null);
    setDraftBrightness(null);
    setDraftZoom(null);
    setDraftOffsetX(null);
    setDraftOffsetY(null);
  };

  const cancelPendingPatch = () => {
    if (commitTimerRef.current !== null) window.clearTimeout(commitTimerRef.current);
    commitTimerRef.current = null;
    pendingPatchRef.current = {};
    editSeqRef.current += 1;
  };

  const commitImmediatePatch = async (patch: ImageSpecPatch) => {
    if (commitTimerRef.current !== null) {
      window.clearTimeout(commitTimerRef.current);
      commitTimerRef.current = null;
    }
    const toSend: ImageSpecPatch = { ...pendingPatchRef.current, ...patch };
    pendingPatchRef.current = {};
    editSeqRef.current += 1;
    const sentSeq = editSeqRef.current;
    await configureImage(item.asset_id, toSend);
    if (editSeqRef.current !== sentSeq) return;
    clearSliderDrafts();
  };

  const schedulePatch = (patch: ImageSpecPatch) => {
    pendingPatchRef.current = { ...pendingPatchRef.current, ...patch };
    editSeqRef.current += 1;
    if (commitTimerRef.current !== null) window.clearTimeout(commitTimerRef.current);
    commitTimerRef.current = window.setTimeout(() => {
      commitTimerRef.current = null;
      const toSend = pendingPatchRef.current;
      pendingPatchRef.current = {};
      const sentSeq = editSeqRef.current;
      void configureImage(item.asset_id, toSend).then(() => {
        if (editSeqRef.current !== sentSeq) return;
        clearSliderDrafts();
      });
    }, 180);
  };

  const widthPercent = draftWidth ?? item.width_percent;
  const contrast = draftContrast ?? item.contrast;
  const brightness = draftBrightness ?? item.brightness;
  const rotation: ImageRotation = item.rotation ?? 'deg0';
  const alignment: ImageAlignment = item.alignment ?? 'center';
  const plateFit: PageArtworkFit = item.plate_fit ?? 'margins';
  const zoom = draftZoom ?? item.zoom ?? 1;
  const offsetX = draftOffsetX ?? item.offset_x ?? 0;
  const offsetY = draftOffsetY ?? item.offset_y ?? 0;

  // A null override prints the source caption, a blank one hides it, any other text replaces it.
  const sourceCaption = item.source_caption ?? '';
  const savedOverride = item.caption_override ?? null;
  const savedCaption = savedOverride ?? sourceCaption;
  const caption = captionDraft ?? savedCaption;
  const isCaptionDirty = caption.trim() !== savedCaption.trim();
  const hasCaption = item.placement !== 'hidden' && Boolean(caption.trim());
  useReportDirty(isCaptionDirty, onDirtyChange);

  const saveCaption = async () => {
    if (!isCaptionDirty) return;
    const next = caption.trim();
    await configureImage(item.asset_id, {
      caption_override: next === sourceCaption.trim() ? null : next,
    });
    setCaptionDraft(null);
    onDirtyChange(false);
  };

  const restoreSourceCaption = async () => {
    await configureImage(item.asset_id, { caption_override: null });
    setCaptionDraft(null);
    onDirtyChange(false);
  };

  const layout = volumeSettings?.layout;
  const trimWmm = layout?.trim_width_mm ?? 148;
  const trimHmm = layout?.trim_height_mm ?? 210;
  const marginInnerMm = layout?.margin_inner_mm ?? 18;
  const marginOuterMm = layout?.margin_outer_mm ?? 14;
  const marginTopMm = layout?.margin_top_mm ?? 16;
  const marginBottomMm = layout?.margin_bottom_mm ?? 18;
  const pageDirection = layout?.page_direction ?? 'ltr';
  const pagePt = { width: (trimWmm * 72) / 25.4, height: (trimHmm * 72) / 25.4 };
  const stagePad = { top: 16, inline: 16, bottom: 52 };
  const scale = fitScale(stageSize, pagePt, stagePad, zoomState.zoom, zoomState.mode);
  const baseScale = fitScale(stageSize, pagePt, stagePad, 1, 'spread');
  const relativeZoom = baseScale > 0 ? scale / baseScale : 1;
  const mockW = scale > 0 ? Math.round(pagePt.width * scale) : 260;
  const mockH = scale > 0 ? Math.round(pagePt.height * scale) : Math.round((260 * trimHmm) / trimWmm);

  const marginRect = rectoMarginRectPx(mockW, mockH, {
    trim_width_mm: trimWmm,
    trim_height_mm: trimHmm,
    margin_inner_mm: marginInnerMm,
    margin_outer_mm: marginOuterMm,
    margin_top_mm: marginTopMm,
    margin_bottom_mm: marginBottomMm,
    page_direction: pageDirection,
  });

  // The core reports the printed width after the natural-size cap and the height budget. While
  // dragging, a capped image keeps that ceiling so the preview never grows past what prints.
  const effectivePct = item.effective_width_percent ?? null;
  const capBinds =
    item.cap_to_natural_size && effectivePct != null && effectivePct < widthPercent - 0.5;
  const visualWidthPct =
    item.placement === 'full_page_plate'
      ? 100
      : draftWidth !== null
        ? Math.max(12, capBinds ? Math.min(draftWidth, effectivePct) : draftWidth)
        : Math.max(12, Math.min(100, effectivePct ?? widthPercent));
  const dpiHint = imageWarningHint(item, t, { widthPercent });

  const naturalSize = loadedSize && loadedSize.url === previewUrl ? loadedSize : null;
  const srcW = naturalSize?.w ?? item.width_px ?? 4;
  const srcH = naturalSize?.h ?? item.height_px ?? 3;

  const fontSizePt = layout?.font_size_pt ?? 10.5;
  const leadingPt = layout?.leading_pt ?? 14.5;
  const captionStyle = {
    fontSize: `${Math.max(1, 8.5 * scale).toFixed(2)}px`,
    lineHeight: (8.5 + Math.max(0, leadingPt - fontSizePt)) / 8.5,
  };

  const computeFrameAndPlacement = (
    rot: ImageRotation,
    fitForPlate: PageArtworkFit,
    z: number,
    ox: number,
    oy: number,
  ) => {
    if (item.placement === 'full_page_plate') {
      const fW = fitForPlate === 'margins' ? marginRect.width : mockW;
      const frameHmm = plateFrameHeightMm(
        {
          trim_width_mm: trimWmm,
          trim_height_mm: trimHmm,
          margin_inner_mm: marginInnerMm,
          margin_outer_mm: marginOuterMm,
          margin_top_mm: marginTopMm,
          margin_bottom_mm: marginBottomMm,
          font_size_pt: fontSizePt,
          leading_pt: leadingPt,
        },
        fitForPlate,
        hasCaption ? caption : null,
      );
      const fH = mockH * (frameHmm / Math.max(1, trimHmm));
      const frameW = Math.max(12, fW);
      const frameH = Math.max(12, fH);
      return {
        frameW,
        frameH,
        placement: computePreviewPlacement({
          srcW,
          srcH,
          frameW,
          frameH,
          fit: fitForPlate,
          rotation: rot,
          zoom: z,
          minZoom: 1,
          offsetX: ox,
          offsetY: oy,
        }),
      };
    }
    const boxW = Math.max(12, marginRect.width * (visualWidthPct / 100));
    const swapped = rot === 'deg90' || rot === 'deg270';
    const aspect = swapped ? srcW / Math.max(1e-3, srcH) : srcH / Math.max(1e-3, srcW);
    const maxH = Math.max(24, marginRect.height * (hasCaption ? 0.74 : 0.82));
    const rawH = Math.min(boxW * aspect, maxH);
    const rawW = Math.min(rawH / Math.max(1e-6, aspect), boxW);
    const frameW = Math.max(8, rawW);
    const frameH = Math.max(8, rawH);
    return {
      frameW,
      frameH,
      placement: computePreviewPlacement({
        srcW,
        srcH,
        frameW,
        frameH,
        fit: 'contain',
        rotation: rot,
        zoom: z,
        minZoom: 1,
        offsetX: ox,
        offsetY: oy,
      }),
    };
  };

  const previewPlateFit: PageArtworkFit = showOriginal ? 'margins' : plateFit;
  const controlsFrame = computeFrameAndPlacement(rotation, plateFit, zoom, offsetX, offsetY);
  const previewFrame = showOriginal
    ? computeFrameAndPlacement('deg0', 'margins', 1, 0, 0)
    : controlsFrame;
  const controlsPlacement = controlsFrame.placement;
  const previewPlacement = previewFrame.placement;
  const isBleedPlate =
    item.placement === 'full_page_plate' && previewPlateFit !== 'margins';
  const canDragPan =
    previewPlacement.canPan &&
    !showOriginal &&
    previewUrl !== null &&
    item.placement !== 'hidden';

  const handleFramePointerDown = (e: ReactPointerEvent<HTMLDivElement>) => {
    suppressNextClickRef.current = false;
    if (e.button !== 0) return;
    pointerOriginRef.current = { pointerId: e.pointerId, x: e.clientX, y: e.clientY };
    if (!canDragPan) return;
    e.preventDefault();
    e.currentTarget.setPointerCapture?.(e.pointerId);
    dragStateRef.current = {
      pointerId: e.pointerId,
      startClientX: e.clientX,
      startClientY: e.clientY,
      startOffsetX: offsetX,
      startOffsetY: offsetY,
      panRangeX: previewPlacement.panRangeX,
      panRangeY: previewPlacement.panRangeY,
      lastOffsetX: offsetX,
      lastOffsetY: offsetY,
      moved: false,
    };
    setIsDraggingPan(true);
  };

  const handleFramePointerMove = (e: ReactPointerEvent<HTMLDivElement>) => {
    const drag = dragStateRef.current;
    if (!drag || drag.pointerId !== e.pointerId) return;
    const deltaPxX = e.clientX - drag.startClientX;
    const deltaPxY = e.clientY - drag.startClientY;
    if (!drag.moved && Math.hypot(deltaPxX, deltaPxY) > 4) {
      drag.moved = true;
    }
    if (!drag.moved) return;
    const next = applyDragDeltaToOffsets({
      startOffsetX: drag.startOffsetX,
      startOffsetY: drag.startOffsetY,
      deltaPxX,
      deltaPxY,
      panRangeX: drag.panRangeX,
      panRangeY: drag.panRangeY,
    });
    drag.lastOffsetX = next.offsetX;
    drag.lastOffsetY = next.offsetY;
    setDraftOffsetX(next.offsetX);
    setDraftOffsetY(next.offsetY);
  };

  const finishFrameDrag = (e: ReactPointerEvent<HTMLDivElement>, cancelled: boolean) => {
    const origin = pointerOriginRef.current;
    if (origin && origin.pointerId === e.pointerId) {
      pointerOriginRef.current = null;
      if (Math.hypot(e.clientX - origin.x, e.clientY - origin.y) > 4) {
        suppressNextClickRef.current = true;
        window.setTimeout(() => {
          suppressNextClickRef.current = false;
        }, 0);
      }
    }
    const drag = dragStateRef.current;
    if (!drag || drag.pointerId !== e.pointerId) return;
    dragStateRef.current = null;
    setIsDraggingPan(false);
    if (e.currentTarget.hasPointerCapture?.(e.pointerId)) {
      e.currentTarget.releasePointerCapture(e.pointerId);
    }
    if (cancelled) {
      setDraftOffsetX(null);
      setDraftOffsetY(null);
    } else if (drag.moved) {
      suppressNextClickRef.current = true;
      window.setTimeout(() => {
        suppressNextClickRef.current = false;
      }, 0);
      void commitImmediatePatch({ offset_x: drag.lastOffsetX, offset_y: drag.lastOffsetY });
    }
  };

  const handleFrameClick = () => {
    if (suppressNextClickRef.current) {
      suppressNextClickRef.current = false;
      return;
    }
    if (previewUrl) setInspectOpen(true);
  };

  const filterCss = showOriginal
    ? 'none'
    : item.grayscale
      ? `grayscale(1) contrast(${contrast}) brightness(${1 + brightness})`
      : `contrast(${contrast}) brightness(${1 + brightness})`;

  const severityTone =
    item.severity === 'critical' ? 'danger' : item.severity === 'low' ? 'warn' : 'ok';
  const severityLabel = dpiSeverityLabel(item.severity, t);

  const isModified =
    item.placement !== 'inline' ||
    item.grayscale ||
    Math.abs(contrast - 1) > 0.01 ||
    Math.abs(brightness) > 0.01 ||
    widthPercent !== DEFAULT_WIDTH_PERCENT ||
    !item.cap_to_natural_size ||
    rotation !== 'deg0' ||
    alignment !== 'center' ||
    plateFit !== 'margins' ||
    Math.abs(zoom - 1) > 0.01 ||
    Math.abs(offsetX) > 0.01 ||
    Math.abs(offsetY) > 0.01 ||
    savedOverride !== null;

  const resetDefaults = async () => {
    cancelPendingPatch();
    clearSliderDrafts();
    setCaptionDraft(null);
    await configureImage(item.asset_id, {
      placement: 'inline',
      grayscale: false,
      contrast: 1.0,
      brightness: 0.0,
      width_percent: DEFAULT_WIDTH_PERCENT,
      cap_to_natural_size: true,
      rotation: 'deg0',
      alignment: 'center',
      plate_fit: 'margins',
      zoom: 1.0,
      offset_x: 0.0,
      offset_y: 0.0,
      caption_override: null,
    });
  };

  const frameClassName = [
    styles.mockFrameBox,
    isBleedPlate ? styles.mockFrameBleed : '',
    canDragPan ? (isDraggingPan ? styles.mockFrameDragging : styles.mockFramePannable) : '',
  ]
    .filter(Boolean)
    .join(' ');

  const artworkFrame = (
    <div
      ref={frameBoxRef}
      className={frameClassName}
      style={{
        width: previewFrame.frameW,
        height: previewFrame.frameH,
        ...(isBleedPlate ? { position: 'absolute', left: 0, top: 0, zIndex: 1 } : undefined),
      }}
      title={canDragPan ? t('images.dragToPanHint') : t('images.inspectOriginalTip')}
      onPointerDown={handleFramePointerDown}
      onPointerMove={handleFramePointerMove}
      onPointerUp={(e) => finishFrameDrag(e, false)}
      onPointerCancel={(e) => finishFrameDrag(e, true)}
      onLostPointerCapture={(e) => finishFrameDrag(e, false)}
      onClick={handleFrameClick}
    >
      {previewUrl ? (
        <img
          src={previewUrl}
          alt={caption.trim() || shortAssetName(item.asset_id)}
          draggable={false}
          className={styles.imagePreviewImg}
          style={{
            left: `${previewPlacement.left}px`,
            top: `${previewPlacement.top}px`,
            width: `${previewPlacement.preW}px`,
            height: `${previewPlacement.preH}px`,
            transform: previewPlacement.deg ? `rotate(${previewPlacement.deg}deg)` : undefined,
            filter: filterCss,
          }}
          data-testid="image-live-preview"
          onLoad={(e) => {
            const { naturalWidth, naturalHeight } = e.currentTarget;
            if (naturalWidth > 0 && naturalHeight > 0) {
              setLoadedSize({ url: previewUrl, w: naturalWidth, h: naturalHeight });
            }
          }}
        />
      ) : (
        <div className={styles.imagePreviewPlaceholder}>{item.mime}</div>
      )}
    </div>
  );

  return (
    <div className={styles.imageWorkspace} data-testid="image-preview-workspace">
      <div className={styles.imageStagePane}>
        <div className={styles.imageStageTop}>
          <div className={studioStyles.ribbonRow}>
            <h3 className={styles.imageTitle} title={item.asset_id}>
              {shortAssetName(item.asset_id)}
            </h3>
            {item.placement === 'hidden' ? (
              <QBadge tone="neutral" testId="image-stage-status-badge">
                {t('images.placementHidden')}
              </QBadge>
            ) : (
              <QBadge tone={severityTone} testId="image-stage-status-badge">
                {item.effective_dpi != null
                  ? t('images.dpiValue', { dpi: Math.floor(item.effective_dpi) })
                  : item.severity === 'ok' && item.mime.toLowerCase() === 'image/svg+xml'
                    ? t('images.vector')
                    : severityLabel}
              </QBadge>
            )}
          </div>
          <div className={studioStyles.ribbonRow}>
            <span className={styles.imageDims}>
              {item.width_px && item.height_px
                ? `${item.width_px}×${item.height_px} px · ${Math.max(1, Math.round(item.size_bytes / 1024))} KB`
                : `${Math.max(1, Math.round(item.size_bytes / 1024))} KB`}
            </span>
            <QButton
              variant="ghost"
              size="xs"
              icon={<ZoomIn size={12} />}
              disabled={!previewUrl}
              ariaLabel={t('images.inspectOriginal')}
              testId="image-inspect-original"
              title={t('images.inspectOriginalTip')}
              onClick={() => setInspectOpen(true)}
            />
            <QButton
              variant="ghost"
              size="xs"
              active={showOriginal}
              pressed={showOriginal}
              testId="image-compare-original"
              title={t('images.compareOriginalTip')}
              onClick={() => setShowOriginal((v) => !v)}
            >
              {t('images.compareOriginal')}
            </QButton>
            {isModified && (
              <QButton
                variant="ghost"
                size="xs"
                icon={<RotateCcw size={12} />}
                testId="image-reset-defaults"
                title={t('images.resetImageTip')}
                onClick={() => void resetDefaults()}
              >
                {t('images.resetImage')}
              </QButton>
            )}
          </div>
        </div>

        {/* Live zoomable book page mockup showing real placement, framing, filter, and caption */}
        <div className={styles.imageStageShell} ref={stageRef} data-agent-watch="">
          <div className={styles.imagePageStage}>
            <div
              className={`${styles.imageMockPage} ${
                item.placement === 'full_page_plate' ? styles.imageMockPlate : ''
              }`}
              style={
                item.placement === 'full_page_plate'
                  ? { width: mockW, height: mockH }
                  : {
                      width: mockW,
                      height: mockH,
                      paddingTop: marginRect.top,
                      paddingBottom: marginRect.bottom,
                      paddingLeft: marginRect.left,
                      paddingRight: Math.max(0, mockW - marginRect.left - marginRect.width),
                    }
              }
              data-testid="image-page-preview"
              data-placement={item.placement}
              data-rotation={rotation}
              data-alignment={alignment}
              data-plate-fit={plateFit}
            >
              {item.placement === 'full_page_plate' ? (
                <>
                  <div
                    className={styles.mockMarginGuide}
                    style={{
                      left: marginRect.left,
                      top: marginRect.top,
                      width: marginRect.width,
                      height: marginRect.height,
                      opacity: previewPlateFit === 'margins' ? 0.5 : 0.28,
                    }}
                    aria-hidden="true"
                  />
                  {previewPlateFit === 'margins' ? (
                    <div
                      className={styles.plateMarginsBox}
                      style={{
                        left: marginRect.left,
                        top: marginRect.top,
                        width: marginRect.width,
                        height: marginRect.height,
                        gap: Math.max(1, 2.5 * (mockH / Math.max(1, trimHmm))),
                      }}
                    >
                      {artworkFrame}
                      {hasCaption && (
                        <span
                          className={styles.mockCaption}
                          style={captionStyle}
                          data-testid="image-preview-caption"
                        >
                          {caption.trim()}
                        </span>
                      )}
                    </div>
                  ) : (
                    <>
                      {artworkFrame}
                      {hasCaption && (
                        <div
                          className={styles.plateBleedCaptionBand}
                          style={{
                            left: marginRect.left,
                            width: marginRect.width,
                            top:
                              previewFrame.frameH +
                              Math.max(1, 2.5 * (mockH / Math.max(1, trimHmm))),
                          }}
                        >
                          <span
                            className={styles.mockCaption}
                            style={captionStyle}
                            data-testid="image-preview-caption"
                          >
                            {caption.trim()}
                          </span>
                        </div>
                      )}
                    </>
                  )}
                </>
              ) : (
                <>
                  {item.placement === 'inline' && (
                    <div className={styles.mockLines} aria-hidden="true">
                      <span style={{ width: '94%' }} />
                      <span style={{ width: '100%' }} />
                      <span style={{ width: '76%' }} />
                    </div>
                  )}

                  <div
                    className={`${styles.mockFigure} ${
                      item.placement === 'hidden' ? styles.mockFigureHidden : ''
                    }`}
                    style={
                      item.placement === 'inline'
                        ? {
                            alignSelf:
                              alignment === 'left'
                                ? 'flex-start'
                                : alignment === 'right'
                                  ? 'flex-end'
                                  : 'center',
                            width: alignment === 'center' ? undefined : previewFrame.frameW,
                          }
                        : { alignSelf: 'center' }
                    }
                  >
                    {artworkFrame}
                    {item.placement === 'hidden' && (
                      <span className={styles.mockHiddenBadge}>{t('images.hiddenLabel')}</span>
                    )}
                    {hasCaption && (
                      <span
                        className={styles.mockCaption}
                        style={captionStyle}
                        data-testid="image-preview-caption"
                      >
                        {caption.trim()}
                      </span>
                    )}
                  </div>

                  {item.placement === 'inline' && (
                    <div className={styles.mockLines} aria-hidden="true">
                      <span style={{ width: '92%' }} />
                      <span style={{ width: '100%' }} />
                      <span style={{ width: '88%' }} />
                    </div>
                  )}
                </>
              )}
            </div>
          </div>

          <CanvasPill testId="image-preview-zoom-pill" ariaLabel={t('canvas.pillLabel')}>
            <ZoomControls
              zoomState={zoomState}
              scale={scale}
              relative={relativeZoom}
              fitLabel={t('canvas.zoomFitLabel')}
              fitWidth
            />
          </CanvasPill>
        </div>

        {dpiHint && <div className={styles.imageDpiHint}>{dpiHint}</div>}
      </div>

      <div className={styles.imageControlsWrap}>
      <div ref={setControlsEl} className={styles.imageControlsPane}>
        <div className={styles.fieldGroup}>
          <span className={styles.controlLabel}>{t('images.placement')}</span>
          <QSegmentedControl<ImagePlacement>
            ariaLabel={t('images.placement')}
            value={item.placement}
            testId="image-placement-control"
            options={[
              {
                value: 'inline',
                label: t('images.placementInline'),
                title: t('images.placementInlineTip'),
              },
              {
                value: 'full_page_plate',
                label: t('images.placementPlateShort'),
                title: t('images.placementPlateTip'),
              },
              {
                value: 'hidden',
                label: t('images.placementHidden'),
                title: t('images.placementHiddenTip'),
              },
            ]}
            onChange={(placement) => void commitImmediatePatch({ placement })}
          />
        </div>

        {item.placement !== 'hidden' && (
          <div className={styles.controlSection}>
            <h3 className={studioStyles.optSectionTitle}>{t('images.sectionFraming')}</h3>

            <div className={styles.rotationRow}>
              <span className={styles.controlLabel}>{t('images.rotation')}</span>
              <div className={styles.rotationControls}>
                <QButton
                  variant="secondary"
                  size="xs"
                  icon={<RotateCcw size={12} />}
                  ariaLabel={t('images.rotateCcw')}
                  title={t('images.rotateCcw')}
                  testId="image-rotate-ccw"
                  onClick={() =>
                    void commitImmediatePatch({ rotation: stepRotation(rotation, -1) })
                  }
                />
                <span
                  className={`q-mono ${styles.rotationValue}`}
                  data-testid="image-rotation-value"
                >
                  {t('images.rotationAngle', { deg: rotationDegrees(rotation) })}
                </span>
                <QButton
                  variant="secondary"
                  size="xs"
                  icon={<RotateCw size={12} />}
                  ariaLabel={t('images.rotateCw')}
                  title={t('images.rotateCw')}
                  testId="image-rotate-cw"
                  onClick={() =>
                    void commitImmediatePatch({ rotation: stepRotation(rotation, 1) })
                  }
                />
              </div>
            </div>

            {item.placement === 'inline' && (
              <>
                <div className={styles.fieldGroup}>
                  <span className={styles.controlLabel}>{t('images.alignment')}</span>
                  <QSegmentedControl<ImageAlignment>
                    ariaLabel={t('images.alignment')}
                    value={alignment}
                    testId="image-alignment-control"
                    options={[
                      { value: 'left', label: t('images.alignLeft') },
                      { value: 'center', label: t('images.alignCenter') },
                      { value: 'right', label: t('images.alignRight') },
                    ]}
                    onChange={(nextAlignment) =>
                      void commitImmediatePatch({ alignment: nextAlignment })
                    }
                  />
                </div>

                <QSlider
                  label={t('images.widthPercent')}
                  value={widthPercent}
                  min={5}
                  max={100}
                  step={5}
                  displayValue={
                    capBinds && effectivePct != null
                      ? `${widthPercent}% → ${formatNumber(Math.round(effectivePct), 0)}%`
                      : `${widthPercent}%`
                  }
                  title={t('images.widthPercentTip')}
                  testId="image-slider-width"
                  onChange={(v) => {
                    setDraftWidth(v);
                    schedulePatch({ width_percent: v });
                  }}
                />
              </>
            )}

            {item.placement === 'full_page_plate' && (
              <div className={styles.fieldGroup}>
                <span className={styles.controlLabel}>{t('images.fit')}</span>
                <QSegmentedControl<PageArtworkFit>
                  ariaLabel={t('images.fit')}
                  value={plateFit}
                  testId="image-plate-fit-control"
                  options={[
                    {
                      value: 'margins',
                      label: t('images.fitMargins'),
                      title: t('images.fitMarginsTip'),
                    },
                    {
                      value: 'contain',
                      label: t('images.fitContain'),
                      title: t('images.fitContainTip'),
                    },
                    {
                      value: 'cover',
                      label: t('images.fitCover'),
                      title: t('images.fitCoverTip'),
                    },
                  ]}
                  onChange={(nextFit) => void commitImmediatePatch({ plate_fit: nextFit })}
                />
              </div>
            )}

            <QSlider
              label={t('images.scale')}
              value={Math.round(zoom * 100)}
              min={100}
              max={300}
              step={5}
              displayValue={`${Math.round(zoom * 100)}%`}
              title={t('images.scaleTip')}
              testId="image-slider-zoom"
              onChange={(v) => {
                const nextZoom = Math.round(v) / 100;
                setDraftZoom(nextZoom);
                schedulePatch({ zoom: nextZoom });
              }}
            />

            {controlsPlacement.canPan && (
              <div className={styles.offsetSection}>
                <div className={styles.offsetGrid}>
                  <QSlider
                    label={t('images.offsetX')}
                    value={Math.round(offsetX * 100)}
                    min={-100}
                    max={100}
                    step={5}
                    disabled={!controlsPlacement.canPanX}
                    displayValue={formatOffsetPct(offsetX)}
                    title={t('images.offsetXTip')}
                    testId="image-slider-offset-x"
                    onChange={(v) => {
                      const nextX = Math.round(v) / 100;
                      setDraftOffsetX(nextX);
                      schedulePatch({ offset_x: nextX });
                    }}
                  />
                  <QSlider
                    label={t('images.offsetY')}
                    value={Math.round(offsetY * 100)}
                    min={-100}
                    max={100}
                    step={5}
                    disabled={!controlsPlacement.canPanY}
                    displayValue={formatOffsetPct(offsetY)}
                    title={t('images.offsetYTip')}
                    testId="image-slider-offset-y"
                    onChange={(v) => {
                      const nextY = Math.round(v) / 100;
                      setDraftOffsetY(nextY);
                      schedulePatch({ offset_y: nextY });
                    }}
                  />
                </div>
                <span className={styles.panHint}>{t('images.dragToPanHint')}</span>
              </div>
            )}
          </div>
        )}

        <div className={styles.controlSection}>
          <h3 className={studioStyles.optSectionTitle}>{t('images.sectionTone')}</h3>

          <QSwitch
            label={t('images.grayscale')}
            checked={item.grayscale}
            title={t('images.grayscaleTip')}
            onChange={(grayscale) => void commitImmediatePatch({ grayscale })}
          />

          <QSlider
            label={t('images.contrast')}
            value={contrast}
            min={0.1}
            max={5.0}
            step={0.05}
            displayValue={`${formatNumber(contrast, 2, 2)}×`}
            title={t('images.contrastTip')}
            testId="image-slider-contrast"
            onChange={(v) => {
              setDraftContrast(v);
              schedulePatch({ contrast: v });
            }}
          />

          <QSlider
            label={t('images.brightness')}
            value={brightness}
            min={-1.0}
            max={1.0}
            step={0.05}
            displayValue={
              brightness >= 0
                ? `+${formatNumber(brightness, 2, 2)}`
                : formatNumber(brightness, 2, 2)
            }
            title={t('images.brightnessTip')}
            testId="image-slider-brightness"
            onChange={(v) => {
              setDraftBrightness(v);
              schedulePatch({ brightness: v });
            }}
          />

          <QCheckbox
            label={t('images.capNatural')}
            checked={item.cap_to_natural_size}
            title={t('images.capNaturalTip')}
            onChange={(cap_to_natural_size) =>
              void commitImmediatePatch({ cap_to_natural_size })
            }
          />
        </div>

        <div className={styles.controlSection}>
          <form
            className={styles.captionRow}
            onSubmit={(e) => {
              e.preventDefault();
              void saveCaption();
            }}
          >
            <QInput
              label={t('images.caption')}
              value={caption}
              onChange={(next) => {
                setCaptionDraft(next);
                onDirtyChange(next.trim() !== savedCaption.trim());
              }}
              placeholder={
                sourceCaption && savedOverride !== null && !savedOverride.trim()
                  ? t('images.captionHiddenPlaceholder')
                  : t('images.captionPlaceholder')
              }
              title={t('images.captionTip')}
              testId="image-caption-input"
              className={styles.captionField}
            />
            <QButton
              type="submit"
              variant={isCaptionDirty ? 'primary' : 'secondary'}
              size="xs"
              disabled={!isCaptionDirty}
              ariaLabel={t('images.saveCaptionAria', { id: item.asset_id })}
              testId="image-caption-save"
            >
              {t('common.save')}
            </QButton>
          </form>
          {savedOverride !== null && (
            <QButton
              variant="ghost"
              size="xs"
              icon={<RotateCcw size={12} />}
              className={styles.captionReset}
              title={t('images.captionResetTip')}
              testId="image-caption-reset"
              onClick={() => void restoreSourceCaption()}
            >
              {t('images.captionReset')}
            </QButton>
          )}
        </div>

        {(item.role === 'illustration' || targetNodeId !== null) && (
          <div className={styles.imageActionsSection}>
            <h3 className={studioStyles.optSectionTitle}>{t('images.actions')}</h3>
            {item.role === 'illustration' && (
              <div className={styles.imageActionRow}>
                <QButton
                  variant="secondary"
                  size="xs"
                  icon={<Download size={12} />}
                  disabled={structuralBusy}
                  testId="image-download-btn"
                  title={t('images.downloadTip')}
                  onClick={() => void downloadBookAsset(item.asset_id)}
                >
                  {t('images.download')}
                </QButton>
                <QButton
                  variant="secondary"
                  size="xs"
                  icon={<Upload size={12} />}
                  disabled={structuralBusy}
                  testId="image-replace-btn"
                  title={t('images.replaceTip')}
                  onClick={() => replaceInputRef.current?.click()}
                >
                  {t('images.replace')}
                </QButton>
                <input
                  ref={replaceInputRef}
                  type="file"
                  accept="image/png,image/jpeg,image/webp,image/gif,image/svg+xml,.png,.jpg,.jpeg,.webp,.gif,.svg"
                  aria-label={t('images.replaceFileAria', { name: shortAssetName(item.asset_id) })}
                  data-testid="image-replace-input"
                  style={{ display: 'none' }}
                  onChange={(e) => {
                    const file = e.target.files?.[0];
                    e.target.value = '';
                    if (!file) return;
                    void replaceBookAsset(item.asset_id, file);
                  }}
                />
              </div>
            )}
            {targetNodeId !== null && (
              <div className={styles.imageActionRow}>
                <QButton
                  variant="ghost"
                  size="xs"
                  icon={<FileText size={12} />}
                  testId="image-show-in-text"
                  title={t('images.showInTextTip')}
                  onClick={() =>
                    requestCloseAnd(() => void showImageInView(item.asset_id, 'edit', targetNodeId))
                  }
                >
                  {t('images.showInText')}
                </QButton>
                <QButton
                  variant="ghost"
                  size="xs"
                  icon={<BookOpen size={12} />}
                  testId="image-show-in-spread"
                  title={t('images.showInSpreadTip')}
                  onClick={() =>
                    requestCloseAnd(
                      () => void showImageInView(item.asset_id, 'spread', targetNodeId),
                    )
                  }
                >
                  {t('images.showInSpread')}
                </QButton>
              </div>
            )}
          </div>
        )}
      </div>
      <QScrollCue visible={hasMoreControls} surface="subtle" />
      </div>

      <QLightbox
        open={inspectOpen && previewUrl !== null}
        onOpenChange={setInspectOpen}
        title={
          item.width_px && item.height_px
            ? `${shortAssetName(item.asset_id)} · ${item.width_px}×${item.height_px} px`
            : shortAssetName(item.asset_id)
        }
        closeLabel={t('common.close')}
        testId="image-inspect-viewer"
        toolbar={
          <QSegmentedControl<'fit' | 'actual'>
            ariaLabel={t('images.inspectScale')}
            value={inspectActualSize ? 'actual' : 'fit'}
            testId="image-inspect-scale"
            options={[
              { value: 'fit', label: t('images.inspectFit') },
              { value: 'actual', label: '100%' },
            ]}
            onChange={(v) => setInspectActualSize(v === 'actual')}
          />
        }
      >
        {previewUrl && (
          <img
            src={previewUrl}
            alt={shortAssetName(item.asset_id)}
            className={inspectActualSize ? styles.inspectImgActual : styles.inspectImgFit}
            data-testid="image-inspect-img"
          />
        )}
      </QLightbox>
    </div>
  );
}

export function ImagesDialog() {
  const { t, tp } = useI18n();
  const {
    imagesModalOpen,
    setImagesModalOpen,
    images,
    selectedImageAssetId,
    setSelectedImageAssetId,
    downloadAllBookAssetsZip,
    structuralBusy,
  } = useStudio();

  const activeItem =
    images.find((i) => i.asset_id === selectedImageAssetId) ?? images[0] ?? null;
  const hasBookIllustrations = images.some((i) => i.role === 'illustration');
  // The inspector pane owns the caption draft; it unmounts on close or image switch, dropping it.
  const [captionDirty, setCaptionDirty, isCaptionDirty] = useDirtyState();
  const dirtyGuard = useDirtyGuard(captionDirty, undefined, isCaptionDirty);

  return (
    <QDialog
      open={imagesModalOpen}
      onOpenChange={(open) => setImagesModalOpen(open)}
      title={`${t('images.openGallery')} (${tp('images.countSummary', images.length)})`}
      size="xl"
      testId="images-dialog"
      dirtyGuard={dirtyGuard}
      footer={({ requestClose }) => (
        <QButton
          variant="primary"
          size="sm"
          ariaLabel={t('images.closeAria')}
          onClick={requestClose}
        >
          {t('common.close')}
        </QButton>
      )}
    >
      {({ requestCloseAnd, requestGuard }) =>
        images.length === 0 ? (
          <div style={{ color: 'var(--q-ink-muted)', fontSize: 'var(--q-text-sm)' }}>
            {t('images.empty')}
          </div>
        ) : (
          <div className={styles.imagesStudio}>
            <div className={styles.imageRailColumn}>
              {hasBookIllustrations && (
                <div className={styles.imageRailActions}>
                  <QButton
                    variant="secondary"
                    size="xs"
                    icon={<Download size={12} />}
                    className={styles.downloadAllBtn}
                    disabled={structuralBusy}
                    testId="images-download-all"
                    title={t('images.downloadAllTip')}
                    onClick={() => void downloadAllBookAssetsZip()}
                  >
                    {t('images.downloadAll')}
                  </QButton>
                </div>
              )}
              <div className={styles.imageRail} role="list" aria-label={t('images.openGallery')}>
                {images.map((item) => (
                  <FilmstripItem
                    key={item.asset_id}
                    item={item}
                    selected={activeItem?.asset_id === item.asset_id}
                    onSelect={() => {
                      if (activeItem?.asset_id === item.asset_id) return;
                      requestGuard(() => setSelectedImageAssetId(item.asset_id));
                    }}
                  />
                ))}
              </div>
            </div>
            {activeItem && (
              <ImageInspectorPane
                key={activeItem.asset_id}
                item={activeItem}
                onDirtyChange={setCaptionDirty}
                requestCloseAnd={requestCloseAnd}
              />
            )}
          </div>
        )
      }
    </QDialog>
  );
}
