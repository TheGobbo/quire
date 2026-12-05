import { useCallback, useEffect, useRef, useState } from 'react';
import type {
  ImageAlignment,
  ImageDiagnostic,
  ImageRotation,
  ImageSpecPatch,
  PageArtworkFit,
} from '@/client/types';
import { fitScale, useElementSize, useFitZoom } from '@/features/canvas/canvasHooks';
import { useAssetObjectUrl } from '@/features/useAssetObjectUrl';
import { useDirtyGuard, useDirtyState, useReportDirty } from '@/features/useDirtyGuard';
import { useI18n } from '@/i18n';
import { useStudioShallow } from '@/state/studioStore';
import { QButton, QDialog, usePreviewLinks } from '@/ui';
import {
  computeImagePreviewFrame,
  imagePreviewLayout,
  imageTonePreview,
  imageVisualWidthPercent,
  mockPageSizePx,
  previewCaptionStyle,
  rectoMarginRectPx,
  trimSizePt,
} from './artworkFraming';
import {
  ImageControlsForm,
  type ImageSliderPatch,
  type ImageSpecValues,
} from './ImageControlsForm';
import { ImageFilmstrip } from './ImageFilmstrip';
import {
  IMAGE_PREVIEW_LINKS,
  ImageInspectLightbox,
  ImagePreviewStage,
} from './ImagePreviewStage';
import styles from './ImagesDialog.module.css';
import { imageWarningHint } from './inspectorWarnings';

// mirrors crates/quire-core/src/model/layout.rs (ImageSpec::default)
export const IMAGE_RESET_DEFAULTS = {
  placement: 'inline',
  grayscale: false,
  contrast: 1.0,
  brightness: 0.0,
  width_percent: 85,
  cap_to_natural_size: true,
  rotation: 'deg0',
  alignment: 'center',
  plate_fit: 'margins',
  zoom: 1.0,
  offset_x: 0.0,
  offset_y: 0.0,
  caption_override: null,
} satisfies ImageSpecPatch;

/** Stage padding around the mock page; the bottom clears the zoom pill. */
const IMAGE_STAGE_PAD = { top: 16, inline: 16, bottom: 52 };

const NO_SLIDER_DRAFTS: ImageSliderPatch = {};

