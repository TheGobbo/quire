import { RotateCcw, ZoomIn } from '@/ui/icons';
import {
  type MouseEvent as ReactMouseEvent,
  type PointerEvent as ReactPointerEvent,
  useEffect,
  useRef,
  useState,
} from 'react';
import type { ImageDiagnostic, PageArtworkFit } from '@/client/types';
import studioStyles from '@/components/studio.module.css';
import { CanvasPill, ZoomControls } from '@/features/canvas/CanvasPill';
import type { FitZoomState } from '@/features/canvas/canvasHooks';
import { useI18n } from '@/i18n';
import { QBadge, QButton, QLightbox, QSegmentedControl } from '@/ui';
import { applyDragDeltaToOffsets, type ImagePreviewFrame } from './artworkFraming';
import { shortAssetName } from './assetNames';
import type { ImageSpecValues } from './ImageControlsForm';
import styles from './ImagesDialog.module.css';
import { dpiSeverityLabel } from './inspectorWarnings';

/** The mock page and the frame the image occupies on it, in CSS pixels at the stage zoom. */
export interface ImageMockGeometry {
  mockW: number;
  mockH: number;
  marginRect: { left: number; top: number; width: number; height: number; bottom: number };
  /** The frame on show: the saved framing, or the unframed original while comparing. */
  frame: ImagePreviewFrame;
  /** Space between a plate and its caption: 2.5 mm at the page scale. */
  captionGap: number;
  captionStyle: { fontSize: string; lineHeight: number };
}

export type ImagePreviewLink = 'artwork' | 'plateFit' | 'caption';

export const IMAGE_PREVIEW_LINKS: readonly ImagePreviewLink[] = ['artwork', 'plateFit', 'caption'];

/**
 * The Images dialog stage: the image's name, DPI verdict and stage actions, then the watched
 * zoomable page mockup that shows placement, framing, tone and caption as they print. Dragging
 * the framed image pans it; a plain click opens the original.
 */
