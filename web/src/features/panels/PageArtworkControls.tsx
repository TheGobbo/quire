import { Image as ImageIcon, RotateCcw, RotateCw, Trash2, Upload } from '@/ui/icons';
import React, { useCallback, useEffect, useImperativeHandle, useRef, useState } from 'react';
import type {
  ImageDiagnostic,
  LayoutSpec,
  PageArtworkFit,
  PageArtworkFraming,
  PageArtworkFramingPatch,
  TypographyPatch,
} from '@/client/types';
import styles from '@/components/studio.module.css';
import { useI18n } from '@/i18n';
import type { PageDesignTarget } from '@/state/studioStore';
import { QButton, QSegmentedControl, QSelect, QSlider, useMediaQuery } from '@/ui';
import {
  computePreviewPlacement,
  DEFAULT_PAGE_FRAMING,
  formatSignedPercent,
  isDefaultPageFraming,
  rectoMarginRectPx,
  rotationDegrees,
  stepRotation,
} from './artworkFraming';
import { PageArtworkPreview } from './PageArtworkPreview';
import panelStyles from './PageDesignDialog.module.css';
import {
  bookImageLabel,
  framingTypographyPatch,
  previewPageSize,
  savedArtworkChoices,
} from './pageDesignHelpers';

/** Lets the dialog settle the framing editor's debounced commit before it changes what is shown. */
export interface FramingController {
  /** Drops the pending commit and the slider drafts. */
  cancel: () => void;
  /** Sends the pending commit now. */
  flush: () => void;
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
  updateTypography: (patch: TypographyPatch, autoPreview?: boolean) => Promise<boolean>;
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

  const compact = useMediaQuery('(max-height: 740px)');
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

/**
 * The artwork half of Page Design: import or clear, the assigned-artwork picker, and for assigned
 * artwork the live preview with its framing controls.
 */
export function PageArtworkControls({
  activeTarget,
  layout,
  assetId,
  rev,
  editorKey,
  diagnostic,
  framing,
  images,
  savedPageAssets,
  uploading,
  canUploadArtwork = true,
  updateTypography,
  controllerRef,
  requestGuard,
  onAssign,
  onUpload,
}: {
  activeTarget: PageDesignTarget;
  layout: LayoutSpec;
  assetId: string | null;
  rev: number;
  /** Remounts the framing editor, dropping its drafts, when the dialog, slot, or artwork changes. */
  editorKey: string;
  diagnostic: ImageDiagnostic | null;
  framing: PageArtworkFraming;
  images: ImageDiagnostic[];
  savedPageAssets: string[];
  uploading: boolean;
  canUploadArtwork?: boolean;
  updateTypography: (patch: TypographyPatch, autoPreview?: boolean) => Promise<boolean>;
  controllerRef: React.Ref<FramingController>;
  requestGuard: (action: () => void) => void;
  onAssign: (assetId: string | null) => Promise<boolean>;
  onUpload: (file: File) => Promise<void>;
}) {
  const { t } = useI18n();
  const fileInputRef = useRef<HTMLInputElement | null>(null);

  const artworkOptions = [
    ...images.map((img) => ({
      value: img.asset_id,
      label: bookImageLabel(img),
      group: t('pageDesign.bookImages'),
    })),
    ...savedArtworkChoices(images, savedPageAssets, assetId).map((id) => ({
      value: id,
      label: id,
      group: t('pageDesign.savedArtwork'),
    })),
  ];

  return (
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
          disabled={!canUploadArtwork}
          style={{ display: 'none' }}
          data-testid="page-design-file-input"
          onChange={(e) => {
            if (!canUploadArtwork) return;
            const f = e.target.files?.[0];
            if (f) void onUpload(f);
            e.currentTarget.value = '';
          }}
        />
        <div className={styles.ribbonRow}>
          <QButton
            variant="secondary"
            size="xs"
            icon={<Upload size={12} />}
            busy={uploading}
            disabled={!canUploadArtwork}
            title={
              canUploadArtwork ? t('pageDesign.importArtworkTip') : t('pageDesign.lanReadOnlyHint')
            }
            testId="page-design-upload-artwork"
            onClick={() => requestGuard(() => fileInputRef.current?.click())}
          >
            {t('pageDesign.importArtwork')}
          </QButton>
          {assetId && (
            <QButton
              variant="ghost"
              size="xs"
              icon={<Trash2 size={12} />}
              title={t('pageDesign.useTypographyTip')}
              testId="page-design-clear-artwork"
              onClick={() => requestGuard(() => void onAssign(null))}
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
          value={assetId ?? '__none__'}
          testId="page-design-artwork-select"
          options={[{ value: '__none__', label: t('pageDesign.noArtwork') }, ...artworkOptions]}
          onChange={(val) => {
            const next = val === '__none__' ? null : val;
            if (next === assetId) return;
            requestGuard(() => void onAssign(next));
          }}
        />
      )}

      {assetId ? (
        <PageArtworkEditor
          key={editorKey}
          activeTarget={activeTarget}
          assetId={assetId}
          layout={layout}
          rev={rev}
          diagnostic={diagnostic}
          framing={framing}
          updateTypography={updateTypography}
          controllerRef={controllerRef}
        />
      ) : (
        <span className={styles.optHint}>
          {t('pageDesign.artworkHint', {
            width: layout.trim_width_mm.toFixed(0),
            height: layout.trim_height_mm.toFixed(0),
          })}
        </span>
      )}
    </div>
  );
}
