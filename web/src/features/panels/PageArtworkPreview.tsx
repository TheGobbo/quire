import React, { useEffect, useRef, useState } from 'react';
import type { ImageDiagnostic, PageArtworkFraming } from '@/client/types';
import { useAssetObjectUrl } from '@/features/useAssetObjectUrl';
import { useI18n } from '@/i18n';
import { QBadge } from '@/ui';
import { applyDragDeltaToOffsets, type PreviewFramePlacement } from './artworkFraming';
import { dpiSeverityLabel, imageWarningHint } from './inspectorWarnings';
import panelStyles from './PageDesignDialog.module.css';

/**
 * The watched page mockup for a title, divider, or end page: the artwork framed as it prints,
 * the margin guide, drag-to-pan, and the DPI verdict.
 */
export function PageArtworkPreview({
  assetId,
  rev,
  diagnostic,
  framing,
  placement,
  pageW,
  pageH,
  compact,
  marginRect,
  onNaturalSize,
  onDragDraft,
  onDragCommit,
  onDragCancel,
}: {
  assetId: string;
  rev: number;
  diagnostic: ImageDiagnostic | null;
  framing: PageArtworkFraming;
  placement: PreviewFramePlacement;
  pageW: number;
  pageH: number;
  compact: boolean;
  marginRect: { left: number; top: number; width: number; height: number; bottom: number };
  onNaturalSize: (w: number, h: number) => void;
  onDragDraft: (offsetX: number, offsetY: number) => void;
  onDragCommit: (offsetX: number, offsetY: number) => void;
  onDragCancel: () => void;
}) {
  const { t } = useI18n();
  const url = useAssetObjectUrl(assetId, 'pages', rev);
  const [dragging, setDragging] = useState(false);
  const sheetRef = useRef<HTMLDivElement | null>(null);
  const onDragCancelRef = useRef(onDragCancel);
  useEffect(() => {
    onDragCancelRef.current = onDragCancel;
  }, [onDragCancel]);
  const dragRef = useRef<{
    pointerId: number;
    startX: number;
    startY: number;
    startOffsetX: number;
    startOffsetY: number;
    panRangeX: number;
    panRangeY: number;
    lastOffsetX: number;
    lastOffsetY: number;
    moved: boolean;
  } | null>(null);

  useEffect(() => {
    if (!dragging) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key !== 'Escape') return;
      e.preventDefault();
      e.stopImmediatePropagation();
      const drag = dragRef.current;
      dragRef.current = null;
      setDragging(false);
      if (drag && sheetRef.current?.hasPointerCapture?.(drag.pointerId)) {
        sheetRef.current.releasePointerCapture(drag.pointerId);
      }
      onDragCancelRef.current();
    };
    window.addEventListener('keydown', onKeyDown, true);
    return () => window.removeEventListener('keydown', onKeyDown, true);
  }, [dragging]);

  const dpiHint = diagnostic ? imageWarningHint(diagnostic, t) : null;
  const frameLeft = framing.fit === 'margins' ? marginRect.left : 0;
  const frameTop = framing.fit === 'margins' ? marginRect.top : 0;
  const frameW = framing.fit === 'margins' ? marginRect.width : pageW;
  const frameH = framing.fit === 'margins' ? marginRect.height : pageH;
  const canPan = placement.canPan && Boolean(url);
  const previewColW = Math.max(pageW + 24, compact ? 168 : 196);

  const finishDrag = (e: React.PointerEvent<HTMLDivElement>, cancelled: boolean) => {
    const drag = dragRef.current;
    if (!drag || drag.pointerId !== e.pointerId) return;
    dragRef.current = null;
    setDragging(false);
    if (e.currentTarget.hasPointerCapture?.(e.pointerId)) {
      e.currentTarget.releasePointerCapture(e.pointerId);
    }
    if (cancelled) {
      onDragCancelRef.current();
    } else if (drag.moved) {
      onDragCommit(drag.lastOffsetX, drag.lastOffsetY);
    }
  };

  return (
    <div
      className={panelStyles.previewCard}
      style={{ '--page-preview-col-w': `${previewColW}px` } as React.CSSProperties}
      data-testid="page-design-artwork-preview"
      data-agent-watch=""
    >
      <div
        ref={sheetRef}
        className={`${panelStyles.pageSheet} ${canPan ? panelStyles.pageSheetPannable : ''} ${
          dragging ? panelStyles.pageSheetDragging : ''
        }`}
        style={{ width: pageW, height: pageH }}
        data-testid="page-design-artwork-sheet"
        data-pannable={canPan ? 'true' : 'false'}
        onPointerDown={(e) => {
          if (!canPan) return;
          if (e.pointerType === 'mouse' && e.button !== 0) return;
          e.preventDefault();
          e.currentTarget.setPointerCapture?.(e.pointerId);
          dragRef.current = {
            pointerId: e.pointerId,
            startX: e.clientX,
            startY: e.clientY,
            startOffsetX: framing.offset_x,
            startOffsetY: framing.offset_y,
            panRangeX: placement.panRangeX,
            panRangeY: placement.panRangeY,
            lastOffsetX: framing.offset_x,
            lastOffsetY: framing.offset_y,
            moved: false,
          };
          setDragging(true);
        }}
        onPointerMove={(e) => {
          const drag = dragRef.current;
          if (!drag || drag.pointerId !== e.pointerId) return;
          const next = applyDragDeltaToOffsets({
            startOffsetX: drag.startOffsetX,
            startOffsetY: drag.startOffsetY,
            deltaPxX: e.clientX - drag.startX,
            deltaPxY: e.clientY - drag.startY,
            panRangeX: drag.panRangeX,
            panRangeY: drag.panRangeY,
          });
          if (next.offsetX !== drag.lastOffsetX || next.offsetY !== drag.lastOffsetY) {
            drag.lastOffsetX = next.offsetX;
            drag.lastOffsetY = next.offsetY;
            drag.moved = true;
            onDragDraft(next.offsetX, next.offsetY);
          }
        }}
        onPointerUp={(e) => finishDrag(e, false)}
        onPointerCancel={(e) => finishDrag(e, true)}
        onLostPointerCapture={(e) => finishDrag(e, false)}
      >
        <div
          className={panelStyles.artFrame}
          style={{
            left: frameLeft,
            top: frameTop,
            width: frameW,
            height: frameH,
          }}
        >
          {url ? (
            <img
              src={url}
              alt={assetId}
              draggable={false}
              onLoad={(e) => {
                const { naturalWidth, naturalHeight } = e.currentTarget;
                if (naturalWidth > 0 && naturalHeight > 0) {
                  onNaturalSize(naturalWidth, naturalHeight);
                }
              }}
              style={{
                position: 'absolute',
                left: placement.left,
                top: placement.top,
                width: placement.preW,
                height: placement.preH,
                transform: `rotate(${placement.deg}deg)`,
                transformOrigin: 'center center',
                maxWidth: 'none',
                maxHeight: 'none',
                userSelect: 'none',
                pointerEvents: 'none',
                display: 'block',
              }}
            />
          ) : (
            <span className={panelStyles.loadingLabel}>{t('common.loading')}</span>
          )}
        </div>
        <div
          aria-hidden="true"
          className={panelStyles.marginGuide}
          style={{
            left: marginRect.left,
            top: marginRect.top,
            width: marginRect.width,
            height: marginRect.height,
            opacity: framing.fit === 'margins' ? 0.55 : 0.28,
          }}
        />
      </div>

      {canPan && <span className={panelStyles.dragHint}>{t('images.dragToPanHint')}</span>}

      <div className={panelStyles.metaRow}>
        <QBadge tone="accent" className={panelStyles.assetBadge} title={assetId}>
          <span className={panelStyles.assetBadgeText}>{assetId}</span>
        </QBadge>
        {diagnostic && (
          <QBadge
            tone={
              diagnostic.severity === 'critical'
                ? 'danger'
                : diagnostic.severity === 'low'
                  ? 'warn'
                  : 'ok'
            }
            className={panelStyles.dpiBadge}
            testId="page-design-artwork-dpi"
          >
            {diagnostic.effective_dpi != null
              ? t('images.dpiValue', { dpi: Math.floor(diagnostic.effective_dpi) })
              : diagnostic.severity === 'ok'
                ? t('images.vector')
                : dpiSeverityLabel(diagnostic.severity, t)}
          </QBadge>
        )}
      </div>

      {diagnostic && dpiHint && (
        <span
          className={`${panelStyles.dpiNote} ${
            diagnostic.severity === 'critical'
              ? panelStyles.dpiNoteDanger
              : panelStyles.dpiNoteWarn
          }`}
          data-testid="page-design-artwork-dpi-note"
        >
          {dpiHint}
        </span>
      )}
    </div>
  );
}