function ImageInspectorPane({
  item,
  onDirtyChange,
  requestCloseAnd,
  requestGuard,
}: {
  item: ImageDiagnostic;
  onDirtyChange: (dirty: boolean) => void;
  requestCloseAnd: (afterClose: () => void) => void;
  requestGuard: (action: () => void) => void;
}) {
  const { t } = useI18n();
  const { configureImage, volumeSettings } = useStudioShallow((s) => ({
    configureImage: s.configureImage,
    volumeSettings: s.volumeSettings,
  }));
  const previewUrl = useAssetObjectUrl(item.asset_id);

  // Instant local drafts keep sliders buttery 60fps; commits coalesce onto the engine.
  const [sliderDrafts, setSliderDrafts] = useState<ImageSliderPatch>(NO_SLIDER_DRAFTS);
  const [captionDraft, setCaptionDraft] = useState<string | null>(null);
  const [showOriginal, setShowOriginal] = useState(false);
  const [inspectOpen, setInspectOpen] = useState(false);
  const [controlsEl, setControlsEl] = useState<HTMLDivElement | null>(null);
  const {
    linked,
    linkAttrs,
    controlsHandlers,
    stageHandlers,
  } = usePreviewLinks(IMAGE_PREVIEW_LINKS, controlsEl);
  const [loadedSize, setLoadedSize] = useState<{ url: string; w: number; h: number } | null>(null);
  const zoomState = useFitZoom();
  const [stageRef, stageSize] = useElementSize();

  const commitTimerRef = useRef<number | null>(null);
  const pendingPatchRef = useRef<ImageSpecPatch>({});
  // Bumped on every slider move and on reset: a commit that resolves after newer input must not
  // clear the drafts, or the thumb would jump back to the older engine value mid-drag.
  const editSeqRef = useRef(0);
  const assetIdRef = useRef(item.asset_id);
  const configureImageRef = useRef(configureImage);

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

  const clearSliderDrafts = () => setSliderDrafts(NO_SLIDER_DRAFTS);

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

  const slide = (patch: ImageSliderPatch) => {
    setSliderDrafts((drafts) => ({ ...drafts, ...patch }));
    schedulePatch(patch);
  };

  // A pan drag drafts the offsets without scheduling: only its release commits them.
  const draftPan = (offsetX: number, offsetY: number) =>
    setSliderDrafts((drafts) => ({ ...drafts, offset_x: offsetX, offset_y: offsetY }));
  const cancelPan = useCallback(() => {
    setSliderDrafts((drafts) => {
      if (drafts.offset_x === undefined && drafts.offset_y === undefined) return drafts;
      const rest = { ...drafts };
      delete rest.offset_x;
      delete rest.offset_y;
      return rest;
    });
  }, []);

  const rotation: ImageRotation = item.rotation ?? 'deg0';
  const alignment: ImageAlignment = item.alignment ?? 'center';
  const plateFit: PageArtworkFit = item.plate_fit ?? 'margins';
  const values: ImageSpecValues = {
    widthPercent: sliderDrafts.width_percent ?? item.width_percent,
    contrast: sliderDrafts.contrast ?? item.contrast,
    brightness: sliderDrafts.brightness ?? item.brightness,
    rotation,
    alignment,
    plateFit,
    zoom: sliderDrafts.zoom ?? item.zoom ?? 1,
    offsetX: sliderDrafts.offset_x ?? item.offset_x ?? 0,
    offsetY: sliderDrafts.offset_y ?? item.offset_y ?? 0,
  };
  const { widthPercent, contrast, brightness, zoom, offsetX, offsetY } = values;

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
    const ok = await configureImage(item.asset_id, {
      caption_override: next === sourceCaption.trim() ? null : next,
    });
    if (!ok) return;
    setCaptionDraft(null);
    onDirtyChange(false);
  };

  const restoreSourceCaption = async () => {
    const ok = await configureImage(item.asset_id, { caption_override: null });
    if (!ok) return;
    setCaptionDraft(null);
    onDirtyChange(false);
  };

  // Reset and Replace overwrite the caption, so an unsaved draft asks before either runs.
  const guardCaptionDraft = (action: () => void) =>
    requestGuard(() => {
      setCaptionDraft(null);
      onDirtyChange(false);
      action();
    });

  const layout = imagePreviewLayout(volumeSettings?.layout);
  const pagePt = trimSizePt(layout);
  const scale = fitScale(stageSize, pagePt, IMAGE_STAGE_PAD, zoomState.zoom, zoomState.mode);
  const baseScale = fitScale(stageSize, pagePt, IMAGE_STAGE_PAD, 1, 'spread');
  const relativeZoom = baseScale > 0 ? scale / baseScale : 1;
  const { mockW, mockH } = mockPageSizePx(scale, layout);
  const marginRect = rectoMarginRectPx(mockW, mockH, layout);

  const { capBinds, visualWidthPct } = imageVisualWidthPercent({
    placement: item.placement,
    widthPercent,
    draftWidth: sliderDrafts.width_percent ?? null,
    effectivePct: item.effective_width_percent ?? null,
    capToNaturalSize: item.cap_to_natural_size,
  });

  const naturalSize = loadedSize && loadedSize.url === previewUrl ? loadedSize : null;
  const frameFor = (
    rot: ImageRotation,
    fit: PageArtworkFit,
    z: number,
    ox: number,
    oy: number,
  ) =>
    computeImagePreviewFrame({
      placement: item.placement,
      layout,
      mockW,
      mockH,
      marginRect,
      srcW: naturalSize?.w ?? item.width_px ?? 4,
      srcH: naturalSize?.h ?? item.height_px ?? 3,
      visualWidthPct,
      caption: hasCaption ? caption : null,
      rotation: rot,
      plateFit: fit,
      zoom: z,
      offsetX: ox,
      offsetY: oy,
    });
  const controlsFrame = frameFor(rotation, plateFit, zoom, offsetX, offsetY);
  const previewFrame = showOriginal ? frameFor('deg0', 'margins', 1, 0, 0) : controlsFrame;

  const tone = imageTonePreview({ mime: item.mime, grayscale: item.grayscale, contrast, brightness });

  const isModified =
    item.placement !== 'inline' ||
    item.grayscale ||
    Math.abs(contrast - 1) > 0.01 ||
    Math.abs(brightness) > 0.01 ||
    widthPercent !== IMAGE_RESET_DEFAULTS.width_percent ||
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
    const ok = await configureImage(item.asset_id, { ...IMAGE_RESET_DEFAULTS });
    if (!ok) return;
    clearSliderDrafts();
    setCaptionDraft(null);
  };

  return (
    <div className={styles.imageWorkspace} data-testid="image-preview-workspace">
      <ImagePreviewStage
        item={item}
        previewUrl={previewUrl}
        values={values}
        caption={caption}
        hasCaption={hasCaption}
        filterCss={showOriginal ? 'none' : tone.filter}
        toneApproximate={!showOriginal && tone.approximate}
        dpiHint={imageWarningHint(item, t, { widthPercent })}
        geometry={{
          mockW,
          mockH,
          marginRect,
          frame: previewFrame,
          captionGap: Math.max(1, 2.5 * (mockH / Math.max(1, layout.trim_height_mm))),
          captionStyle: previewCaptionStyle(scale, layout),
        }}
        showOriginal={showOriginal}
        isModified={isModified}
        stageRef={stageRef}
        zoomState={zoomState}
        scale={scale}
        relativeZoom={relativeZoom}
        onToggleOriginal={() => setShowOriginal((v) => !v)}
        onReset={() => guardCaptionDraft(() => void resetDefaults())}
        onInspect={() => setInspectOpen(true)}
        onNaturalSize={(url, w, h) => setLoadedSize({ url, w, h })}
        onPanDraft={draftPan}
        onPanCommit={(x, y) => void commitImmediatePatch({ offset_x: x, offset_y: y })}
        onPanCancel={cancelPan}
        linked={linked}
        stageHandlers={stageHandlers}
      />

      <ImageControlsForm
        item={item}
        values={values}
        capBinds={capBinds}
        pan={controlsFrame.placement}
        caption={caption}
        isCaptionDirty={isCaptionDirty}
        onCommit={(patch) => void commitImmediatePatch(patch)}
        onSlide={slide}
        onCaptionChange={(next) => {
          setCaptionDraft(next);
          onDirtyChange(next.trim() !== savedCaption.trim());
        }}
        onCaptionSave={() => void saveCaption()}
        onCaptionReset={() => void restoreSourceCaption()}
        guardCaptionDraft={guardCaptionDraft}
        requestCloseAnd={requestCloseAnd}
        controlsEl={controlsEl}
        onControlsEl={setControlsEl}
        linkAttrs={linkAttrs}
        controlsHandlers={controlsHandlers}
      />

      <ImageInspectLightbox
        item={item}
        previewUrl={previewUrl}
        open={inspectOpen}
        onOpenChange={setInspectOpen}
      />
    </div>
  );
}

export function ImagesDialog() {
  const { t, tp } = useI18n();
  const { imagesModalOpen, setImagesModalOpen, images, selectedImageAssetId, setSelectedImageAssetId } =
    useStudioShallow((s) => ({
      imagesModalOpen: s.imagesModalOpen,
      setImagesModalOpen: s.setImagesModalOpen,
      images: s.images,
      selectedImageAssetId: s.selectedImageAssetId,
      setSelectedImageAssetId: s.setSelectedImageAssetId,
    }));

  const activeItem =
    images.find((i) => i.asset_id === selectedImageAssetId) ?? images[0] ?? null;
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
          variant="secondary"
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
            <ImageFilmstrip
              images={images}
              activeAssetId={activeItem?.asset_id ?? null}
              onSelect={(assetId) => {
                if (activeItem?.asset_id === assetId) return;
                requestGuard(() => setSelectedImageAssetId(assetId));
              }}
            />
            {activeItem && (
              <ImageInspectorPane
                key={activeItem.asset_id}
                item={activeItem}
                onDirtyChange={setCaptionDirty}
                requestCloseAnd={requestCloseAnd}
                requestGuard={requestGuard}
              />
            )}
          </div>
        )
      }
    </QDialog>
  );
}
