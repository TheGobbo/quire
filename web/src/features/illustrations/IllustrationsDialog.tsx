import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { formatByteLimit } from '@/client/humanizeError';
import type { ImageSpecPatch } from '@/client/types';
import { imagePreviewLayout, imageTonePreview } from '@/features/panels/artworkFraming';
import { pickIllustrationTargetNodeId, shortAssetName } from '@/features/panels/assetNames';
import { filterImagesForVolume } from '@/features/panels/inspectorWarnings';
import { useAssetObjectUrl } from '@/features/useAssetObjectUrl';
import { useI18n } from '@/i18n';
import { useStudioShallow, useStudioStoreApi } from '@/state/studioStore';
import {
  QBadge,
  QButton,
  QDialog,
  previewLinkAttrs,
  QOptionsDialog,
  type QOptionsDialogProps,
  usePhoneLayout,
  usePreviewLinks,
} from '@/ui';
import { Download, Image as ImageIcon, PageFrame, Upload } from '@/ui/icons';
import {
  buildIllustrationsSections,
  type IllustrationsOptionsContext,
} from './illustrations.options';
import { IllustrationsFooterEnd, IllustrationsFooterStart } from './IllustrationsFooter';
import {
  computeLiveImageMetrics,
  focusedFigure,
  IMAGE_PREVIEW_LINKS,
  type ImageDrafts,
  type ImagePreviewLink,
  imageReadoutFlags,
  imageResetDefaults,
  type ImageSpecValues,
  type ImageStageView,
  isImageModified,
  sectionForImageLink,
} from './illustrationsModel';
import {
  IllustrationsPhoneRail,
  IllustrationsRailActions,
  illustrationsRailItems,
} from './IllustrationsRail';
import {
  imageDpiBadge,
  imageDpiHint,
  PhoneReadoutStrip,
  ResolutionBlock,
  StageDpiNotice,
} from './IllustrationsResolution';
import { IllustrationsStage, IllustrationsStageTools } from './IllustrationsStage';
import { ReplaceAllDialog } from './ReplaceAllDialog';
import { useIllustrationCaptions } from './useIllustrationCaptions';
import { useReplaceAllBatch } from './useReplaceAllBatch';
import { WidthTrackControl } from './WidthTrackControl';
import styles from './Illustrations.module.css';

const KEY_DEBOUNCE_MS = 250;
const ACCEPTED_IMAGE_TYPES =
  'image/png,image/jpeg,image/webp,image/gif,image/svg+xml,.png,.jpg,.jpeg,.webp,.gif,.svg';
const ACCEPTED_REPLACE_ALL_TYPES = `.zip,application/zip,${ACCEPTED_IMAGE_TYPES}`;
const PREVIEW_LINK_KEYS = Object.keys(IMAGE_PREVIEW_LINKS) as ImagePreviewLink[];

/**
 * Illustrations dialog on the shared `QOptionsDialog` shell: the images are the subjects rail,
 * the direct-manipulation stage is the preview figure, and the two sections are named after its
 * views: Page (placement, width, resolution, caption) and Image (crop and tone). Choosing a
 * section shows its view. Every control applies live; captions commit on blur, Enter, selection
 * change, and close (no dirty guard, Decision 5).
 */
