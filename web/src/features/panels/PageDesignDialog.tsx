import { BookOpen, Image as ImageIcon, RotateCcw, RotateCw, Trash2, Upload } from '@/ui/icons';
import React, { useCallback, useEffect, useImperativeHandle, useMemo, useRef, useState } from 'react';
import type {
  ImageDiagnostic,
  LayoutSpec,
  NodeSummary,
  PageArtworkFit,
  PageArtworkFraming,
  PageArtworkFramingPatch,
  TypographyPatch,
} from '@/client/types';
import styles from '@/components/studio.module.css';
import { useAssetObjectUrl } from '@/features/useAssetObjectUrl';
import { useDirtyGuard, useDirtyState, useReportDirty } from '@/features/useDirtyGuard';
import { useI18n } from '@/i18n';
import { type PageDesignTarget, useStudio } from '@/state/studioStore';
import {
  QBadge,
  QButton,
  QDialog,
  QInput,
  QSegmentedControl,
  QSelect,
  QSeparator,
  QSlider,
  QSwitch,
} from '@/ui';
import {
  applyDragDeltaToOffsets,
  computePreviewPlacement,
  DEFAULT_PAGE_FRAMING,
  isDefaultPageFraming,
  type PreviewFramePlacement,
  rectoMarginRectPx,
  rotationDegrees,
  stepRotation,
} from './artworkFraming';
import { shortAssetName } from './assetNames';
import { dpiSeverityLabel, imageWarningHint } from './inspectorWarnings';
import panelStyles from './PageDesignDialog.module.css';

interface FramingController {
  cancel: () => void;
  flush: () => void;
}

function collectContainerNodes(nodes: NodeSummary[], out: NodeSummary[] = []): NodeSummary[] {
  for (const n of nodes) {
    if (n.children.length > 0) {
      out.push(n);
      collectContainerNodes(n.children, out);
    }
  }
  return out;
}

function framingForTarget(layout: LayoutSpec, target: PageDesignTarget): PageArtworkFraming {
  if (target.kind === 'title_page') {
    return layout.title_page_framing ?? DEFAULT_PAGE_FRAMING;
  }
  if (target.kind === 'end_page') {
    return layout.end_page_framing ?? DEFAULT_PAGE_FRAMING;
  }
  return layout.divider_page_framings?.[String(target.nodeId)] ?? DEFAULT_PAGE_FRAMING;
}

function framingTypographyPatch(
  target: PageDesignTarget,
  patch: PageArtworkFramingPatch,
): TypographyPatch {
  if (target.kind === 'title_page') {
    return { title_page_framing: patch };
  }
  if (target.kind === 'end_page') {
    return { end_page_framing: patch };
  }
  return { divider_page_framings: { [String(target.nodeId)]: patch } };
}

function useCompactHeight(): boolean {
  const [compact, setCompact] = useState(() =>
    typeof window !== 'undefined' && typeof window.matchMedia === 'function'
      ? window.matchMedia('(max-height: 740px)').matches
      : false,
  );
  useEffect(() => {
    if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') return;
    const mq = window.matchMedia('(max-height: 740px)');
    const onChange = (e: MediaQueryListEvent) => setCompact(e.matches);
    mq.addEventListener('change', onChange);
    return () => mq.removeEventListener('change', onChange);
  }, []);
  return compact;
}

function previewPageSize(
  trimW: number,
  trimH: number,
  compact = false,
): { pageW: number; pageH: number } {
  const maxDim = compact ? 156 : 210;
  const ratio = trimW > 0 && trimH > 0 ? trimW / trimH : 148 / 210;
  let pageW = Math.max(compact ? 100 : 130, Math.min(maxDim, Math.round(maxDim * ratio)));
  let pageH = Math.round(pageW / ratio);
  if (pageH > maxDim + 10) {
    pageH = maxDim;
    pageW = Math.max(80, Math.round(pageH * ratio));
  }
  return { pageW, pageH };
}

function formatSignedPercent(value: number): string {
  const pct = Math.round(value * 100) || 0;
  return pct > 0 ? `+${pct}%` : `${pct}%`;
}