export function ImagePreviewStage({
  item,
  previewUrl,
  values,
  caption,
  hasCaption,
  filterCss,
  toneApproximate,
  dpiHint,
  geometry,
  showOriginal,
  isModified,
  stageRef,
  zoomState,
  scale,
  relativeZoom,
  onToggleOriginal,
  onReset,
  onInspect,
  onNaturalSize,
  onPanDraft,
  onPanCommit,
  onPanCancel,
  linked = null,
  stageHandlers,
}: {
  item: ImageDiagnostic;
  previewUrl: string | null;
  values: ImageSpecValues;
  caption: string;
  hasCaption: boolean;
  filterCss: string;
  /** The tone filter on show only approximates the printed levels. */
  toneApproximate: boolean;
  dpiHint: string | null;
  geometry: ImageMockGeometry;
  showOriginal: boolean;
  isModified: boolean;
  stageRef: (el: HTMLElement | null) => void;
  zoomState: FitZoomState;
  scale: number;
  relativeZoom: number;
  onToggleOriginal: () => void;
  onReset: () => void;
  onInspect: () => void;
  onNaturalSize: (url: string, w: number, h: number) => void;
  onPanDraft: (offsetX: number, offsetY: number) => void;
  onPanCommit: (offsetX: number, offsetY: number) => void;
  /** Must keep its identity across renders: the Escape listener is bound once per drag. */
  onPanCancel: () => void;
  linked?: ImagePreviewLink | null;
  stageHandlers?: {
    onPointerOver: (e: ReactPointerEvent) => void;
    onPointerLeave: () => void;
    onClick: (e: ReactMouseEvent) => void;
  };
}) {
  const { t, formatNumber } = useI18n();
  const { rotation, alignment, plateFit, offsetX, offsetY } = values;
  const { mockW, mockH, marginRect, frame, captionGap, captionStyle } = geometry;
  const [isDraggingPan, setIsDraggingPan] = useState(false);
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
      onPanCancel();
    };
    window.addEventListener('keydown', onKeyDown, true);
    return () => window.removeEventListener('keydown', onKeyDown, true);
  }, [isDraggingPan, onPanCancel]);

  const previewPlateFit: PageArtworkFit = showOriginal ? 'margins' : plateFit;
  const isBleedPlate = item.placement === 'full_page_plate' && previewPlateFit !== 'margins';
  const canDragPan =
    frame.placement.canPan && !showOriginal && previewUrl !== null && item.placement !== 'hidden';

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
      panRangeX: frame.placement.panRangeX,
      panRangeY: frame.placement.panRangeY,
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
    onPanDraft(next.offsetX, next.offsetY);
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
      onPanCancel();
    } else if (drag.moved) {
      suppressNextClickRef.current = true;
      window.setTimeout(() => {
        suppressNextClickRef.current = false;
      }, 0);
      onPanCommit(drag.lastOffsetX, drag.lastOffsetY);
    }
  };

  const handleFrameClick = () => {
    if (suppressNextClickRef.current) {
      suppressNextClickRef.current = false;
      return;
    }
    if (previewUrl) onInspect();
  };

  const severityTone =
    item.severity === 'critical' ? 'danger' : item.severity === 'low' ? 'warn' : 'ok';
  const severityLabel = dpiSeverityLabel(item.severity, t);
  const sizeLabel = t('bookshelf.sizeKb', {
    size: formatNumber(Math.max(1, Math.round(item.size_bytes / 1024)), 0),
  });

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
      data-linked={linked === 'artwork' ? '' : undefined}
      style={{
        width: frame.frameW,
        height: frame.frameH,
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
            left: `${frame.placement.left}px`,
            top: `${frame.placement.top}px`,
            width: `${frame.placement.preW}px`,
            height: `${frame.placement.preH}px`,
            transform: frame.placement.deg ? `rotate(${frame.placement.deg}deg)` : undefined,
            filter: filterCss,
          }}
          data-testid="image-live-preview"
          onLoad={(e) => {
            const { naturalWidth, naturalHeight } = e.currentTarget;
            if (naturalWidth > 0 && naturalHeight > 0) {
              onNaturalSize(previewUrl, naturalWidth, naturalHeight);
            }
          }}
        />
      ) : (
        <div className={styles.imagePreviewPlaceholder}>{item.mime}</div>
      )}
    </div>
  );

  return (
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
          {toneApproximate && (
            <QBadge tone="neutral" testId="image-tone-approx-badge" title={t('images.toneApproxTip')}>
              {t('images.toneApprox')}
            </QBadge>
          )}
        </div>
        <div className={studioStyles.ribbonRow}>
          <span className={styles.imageDims}>
            {item.width_px && item.height_px
              ? `${t('images.pixelSize', { width: item.width_px, height: item.height_px })} · ${sizeLabel}`
              : sizeLabel}
          </span>
          <QButton
            variant="ghost"
            size="xs"
            icon={<ZoomIn size={12} />}
            disabled={!previewUrl}
            ariaLabel={t('images.inspectOriginal')}
            testId="image-inspect-original"
            title={t('images.inspectOriginalTip')}
            onClick={onInspect}
          />
          <QButton
            variant="ghost"
            size="xs"
            active={showOriginal}
            pressed={showOriginal}
            testId="image-compare-original"
            title={t('images.compareOriginalTip')}
            onClick={onToggleOriginal}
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
              onClick={onReset}
            >
              {t('images.resetImage')}
            </QButton>
          )}
        </div>
      </div>

      {/* Live zoomable book page mockup showing real placement, framing, filter, and caption */}
      <div
        className={styles.imageStageShell}
        ref={stageRef}
        data-agent-watch=""
        data-active-link={linked ?? undefined}
        {...stageHandlers}
      >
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
                  data-linked={linked === 'plateFit' ? '' : undefined}
                  style={{
                    left: marginRect.left,
                    top: marginRect.top,
                    width: marginRect.width,
                    height: marginRect.height,
                    opacity: linked === 'plateFit' ? 1 : previewPlateFit === 'margins' ? 0.5 : 0.28,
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
                      gap: captionGap,
                    }}
                  >
                    {artworkFrame}
                    {hasCaption && (
                      <span
                        className={styles.mockCaption}
                        style={captionStyle}
                        data-link="caption"
                        data-linked={linked === 'caption' ? '' : undefined}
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
                          top: frame.frameH + captionGap,
                        }}
                      >
                        <span
                          className={styles.mockCaption}
                          style={captionStyle}
                          data-link="caption"
                          data-linked={linked === 'caption' ? '' : undefined}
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
                          width: alignment === 'center' ? undefined : frame.frameW,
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
                      data-link="caption"
                      data-linked={linked === 'caption' ? '' : undefined}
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
  );
}

/** The original image at fit or 100%, stacked above the Images dialog. */
export function ImageInspectLightbox({
  item,
  previewUrl,
  open,
  onOpenChange,
}: {
  item: ImageDiagnostic;
  previewUrl: string | null;
  open: boolean;
  onOpenChange: (open: boolean) => void;
}) {
  const { t } = useI18n();
  const [inspectActualSize, setInspectActualSize] = useState(false);

  return (
    <QLightbox
      open={open && previewUrl !== null}
      onOpenChange={onOpenChange}
      title={
        item.width_px && item.height_px
          ? `${shortAssetName(item.asset_id)} · ${t('images.pixelSize', { width: item.width_px, height: item.height_px })}`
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
  );
}