export function IllustrationsDialog() {
  const { t, tp, formatNumber } = useI18n();
  const storeApi = useStudioStoreApi();
  const isPhone = usePhoneLayout();
  const {
    open,
    structure,
    projectGen,
    activeVolumeId,
    images,
    selectedImageAssetId,
    volumeSettings,
    structuralBusy,
    busyLabel,
    setImagesModalOpen,
    setSelectedImageAssetId,
    configureImage,
    replaceBookAsset,
    downloadBookAsset,
    downloadAllBookAssetsZip,
    showImageInView,
    pushToast,
  } = useStudioShallow((s) => ({
    open: s.activeModal?.kind === 'images',
    structure: s.structure,
    projectGen: s.projectGen,
    activeVolumeId: s.activeVolumeId,
    images: s.images,
    selectedImageAssetId: s.selectedImageAssetId,
    volumeSettings: s.volumeSettings,
    structuralBusy: s.structuralBusy,
    busyLabel: s.busyLabel,
    setImagesModalOpen: s.setImagesModalOpen,
    setSelectedImageAssetId: s.setSelectedImageAssetId,
    configureImage: s.configureImage,
    replaceBookAsset: s.replaceBookAsset,
    downloadBookAsset: s.downloadBookAsset,
    downloadAllBookAssetsZip: s.downloadAllBookAssetsZip,
    showImageInView: s.showImageInView,
    pushToast: s.pushToast,
  }));

  const bounds = volumeSettings?.bounds ?? structure?.bounds;
  const activeVol = structure?.volumes.find((v) => v.volume_id === activeVolumeId);
  const activeNodeIds = useMemo(
    () =>
      activeVol?.node_ids && activeVol.node_ids.length > 0 ? new Set(activeVol.node_ids) : null,
    [activeVol],
  );
  const scopedImages = useMemo(
    () => filterImagesForVolume(images, activeNodeIds),
    [images, activeNodeIds],
  );
  const selected = useMemo(
    () =>
      scopedImages.find((img) => img.asset_id === selectedImageAssetId) ??
      scopedImages[0] ??
      null,
    [scopedImages, selectedImageAssetId],
  );

  const [tab, setTab] = useState<ImageStageView>('page');
  const [view, setView] = useState<ImageStageView>('page');
  const [pinnedView, setPinnedView] = useState(false);
  const [showOriginal, setShowOriginal] = useState(false);
  const [inspectOpen, setInspectOpen] = useState(false);
  const [drafts, setDrafts] = useState<ImageDrafts>({});
  const [cropHitMax, setCropHitMax] = useState(false);
  const widthBlockRef = useRef<HTMLDivElement | null>(null);
  const singleFileInputRef = useRef<HTMLInputElement | null>(null);
  const replaceAllInputRef = useRef<HTMLInputElement | null>(null);

  const captions = useIllustrationCaptions({
    selected,
    maxCaptionChars: bounds?.image.max_caption_chars,
    configureImage,
  });
  const { commitCaption, clearAll: clearCaptions, activeOccurrenceKey } = captions;
  const figure = useMemo(
    () => selected && focusedFigure(selected, activeOccurrenceKey),
    [selected, activeOccurrenceKey],
  );

  // Hover and focus on the Width and Resolution blocks and on stage parts mark the linked part.
  const { linked, controlsHandlers, stageHandlers } = usePreviewLinks<ImagePreviewLink>(
    PREVIEW_LINK_KEYS,
    null,
  );

  // Debounced commit timer for keyboard slider and crop steps (250ms shared constant).
  const commitTimerRef = useRef<number | null>(null);
  const pendingPatchRef = useRef<ImageSpecPatch>({});
  const editSeqRef = useRef(0);
  const selectedAssetIdRef = useRef<string | null>(selected?.asset_id ?? null);
  useEffect(() => {
    selectedAssetIdRef.current = selected?.asset_id ?? null;
  }, [selected?.asset_id]);

  // Reset per-image transient drafts when the selection changes (caption drafts reset in their hook).
  const currentAssetId = selected?.asset_id ?? null;
  const [prevAssetId, setPrevAssetId] = useState<string | null>(currentAssetId);
  if (prevAssetId !== currentAssetId) {
    setPrevAssetId(currentAssetId);
    setDrafts({});
    setCropHitMax(false);
    setShowOriginal(false);
    setInspectOpen(false);
  }

  // Flush any pending debounced patch on unmount (declared before the batch hook so the patch
  // flush still runs before a lingering staged batch is discarded).
  useEffect(() => {
    return () => {
      if (commitTimerRef.current !== null) {
        window.clearTimeout(commitTimerRef.current);
        commitTimerRef.current = null;
      }
      const pending = pendingPatchRef.current;
      pendingPatchRef.current = {};
      const state = storeApi.getState();
      if (state.projectGen !== projectGen || state.activeVolumeId !== activeVolumeId) return;
      if (selectedAssetIdRef.current && Object.keys(pending).length > 0) {
        void state.configureImage(selectedAssetIdRef.current, pending);
      }
    };
  }, [storeApi, projectGen, activeVolumeId]);

  const batch = useReplaceAllBatch(bounds);
  const { report: batchReport, close: closeBatch } = batch;
  const batchBusy = batch.staging || batch.applying;

  const flags = selected && imageReadoutFlags(selected);
  const previewUrl = useAssetObjectUrl(open && !flags?.isUnreadable ? currentAssetId : null);

  const cancelPendingTimer = useCallback(() => {
    if (commitTimerRef.current !== null) {
      window.clearTimeout(commitTimerRef.current);
      commitTimerRef.current = null;
    }
    pendingPatchRef.current = {};
    editSeqRef.current += 1;
  }, []);

  const commitPatchNow = useCallback(
    async (assetId: string, patch: ImageSpecPatch): Promise<boolean> => {
      if (commitTimerRef.current !== null) {
        window.clearTimeout(commitTimerRef.current);
        commitTimerRef.current = null;
      }
      const merged: ImageSpecPatch = { ...pendingPatchRef.current, ...patch };
      pendingPatchRef.current = {};
      editSeqRef.current += 1;
      const seq = editSeqRef.current;
      const ok = await configureImage(assetId, merged);
      if (ok) {
        if (editSeqRef.current === seq) {
          setDrafts({});
        }
      } else if (editSeqRef.current === seq) {
        pendingPatchRef.current = { ...merged, ...pendingPatchRef.current };
      }
      return ok;
    },
    [configureImage],
  );

  const scheduleStepPatch = useCallback(
    (assetId: string, patch: ImageSpecPatch) => {
      pendingPatchRef.current = { ...pendingPatchRef.current, ...patch };
      editSeqRef.current += 1;
      if (commitTimerRef.current !== null) window.clearTimeout(commitTimerRef.current);
      commitTimerRef.current = window.setTimeout(() => {
        commitTimerRef.current = null;
        const toSend = pendingPatchRef.current;
        pendingPatchRef.current = {};
        const seq = editSeqRef.current;
        const state = storeApi.getState();
        if (state.projectGen !== projectGen || state.activeVolumeId !== activeVolumeId) return;
        void configureImage(assetId, toSend).then((ok) => {
          if (ok) {
            if (editSeqRef.current === seq) setDrafts({});
          } else if (editSeqRef.current === seq) {
            pendingPatchRef.current = { ...toSend, ...pendingPatchRef.current };
          }
        });
      }, KEY_DEBOUNCE_MS);
    },
    [activeVolumeId, configureImage, projectGen, storeApi],
  );

  const flushBeforeClose = useCallback(async (): Promise<boolean> => {
    const captionOk = await commitCaption();
    if (!captionOk) return false;
    if (
      (commitTimerRef.current !== null || Object.keys(pendingPatchRef.current).length > 0) &&
      selected
    ) {
      const patchOk = await commitPatchNow(selected.asset_id, {});
      if (!patchOk) return false;
    }
    if (batchReport) closeBatch();
    return true;
  }, [commitCaption, commitPatchNow, selected, batchReport, closeBatch]);

  const selectImage = useCallback(
    async (nextAssetId: string) => {
      if (nextAssetId === selected?.asset_id) return;
      const ok = await commitCaption();
      if (!ok) return;
      if (
        (commitTimerRef.current !== null || Object.keys(pendingPatchRef.current).length > 0) &&
        selected
      ) {
        const patchOk = await commitPatchNow(selected.asset_id, {});
        if (!patchOk) return;
      }
      setSelectedImageAssetId(nextAssetId);
    },
    [selected, commitCaption, commitPatchNow, setSelectedImageAssetId],
  );

  // The caption belongs to Page. A refused draft must stay visible and editable.
  const handleTabChange = async (nextTab: ImageStageView, link?: ImagePreviewLink) => {
    if (nextTab === 'image' && !(await commitCaption())) return;
    setTab(nextTab);
    // Stage links focus their control without switching away from the view the user clicked.
    if (link) {
      const selector = IMAGE_PREVIEW_LINKS[link].selector;
      window.requestAnimationFrame(() => {
        document.querySelector<HTMLElement>(selector)?.focus();
      });
      return;
    }
    setPinnedView(false);
    setView(nextTab);
  };

  const followView = (home: ImageStageView) => {
    if (!pinnedView) setView(home);
  };

  const values = useMemo<ImageSpecValues | null>(
    () =>
      selected
        ? {
            placement: selected.placement,
            widthPercent: drafts.width_percent ?? selected.width_percent,
            capToNaturalSize: selected.cap_to_natural_size,
            grayscale: selected.grayscale,
            contrast: drafts.contrast ?? selected.contrast,
            brightness: drafts.brightness ?? selected.brightness,
            rotation: selected.rotation ?? 'deg0',
            alignment: selected.alignment ?? 'center',
            plateFit: selected.plate_fit ?? 'margins',
            zoom: drafts.zoom ?? selected.zoom ?? 1,
            offsetX: drafts.offset_x ?? selected.offset_x ?? 0,
            offsetY: drafts.offset_y ?? selected.offset_y ?? 0,
          }
        : null,
    [selected, drafts],
  );

  const widthBounds = bounds?.image.width_percent;
  const metrics = useMemo(
    () =>
      figure && values && widthBounds
        ? computeLiveImageMetrics(figure, values, widthBounds.max)
        : null,
    [figure, values, widthBounds],
  );

  const lowDpiItems = useMemo(
    () => scopedImages.filter((i) => i.severity !== 'ok' && i.placement !== 'hidden'),
    [scopedImages],
  );
  const canShowInBook = useMemo(() => {
    if (!selected) return false;
    return pickIllustrationTargetNodeId(selected, activeNodeIds ?? new Set()) !== null;
  }, [selected, activeNodeIds]);
  const modified = Boolean(selected && values && bounds && isImageModified(selected, values, bounds));
  const busy = structuralBusy || batchBusy;

  const selectNextLowDpi = useCallback(() => {
    if (lowDpiItems.length === 0) return;
    const curIdx = selected ? scopedImages.findIndex((i) => i.asset_id === selected.asset_id) : -1;
    for (let offset = 1; offset <= scopedImages.length; offset += 1) {
      const candidate = scopedImages[(curIdx + offset) % scopedImages.length];
      if (candidate.severity !== 'ok' && candidate.placement !== 'hidden') {
        void selectImage(candidate.asset_id);
        return;
      }
    }
  }, [lowDpiItems.length, scopedImages, selected, selectImage]);

  const resetSelected = useCallback(async () => {
    if (!selected || !bounds) return;
    const captionOk = await commitCaption();
    if (!captionOk) return;
    cancelPendingTimer();
    const ok = await configureImage(selected.asset_id, imageResetDefaults(bounds));
    if (ok) {
      setDrafts({});
      clearCaptions();
      setCropHitMax(false);
    }
  }, [selected, commitCaption, cancelPendingTimer, configureImage, bounds, clearCaptions]);

  const dismiss = useCallback(() => setImagesModalOpen(false), [setImagesModalOpen]);

  const handleClose = useCallback(async () => {
    if (busy) return;
    const ok = await flushBeforeClose();
    if (!ok) return;
    dismiss();
  }, [busy, flushBeforeClose, dismiss]);

  const handleShowInView = useCallback(
    async (targetView: 'edit' | 'spread') => {
      if (!selected) return;
      const ok = await flushBeforeClose();
      if (!ok) return;
      const state = storeApi.getState();
      if (state.projectGen !== projectGen || state.activeModal?.kind !== 'images') return;
      await showImageInView(selected.asset_id, targetView, undefined, activeOccurrenceKey);
    },
    [selected, flushBeforeClose, storeApi, projectGen, showImageInView, activeOccurrenceKey],
  );

  const title =
    scopedImages.length > 0
      ? `${t('images.openGallery')} (${tp('images.countSummary', scopedImages.length)})`
      : t('images.openGallery');

  if (scopedImages.length === 0) {
    return (
      <QDialog
        open={open}
        onOpenChange={(next) => {
          if (!next) dismiss();
        }}
        title={title}
        size="xl"
        testId="images-dialog"
        footer={
          <QButton
            variant="secondary"
            size="sm"
            dialogDismiss
            testId="images-close"
            onClick={dismiss}
          >
            {t('common.close')}
          </QButton>
        }
      >
        <div className={styles.emptyState} data-testid="images-empty">
          <p>{t('images.empty')}</p>
        </div>
      </QDialog>
    );
  }
  if (!bounds || !selected || !values || !metrics || !flags || !figure) return null;

  const { isSvg, isUnreadable, isHidden } = flags;
  const isPlate = values.placement === 'full_page_plate';
  const dimensions = selected.raster_overflow ?? selected;
  const dpiBadge = imageDpiBadge(metrics, flags, t);
  const dpiHint = imageDpiHint(figure, values, metrics, t);
  const layout = imagePreviewLayout(volumeSettings?.layout);
  const stageCaption = captions.stageCaption;
  const hasCaption = !isHidden && Boolean(stageCaption.trim());
  const tone = imageTonePreview({
    mime: selected.mime,
    grayscale: values.grayscale,
    contrast: values.contrast,
    brightness: values.brightness,
  });
  const assetId = selected.asset_id;

  const widthTrack = (
    <div {...previewLinkAttrs<ImagePreviewLink>('width')}>
      <WidthTrackControl
        askedPct={values.widthPercent}
        metrics={metrics}
        placement={values.placement}
        capToNaturalSize={values.capToNaturalSize}
        isSvg={isSvg}
        isUnreadable={isUnreadable}
        widthBounds={bounds.image.width_percent}
        disabled={isPlate || isHidden || isUnreadable}
        linkedCap={linked === 'cap'}
        onDraft={(pct) => setDrafts((prev) => ({ ...prev, width_percent: pct }))}
        onCommit={(pct) => void commitPatchNow(assetId, { width_percent: pct })}
        onStepCommit={(pct) => scheduleStepPatch(assetId, { width_percent: pct })}
      />
    </div>
  );
  const resolutionBlock = (
    <ResolutionBlock
      item={figure}
      values={values}
      metrics={metrics}
      flags={flags}
      isPlate={isPlate}
      dpiBadge={dpiBadge}
      onCommit={(patch) => void commitPatchNow(assetId, patch)}
    />
  );

  const sectionsContext: IllustrationsOptionsContext = {
    item: selected,
    values,
    imageBounds: bounds.image,
    layout,
    flags,
    cropHitMax,
    effectiveDpi: metrics.effectiveDpi,
    captions,
    t,
    formatNumber,
    onFollowView: followView,
    onCommit: async (patch) => {
      if (patch.placement === 'hidden' && !(await commitCaption())) return;
      await commitPatchNow(assetId, patch);
    },
    onStepCommit: (patch) => scheduleStepPatch(assetId, patch),
    onDraft: (next) => setDrafts((prev) => ({ ...prev, ...next })),
    onCropHitMaxChange: setCropHitMax,
    widthTrack: (
      <div ref={widthBlockRef} className={styles.sheetSlot} {...controlsHandlers}>
        {widthTrack}
      </div>
    ),
    resolution: (
      <div className={styles.sheetSlot} {...controlsHandlers}>
        {resolutionBlock}
      </div>
    ),
    dpiBadge: <QBadge tone={dpiBadge.tone}>{dpiBadge.text}</QBadge>,
  };

  const openReplaceAllPicker = () => replaceAllInputRef.current?.click();
  const stageTools = (
    <IllustrationsStageTools
      toneApproximate={!showOriginal && tone.approximate}
      showOriginal={showOriginal}
      onToggleOriginal={() => setShowOriginal((v) => !v)}
      unreadable={isUnreadable}
      canInspect={Boolean(previewUrl) && !isUnreadable}
      onInspect={() => setInspectOpen(true)}
    />
  );

  const identityHead = (
    <div className={styles.identityRow}>
      {/* Hidden file inputs for single Replace and bulk Replace All (every layout mounts the head). */}
      <input
        ref={singleFileInputRef}
        type="file"
        accept={ACCEPTED_IMAGE_TYPES}
        aria-label={t('images.replaceFileAria', { name: shortAssetName(assetId) })}
        className="q-sr-only"
        data-testid="image-replace-file-input"
        onChange={(e) => {
          const file = e.currentTarget.files?.[0];
          e.currentTarget.value = '';
          if (!file) return;
          const maxAsset = bounds.image.max_asset_bytes;
          if (typeof maxAsset === 'number' && file.size > maxAsset) {
            pushToast('danger', t('errors.imageTooLarge', { size: formatByteLimit(maxAsset, t) }));
            return;
          }
          void replaceBookAsset(assetId, file);
        }}
      />
      <input
        ref={replaceAllInputRef}
        type="file"
        multiple
        accept={ACCEPTED_REPLACE_ALL_TYPES}
        aria-label={t('images.replaceAll')}
        className="q-sr-only"
        data-testid="images-replace-all-input"
        onChange={(e) => {
          const files = e.currentTarget.files ? Array.from(e.currentTarget.files) : [];
          e.currentTarget.value = '';
          if (files.length > 0) void batch.stagePickedFiles(files);
        }}
      />
      <div className={styles.identityText}>
        <h3 className={styles.identityName} data-q-tip={assetId} data-testid="image-selected-name">
          {shortAssetName(selected.export_name || assetId)}
        </h3>
        <span className={`${styles.identityMeta} q-mono`}>
          {dimensions.width_px != null && dimensions.height_px != null
            ? `${t('images.pixelSize', {
                width: formatNumber(dimensions.width_px, 0),
                height: formatNumber(dimensions.height_px, 0),
              })} · ${formatByteLimit(selected.size_bytes, t)}`
            : formatByteLimit(selected.size_bytes, t)}
        </span>
      </div>
      <div className={styles.identityActions}>
        <QButton
          variant="secondary"
          size="xs"
          icon={<Download size={13} />}
          ariaLabel={t('images.download')}
          title={t('images.downloadTip')}
          held={busy}
          testId="image-download-one"
          onClick={() => void downloadBookAsset(assetId)}
        />
        <QButton
          variant="secondary"
          size="xs"
          icon={<Upload size={13} />}
          ariaLabel={t('images.replace')}
          title={t('images.replaceTip')}
          held={busy}
          testId="image-replace-one"
          onClick={async () => {
            const ok = await commitCaption();
            if (!ok) return;
            singleFileInputRef.current?.click();
          }}
        />
      </div>
    </div>
  );

  return (
    <>
      <IllustrationsOptionsShell
        sectionsContext={sectionsContext}
        open={open}
        onOpenChange={(next) => {
          if (!next) void handleClose();
        }}
        title={title}
        size="xl"
        testId="images-dialog"
        workspaceTestId="image-preview-workspace"
        ariaBusy={batchBusy}
        values={values}
        bounds={bounds.image}
        onChange={() => {}}
        sectionId={tab}
        onSectionChange={(id) => void handleTabChange(id as ImageStageView)}
        subjects={{
          label: t('images.openGallery'),
          tabsLabel: t('images.tabsLabel'),
          listTestId: 'images-rail-list',
          activeId: assetId,
          items: () => illustrationsRailItems(scopedImages, t),
          onSelect: (id) => void selectImage(id),
          top: (
            <IllustrationsRailActions
              placement="rail"
              structuralBusy={structuralBusy}
              batchBusy={batchBusy}
              busyLabel={busyLabel}
              onDownloadAll={() => void downloadAllBookAssetsZip()}
              onReplaceAll={async () => {
                const ok = await commitCaption();
                if (ok) openReplaceAllPicker();
              }}
            />
          ),
          phoneRail: (
            <IllustrationsPhoneRail
              images={scopedImages}
              selected={selected}
              previewUrl={previewUrl}
              dpiBadgeTone={dpiBadge.tone}
              dpiBadgeText={dpiBadge.text}
              structuralBusy={structuralBusy}
              batchBusy={batchBusy}
              busyLabel={busyLabel}
              onSelect={(id) => void selectImage(id)}
              onDownloadAll={() => void downloadAllBookAssetsZip()}
              commitCaption={commitCaption}
              onOpenReplaceAllPicker={openReplaceAllPicker}
            />
          ),
          head: identityHead,
        }}
        preview={{
          ariaLabel: t('images.openGallery'),
          viewSwitchAriaLabel: t('impose.preview.tabsLabel'),
          viewSwitchTestId: 'image-stage-view-switch',
          testId: 'image-preview-stage',
          stageTestId: 'image-stage-surface',
          pending: !isUnreadable && !previewUrl,
          pendingLabel: t('common.loading'),
          view,
          onViewChange: (next, reason) => {
            if (reason === 'manual') {
              setView(next);
              setPinnedView(true);
            } else if (!pinnedView) {
              setView(next);
            }
          },
          activePartOverride: linked,
          views: [
            { id: 'image', label: t('images.viewImage'), icon: <ImageIcon size={13} /> },
            { id: 'page', label: t('images.viewPage'), icon: <PageFrame size={13} /> },
          ],
          render: ({ view: activeView, activePart }) => ({
            tools: stageTools,
            phoneTools: stageTools,
            figure: (
              <>
                {/* On Phone the readout strip under the stage carries the warning. */}
                {!isPhone && !flags.oversized && <StageDpiNotice hint={dpiHint} dpiBadge={dpiBadge} />}
                <IllustrationsStage
                  item={selected}
                  previewUrl={previewUrl}
                  values={values}
                  metrics={metrics}
                  bounds={bounds}
                  layout={layout}
                  caption={stageCaption}
                  hasCaption={hasCaption}
                  filterCss={showOriginal ? 'none' : tone.filter}
                  view={activeView}
                  onViewChange={(next) => {
                    setView(next);
                    setPinnedView(true);
                  }}
                  showOriginal={showOriginal}
                  inspectOpen={inspectOpen}
                  onInspectOpenChange={setInspectOpen}
                  linked={activePart}
                  stageHandlers={stageHandlers}
                  onDraftCrop={(next) => {
                    if (next.hitMax !== undefined) setCropHitMax(next.hitMax);
                    setDrafts((prev) => ({
                      ...prev,
                      ...(next.zoom !== undefined ? { zoom: next.zoom } : {}),
                      ...(next.offsetX !== undefined ? { offset_x: next.offsetX } : {}),
                      ...(next.offsetY !== undefined ? { offset_y: next.offsetY } : {}),
                    }));
                  }}
                  onCommitCrop={(next) => {
                    void commitPatchNow(assetId, {
                      ...(next.zoom !== undefined ? { zoom: next.zoom } : {}),
                      ...(next.offsetX !== undefined ? { offset_x: next.offsetX } : {}),
                      ...(next.offsetY !== undefined ? { offset_y: next.offsetY } : {}),
                    });
                  }}
                  onCancelCrop={() => {
                    setCropHitMax(false);
                    setDrafts((prev) => {
                      const copy = { ...prev };
                      delete copy.zoom;
                      delete copy.offset_x;
                      delete copy.offset_y;
                      return copy;
                    });
                  }}
                  onStepCrop={(next) => {
                    setCropHitMax(next.hitMax);
                    setDrafts((prev) => ({
                      ...prev,
                      zoom: next.zoom,
                      offset_x: next.offsetX,
                      offset_y: next.offsetY,
                    }));
                    scheduleStepPatch(assetId, {
                      zoom: next.zoom,
                      offset_x: next.offsetX,
                      offset_y: next.offsetY,
                    });
                  }}
                  onActivateLink={(link) => void handleTabChange(sectionForImageLink(link), link)}
                />
              </>
            ),
          }),
        }}
        stageAfter={
          flags.oversized && dpiHint ? (
            <div className={styles.imageLimitHint} role="note" data-testid="image-dpi-hint">
              {dpiHint}
            </div>
          ) : isPhone ? (
            <PhoneReadoutStrip
              metrics={metrics}
              flags={flags}
              isPlate={isPlate}
              dpiBadge={dpiBadge}
              dpiHint={dpiHint}
              onActivate={() => {
                void handleTabChange('page');
                window.requestAnimationFrame(() =>
                  widthBlockRef.current?.scrollIntoView({ behavior: 'smooth', block: 'nearest' }),
                );
              }}
            />
          ) : undefined
        }
        footer={{
          start: (
            <IllustrationsFooterStart
              lowDpiCount={lowDpiItems.length}
              onNextLowDpi={selectNextLowDpi}
            />
          ),
          end: () => (
            <IllustrationsFooterEnd
              canShowInBook={canShowInBook}
              isModified={modified}
              busy={busy}
              busyLabel={busyLabel}
              onShowInView={(target) => void handleShowInView(target)}
              onReset={() => void resetSelected()}
              onClose={() => void handleClose()}
            />
          ),
        }}
      />

      <ReplaceAllDialog
        report={batchReport}
        bounds={bounds}
        applying={batch.applying}
        onClose={closeBatch}
        onApply={batch.apply}
        onDownloadAll={() => void downloadAllBookAssetsZip()}
      />
    </>
  );
}

type IllustrationsOptionsShellProps = Omit<
  QOptionsDialogProps<ImageSpecValues, ImagePreviewLink, ImageStageView>,
  'sections'
> & { sectionsContext: IllustrationsOptionsContext };

/**
 * Builds the sections from props, not in the dialog's render: the context carries callbacks that
 * read the dialog's refs, and the React Compiler lint forbids passing those to a plain call there.
 */
function IllustrationsOptionsShell({ sectionsContext, ...props }: IllustrationsOptionsShellProps) {
  return <QOptionsDialog {...props} sections={buildIllustrationsSections(sectionsContext)} />;
}
