import { useCallback, useMemo, useRef, useState } from 'react';
import { formatByteLimit, formatByteSize } from '@/client/humanizeError';
import { imagePreviewLayout, imageTonePreview } from '@/features/panels/artworkFraming';
import { assetLabels, pickIllustrationTargetNodeId } from '@/features/panels/assetNames';
import { filterImagesForVolume, isIllustrationWarning } from '@/features/panels/inspectorWarnings';
import { useAssetObjectUrl } from '@/features/useAssetObjectUrl';
import { useI18n } from '@/i18n';
import { useStudioShallow, useStudioStoreApi } from '@/state/studioStore';
import {
  filenameEdges,
  QFilename,
  QBadge,
  QButton,
  QDialog,
  previewLinkAttrs,
  QOptionsDialog,
  type QOptionsDialogProps,
  useBeforeUnloadGuard,
  usePhoneLayout,
  usePreviewLinks,
} from '@/ui';
import { Download, Image as ImageIcon, PageFrame, Upload } from '@/ui/icons';
import {
  buildIllustrationsSections,
  type IllustrationsOptionsContext,
} from './illustrations.options';
import { ImageDpiLimits } from './ImageDpiLimits';
import { IllustrationsFooterEnd, IllustrationsFooterStart } from './IllustrationsFooter';
import {
  computeLiveImageMetrics,
  focusedFigure,
  IMAGE_PREVIEW_LINKS,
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
import { useIllustrationEdits } from './useIllustrationEdits';
import { useReplaceAllBatch } from './useReplaceAllBatch';
import { WidthTrackControl } from './WidthTrackControl';
import styles from './Illustrations.module.css';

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
    target,
    volumeSettings,
    structuralBusy,
    busyLabel,
    setImagesModalOpen,
    setSelectedImageAssetId,
    setImageDpiCaps,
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
    target: s.activeModal?.kind === 'images' ? s.activeModal.target : undefined,
    volumeSettings: s.volumeSettings,
    structuralBusy: s.structuralBusy,
    busyLabel: s.busyLabel,
    setImagesModalOpen: s.setImagesModalOpen,
    setSelectedImageAssetId: s.setSelectedImageAssetId,
    setImageDpiCaps: s.setImageDpiCaps,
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
    // Text can explicitly open a figure in an excluded chapter. Keep that
    // placement reachable without adding it to this book's print warnings.
    () => filterImagesForVolume(images, activeNodeIds, target?.assetId),
    [images, activeNodeIds, target],
  );
  const labels = useMemo(() => {
    const names = assetLabels(images);
    return { names, edges: filenameEdges([...names.values()]) };
  }, [images]);
  const selected = useMemo(
    () =>
      scopedImages.find((img) => img.asset_id === selectedImageAssetId) ??
      (target && selectedImageAssetId === target.assetId ? null : scopedImages[0]) ??
      null,
    [scopedImages, selectedImageAssetId, target],
  );

  const [tab, setTab] = useState<ImageStageView>('page');
  const [view, setView] = useState<ImageStageView>('page');
  const [pinnedView, setPinnedView] = useState(false);
  const [showOriginal, setShowOriginal] = useState(false);
  const [inspectOpen, setInspectOpen] = useState(false);
  const currentAssetId = selected?.asset_id ?? null;
  const { edits, drafts } = useIllustrationEdits(currentAssetId, projectGen, activeVolumeId);
  const [cropHitMax, setCropHitMax] = useState(false);
  const widthBlockRef = useRef<HTMLDivElement | null>(null);
  const singleFileInputRef = useRef<HTMLInputElement | null>(null);
  const replaceAllInputRef = useRef<HTMLInputElement | null>(null);

  const captions = useIllustrationCaptions({
    selected,
    initialOccurrenceKey: currentAssetId === target?.assetId ? target.occurrenceKey : undefined,
    volumes: structure?.volumes,
    maxCaptionChars: bounds?.image.max_caption_chars,
    currentWrite: edits.currentWrite,
    configureImage: edits.saveCaption,
  });
  const { commitCaption, hasDrafts, activeOccurrenceKey, setActiveOccurrenceKey } = captions;
  useBeforeUnloadGuard(open, () => hasDrafts() || edits.pending());
  const figure = useMemo(
    () => selected && focusedFigure(selected, activeOccurrenceKey),
    [selected, activeOccurrenceKey],
  );

  // Hover and focus on the Width and Resolution blocks and on stage parts mark the linked part.
  const { linked, controlsHandlers, stageHandlers } = usePreviewLinks<ImagePreviewLink>(
    PREVIEW_LINK_KEYS,
    null,
  );

  const [prevAssetId, setPrevAssetId] = useState<string | null>(currentAssetId);
  if (prevAssetId !== currentAssetId) {
    setPrevAssetId(currentAssetId);
    setCropHitMax(false);
    setShowOriginal(false);
    setInspectOpen(false);
  }

  const batch = useReplaceAllBatch();
  const { report: batchReport, close: closeBatch } = batch;
  const batchBusy = batch.busy;
  const busy = structuralBusy || batchBusy;

  const flags = selected && imageReadoutFlags({
    ...selected,
    placement: drafts.placement ?? selected.placement,
  });
  const previewUrl = useAssetObjectUrl(open && !flags?.isUnreadable ? currentAssetId : null);

  // A later navigation request supersedes an earlier waiter on the same save.
  const exitSeq = useRef(0);
  const flushSelection = useCallback(async () => {
    const seq = ++exitSeq.current;
    const { activeModal, selectedImageAssetId } = storeApi.getState();
    if (!(await commitCaption()) || !(await edits.flush())) return false;
    const state = storeApi.getState();
    return seq === exitSeq.current && !hasDrafts() && !edits.pending() &&
      state.projectGen === projectGen && state.activeVolumeId === activeVolumeId &&
      state.activeModal === activeModal && state.selectedImageAssetId === selectedImageAssetId;
  }, [storeApi, projectGen, activeVolumeId, commitCaption, hasDrafts, edits]);

  const flushBeforeClose = useCallback(async () => {
    if (busy || !(await flushSelection())) return false;
    if (batchReport) closeBatch();
    return true;
  }, [busy, flushSelection, batchReport, closeBatch]);

  const selectImage = useCallback(
    async (nextAssetId: string) => {
      if (!(await flushSelection())) return;
      // A warning can lead back to the same image after a different caption took focus.
      if (nextAssetId === currentAssetId) setActiveOccurrenceKey(null);
      else setSelectedImageAssetId(nextAssetId);
    },
    [currentAssetId, flushSelection, setActiveOccurrenceKey, setSelectedImageAssetId],
  );

  // The caption belongs to Page. A refused draft must stay visible and editable.
  const handleTabChange = async (nextTab: ImageStageView, link?: ImagePreviewLink) => {
    if (nextTab === 'image' && !(await commitCaption())) return;
    setTab(nextTab);
    // Stage links focus their control without switching away from the view the user clicked.
    if (link) {
      window.requestAnimationFrame(() => {
        if (link === 'caption') captions.focusCaption();
        else document.querySelector<HTMLElement>(IMAGE_PREVIEW_LINKS[link].selector)?.focus();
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
            placement: drafts.placement ?? selected.placement,
            widthPercent: drafts.width_percent ?? selected.width_percent,
            capToNaturalSize: drafts.cap_to_natural_size ?? selected.cap_to_natural_size,
            grayscale: drafts.grayscale ?? selected.grayscale,
            contrast: drafts.contrast ?? selected.contrast,
            brightness: drafts.brightness ?? selected.brightness,
            rotation: drafts.rotation ?? selected.rotation ?? 'deg0',
            alignment: drafts.alignment ?? selected.alignment ?? 'center',
            plateFit: drafts.plate_fit ?? selected.plate_fit ?? 'margins',
            zoom: drafts.zoom ?? selected.zoom ?? 1,
            offsetX: drafts.offset_x ?? selected.offset_x ?? 0,
            offsetY: drafts.offset_y ?? selected.offset_y ?? 0,
          }
        : null,
    [selected, drafts],
  );

  const widthBounds = bounds?.image.width_percent;
  const layout = useMemo(() => imagePreviewLayout(volumeSettings?.layout), [volumeSettings?.layout]);
  const stageCaption = captions.stageCaption;
  const metrics = useMemo(
    () =>
      values && widthBounds
        ? computeLiveImageMetrics(figure, values, widthBounds.max, { text: stageCaption, layout })
        : null,
    [figure, values, widthBounds, stageCaption, layout],
  );

  const lowDpiItems = useMemo(
    () => scopedImages.filter((i) => isIllustrationWarning(i, activeNodeIds)),
    [scopedImages, activeNodeIds],
  );
  const canShowInBook = useMemo(() => {
    if (!selected) return false;
    return pickIllustrationTargetNodeId(selected, activeNodeIds ?? new Set()) !== null;
  }, [selected, activeNodeIds]);
  const modified = Boolean(selected && values && bounds && isImageModified(selected, values, bounds));

  const selectNextLowDpi = useCallback(() => {
    if (lowDpiItems.length === 0) return;
    const curIdx = selected ? scopedImages.findIndex((i) => i.asset_id === selected.asset_id) : -1;
    for (let offset = 1; offset <= scopedImages.length; offset += 1) {
      const candidate = scopedImages[(curIdx + offset) % scopedImages.length];
      if (isIllustrationWarning(candidate, activeNodeIds)) {
        void selectImage(candidate.asset_id);
        return;
      }
    }
  }, [lowDpiItems.length, scopedImages, selected, selectImage, activeNodeIds]);

  const resetSelected = useCallback(async () => {
    if (!selected || !bounds || !(await flushSelection())) return;
    const ok = await edits.write(imageResetDefaults(bounds));
    if (ok && !edits.pending()) setCropHitMax(false);
  }, [selected, flushSelection, bounds, edits]);

  const dismiss = useCallback(() => setImagesModalOpen(false), [setImagesModalOpen]);

  const handleClose = useCallback(async () => {
    if (await flushBeforeClose()) dismiss();
  }, [flushBeforeClose, dismiss]);

  const handleShowInView = useCallback(
    async (targetView: 'edit' | 'spread') => {
      if (!selected) return;
      const ok = await flushBeforeClose();
      if (!ok) return;
      const state = storeApi.getState();
      if (state.projectGen !== projectGen || state.activeModal?.kind !== 'images') return;
      if (isPhone && state.inspectorOpen) state.setInspectorOpen(false);
      await showImageInView(selected.asset_id, targetView, undefined, activeOccurrenceKey);
    },
    [selected, flushBeforeClose, storeApi, projectGen, isPhone, showImageInView, activeOccurrenceKey],
  );

  const title =
    scopedImages.length > 0
      ? `${t('images.openGallery')} (${tp('images.countSummary', scopedImages.length)})`
      : t('images.openGallery');

  const allBooks = (structure?.volumes.length ?? 0) > 1;
  const dpiLimits = (
    <ImageDpiLimits
      images={images}
      scope={scopedImages.length === 0 ? t('images.allBooks') : undefined}
      disabled={busy}
      onChange={async (enabled) =>
        (await flushSelection()) && edits.run(() => setImageDpiCaps(enabled))
      }
    />
  );

  if (!selected) {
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
          {allBooks && dpiLimits}
        </div>
      </QDialog>
    );
  }
  if (!bounds || !values || !metrics || !flags) return null;

  const { isSvg, isUnreadable, isHidden } = flags;
  const isPlate = values.placement === 'full_page_plate';
  const dimensions = selected.raster_overflow ?? selected;
  const inactive = activeOccurrenceKey && !isHidden && !isUnreadable
    ? captions.inactivePlacements.get(activeOccurrenceKey)
    : undefined;
  const dpiBadge = inactive
    ? { tone: 'neutral' as const, text: inactive.label }
    : imageDpiBadge(metrics, flags, t);
  const dpiHint = imageDpiHint(figure ?? selected, values, metrics, t, bounds.image.width_percent.min, formatNumber);
  const stageNotice = inactive?.hint ?? (flags.oversized ? dpiHint : null);
  const hasCaption = !isHidden && Boolean(stageCaption.trim());
  const tone = imageTonePreview({
    mime: selected.mime,
    grayscale: values.grayscale,
    contrast: values.contrast,
    brightness: values.brightness,
  });
  const assetId = selected.asset_id;
  const name = labels.names.get(assetId)!;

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
        onDraft={(pct) => edits.draft({ width_percent: pct })}
        onCancel={edits.cancelWidth}
        onCommit={(pct) => void edits.commit({ width_percent: pct })}
        onStepCommit={(pct) => edits.step({ width_percent: pct })}
      />
    </div>
  );
  const resolutionBlock = (
    <ResolutionBlock
      capDpi={selected.limits?.dpi_marks.find((m) => m.is_cap)?.dpi ?? null}
      dpiHint={dpiHint}
      values={values}
      metrics={metrics}
      flags={flags}
      isPlate={isPlate}
      dpiBadge={dpiBadge}
      onCommit={(patch) => void edits.commit(patch)}
    />
  );

  const sectionsContext: IllustrationsOptionsContext = {
    item: selected,
    values,
    imageBounds: bounds.image,
    layout,
    plateFrame: metrics.plateFrame,
    flags,
    cropHitMax,
    effectiveDpi: metrics.effectiveDpi,
    captions,
    t,
    formatNumber,
    onFollowView: followView,
    onCommit: async (patch) => {
      if (patch.placement === 'hidden' && !(await commitCaption())) return;
      await edits.commit(patch);
    },
    onStepCommit: (patch) => edits.step(patch),
    onDraft: edits.draft,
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
        key={assetId}
        ref={singleFileInputRef}
        type="file"
        accept={ACCEPTED_IMAGE_TYPES}
        aria-label={t('images.replaceFileAria', { name })}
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
          <QFilename name={name} fixed edges={labels.edges} />
        </h3>
        <span className={`${styles.identityMeta} q-mono`}>
          {dimensions.width_px != null && dimensions.height_px != null
            ? `${t('images.pixelSize', {
                width: formatNumber(dimensions.width_px, 0),
                height: formatNumber(dimensions.height_px, 0),
              })} · ${formatByteSize(selected.size_bytes, t, formatNumber)}`
            : formatByteSize(selected.size_bytes, t, formatNumber)}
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
            const ok = await flushSelection();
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
        dismissDisabled={busy}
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
          items: () => illustrationsRailItems(scopedImages, labels, t, assetId, dpiBadge),
          onSelect: (id) => void selectImage(id),
          top: (
            <IllustrationsRailActions
              placement="rail"
              allBooks={allBooks}
              dpiLimits={dpiLimits}
              structuralBusy={structuralBusy}
              batchBusy={batchBusy}
              busyLabel={busyLabel}
              onDownloadAll={() => void downloadAllBookAssetsZip()}
              onReplaceAll={async () => {
                const ok = await flushSelection();
                if (ok) openReplaceAllPicker();
              }}
            />
          ),
          phoneRail: (
            <IllustrationsPhoneRail
              images={scopedImages}
              labels={labels}
              selected={selected}
              previewUrl={previewUrl}
              dpiBadge={dpiBadge}
              allBooks={allBooks}
              dpiLimits={dpiLimits}
              structuralBusy={structuralBusy}
              batchBusy={batchBusy}
              busyLabel={busyLabel}
              onSelect={(id) => void selectImage(id)}
              onDownloadAll={() => void downloadAllBookAssetsZip()}
              commitCaption={flushSelection}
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
                  name={name}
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
                    edits.draft({
                      ...(next.zoom !== undefined ? { zoom: next.zoom } : {}),
                      ...(next.offsetX !== undefined ? { offset_x: next.offsetX } : {}),
                      ...(next.offsetY !== undefined ? { offset_y: next.offsetY } : {}),
                    });
                  }}
                  onCommitCrop={(next) => {
                    void edits.commit({
                      ...(next.zoom !== undefined ? { zoom: next.zoom } : {}),
                      ...(next.offsetX !== undefined ? { offset_x: next.offsetX } : {}),
                      ...(next.offsetY !== undefined ? { offset_y: next.offsetY } : {}),
                    });
                  }}
                  onCancelCrop={() => {
                    setCropHitMax(false);
                    edits.cancelCrop();
                  }}
                  onStepCrop={(next) => {
                    setCropHitMax(next.hitMax);
                    edits.step({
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
          stageNotice ? (
            <div className={styles.imageLimitHint} role="note" data-testid="image-dpi-hint">
              {stageNotice}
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
        batch={batch}
        bounds={bounds}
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