function PageArtworkPreview({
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

function PageArtworkEditor({
  activeTarget,
  assetId,
  layout,
  rev,
  diagnostic,
  framing,
  updateTypography,
  controllerRef,
}: {
  activeTarget: PageDesignTarget;
  assetId: string;
  layout: LayoutSpec;
  rev: number;
  diagnostic: ImageDiagnostic | null;
  framing: PageArtworkFraming;
  updateTypography: (patch: TypographyPatch, autoPreview?: boolean) => Promise<void>;
  controllerRef: React.Ref<FramingController>;
}) {
  const { t } = useI18n();
  const assetKey = `${assetId}:${rev}`;
  const [loadedSize, setLoadedSize] = useState<{ key: string; w: number; h: number } | null>(null);
  const [draftZoom, setDraftZoom] = useState<number | null>(null);
  const [draftOffsetX, setDraftOffsetX] = useState<number | null>(null);
  const [draftOffsetY, setDraftOffsetY] = useState<number | null>(null);

  const commitTimerRef = useRef<number | null>(null);
  const pendingPatchRef = useRef<PageArtworkFramingPatch>({});
  // Bumped on every edit and reset so an older in-flight commit resolving later never clears newer drafts.
  const editSeqRef = useRef(0);
  const targetRef = useRef(activeTarget);
  const updateTypographyRef = useRef(updateTypography);
  useEffect(() => {
    targetRef.current = activeTarget;
    updateTypographyRef.current = updateTypography;
  }, [activeTarget, updateTypography]);

  const updateFraming = useCallback(
    (patch: PageArtworkFramingPatch) =>
      updateTypographyRef.current(framingTypographyPatch(targetRef.current, patch)),
    [],
  );

  const cancelPending = useCallback((clearDrafts = false) => {
    if (commitTimerRef.current !== null) {
      window.clearTimeout(commitTimerRef.current);
      commitTimerRef.current = null;
    }
    pendingPatchRef.current = {};
    editSeqRef.current += 1;
    if (clearDrafts) {
      setDraftZoom(null);
      setDraftOffsetX(null);
      setDraftOffsetY(null);
    }
  }, []);

  const flushPending = useCallback(() => {
    if (commitTimerRef.current !== null) {
      window.clearTimeout(commitTimerRef.current);
      commitTimerRef.current = null;
    }
    const toSend = pendingPatchRef.current;
    pendingPatchRef.current = {};
    if (Object.keys(toSend).length > 0) {
      void updateTypographyRef.current(framingTypographyPatch(targetRef.current, toSend));
    }
  }, []);

  useImperativeHandle(
    controllerRef,
    () => ({
      cancel: () => cancelPending(true),
      flush: flushPending,
    }),
    [cancelPending, flushPending],
  );

  useEffect(() => {
    return () => {
      flushPending();
    };
  }, [flushPending]);

  const schedulePatch = (patch: PageArtworkFramingPatch) => {
    pendingPatchRef.current = { ...pendingPatchRef.current, ...patch };
    editSeqRef.current += 1;
    if (commitTimerRef.current !== null) window.clearTimeout(commitTimerRef.current);
    commitTimerRef.current = window.setTimeout(() => {
      commitTimerRef.current = null;
      const toSend = pendingPatchRef.current;
      pendingPatchRef.current = {};
      const sentSeq = editSeqRef.current;
      void updateFraming(toSend).then(() => {
        if (editSeqRef.current !== sentSeq) return;
        setDraftZoom(null);
        setDraftOffsetX(null);
        setDraftOffsetY(null);
      });
    }, 150);
  };

  const commitImmediate = (
    patch: PageArtworkFramingPatch,
    opts?: { mergePending?: boolean; clearDraftsNow?: boolean },
  ) => {
    const mergePending = opts?.mergePending ?? true;
    const toSend: PageArtworkFramingPatch = mergePending
      ? { ...pendingPatchRef.current, ...patch }
      : { ...patch };
    if (commitTimerRef.current !== null) {
      window.clearTimeout(commitTimerRef.current);
      commitTimerRef.current = null;
    }
    pendingPatchRef.current = {};
    editSeqRef.current += 1;
    const sentSeq = editSeqRef.current;
    if (opts?.clearDraftsNow) {
      setDraftZoom(null);
      setDraftOffsetX(null);
      setDraftOffsetY(null);
    } else if (patch.zoom !== undefined) {
      setDraftZoom(null);
    }
    void updateFraming(toSend).then(() => {
      if (editSeqRef.current !== sentSeq) return;
      setDraftZoom(null);
      setDraftOffsetX(null);
      setDraftOffsetY(null);
    });
  };

  const effectiveFit = framing.fit;
  const rawZoom = draftZoom ?? framing.zoom;
  const effectiveZoom = effectiveFit === 'cover' ? Math.max(1, rawZoom) : rawZoom;
  const effectiveOffsetX = draftOffsetX ?? framing.offset_x;
  const effectiveOffsetY = draftOffsetY ?? framing.offset_y;
  const effectiveFraming: PageArtworkFraming = {
    fit: effectiveFit,
    rotation: framing.rotation,
    zoom: effectiveZoom,
    offset_x: effectiveOffsetX,
    offset_y: effectiveOffsetY,
  };

  const compact = useCompactHeight();
  const { pageW, pageH } = previewPageSize(layout.trim_width_mm, layout.trim_height_mm, compact);
  const marginRect = rectoMarginRectPx(pageW, pageH, layout);
  const frameW = effectiveFit === 'margins' ? marginRect.width : pageW;
  const frameH = effectiveFit === 'margins' ? marginRect.height : pageH;

  const srcW =
    (loadedSize?.key === assetKey ? loadedSize.w : null) ??
    (diagnostic?.width_px && diagnostic.width_px > 0 ? diagnostic.width_px : null) ??
    frameW;
  const srcH =
    (loadedSize?.key === assetKey ? loadedSize.h : null) ??
    (diagnostic?.height_px && diagnostic.height_px > 0 ? diagnostic.height_px : null) ??
    frameH;

  const placement = computePreviewPlacement({
    srcW,
    srcH,
    frameW,
    frameH,
    fit: effectiveFit,
    rotation: framing.rotation,
    zoom: effectiveZoom,
    minZoom: 0.25,
    offsetX: effectiveOffsetX,
    offsetY: effectiveOffsetY,
  });

  const handleFitChange = (nextFit: PageArtworkFit) => {
    const patch: PageArtworkFramingPatch =
      nextFit === 'cover' && effectiveZoom < 1 ? { fit: 'cover', zoom: 1 } : { fit: nextFit };
    commitImmediate(patch);
  };

  const handleRotate = (delta: 1 | -1) => {
    commitImmediate({ rotation: stepRotation(framing.rotation, delta) });
  };

  const handleResetFraming = () => {
    commitImmediate(DEFAULT_PAGE_FRAMING, { mergePending: false, clearDraftsNow: true });
  };

  const handleDragDraft = (offsetX: number, offsetY: number) => {
    pendingPatchRef.current = {
      ...pendingPatchRef.current,
      offset_x: offsetX,
      offset_y: offsetY,
    };
    editSeqRef.current += 1;
    setDraftOffsetX(offsetX);
    setDraftOffsetY(offsetY);
  };

  const handleDragCommit = (offsetX: number, offsetY: number) => {
    commitImmediate({ offset_x: offsetX, offset_y: offsetY });
  };

  const handleDragCancel = () => {
    const rest = { ...pendingPatchRef.current };
    delete rest.offset_x;
    delete rest.offset_y;
    pendingPatchRef.current = rest;
    editSeqRef.current += 1;
    setDraftOffsetX(null);
    setDraftOffsetY(null);
  };

  const scalePct = Math.round(effectiveZoom * 100);
  const offsetXPct = Math.round(effectiveOffsetX * 100) || 0;
  const offsetYPct = Math.round(effectiveOffsetY * 100) || 0;

  return (
    <div className={panelStyles.artworkWorkspace}>
      <PageArtworkPreview
        assetId={assetId}
        rev={rev}
        diagnostic={diagnostic}
        framing={effectiveFraming}
        placement={placement}
        pageW={pageW}
        pageH={pageH}
        compact={compact}
        marginRect={marginRect}
        onNaturalSize={(w, h) => setLoadedSize({ key: assetKey, w, h })}
        onDragDraft={handleDragDraft}
        onDragCommit={handleDragCommit}
        onDragCancel={handleDragCancel}
      />

      <div className={panelStyles.controlsPane}>
        <div className={panelStyles.fieldGroup}>
          <span className={panelStyles.controlLabel}>{t('images.fit')}</span>
          <QSegmentedControl<PageArtworkFit>
            ariaLabel={t('images.fit')}
            value={effectiveFit}
            testId="page-design-fit-control"
            options={[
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
              {
                value: 'margins',
                label: t('images.fitMargins'),
                title: t('images.fitMarginsTip'),
              },
            ]}
            onChange={handleFitChange}
          />
        </div>

        <div className={panelStyles.rotationRow}>
          <span className={panelStyles.controlLabel}>{t('images.rotation')}</span>
          <div className={panelStyles.rotationGroup}>
            <QButton
              variant="secondary"
              size="xs"
              icon={<RotateCcw size={13} />}
              ariaLabel={t('images.rotateCcw')}
              title={t('images.rotateCcw')}
              testId="page-design-rotate-ccw"
              onClick={() => handleRotate(-1)}
            />
            <span
              className={`q-mono ${panelStyles.rotationReadout}`}
              data-testid="page-design-rotation-value"
            >
              {t('images.rotationAngle', { deg: rotationDegrees(framing.rotation) })}
            </span>
            <QButton
              variant="secondary"
              size="xs"
              icon={<RotateCw size={13} />}
              ariaLabel={t('images.rotateCw')}
              title={t('images.rotateCw')}
              testId="page-design-rotate-cw"
              onClick={() => handleRotate(1)}
            />
          </div>
          {!isDefaultPageFraming(effectiveFraming) && (
            <QButton
              variant="ghost"
              size="xs"
              className={panelStyles.resetBtn}
              title={t('images.resetFramingTip')}
              testId="page-design-reset-framing"
              onClick={handleResetFraming}
            >
              {t('images.resetFraming')}
            </QButton>
          )}
        </div>

        <QSlider
          label={t('images.scale')}
          title={t('images.scaleTip')}
          testId="page-design-scale-slider"
          min={effectiveFit === 'cover' ? 100 : 25}
          max={300}
          step={5}
          value={scalePct}
          displayValue={`${scalePct}%`}
          onChange={(pct) => {
            const nextZoom = Math.round(pct) / 100;
            setDraftZoom(nextZoom);
            schedulePatch({ zoom: nextZoom });
          }}
        />

        <div className={panelStyles.offsetGrid}>
          <QSlider
            label={t('images.offsetX')}
            title={t('images.offsetXTip')}
            testId="page-design-offset-x"
            min={-100}
            max={100}
            step={5}
            disabled={!placement.canPanX}
            value={offsetXPct}
            displayValue={formatSignedPercent(effectiveOffsetX)}
            onChange={(pct) => {
              const nextX = Math.round(pct) / 100;
              setDraftOffsetX(nextX);
              schedulePatch({ offset_x: nextX });
            }}
          />
          <QSlider
            label={t('images.offsetY')}
            title={t('images.offsetYTip')}
            testId="page-design-offset-y"
            min={-100}
            max={100}
            step={5}
            disabled={!placement.canPanY}
            value={offsetYPct}
            displayValue={formatSignedPercent(effectiveOffsetY)}
            onChange={(pct) => {
              const nextY = Math.round(pct) / 100;
              setDraftOffsetY(nextY);
              schedulePatch({ offset_y: nextY });
            }}
          />
        </div>
      </div>
    </div>
  );
}

function PageDesignTextForm({
  activeTarget,
  volumeSettings,
  layout,
  containers,
  currentAssetId,
  onSaveText,
  onToggleTitle,
  onToggleEnd,
  onDirtyChange,
}: {
  activeTarget: PageDesignTarget;
  volumeSettings: NonNullable<ReturnType<typeof useStudio>['volumeSettings']>;
  layout: NonNullable<ReturnType<typeof useStudio>['volumeSettings']>['layout'];
  containers: NodeSummary[];
  currentAssetId: string | null;
  onSaveText: (drafts: {
    title: string;
    subtitle: string;
    author: string;
    dividerTitle: string;
    endTitle: string;
    endSub: string;
  }) => Promise<void>;
  onToggleTitle: (enabled: boolean) => void;
  onToggleEnd: (enabled: boolean) => void;
  onDirtyChange: (dirty: boolean) => void;
}) {
  const { t } = useI18n();
  const initialDivider =
    activeTarget.kind === 'divider_page'
      ? (containers.find((c) => c.id === activeTarget.nodeId)?.title ?? activeTarget.title)
      : '';
  const [titleDraft, setTitleDraft] = useState(volumeSettings.title ?? '');
  const [subtitleDraft, setSubtitleDraft] = useState(volumeSettings.subtitle ?? '');
  const [authorDraft, setAuthorDraft] = useState(volumeSettings.author_line ?? '');
  const [dividerTitleDraft, setDividerTitleDraft] = useState(initialDivider);
  const [endTitleDraft, setEndTitleDraft] = useState(layout.end_page_title ?? '');
  const [endSubDraft, setEndSubDraft] = useState(layout.end_page_subtitle ?? '');

  // Only the text fields on screen count: hidden ones cannot hold edits the user expects to keep.
  const differs = (draft: string, saved: string | null | undefined) =>
    draft.trim() !== (saved ?? '').trim();
  const computeDirty = (next: {
    title?: string;
    subtitle?: string;
    author?: string;
    dividerTitle?: string;
    endTitle?: string;
    endSub?: string;
  } = {}) => {
    const tVal = next.title ?? titleDraft;
    const sVal = next.subtitle ?? subtitleDraft;
    const aVal = next.author ?? authorDraft;
    const dVal = next.dividerTitle ?? dividerTitleDraft;
    const etVal = next.endTitle ?? endTitleDraft;
    const esVal = next.endSub ?? endSubDraft;
    return activeTarget.kind === 'title_page'
      ? layout.include_title_page &&
          !currentAssetId &&
          (differs(tVal, volumeSettings.title) ||
            differs(sVal, volumeSettings.subtitle) ||
            differs(aVal, volumeSettings.author_line))
      : activeTarget.kind === 'divider_page'
        ? differs(dVal, initialDivider)
        : Boolean(layout.include_end_page) &&
          !currentAssetId &&
          (differs(etVal, layout.end_page_title) ||
            differs(esVal, layout.end_page_subtitle));
  };
  const dirty = computeDirty();
  useReportDirty(dirty, onDirtyChange);

  const defaultEndTitle = t('pageDesign.endTitleDefault', {
    name: volumeSettings.subtitle?.trim() || volumeSettings.title,
  });
  const defaultEndSub = volumeSettings.subtitle?.trim() ? volumeSettings.title : '';

  const submit = () =>
    void onSaveText({
      title: titleDraft,
      subtitle: subtitleDraft,
      author: authorDraft,
      dividerTitle: dividerTitleDraft,
      endTitle: endTitleDraft,
      endSub: endSubDraft,
    });

  if (activeTarget.kind === 'title_page') {
    return (
      <div className={panelStyles.textSection}>
        <div className={styles.blockCardHeader}>
          <h3 className={styles.optSectionTitle}>{t('pageDesign.titleHeading')}</h3>
          <QSwitch
            label={t('pageDesign.includeTitle')}
            title={t('pageDesign.includeTitleTip')}
            checked={layout.include_title_page}
            testId="page-design-toggle-title"
            onChange={onToggleTitle}
          />
        </div>
        {layout.include_title_page && !currentAssetId && (
          <form
            className={panelStyles.textFields}
            onSubmit={(e) => {
              e.preventDefault();
              submit();
            }}
          >
            <QInput
              label={t('pageDesign.bookTitle')}
              title={t('pageDesign.bookTitleTip')}
              value={titleDraft}
              testId="page-design-title-input"
              onChange={(next) => {
                setTitleDraft(next);
                onDirtyChange(computeDirty({ title: next }));
              }}
            />
            <div className={styles.formGrid}>
              <QInput
                label={t('pageDesign.subtitle')}
                title={t('pageDesign.subtitleTip')}
                value={subtitleDraft}
                placeholder={t('pageDesign.subtitlePlaceholder')}
                testId="page-design-subtitle-input"
                onChange={(next) => {
                  setSubtitleDraft(next);
                  onDirtyChange(computeDirty({ subtitle: next }));
                }}
              />
              <QInput
                label={t('pageDesign.authorLine')}
                title={t('pageDesign.authorLineTip')}
                value={authorDraft}
                placeholder={t('pageDesign.authorPlaceholder')}
                testId="page-design-author-input"
                onChange={(next) => {
                  setAuthorDraft(next);
                  onDirtyChange(computeDirty({ author: next }));
                }}
              />
            </div>
            <div>
              <QButton
                type="submit"
                variant={dirty ? 'primary' : 'secondary'}
                size="xs"
                disabled={!dirty}
                testId="page-design-save-text"
              >
                {t('pageDesign.applyText')}
              </QButton>
            </div>
          </form>
        )}
      </div>
    );
  }

  if (activeTarget.kind === 'divider_page') {
    return (
      <div className={panelStyles.textSection}>
        <div className={styles.blockCardHeader}>
          <h3 className={styles.optSectionTitle}>{t('pageDesign.dividerHeading')}</h3>
          <QBadge tone="neutral">
            <BookOpen size={11} aria-hidden="true" /> {t('pageDesign.dividerRecto')}
          </QBadge>
        </div>
        <form
          className={`${styles.ribbonRow} ${panelStyles.dividerRenameRow}`}
          onSubmit={(e) => {
            e.preventDefault();
            submit();
          }}
        >
          <div className={panelStyles.dividerRenameInput}>
            <QInput
              label={t('pageDesign.dividerTitle')}
              title={t('pageDesign.dividerTitleTip')}
              value={dividerTitleDraft}
              testId="page-design-divider-title-input"
              onChange={(next) => {
                setDividerTitleDraft(next);
                onDirtyChange(computeDirty({ dividerTitle: next }));
              }}
            />
          </div>
          <QButton
            type="submit"
            variant={dirty ? 'primary' : 'secondary'}
            size="sm"
            disabled={!dirty}
            testId="page-design-save-text"
          >
            {t('pageDesign.rename')}
          </QButton>
        </form>
      </div>
    );
  }

  return (
    <div className={panelStyles.textSection}>
      <div className={styles.blockCardHeader}>
        <h3 className={styles.optSectionTitle}>{t('pageDesign.endHeading')}</h3>
        <QSwitch
          label={t('pageDesign.includeEnd')}
          title={t('pageDesign.includeEndTip')}
          checked={Boolean(layout.include_end_page)}
          testId="page-design-toggle-end"
          onChange={onToggleEnd}
        />
      </div>
      {layout.include_end_page && !currentAssetId && (
        <form
          className={panelStyles.textFields}
          onSubmit={(e) => {
            e.preventDefault();
            submit();
          }}
        >
          <QInput
            label={t('pageDesign.endTitle')}
            title={t('pageDesign.endTitleTip')}
            value={endTitleDraft}
            placeholder={defaultEndTitle}
            testId="page-design-end-title-input"
            onChange={(next) => {
              setEndTitleDraft(next);
              onDirtyChange(computeDirty({ endTitle: next }));
            }}
          />
          <QInput
            label={t('pageDesign.endSubtitle')}
            title={t('pageDesign.endSubtitleTip')}
            value={endSubDraft}
            placeholder={defaultEndSub || t('pageDesign.endSubtitlePlaceholder')}
            testId="page-design-end-subtitle-input"
            onChange={(next) => {
              setEndSubDraft(next);
              onDirtyChange(computeDirty({ endSub: next }));
            }}
          />
          <div>
            <QButton
              type="submit"
              variant={dirty ? 'primary' : 'secondary'}
              size="xs"
              disabled={!dirty}
              testId="page-design-save-text"
            >
              {t('pageDesign.applyText')}
            </QButton>
          </div>
        </form>
      )}
    </div>
  );
}

export function PageDesignDialog() {
  const { t } = useI18n();
  const {
    structure,
    volumeSettings,
    images,
    localAssets,
    pageDesignTarget,
    setPageDesignTarget,
    updateTypography,
    updateNode,
    registerCraftAsset,
    refreshAssets,
    pushToast,
  } = useStudio();

  const fileInputRef = useRef<HTMLInputElement | null>(null);
  const framingControllerRef = useRef<FramingController | null>(null);
  const [thumbRev, setThumbRev] = useState(0);
  const [uploading, setUploading] = useState(false);
  const [textDirty, setTextDirty, isTextDirty] = useDirtyState();
  const dirtyGuard = useDirtyGuard(textDirty, undefined, isTextDirty);

  const containers = useMemo(
    () => (structure ? collectContainerNodes(structure.tree) : []),
    [structure],
  );
  const layout = volumeSettings?.layout;
  const open = pageDesignTarget !== null;

  useEffect(() => {
    if (open && !localAssets) {
      void refreshAssets();
    }
  }, [open, localAssets, refreshAssets]);

  const activeTarget: PageDesignTarget = pageDesignTarget ?? { kind: 'title_page' };

  if (!volumeSettings || !layout) return null;

  const slotKey =
    activeTarget.kind === 'title_page'
      ? 'title'
      : activeTarget.kind === 'end_page'
        ? 'end'
        : `div:${activeTarget.nodeId}`;

  const slotOptions = [
    { value: 'title', label: t('pageDesign.slotTitle') },
    ...containers.map((c) => ({
      value: `div:${c.id}`,
      label: t('pageDesign.slotDivider', { title: c.title }),
    })),
    { value: 'end', label: t('pageDesign.slotEnd') },
  ];

  const returnToBookOptions = activeTarget.returnToBookOptions;
  const handleSlotChange = (val: string) => {
    framingControllerRef.current?.flush();
    if (val === 'title') {
      setPageDesignTarget({ kind: 'title_page', returnToBookOptions });
    } else if (val === 'end') {
      setPageDesignTarget({ kind: 'end_page', returnToBookOptions });
    } else if (val.startsWith('div:')) {
      const nid = Number(val.slice(4));
      const found = containers.find((c) => c.id === nid);
      if (found) {
        setPageDesignTarget({
          kind: 'divider_page',
          nodeId: found.id,
          title: found.title,
          returnToBookOptions,
        });
      }
    }
  };

  const currentAssetId: string | null =
    activeTarget.kind === 'title_page'
      ? (layout.title_page_asset ?? null)
      : activeTarget.kind === 'end_page'
        ? (layout.end_page_asset ?? null)
        : (layout.divider_page_assets?.[String(activeTarget.nodeId)] ?? null);

  const currentFraming = framingForTarget(layout, activeTarget);

  const currentArtworkDiagnostic =
    (currentAssetId &&
      (volumeSettings.artwork_diagnostics ?? []).find(
        (d) =>
          d.asset_id === currentAssetId &&
          d.role === activeTarget.kind &&
          (activeTarget.kind !== 'divider_page' || d.node_id === activeTarget.nodeId),
      )) ||
    null;

  const bookImageIdSet = new Set(images.map((img) => img.asset_id));
  const savedPages = (localAssets?.pages ?? []).filter((id) => !bookImageIdSet.has(id));
  const listed = new Set([...bookImageIdSet, ...savedPages]);
  const savedChoices =
    currentAssetId && !listed.has(currentAssetId) ? [...savedPages, currentAssetId] : savedPages;
  const formatBookImageLabel = (img: (typeof images)[number]) => {
    const name = shortAssetName(img.asset_id);
    const cap = (img.caption_override ?? img.source_caption ?? '').trim();
    if (!cap) return name;
    const snippet = cap.length > 40 ? `${cap.slice(0, 39).trimEnd()}…` : cap;
    return `${name} · ${snippet}`;
  };
  const artworkOptions = [
    ...images.map((img) => ({
      value: img.asset_id,
      label: formatBookImageLabel(img),
      group: t('pageDesign.bookImages'),
    })),
    ...savedChoices.map((id) => ({ value: id, label: id, group: t('pageDesign.savedArtwork') })),
  ];

  const assignArtwork = async (
    assetId: string | null,
    options?: { forceResetFraming?: boolean },
  ) => {
    const forceResetFraming = options?.forceResetFraming ?? false;
    if (assetId !== null && assetId === currentAssetId && !forceResetFraming) {
      return;
    }
    framingControllerRef.current?.cancel();
    const resetFraming = assetId !== null && (forceResetFraming || assetId !== currentAssetId);
    if (activeTarget.kind === 'title_page') {
      await updateTypography({
        include_title_page: true,
        title_page_asset: assetId,
        ...(resetFraming ? { title_page_framing: { ...DEFAULT_PAGE_FRAMING } } : {}),
      });
    } else if (activeTarget.kind === 'end_page') {
      await updateTypography({
        include_end_page: true,
        end_page_asset: assetId,
        ...(resetFraming ? { end_page_framing: { ...DEFAULT_PAGE_FRAMING } } : {}),
      });
    } else {
      const nodeKey = String(activeTarget.nodeId);
      await updateTypography({
        divider_page_assets: { [nodeKey]: assetId },
        ...(resetFraming ? { divider_page_framings: { [nodeKey]: { ...DEFAULT_PAGE_FRAMING } } } : {}),
      });
    }
  };

  const handleUploadArtwork = async (file: File) => {
    const stem = file.name
      .replace(/\.[^.]+$/, '')
      .replace(/[^a-zA-Z0-9_-]/g, '-')
      .replace(/^-+/, '')
      .slice(0, 64);
    const prefix =
      activeTarget.kind === 'title_page'
        ? 'title'
        : activeTarget.kind === 'end_page'
          ? 'end'
          : `divider-${activeTarget.nodeId}`;
    const assetId = stem ? `page-${stem}` : `page-${prefix}`;
    setUploading(true);
    try {
      await registerCraftAsset('pages', assetId, file, true);
      setThumbRev((n) => n + 1);
      await assignArtwork(assetId, { forceResetFraming: true });
    } finally {
      setUploading(false);
    }
  };

  const handleSaveText = async (drafts: {
    title: string;
    subtitle: string;
    author: string;
    dividerTitle: string;
    endTitle: string;
    endSub: string;
  }) => {
    if (activeTarget.kind === 'title_page') {
      if (!drafts.title.trim()) {
        pushToast('warn', t('pageDesign.titleEmpty'));
        return;
      }
      await updateTypography({
        title: drafts.title.trim(),
        subtitle: drafts.subtitle.trim() || null,
        author_line: drafts.author.trim() || null,
      });
      pushToast('ok', t('pageDesign.titleUpdated'));
    } else if (activeTarget.kind === 'divider_page') {
      const next = drafts.dividerTitle.trim();
      if (!next) {
        pushToast('warn', t('pageDesign.dividerEmpty'));
        return;
      }
      await updateNode(activeTarget.nodeId, next);
      setPageDesignTarget({
        kind: 'divider_page',
        nodeId: activeTarget.nodeId,
        title: next,
        returnToBookOptions,
      });
    } else {
      await updateTypography({
        include_end_page: true,
        end_page_title: drafts.endTitle.trim() || null,
        end_page_subtitle: drafts.endSub.trim() || null,
      });
      pushToast('ok', t('pageDesign.endUpdated'));
    }
  };

  const trimWidth = layout.trim_width_mm.toFixed(0);
  const trimHeight = layout.trim_height_mm.toFixed(0);
  const formKey = `${open ? 'open' : 'closed'}:${slotKey}:${volumeSettings.volume_id}:${volumeSettings.title}:${volumeSettings.subtitle ?? ''}:${volumeSettings.author_line ?? ''}:${layout.end_page_title ?? ''}:${layout.end_page_subtitle ?? ''}`;
  const artworkKey = `${open ? 'open' : 'closed'}:${slotKey}:${currentAssetId ?? ''}`;

  return (
    <QDialog
      open={open}
      onOpenChange={(next) => {
        if (!next) {
          framingControllerRef.current?.flush();
          setPageDesignTarget(null);
        }
      }}
      title={t('pageDesign.dialogTitle')}
      description={t('pageDesign.dialogDescription')}
      size="md"
      testId="page-design-dialog"
      dirtyGuard={dirtyGuard}
      footer={({ requestClose }) => (
        <div className={styles.dialogFooterSpread}>
          <span className={styles.optHint}>
            {t('pageDesign.trimSize', { width: trimWidth, height: trimHeight })}
          </span>
          <QButton variant="secondary" size="sm" onClick={requestClose}>
            {t('common.close')}
          </QButton>
        </div>
      )}
    >
      {({ requestGuard }) => (
        <div className={panelStyles.dialogStack}>
          <QSelect<string>
            label={t('pageDesign.slotLabel')}
            title={t('pageDesign.slotTip')}
            value={slotKey}
            testId="page-design-slot-select"
            options={slotOptions}
            onChange={(val) => {
              if (val === slotKey) return;
              requestGuard(() => handleSlotChange(val));
            }}
          />

          <QSeparator />

          <PageDesignTextForm
            key={formKey}
            activeTarget={activeTarget}
            volumeSettings={volumeSettings}
            layout={layout}
            containers={containers}
            currentAssetId={currentAssetId}
            onSaveText={handleSaveText}
            onToggleTitle={(include_title_page) =>
              requestGuard(() => void updateTypography({ include_title_page }))
            }
            onToggleEnd={(include_end_page) =>
              requestGuard(() => void updateTypography({ include_end_page }))
            }
            onDirtyChange={setTextDirty}
          />

          <QSeparator />

          <div className={panelStyles.artworkSection}>
            <div className={styles.blockCardHeader}>
              <h3 className={styles.optSectionTitle}>
                <ImageIcon size={14} aria-hidden="true" />
                {t('pageDesign.artworkHeading')}
              </h3>
              <input
                ref={fileInputRef}
                type="file"
                accept="image/png,image/jpeg,image/webp,image/svg+xml,.png,.jpg,.jpeg,.webp,.svg"
                style={{ display: 'none' }}
                data-testid="page-design-file-input"
                onChange={(e) => {
                  const f = e.target.files?.[0];
                  if (f) void handleUploadArtwork(f);
                  e.currentTarget.value = '';
                }}
              />
              <div className={styles.ribbonRow}>
                <QButton
                  variant="secondary"
                  size="xs"
                  icon={<Upload size={12} />}
                  busy={uploading}
                  title={t('pageDesign.importArtworkTip')}
                  testId="page-design-upload-artwork"
                  onClick={() => requestGuard(() => fileInputRef.current?.click())}
                >
                  {t('pageDesign.importArtwork')}
                </QButton>
                {currentAssetId && (
                  <QButton
                    variant="ghost"
                    size="xs"
                    icon={<Trash2 size={12} />}
                    title={t('pageDesign.useTypographyTip')}
                    testId="page-design-clear-artwork"
                    onClick={() => requestGuard(() => void assignArtwork(null))}
                  >
                    {t('pageDesign.useTypography')}
                  </QButton>
                )}
              </div>
            </div>

            {artworkOptions.length > 0 && (
              <QSelect<string>
                label={t('pageDesign.assignedArtwork')}
                title={t('pageDesign.assignedArtworkTip')}
                value={currentAssetId ?? '__none__'}
                testId="page-design-artwork-select"
                options={[
                  { value: '__none__', label: t('pageDesign.noArtwork') },
                  ...artworkOptions,
                ]}
                onChange={(val) => {
                  const next = val === '__none__' ? null : val;
                  if (next === currentAssetId) return;
                  requestGuard(() => void assignArtwork(next));
                }}
              />
            )}

            {currentAssetId ? (
              <PageArtworkEditor
                key={artworkKey}
                activeTarget={activeTarget}
                assetId={currentAssetId}
                layout={layout}
                rev={thumbRev}
                diagnostic={currentArtworkDiagnostic}
                framing={currentFraming}
                updateTypography={updateTypography}
                controllerRef={framingControllerRef}
              />
            ) : (
              <span className={styles.optHint}>
                {t('pageDesign.artworkHint', { width: trimWidth, height: trimHeight })}
              </span>
            )}
          </div>
        </div>
      )}
    </QDialog>
  );
}
