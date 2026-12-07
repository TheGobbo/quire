import {
  useCallback,
  useEffect,
  useId,
  useImperativeHandle,
  useMemo,
  useRef,
  useState,
} from 'react';
import { formatByteLimit, humanizeError } from '@/client/humanizeError';
import type {
  AssetBatchStageReport,
  ImageAlignment,
  ImageDiagnostic,
  ImagePlacement,
  ImageSpecPatch,
  PageArtworkFit,
  StagedBatchFilePayload,
} from '@/client/types';
import {
  imagePreviewLayout,
  imageTonePreview,
  rotationDegrees,
  stepRotation,
} from '@/features/panels/artworkFraming';
import { pickIllustrationTargetNodeId, shortAssetName } from '@/features/panels/assetNames';
import { filterImagesForVolume, imageWarningHint } from '@/features/panels/inspectorWarnings';
import { useAssetObjectUrl } from '@/features/useAssetObjectUrl';
import { useI18n } from '@/i18n';
import { useStudioShallow, useStudioStoreApi } from '@/state/studioStore';
import {
  QBadge,
  QButton,
  QInput,
  QSectionHeading,
  QSegmentedControl,
  QSheet,
  QSlider,
  QSwitch,
  QTabs,
  QTabsList,
  QTabsPanel,
  QTabsTab,
  QWindowedList,
  usePhoneLayout,
  usePreviewLinks,
} from '@/ui';
import {
  AlignCenter,
  AlignLeft,
  AlignRight,
  ChevronDown,
  Download,
  RotateCcw,
  RotateCw,
  Upload,
} from '@/ui/icons';
import {
  computeCropRect,
  computeLiveImageMetrics,
  cropPixelDimensions,
  IMAGE_PREVIEW_LINKS,
  type ImageControlTab,
  type ImagePreviewLink,
  imageResetDefaults,
  type ImageSpecValues,
  type ImageStageView,
  isImageModified,
  tabForImageLink,
} from './illustrationsModel';
import { IllustrationsStage } from './IllustrationsStage';
import { ReplaceAllDialog } from './ReplaceAllDialog';
import { WidthTrackControl } from './WidthTrackControl';
import styles from './Illustrations.module.css';

const KEY_DEBOUNCE_MS = 250;
const RAIL_PITCH_PX = 64;
const ACCEPTED_IMAGE_TYPES =
  'image/png,image/jpeg,image/webp,image/gif,image/svg+xml,.png,.jpg,.jpeg,.webp,.gif,.svg';
const ACCEPTED_REPLACE_ALL_TYPES = `.zip,application/zip,${ACCEPTED_IMAGE_TYPES}`;

export interface IllustrationsBodyHandle {
  /** Commits any typed caption and queued slider patches before closing. Returns false if refused. */
  flushBeforeClose: () => Promise<boolean>;
  resetSelected: () => Promise<void>;
  selectNextLowDpi: () => void;
  showInView: (view: 'edit' | 'spread') => void;
}

export interface IllustrationsFooterState {
  lowDpiCount: number;
  selectedAssetId: string | null;
  canShowInBook: boolean;
  isModified: boolean;
  busy: boolean;
}

export interface IllustrationsBodyProps {
  bodyRef?: React.Ref<IllustrationsBodyHandle>;
  onClose?: () => void;
  onFooterStateChange?: (state: IllustrationsFooterState) => void;
}

interface ImageDrafts {
  width_percent?: number;
  contrast?: number;
  brightness?: number;
  zoom?: number;
  offset_x?: number;
  offset_y?: number;
}

function RailCard({
  item,
  selected,
  onSelect,
}: {
  item: ImageDiagnostic;
  selected: boolean;
  onSelect: (assetId: string) => void;
}) {
  const { t } = useI18n();
  const thumbUrl = useAssetObjectUrl(item.asset_id);
  const displayName = shortAssetName(item.export_name || item.asset_id);
  const isSvg = item.mime.toLowerCase() === 'image/svg+xml';
  const isHidden = item.placement === 'hidden';
  const badgeTone = isHidden
    ? 'neutral'
    : item.severity === 'critical'
      ? 'danger'
      : item.severity === 'low'
        ? 'warn'
        : 'ok';
  const badgeLabel = isHidden
    ? t('images.placementHidden')
    : isSvg
      ? t('images.vector')
      : item.effective_dpi != null
        ? t('images.dpiValue', { dpi: Math.floor(item.effective_dpi) })
        : t('images.dpiLow');

  return (
    <div className={styles.railCardWrap} role="listitem">
      <button
        type="button"
        className={`${styles.railCard} ${selected ? styles.railCardSelected : ''}`}
        aria-current={selected ? 'true' : undefined}
        data-testid={`image-rail-card-${item.asset_id}`}
        onClick={() => onSelect(item.asset_id)}
      >
        <span className={styles.railThumb}>
          {thumbUrl ? <img src={thumbUrl} alt="" /> : null}
        </span>
        <span className={styles.railCardBody}>
          <span className={styles.railCardName}>{displayName}</span>
          <span className={styles.railCardMeta}>
            <QBadge tone={badgeTone}>{badgeLabel}</QBadge>
            {item.placement === 'full_page_plate' && (
              <span className={styles.railPlateTag}>{t('images.placementPlateShort')}</span>
            )}
          </span>
        </span>
      </button>
    </div>
  );
}

const SINGLE_CAPTION_KEY = '__single__';

/**
 * Pure shell-agnostic Illustrations studio body (`DA-10`).
 * Mounts inside desktop `IllustrationsDialog` and Wave 3 phone sheets without duplicating logic.
 */
export function IllustrationsBody({
  bodyRef,
  onClose,
  onFooterStateChange,
}: IllustrationsBodyProps) {
  const { t, formatNumber } = useI18n();
  const storeApi = useStudioStoreApi();
  const {
    structure,
    activeVolumeId,
    images,
    selectedImageAssetId,
    volumeSettings,
    structuralBusy,
    busyLabel,
    setSelectedImageAssetId,
    configureImage,
    replaceBookAsset,
    stageBookAssetBatchZip,
    stageBookAssetBatchFiles,
    applyBookAssetBatch,
    discardBookAssetBatch,
    downloadBookAsset,
    downloadAllBookAssetsZip,
    showImageInView,
    pushToast,
  } = useStudioShallow((s) => ({
    structure: s.structure,
    activeVolumeId: s.activeVolumeId,
    images: s.images,
    selectedImageAssetId: s.selectedImageAssetId,
    volumeSettings: s.volumeSettings,
    structuralBusy: s.structuralBusy,
    busyLabel: s.busyLabel,
    setSelectedImageAssetId: s.setSelectedImageAssetId,
    configureImage: s.configureImage,
    replaceBookAsset: s.replaceBookAsset,
    stageBookAssetBatchZip: s.stageBookAssetBatchZip,
    stageBookAssetBatchFiles: s.stageBookAssetBatchFiles,
    applyBookAssetBatch: s.applyBookAssetBatch,
    discardBookAssetBatch: s.discardBookAssetBatch,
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

  const isPhone = usePhoneLayout();
  const [tab, setTab] = useState<ImageControlTab>('layout');
  const [view, setView] = useState<ImageStageView>('page');
  const [pinnedView, setPinnedView] = useState(false);
  const [showOriginal, setShowOriginal] = useState(false);
  const [inspectOpen, setInspectOpen] = useState(false);
  const [pickerOpen, setPickerOpen] = useState(false);
  const [drafts, setDrafts] = useState<ImageDrafts>({});
  const [cropHitMax, setCropHitMax] = useState(false);
  const pinnedBlockRef = useRef<HTMLDivElement | null>(null);

  // Caption drafts keyed by occurrence_key (or SINGLE_CAPTION_KEY for single-use images).
  // Commit-on-blur / Enter / selection change / close; no dirty guard per Decision 5.
  const [captionDrafts, setCaptionDrafts] = useState<Record<string, string>>({});
  const [captionErrors, setCaptionErrors] = useState<Record<string, string>>({});
  const [activeOccurrenceKey, setActiveOccurrenceKey] = useState<string | null>(null);
  const captionInputId = useId();
  const captionErrorId = useId();
  const capReasonId = useId();
  const captionInputRefs = useRef<Record<string, HTMLInputElement | null>>({});
  const captionDraftsRef = useRef<Record<string, string>>({});
  const captionCommitInFlightRef = useRef<Promise<boolean> | null>(null);

  // Replace All staged batch state
  const [batchReport, setBatchReport] = useState<AssetBatchStageReport | null>(null);
  const [batchBusy, setBatchBusy] = useState(false);
  const [batchApplying, setBatchApplying] = useState(false);
  const batchReportIdRef = useRef<string | null>(null);
  const pickedBatchFilesRef = useRef<File[] | null>(null);
  const singleFileInputRef = useRef<HTMLInputElement | null>(null);
  const replaceAllInputRef = useRef<HTMLInputElement | null>(null);

  const [controlsEl, setControlsEl] = useState<HTMLDivElement | null>(null);
  const { linked, linkAttrs, controlsHandlers, stageHandlers } = usePreviewLinks<ImagePreviewLink>(
    Object.keys(IMAGE_PREVIEW_LINKS) as ImagePreviewLink[],
    controlsEl,
  );

  // Debounced commit timer for keyboard slider/crop steps (250ms shared constant).
  const commitTimerRef = useRef<number | null>(null);
  const pendingPatchRef = useRef<ImageSpecPatch>({});
  const editSeqRef = useRef(0);
  const selectedAssetIdRef = useRef<string | null>(selected?.asset_id ?? null);
  useEffect(() => {
    selectedAssetIdRef.current = selected?.asset_id ?? null;
  }, [selected?.asset_id]);
  useEffect(() => {
    batchReportIdRef.current = batchReport?.batch_id ?? null;
  }, [batchReport?.batch_id]);

  useEffect(() => {
    captionDraftsRef.current = captionDrafts;
  }, [captionDrafts]);

  // Reset per-image transient drafts when selection changes.
  const currentAssetId = selected?.asset_id ?? null;
  const [prevAssetId, setPrevAssetId] = useState<string | null>(currentAssetId);
  if (prevAssetId !== currentAssetId) {
    setPrevAssetId(currentAssetId);
    setDrafts({});
    setCaptionDrafts({});
    setCaptionErrors({});
    setActiveOccurrenceKey(null);
    setCropHitMax(false);
    setShowOriginal(false);
    setInspectOpen(false);
  }

  // Flush any pending debounced patch and discard any lingering staged batch on unmount.
  useEffect(() => {
    return () => {
      if (commitTimerRef.current !== null) {
        window.clearTimeout(commitTimerRef.current);
        commitTimerRef.current = null;
      }
      const pending = pendingPatchRef.current;
      pendingPatchRef.current = {};
      if (selectedAssetIdRef.current && Object.keys(pending).length > 0) {
        void storeApi.getState().configureImage(selectedAssetIdRef.current, pending);
      }
      const lingeringBatchId = batchReportIdRef.current;
      batchReportIdRef.current = null;
      if (lingeringBatchId) {
        void storeApi.getState().discardBookAssetBatch(lingeringBatchId);
      }
    };
  }, [storeApi]);

  const previewUrl = useAssetObjectUrl(selected?.asset_id ?? null);
  const pendingUrl = Boolean(selected && !previewUrl);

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
      if (editSeqRef.current === seq) {
        setDrafts({});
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
        void configureImage(assetId, toSend).then(() => {
          if (editSeqRef.current === seq) setDrafts({});
        });
      }, KEY_DEBOUNCE_MS);
    },
    [configureImage],
  );

  const buildOccurrenceCaptionPatch = useCallback(
    (item: ImageDiagnostic, occKey: string, nextOverride: string | null): ImageSpecPatch => {
      const legacyGlobal = item.caption_override ?? null;
      if (legacyGlobal !== null) {
        const nextMap: Record<string, string | null> = {};
        for (const occ of item.occurrences ?? []) {
          nextMap[occ.occurrence_key] =
            occ.occurrence_key === occKey ? nextOverride : (occ.caption_override ?? legacyGlobal);
        }
        return { caption_override: null, occurrence_caption_overrides: nextMap };
      }
      return { occurrence_caption_overrides: { [occKey]: nextOverride } };
    },
    [],
  );

  // Caption commit (spec 2.7: commits on blur, Enter, selection change, close; refused keeps draft & focuses field)
  const commitCaption = useCallback(
    async (onlyKey?: string): Promise<boolean> => {
      if (captionCommitInFlightRef.current) {
        const prevOk = await captionCommitInFlightRef.current;
        if (!prevOk) return false;
      }
      if (!selected) return true;
      const keys =
        onlyKey !== undefined
          ? onlyKey in captionDraftsRef.current
            ? [onlyKey]
            : []
          : Object.keys(captionDraftsRef.current);
      if (keys.length === 0) return true;

      const targetAssetId = selected.asset_id;
      const maxChars = bounds?.image.max_caption_chars;
      const promise = (async (): Promise<boolean> => {
        for (const key of keys) {
          const draftSnapshot = captionDraftsRef.current[key];
          if (draftSnapshot === undefined) continue;
          const latest =
            storeApi.getState().images.find((img) => img.asset_id === targetAssetId) ?? selected;
          const occs = latest.occurrences ?? [];
          const isMulti = occs.length > 1;
          const nextTrimmed = draftSnapshot.trim();

          let sourceCaption: string;
          let savedCaption: string;
          let patch: ImageSpecPatch;

          if (isMulti) {
            const occ = occs.find((o) => o.occurrence_key === key);
            if (!occ) {
              if (captionDraftsRef.current[key] === draftSnapshot) {
                const copy = { ...captionDraftsRef.current };
                delete copy[key];
                captionDraftsRef.current = copy;
                setCaptionDrafts(copy);
              }
              continue;
            }
            sourceCaption = occ.source_caption ?? '';
            savedCaption = occ.caption_override ?? sourceCaption;
            const nextOverride = nextTrimmed === sourceCaption.trim() ? null : nextTrimmed;
            patch = buildOccurrenceCaptionPatch(latest, key, nextOverride);
          } else {
            const singleOcc = occs[0] ?? null;
            sourceCaption = singleOcc?.source_caption ?? latest.source_caption ?? '';
            savedCaption =
              singleOcc?.caption_override ?? latest.caption_override ?? sourceCaption;
            patch = {
              caption_override: nextTrimmed === sourceCaption.trim() ? null : nextTrimmed,
              occurrence_caption_overrides: null,
            };
          }

          if (nextTrimmed === savedCaption.trim()) {
            if (captionDraftsRef.current[key] === draftSnapshot) {
              const copy = { ...captionDraftsRef.current };
              delete copy[key];
              captionDraftsRef.current = copy;
              setCaptionDrafts(copy);
              setCaptionErrors((prev) => {
                if (!(key in prev)) return prev;
                const next = { ...prev };
                delete next[key];
                return next;
              });
            }
            continue;
          }

          if (typeof maxChars === 'number' && [...nextTrimmed].length > maxChars) {
            setCaptionErrors((prev) => ({
              ...prev,
              [key]: t('err.captionTooLong', { max: maxChars, got: [...nextTrimmed].length }),
            }));
            captionInputRefs.current[key]?.focus();
            return false;
          }

          const ok = await configureImage(targetAssetId, patch);
          if (!ok) {
            const lastErr = storeApi.getState().lastError;
            setCaptionErrors((prev) => ({
              ...prev,
              [key]: lastErr ? humanizeError(lastErr, t).message : t('images.captionNotSaved'),
            }));
            captionInputRefs.current[key]?.focus();
            return false;
          }
          if (captionDraftsRef.current[key] === draftSnapshot) {
            const copy = { ...captionDraftsRef.current };
            delete copy[key];
            captionDraftsRef.current = copy;
            setCaptionDrafts(copy);
            setCaptionErrors((prev) => {
              if (!(key in prev)) return prev;
              const next = { ...prev };
              delete next[key];
              return next;
            });
          }
        }
        return true;
      })();
      captionCommitInFlightRef.current = promise;
      try {
        return await promise;
      } finally {
        if (captionCommitInFlightRef.current === promise) {
          captionCommitInFlightRef.current = null;
        }
      }
    },
    [selected, bounds?.image.max_caption_chars, buildOccurrenceCaptionPatch, configureImage, storeApi, t],
  );

  const flushBeforeClose = useCallback(async (): Promise<boolean> => {
    const captionOk = await commitCaption();
    if (!captionOk) return false;
    if (commitTimerRef.current !== null && selected) {
      await commitPatchNow(selected.asset_id, {});
    }
    if (batchReport) {
      void discardBookAssetBatch(batchReport.batch_id);
      setBatchReport(null);
      pickedBatchFilesRef.current = null;
    }
    return true;
  }, [commitCaption, commitPatchNow, selected, batchReport, discardBookAssetBatch]);

  const selectImage = useCallback(
    async (nextAssetId: string) => {
      if (nextAssetId === selected?.asset_id) return;
      const ok = await commitCaption();
      if (!ok) return;
      if (commitTimerRef.current !== null && selected) {
        await commitPatchNow(selected.asset_id, {});
      }
      setSelectedImageAssetId(nextAssetId);
    },
    [selected, commitCaption, commitPatchNow, setSelectedImageAssetId],
  );

  // Stage view rules (spec 2.4 & phone/spec.md §2.10: Layout -> page, Crop/Tone -> image on phone)
  const handleTabChange = (nextTab: ImageControlTab) => {
    setTab(nextTab);
    setPinnedView(false);
    if (nextTab === 'crop' || (isPhone && nextTab === 'tone')) setView('image');
    else if (nextTab === 'layout') setView('page');
  };

  const handleManualViewChange = (nextView: ImageStageView) => {
    setView(nextView);
    setPinnedView(true);
  };

  const followView = (home: ImageStageView) => {
    if (!pinnedView) setView(home);
  };

  // Staging Replace All batch files / ZIP (spec 2.11 & 2.17)
  const stagePickedFiles = useCallback(
    async (files: File[]) => {
      if (files.length === 0 || !bounds) return;
      const maxFiles = bounds.image.max_batch_files;
      const maxBatchBytes = bounds.image.max_batch_input_bytes;
      const maxAssetBytes = bounds.image.max_asset_bytes;

      if (files.length > maxFiles) {
        pushToast('danger', t('errors.archiveCauseTooManyFiles'));
        return;
      }

      setBatchBusy(true);
      try {
        // Single ZIP goes unopened to core
        const first = files[0];
        const isSingleZip =
          files.length === 1 &&
          (first.name.toLowerCase().endsWith('.zip') || first.type === 'application/zip');

        let report: AssetBatchStageReport | null = null;
        if (isSingleZip) {
          if (first.size > maxBatchBytes) {
            pushToast(
              'danger',
              `${t('errors.replaceAllRefused')} ${t('errors.archiveCauseSizeLimit')}`,
            );
            return;
          }
          report = await stageBookAssetBatchZip(first);
        } else {
          let totalBytes = 0;
          const payloads: StagedBatchFilePayload[] = [];
          for (const f of files) {
            totalBytes += f.size;
            if (totalBytes > maxBatchBytes) {
              pushToast(
                'danger',
                `${t('errors.replaceAllRefused')} ${t('errors.archiveCauseSizeLimit')}`,
              );
              return;
            }
            if (f.size > maxAssetBytes) {
              // Never read bytes of a file over the per-image cap (spec 2.11).
              payloads.push({
                filename: f.name,
                mime: f.type || undefined,
                declaredSizeBytes: f.size,
              });
            } else {
              payloads.push({
                filename: f.name,
                mime: f.type || undefined,
                bytes: new Uint8Array(await f.arrayBuffer()),
                declaredSizeBytes: f.size,
              });
            }
          }
          report = await stageBookAssetBatchFiles(payloads);
        }

        if (report) {
          pickedBatchFilesRef.current = files;
          setBatchReport(report);
        }
      } finally {
        setBatchBusy(false);
      }
    },
    [bounds, pushToast, stageBookAssetBatchZip, stageBookAssetBatchFiles, t],
  );

  const handleApplyBatch = useCallback(
    async (selectedAssetIds: string[]) => {
      if (!batchReport) return;
      setBatchApplying(true);
      try {
        const res = await applyBookAssetBatch(batchReport.batch_id, {
          selectedAssetIds,
          expectedStateVersion: batchReport.state_version,
        });
        if (res.ok) {
          setBatchReport(null);
          pickedBatchFilesRef.current = null;
          return;
        }
        // If stale_preview caused rejection, refresh staging automatically from retained Files.
        if (res.code === 'stale_preview' && pickedBatchFilesRef.current) {
          await stagePickedFiles(pickedBatchFilesRef.current);
        }
      } finally {
        setBatchApplying(false);
      }
    },
    [batchReport, applyBookAssetBatch, stagePickedFiles],
  );

  const handleCloseBatchDialog = useCallback(() => {
    if (batchReport) {
      void discardBookAssetBatch(batchReport.batch_id);
    }
    setBatchReport(null);
    pickedBatchFilesRef.current = null;
  }, [batchReport, discardBookAssetBatch]);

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

  const imgBounds = bounds?.image;
  const widthBounds = imgBounds?.width_percent;
  const contrastBounds = imgBounds?.contrast;
  const brightnessBounds = imgBounds?.brightness;
  const zoomBounds = imgBounds?.zoom;

  const metrics = useMemo(
    () =>
      selected && values && widthBounds
        ? computeLiveImageMetrics(selected, values, widthBounds.max)
        : null,
    [selected, values, widthBounds],
  );

  const layout = imagePreviewLayout(volumeSettings?.layout);
  const lowDpiItems = useMemo(
    () => scopedImages.filter((i) => i.severity !== 'ok' && i.placement !== 'hidden'),
    [scopedImages],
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
      captionDraftsRef.current = {};
      setCaptionDrafts({});
      setCaptionErrors({});
      setCropHitMax(false);
    }
  }, [selected, commitCaption, cancelPendingTimer, configureImage, bounds]);

  const handleShowInView = useCallback(
    async (targetView: 'edit' | 'spread') => {
      if (!selected) return;
      const ok = await flushBeforeClose();
      if (!ok) return;
      onClose?.();
      void showImageInView(selected.asset_id, targetView, undefined, selected.page);
    },
    [selected, flushBeforeClose, onClose, showImageInView],
  );

  useImperativeHandle(
    bodyRef,
    () => ({
      flushBeforeClose,
      resetSelected,
      selectNextLowDpi,
      showInView: (targetView) => {
        void handleShowInView(targetView);
      },
    }),
    [flushBeforeClose, resetSelected, selectNextLowDpi, handleShowInView],
  );

  useEffect(() => {
    onFooterStateChange?.({
      lowDpiCount: lowDpiItems.length,
      selectedAssetId: selected?.asset_id ?? null,
      canShowInBook,
      isModified: modified,
      busy: structuralBusy || batchBusy || batchApplying,
    });
  }, [
    onFooterStateChange,
    lowDpiItems.length,
    selected?.asset_id,
    canShowInBook,
    modified,
    structuralBusy,
    batchBusy,
    batchApplying,
  ]);

  const handleActivateLink = useCallback((link: ImagePreviewLink) => {
    const ownerTab = tabForImageLink(link);
    if (ownerTab) {
      setTab(ownerTab);
    }
    const selector = IMAGE_PREVIEW_LINKS[link].selector;
    window.requestAnimationFrame(() => {
      const target = document.querySelector<HTMLElement>(selector);
      target?.focus();
    });
  }, []);

  if (scopedImages.length === 0) {
    return (
      <div className={styles.emptyState} data-testid="images-empty">
        <p>{t('images.empty')}</p>
      </div>
    );
  }
  if (!bounds || !widthBounds || !contrastBounds || !brightnessBounds || !zoomBounds || !selected || !values || !metrics) {
    return null;
  }

  const isSvg = selected.mime.toLowerCase() === 'image/svg+xml';
  const isUnreadable = !isSvg && (selected.width_px == null || selected.height_px == null);
  const isHidden = values.placement === 'hidden';
  const isPlate = values.placement === 'full_page_plate';
  const railHeld = structuralBusy || batchBusy || batchApplying;

  const occurrences = selected.occurrences ?? [];
  const isMultiOccurrence = occurrences.length > 1;
  const singleOcc = occurrences[0] ?? null;
  const sourceCaption = singleOcc?.source_caption ?? selected.source_caption ?? '';
  const savedCaption = singleOcc?.caption_override ?? selected.caption_override ?? sourceCaption;
  const singleCaptionDraft = captionDrafts[SINGLE_CAPTION_KEY];
  const shownCaption = singleCaptionDraft ?? savedCaption;
  const singleCaptionError = captionErrors[SINGLE_CAPTION_KEY] ?? null;
  const hasCaptionOverride =
    (singleOcc?.caption_override ?? selected.caption_override ?? null) !== null;

  const previewOcc = isMultiOccurrence
    ? (occurrences.find((o) => o.occurrence_key === activeOccurrenceKey) ?? occurrences[0])
    : null;
  const stageCaption = previewOcc
    ? (() => {
        const occSaved = previewOcc.caption_override ?? previewOcc.source_caption ?? '';
        const occErr = captionErrors[previewOcc.occurrence_key];
        const occShown = captionDrafts[previewOcc.occurrence_key] ?? occSaved;
        return occErr ? occSaved : occShown;
      })()
    : singleCaptionError
      ? savedCaption
      : shownCaption;
  const hasCaption = !isHidden && Boolean(stageCaption.trim());

  const tone = imageTonePreview({
    mime: selected.mime,
    grayscale: values.grayscale,
    contrast: values.contrast,
    brightness: values.brightness,
  });

  // Crop pixel readout for Crop tab
  const cropRect = computeCropRect({
    placement: values.placement,
    plateFit: values.plateFit,
    rotation: values.rotation,
    srcW: selected.width_px ?? 4,
    srcH: selected.height_px ?? 3,
    frameW: 100,
    frameH: (100 * layout.trim_height_mm) / Math.max(10, layout.trim_width_mm),
    zoom: values.zoom,
    offsetX: values.offsetX,
    offsetY: values.offsetY,
    minZoom: zoomBounds.min,
  });
  const cropPx = cropPixelDimensions(selected, values.rotation, cropRect);
  const cropModified =
    Math.abs(values.zoom - zoomBounds.default) > 0.01 ||
    Math.abs(values.offsetX) > 0.01 ||
    Math.abs(values.offsetY) > 0.01;
  const atSmallestCrop = cropHitMax || values.zoom >= zoomBounds.max - 1e-4;

  // Resolution meter geometry strictly from core-reported dpi_marks
  const capDpi = metrics.capMark?.dpi ?? null;
  const meterScale = metrics.highestMark ? metrics.highestMark.dpi * 1.5 : null;
  const meterMarks = [...metrics.marks].sort((a, b) => a.dpi - b.dpi);
  const meterFillPct =
    !isSvg && !isHidden && !isUnreadable && metrics.effectiveDpi != null && meterScale !== null && meterScale > 0
      ? Math.max(0, Math.min(100, (metrics.effectiveDpi / meterScale) * 100))
      : 0;
  const dpiBadgeTone = isHidden
    ? 'neutral'
    : isSvg
      ? 'ok'
      : metrics.severity === 'critical'
        ? 'danger'
        : metrics.severity === 'low'
          ? 'warn'
          : 'ok';
  const dpiBadgeText = isHidden
    ? t('images.placementHidden')
    : isSvg
      ? t('images.vector')
      : isUnreadable
        ? t('images.dpiLow')
        : metrics.effectiveDpi != null
          ? t('images.dpiValue', { dpi: Math.floor(metrics.effectiveDpi) })
          : t('images.dpiLow');
  const dpiBadgeTip = imageWarningHint(
    {
      ...selected,
      effective_dpi: metrics.effectiveDpi,
      effective_width_percent: metrics.printedPct,
      severity: metrics.severity,
      zoom: values.zoom,
      plate_fit: values.plateFit,
      placement: values.placement,
      cap_to_natural_size: values.capToNaturalSize,
    },
    t,
    { widthPercent: values.widthPercent },
  );

  const capDisabled = isPlate || isSvg || isHidden || isUnreadable;
  const capReason = isPlate
    ? t('images.capInlineOnly')
    : isSvg
      ? t('images.vector')
      : null;

  const cropTabNote = isUnreadable
    ? t('images.unreadable')
    : isHidden
      ? t('images.hiddenLabel')
      : atSmallestCrop
        ? t('images.cropMin')
        : null;
  const toneTabNote = isUnreadable
    ? t('images.unreadable')
    : isHidden
      ? t('images.hiddenLabel')
      : isSvg
        ? t('images.toneVector')
        : null;

  return (
    <div className={styles.studioHost}>
      <div
        className={styles.studioBody}
        data-testid="image-preview-workspace"
        aria-busy={batchBusy || batchApplying ? true : undefined}
      >
        {/* Hidden file inputs for single Replace and bulk Replace All */}
        <input
          ref={singleFileInputRef}
          type="file"
          accept={ACCEPTED_IMAGE_TYPES}
          aria-label={t('images.replaceFileAria', { name: shortAssetName(selected.asset_id) })}
          className="q-sr-only"
        data-testid="image-replace-file-input"
        onChange={(e) => {
          const file = e.currentTarget.files?.[0];
          e.currentTarget.value = '';
          if (!file || !selected) return;
          const maxAsset = bounds?.image.max_asset_bytes;
          if (typeof maxAsset === 'number' && file.size > maxAsset) {
            pushToast('danger', t('errors.imageTooLarge', { size: formatByteLimit(maxAsset, t) }));
            return;
          }
          void replaceBookAsset(selected.asset_id, file);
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
          if (files.length > 0) void stagePickedFiles(files);
        }}
      />

      {/* Left Rail (desktop/tablet) or Phone Picker Trigger + Full Sheet (§2.10) */}
      {isPhone ? (
        <>
          <button
            type="button"
            className={styles.phonePickerTrigger}
            data-testid="images-phone-picker-trigger"
            onClick={() => setPickerOpen(true)}
          >
            <span className={styles.phonePickerThumb}>
              {previewUrl ? <img src={previewUrl} alt="" /> : null}
            </span>
            <span className={styles.phonePickerText}>
              <span className={styles.phonePickerName}>
                {shortAssetName(selected.export_name || selected.asset_id)}
              </span>
              <span className={`${styles.phonePickerPos} q-mono`}>
                {formatNumber(
                  Math.max(1, scopedImages.findIndex((i) => i.asset_id === selected.asset_id) + 1),
                  0,
                )}
                /{formatNumber(scopedImages.length, 0)}
              </span>
            </span>
            <QBadge tone={dpiBadgeTone}>{dpiBadgeText}</QBadge>
            <ChevronDown size={15} aria-hidden="true" />
          </button>

          <QSheet
            open={pickerOpen}
            size="full"
            layer="modal"
            onOpenChange={setPickerOpen}
            title={t('images.openGallery')}
            testId="images-picker-sheet"
            bodyScrollable={false}
            footer={
              <div className={styles.phonePickerFooter}>
                <QButton
                  variant="secondary"
                  size="sm"
                  icon={<Download size={13} />}
                  held={railHeld}
                  title={railHeld && busyLabel ? busyLabel : t('images.downloadAllTip')}
                  testId="images-download-all"
                  onClick={() => void downloadAllBookAssetsZip()}
                >
                  {t('images.downloadAll')}
                </QButton>
                <QButton
                  variant="secondary"
                  size="sm"
                  icon={<Upload size={13} />}
                  busy={batchBusy || batchApplying}
                  held={!batchBusy && !batchApplying && structuralBusy}
                  title={railHeld && busyLabel ? busyLabel : t('images.replaceAllTip')}
                  testId="images-replace-all"
                  onClick={async () => {
                    const ok = await commitCaption();
                    if (!ok) return;
                    setPickerOpen(false);
                    replaceAllInputRef.current?.click();
                  }}
                >
                  {t('images.replaceAll')}
                </QButton>
              </div>
            }
          >
            <QWindowedList
              items={scopedImages}
              rowHeight={RAIL_PITCH_PX}
              initialHeight={440}
              role="list"
              ariaLabel={t('images.openGallery')}
              className={styles.railList}
              testId="images-rail-list"
              itemKey={(img) => img.asset_id}
              renderItem={(img) => (
                <RailCard
                  item={img}
                  selected={img.asset_id === selected.asset_id}
                  onSelect={(id) => {
                    setPickerOpen(false);
                    void selectImage(id);
                  }}
                />
              )}
            />
          </QSheet>
        </>
      ) : (
        <aside className={styles.rail} aria-label={t('images.openGallery')}>
          <div className={styles.railActions}>
            <QButton
              variant="secondary"
              size="xs"
              icon={<Download size={12} />}
              held={railHeld}
              title={railHeld && busyLabel ? busyLabel : t('images.downloadAllTip')}
              testId="images-download-all"
              className={styles.railActionBtn}
              onClick={() => void downloadAllBookAssetsZip()}
            >
              {t('images.downloadAll')}
            </QButton>
            <QButton
              variant="secondary"
              size="xs"
              icon={<Upload size={12} />}
              busy={batchBusy || batchApplying}
              held={!batchBusy && !batchApplying && structuralBusy}
              title={railHeld && busyLabel ? busyLabel : t('images.replaceAllTip')}
              testId="images-replace-all"
              className={styles.railActionBtn}
              onClick={async () => {
                const ok = await commitCaption();
                if (!ok) return;
                replaceAllInputRef.current?.click();
              }}
            >
              {t('images.replaceAll')}
            </QButton>
          </div>

          <QWindowedList
            items={scopedImages}
            rowHeight={RAIL_PITCH_PX}
            initialHeight={440}
            role="list"
            ariaLabel={t('images.openGallery')}
            className={styles.railList}
            testId="images-rail-list"
            itemKey={(img) => img.asset_id}
            renderItem={(img) => (
              <RailCard
                item={img}
                selected={img.asset_id === selected.asset_id}
                onSelect={(id) => void selectImage(id)}
              />
            )}
          />
        </aside>
      )}

      {/* Center Preview Stage */}
      <IllustrationsStage
        item={selected}
        previewUrl={previewUrl}
        pendingUrl={pendingUrl}
        values={values}
        metrics={metrics}
        bounds={bounds}
        layout={layout}
        caption={stageCaption}
        hasCaption={hasCaption}
        filterCss={showOriginal ? 'none' : tone.filter}
        toneApproximate={!showOriginal && tone.approximate}
        view={view}
        onViewChange={handleManualViewChange}
        showOriginal={showOriginal}
        onToggleOriginal={() => setShowOriginal((v) => !v)}
        inspectOpen={inspectOpen}
        onInspectOpenChange={setInspectOpen}
        linked={linked}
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
          void commitPatchNow(selected.asset_id, {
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
          scheduleStepPatch(selected.asset_id, {
            zoom: next.zoom,
            offset_x: next.offsetX,
            offset_y: next.offsetY,
          });
        }}
        onActivateLink={handleActivateLink}
      />

      {/* Phone 36px Readout Strip under pinned stage (taps scroll to Width & Resolution block) */}
      {isPhone && (
        <button
          type="button"
          className={styles.phoneReadoutStrip}
          data-testid="images-phone-readout-strip"
          onClick={() =>
            pinnedBlockRef.current?.scrollIntoView({ behavior: 'smooth', block: 'nearest' })
          }
        >
          <span className={`${styles.phoneReadoutWidth} q-mono`}>
            {isPlate
              ? t('images.placementPlateShort')
              : metrics.heldBy !== 'none' && metrics.askedPct > metrics.printedPct + 0.4
                ? `${t('images.widthPercent')} ${formatNumber(metrics.askedPct, 0)}% → ${formatNumber(metrics.printedPct, 0)}%`
                : `${t('images.widthPercent')} ${formatNumber(metrics.printedPct, 0)}%`}
          </span>
          <span className={styles.phoneReadoutMeter} aria-hidden="true">
            {!isSvg && !isHidden && !isUnreadable && (
              <span
                className={`${styles.meterFill} ${
                  metrics.severity === 'critical'
                    ? styles.meterFillDanger
                    : metrics.severity === 'low'
                      ? styles.meterFillWarn
                      : styles.meterFillOk
                }`}
                style={{ width: `${meterFillPct}%` }}
              />
            )}
          </span>
          <QBadge tone={dpiBadgeTone}>{dpiBadgeText}</QBadge>
        </button>
      )}

      {/* Right Controls Column */}
      <div
        ref={setControlsEl}
        className={styles.controlsCol}
        {...controlsHandlers}
        data-testid="images-controls-column"
      >
        {/* Row 1: Identity (40px) */}
        <div className={styles.identityRow}>
          <div className={styles.identityText}>
            <h3
              className={styles.identityName}
              data-q-tip={selected.asset_id}
              data-testid="image-selected-name"
            >
              {shortAssetName(selected.export_name || selected.asset_id)}
            </h3>
            <span className={`${styles.identityMeta} q-mono`}>
              {selected.width_px != null && selected.height_px != null
                ? `${t('images.pixelSize', {
                    width: formatNumber(selected.width_px, 0),
                    height: formatNumber(selected.height_px, 0),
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
              held={railHeld}
              testId="image-download-one"
              onClick={() => void downloadBookAsset(selected.asset_id)}
            />
            <QButton
              variant="secondary"
              size="xs"
              icon={<Upload size={13} />}
              ariaLabel={t('images.replace')}
              title={t('images.replaceTip')}
              held={railHeld}
              testId="image-replace-one"
              onClick={async () => {
                const ok = await commitCaption();
                if (!ok) return;
                singleFileInputRef.current?.click();
              }}
            />
          </div>
        </div>

        {/* Row 2 & 3: Tabs + Panel */}
        <QTabs
          value={tab}
          onChange={(v) => handleTabChange(v as ImageControlTab)}
          className={styles.controlsTabs}
        >
          <QTabsList ariaLabel={t('images.tabsLabel')}>
            <QTabsTab value="layout" testId="image-tab-layout">
              {t('images.tabLayout')}
            </QTabsTab>
            <QTabsTab value="crop" testId="image-tab-crop">
              {t('images.tabCrop')}
            </QTabsTab>
            <QTabsTab value="tone" testId="image-tab-tone">
              {t('images.tabTone')}
            </QTabsTab>
          </QTabsList>

          <div className={styles.tabPanelScroll}>
            <QTabsPanel value="layout" className={styles.tabPanel}>
              <div {...linkAttrs('placement')}>
                <QSegmentedControl<ImagePlacement>
                  label={t('images.placement')}
                  ariaLabel={t('images.placement')}
                  value={values.placement}
                  testId="image-placement-control"
                  onChange={(placement) => {
                    followView('page');
                    void commitPatchNow(selected.asset_id, { placement });
                  }}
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
                />
              </div>

              {isPlate ? (
                <div {...linkAttrs('fit')}>
                  <QSegmentedControl<PageArtworkFit>
                    label={t('images.fit')}
                    ariaLabel={t('images.fit')}
                    value={values.plateFit}
                    disabled={isUnreadable}
                    testId="image-plate-fit-control"
                    onChange={(plate_fit) => {
                      followView('page');
                      void commitPatchNow(selected.asset_id, { plate_fit });
                    }}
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
                  />
                </div>
              ) : (
                <div {...linkAttrs('align')}>
                  <QSegmentedControl<ImageAlignment>
                    label={t('images.alignment')}
                    ariaLabel={t('images.alignment')}
                    value={values.alignment}
                    disabled={isHidden || isUnreadable}
                    labels="fit"
                    testId="image-alignment-control"
                    onChange={(alignment) => {
                      followView('page');
                      void commitPatchNow(selected.asset_id, { alignment });
                    }}
                    options={[
                      { value: 'left', label: t('images.alignLeft'), icon: <AlignLeft size={13} /> },
                      {
                        value: 'center',
                        label: t('images.alignCenter'),
                        icon: <AlignCenter size={13} />,
                      },
                      {
                        value: 'right',
                        label: t('images.alignRight'),
                        icon: <AlignRight size={13} />,
                      },
                    ]}
                  />
                </div>
              )}

              {/* Caption: commit-on-blur / Enter / selection / close; no Save button */}
              <div className={styles.captionField} {...linkAttrs('caption')}>
                <div className={styles.captionLabelLine}>
                  <label
                    htmlFor={isMultiOccurrence ? `${captionInputId}-0` : captionInputId}
                    className={styles.fieldLabelText}
                  >
                    {t('images.caption')}
                  </label>
                  <span className={styles.captionReasonSlot}>
                    {isMultiOccurrence && (
                      <QBadge tone="neutral" testId="image-usage-badge">
                        {t('images.usedInPlaces', { count: formatNumber(occurrences.length, 0) })}
                      </QBadge>
                    )}
                    {!isMultiOccurrence && singleCaptionError && (
                      <span
                        id={captionErrorId}
                        className={`${styles.compactNote} ${styles.compactNoteError}`}
                        role="note"
                        tabIndex={0}
                        data-q-tip={singleCaptionError}
                        data-testid="image-caption-error"
                      >
                        {t('images.captionNotSaved')}
                      </span>
                    )}
                  </span>
                </div>
                {isMultiOccurrence ? (
                  <div className={styles.captionOccurrencesList} data-testid="image-caption-occurrences">
                    {occurrences.map((occ, idx) => {
                      const occKey = occ.occurrence_key;
                      const occSource = occ.source_caption ?? '';
                      const occSaved = occ.caption_override ?? occSource;
                      const occShown = captionDrafts[occKey] ?? occSaved;
                      const occError = captionErrors[occKey] ?? null;
                      const occHasOverride = (occ.caption_override ?? null) !== null;
                      const occInputId = `${captionInputId}-${idx}`;
                      const occErrorId = `${captionErrorId}-${idx}`;
                      const sameTitleCount = occurrences.filter(
                        (o) => o.node_title === occ.node_title,
                      ).length;
                      const baseLabel =
                        occ.node_title.trim() ||
                        t('images.occurrenceLabel', { index: formatNumber(idx + 1, 0) });
                      const occLabel =
                        sameTitleCount > 1
                          ? `${baseLabel} (${t('images.occurrenceLabel', { index: formatNumber(idx + 1, 0) })})`
                          : baseLabel;
                      return (
                        <div
                          key={occKey}
                          className={styles.captionOccurrenceRow}
                          data-occurrence-key={occKey}
                          onFocusCapture={() => setActiveOccurrenceKey(occKey)}
                        >
                          <div className={styles.captionOccurrenceMeta}>
                            <label htmlFor={occInputId} className={styles.captionOccurrenceLabel}>
                              {occLabel}
                            </label>
                            {occError && (
                              <span
                                id={occErrorId}
                                className={`${styles.compactNote} ${styles.compactNoteError}`}
                                role="note"
                                tabIndex={0}
                                data-q-tip={occError}
                                data-testid={
                                  idx === 0 ? 'image-caption-error' : `image-caption-error-${idx}`
                                }
                              >
                                {t('images.captionNotSaved')}
                              </span>
                            )}
                          </div>
                          <div className={styles.captionInputRow}>
                            <QInput
                              id={occInputId}
                              inputRef={(el) => {
                                captionInputRefs.current[occKey] = el;
                              }}
                              value={occShown}
                              placeholder={
                                occSource
                                  ? t('images.captionPlaceholderEdit')
                                  : t('images.captionPlaceholderAdd')
                              }
                              disabled={isHidden || isUnreadable}
                              invalid={occError !== null}
                              ariaLabel={`${t('images.caption')} (${occLabel})`}
                              ariaDescribedBy={occError ? occErrorId : undefined}
                              title={t('images.captionTip')}
                              testId={
                                idx === 0 ? 'image-caption-input' : `image-caption-input-${idx}`
                              }
                              className={styles.captionInputGrow}
                              onChange={(next) => {
                                followView('page');
                                setActiveOccurrenceKey(occKey);
                                captionDraftsRef.current = {
                                  ...captionDraftsRef.current,
                                  [occKey]: next,
                                };
                                setCaptionDrafts((prev) => ({ ...prev, [occKey]: next }));
                                if (occError) {
                                  setCaptionErrors((prev) => {
                                    const copy = { ...prev };
                                    delete copy[occKey];
                                    return copy;
                                  });
                                }
                              }}
                              onBlur={() => void commitCaption(occKey)}
                              onEnter={() => void commitCaption(occKey)}
                            />
                            <QButton
                              variant="secondary"
                              size="xs"
                              icon={<RotateCcw size={13} />}
                              disabled={isHidden || isUnreadable || !occHasOverride}
                              ariaLabel={`${t('images.captionReset')} (${occLabel})`}
                              title={t('images.captionResetTip')}
                              testId={
                                idx === 0 ? 'image-caption-reset' : `image-caption-reset-${idx}`
                              }
                              onClick={async () => {
                                const copy = { ...captionDraftsRef.current };
                                delete copy[occKey];
                                captionDraftsRef.current = copy;
                                setCaptionDrafts(copy);
                                setCaptionErrors((prev) => {
                                  if (!(occKey in prev)) return prev;
                                  const next = { ...prev };
                                  delete next[occKey];
                                  return next;
                                });
                                await configureImage(
                                  selected.asset_id,
                                  buildOccurrenceCaptionPatch(selected, occKey, null),
                                );
                              }}
                            />
                          </div>
                        </div>
                      );
                    })}
                  </div>
                ) : (
                  <div className={styles.captionInputRow}>
                    <QInput
                      id={captionInputId}
                      inputRef={(el) => {
                        captionInputRefs.current[SINGLE_CAPTION_KEY] = el;
                      }}
                      value={shownCaption}
                      placeholder={
                        sourceCaption
                          ? t('images.captionPlaceholderEdit')
                          : t('images.captionPlaceholderAdd')
                      }
                      disabled={isHidden || isUnreadable}
                      invalid={singleCaptionError !== null}
                      ariaLabel={t('images.caption')}
                      ariaDescribedBy={singleCaptionError ? captionErrorId : undefined}
                      title={t('images.captionTip')}
                      testId="image-caption-input"
                      className={styles.captionInputGrow}
                      onChange={(next) => {
                        followView('page');
                        captionDraftsRef.current = {
                          ...captionDraftsRef.current,
                          [SINGLE_CAPTION_KEY]: next,
                        };
                        setCaptionDrafts((prev) => ({ ...prev, [SINGLE_CAPTION_KEY]: next }));
                        if (singleCaptionError) {
                          setCaptionErrors((prev) => {
                            const copy = { ...prev };
                            delete copy[SINGLE_CAPTION_KEY];
                            return copy;
                          });
                        }
                      }}
                      onBlur={() => void commitCaption(SINGLE_CAPTION_KEY)}
                      onEnter={() => void commitCaption(SINGLE_CAPTION_KEY)}
                    />
                    <QButton
                      variant="secondary"
                      size="xs"
                      icon={<RotateCcw size={13} />}
                      disabled={isHidden || isUnreadable || !hasCaptionOverride}
                      ariaLabel={t('images.captionReset')}
                      title={t('images.captionResetTip')}
                      testId="image-caption-reset"
                      onClick={async () => {
                        const copy = { ...captionDraftsRef.current };
                        delete copy[SINGLE_CAPTION_KEY];
                        captionDraftsRef.current = copy;
                        setCaptionDrafts(copy);
                        setCaptionErrors((prev) => {
                          if (!(SINGLE_CAPTION_KEY in prev)) return prev;
                          const next = { ...prev };
                          delete next[SINGLE_CAPTION_KEY];
                          return next;
                        });
                        await configureImage(selected.asset_id, {
                          caption_override: null,
                          occurrence_caption_overrides: null,
                        });
                      }}
                    />
                  </div>
                )}
              </div>
            </QTabsPanel>

            <QTabsPanel value="crop" className={styles.tabPanel}>
              <div className={styles.inlineActionRow} {...linkAttrs('rotation')}>
                <span className={styles.rowLabel}>{t('images.rotation')}</span>
                <div className={styles.rotationGroup}>
                  <QButton
                    variant="secondary"
                    size="xs"
                    icon={<RotateCcw size={13} />}
                    disabled={isHidden || isUnreadable}
                    ariaLabel={t('images.rotateCcw')}
                    title={t('images.rotateCcw')}
                    testId="image-rotate-ccw"
                    onClick={() => {
                      followView('image');
                      void commitPatchNow(selected.asset_id, {
                        rotation: stepRotation(values.rotation, -1),
                      });
                    }}
                  />
                  <span className={`${styles.rotationAngle} q-mono`}>
                    {t('images.rotationAngle', { deg: rotationDegrees(values.rotation) })}
                  </span>
                  <QButton
                    variant="secondary"
                    size="xs"
                    icon={<RotateCw size={13} />}
                    disabled={isHidden || isUnreadable}
                    ariaLabel={t('images.rotateCw')}
                    title={t('images.rotateCw')}
                    testId="image-rotate-cw"
                    onClick={() => {
                      followView('image');
                      void commitPatchNow(selected.asset_id, {
                        rotation: stepRotation(values.rotation, 1),
                      });
                    }}
                  />
                </div>
              </div>

              <div className={styles.inlineActionRow} {...linkAttrs('crop')}>
                <span className={styles.rowLabel}>{t('images.tabCrop')}</span>
                <div className={styles.cropReadoutGroup}>
                  <span className={`${styles.cropPxReadout} q-mono`} data-testid="image-crop-px">
                    {cropPx
                      ? t('images.pixelSize', {
                          width: formatNumber(cropPx.width, 0),
                          height: formatNumber(cropPx.height, 0),
                        })
                      : ''}
                  </span>
                  <QButton
                    variant="secondary"
                    size="xs"
                    disabled={isHidden || isUnreadable || !cropModified}
                    title={t('images.cropResetTip')}
                    testId="image-crop-reset"
                    onClick={() => {
                      followView('image');
                      setCropHitMax(false);
                      void commitPatchNow(selected.asset_id, {
                        zoom: zoomBounds.default,
                        offset_x: 0,
                        offset_y: 0,
                      });
                    }}
                  >
                    {t('common.reset')}
                  </QButton>
                </div>
              </div>

              {cropTabNote && (
                <div className={styles.tabEndNote}>
                  <span className={styles.compactNote} role="note">
                    {cropTabNote}
                  </span>
                </div>
              )}
            </QTabsPanel>

            <QTabsPanel value="tone" className={styles.tabPanel}>
              <div {...linkAttrs('tone')}>
                <QSwitch
                  label={t('images.grayscale')}
                  checked={values.grayscale}
                  disabled={isSvg || isHidden || isUnreadable}
                  title={t('images.grayscaleTip')}
                  testId="image-grayscale-switch"
                  onChange={(grayscale) => void commitPatchNow(selected.asset_id, { grayscale })}
                />
              </div>

              <div {...linkAttrs('tone')}>
                <QSlider
                  label={t('images.contrast')}
                  value={values.contrast}
                  min={contrastBounds.min}
                  max={contrastBounds.max}
                  step={0.05}
                  displayValue={`${formatNumber(values.contrast, 2, 2)}×`}
                  disabled={isSvg || isHidden || isUnreadable}
                  title={t('images.contrastTip')}
                  testId="image-slider-contrast"
                  onChange={(contrast) => {
                    setDrafts((prev) => ({ ...prev, contrast }));
                    scheduleStepPatch(selected.asset_id, { contrast });
                  }}
                />
              </div>

              <div {...linkAttrs('tone')}>
                <QSlider
                  label={t('images.brightness')}
                  value={values.brightness}
                  min={brightnessBounds.min}
                  max={brightnessBounds.max}
                  step={0.05}
                  displayValue={
                    values.brightness > 0
                      ? `+${formatNumber(values.brightness, 2, 2)}`
                      : formatNumber(values.brightness, 2, 2)
                  }
                  disabled={isSvg || isHidden || isUnreadable}
                  title={t('images.brightnessTip')}
                  testId="image-slider-brightness"
                  onChange={(brightness) => {
                    setDrafts((prev) => ({ ...prev, brightness }));
                    scheduleStepPatch(selected.asset_id, { brightness });
                  }}
                />
              </div>

              {toneTabNote && (
                <div className={styles.tabEndNote}>
                  <span className={styles.compactNote} role="note">
                    {toneTabNote}
                  </span>
                </div>
              )}
            </QTabsPanel>
          </div>
        </QTabs>

        {/* Row 4: Pinned Width + Resolution Block (always visible on every tab) */}
        <div ref={pinnedBlockRef} className={styles.pinnedBlock}>
          <div {...linkAttrs('width')}>
            <WidthTrackControl
              askedPct={values.widthPercent}
              metrics={metrics}
              placement={values.placement}
              capToNaturalSize={values.capToNaturalSize}
              isSvg={isSvg}
              isUnreadable={isUnreadable}
              widthBounds={widthBounds}
              disabled={isPlate || isHidden || isUnreadable}
              linkedCap={linked === 'cap'}
              onDraft={(pct) => setDrafts((prev) => ({ ...prev, width_percent: pct }))}
              onCommit={(pct) => void commitPatchNow(selected.asset_id, { width_percent: pct })}
              onStepCommit={(pct) => scheduleStepPatch(selected.asset_id, { width_percent: pct })}
            />
          </div>

          <div className={styles.resolutionBlock} {...linkAttrs('cap')}>
            <div className={styles.resolutionHead}>
              <QSectionHeading>{t('images.resolution')}</QSectionHeading>
              <span
                role="note"
                tabIndex={dpiBadgeTip ? 0 : undefined}
                data-q-tip={dpiBadgeTip ?? undefined}
                data-tip-place="above"
                className={styles.dpiBadgeWrap}
                data-testid="image-dpi-badge"
              >
                <QBadge tone={dpiBadgeTone}>{dpiBadgeText}</QBadge>
              </span>
            </div>

            {/* DPI meter drawn strictly from limits.dpi_marks */}
            <div
              className={styles.meterWrap}
              role="img"
              aria-label={t('images.resolution')}
              data-empty={isSvg || isHidden || isUnreadable ? '' : undefined}
            >
              <div className={styles.meterTrack}>
                {meterMarks.length > 0 && meterScale !== null && meterScale > 0 && (
                  <>
                    <span
                      className={styles.meterZoneDanger}
                      style={{
                        insetInlineStart: '0%',
                        width: `${(meterMarks[0].dpi / meterScale) * 100}%`,
                      }}
                    />
                    {meterMarks.length > 1 && (
                      <span
                        className={styles.meterZoneWarn}
                        style={{
                          insetInlineStart: `${(meterMarks[0].dpi / meterScale) * 100}%`,
                          width: `${((meterMarks[meterMarks.length - 1].dpi - meterMarks[0].dpi) / meterScale) * 100}%`,
                        }}
                      />
                    )}
                    <span
                      className={styles.meterZoneOk}
                      style={{
                        insetInlineStart: `${(meterMarks[meterMarks.length - 1].dpi / meterScale) * 100}%`,
                        width: `${Math.max(0, 100 - (meterMarks[meterMarks.length - 1].dpi / meterScale) * 100)}%`,
                      }}
                    />
                  </>
                )}

                {!isSvg && !isHidden && !isUnreadable && (
                  <span
                    className={`${styles.meterFill} ${
                      metrics.severity === 'critical'
                        ? styles.meterFillDanger
                        : metrics.severity === 'low'
                          ? styles.meterFillWarn
                          : styles.meterFillOk
                    }`}
                    style={{ width: `${meterFillPct}%` }}
                  />
                )}

                {!isSvg &&
                  !isHidden &&
                  !isUnreadable &&
                  meterScale !== null &&
                  meterScale > 0 &&
                  meterMarks.map((m) => (
                    <span
                      key={m.dpi}
                      className={`${styles.meterTick} ${
                        m.is_cap && metrics.heldBy === 'natural_dpi' ? styles.meterTickAccent : ''
                      }`}
                      style={{ insetInlineStart: `${(m.dpi / meterScale) * 100}%` }}
                    />
                  ))}
              </div>
              <div className={styles.meterNumerals} aria-hidden="true">
                {!isSvg &&
                  !isHidden &&
                  !isUnreadable &&
                  meterScale !== null &&
                  meterScale > 0 &&
                  meterMarks.map((m) => (
                    <span
                      key={m.dpi}
                      className={`${styles.meterNumeral} q-mono`}
                      style={{ insetInlineStart: `${(m.dpi / meterScale) * 100}%` }}
                    >
                      {m.dpi}
                    </span>
                  ))}
              </div>
            </div>

            <div className={styles.capSwitchRow}>
              <QSwitch
                label={capDpi !== null ? t('images.capNatural', { dpi: capDpi }) : t('images.resolution')}
                checked={values.capToNaturalSize}
                disabled={capDisabled || capDpi === null}
                title={capDpi !== null ? t('images.capNaturalTip', { dpi: capDpi }) : undefined}
                ariaDescribedBy={capReason ? capReasonId : undefined}
                testId="image-cap-natural-switch"
                onChange={(cap_to_natural_size) =>
                  void commitPatchNow(selected.asset_id, { cap_to_natural_size })
                }
              />
              {capReason && (
                <span id={capReasonId} className={styles.compactNote} role="note">
                  {capReason}
                </span>
              )}
              {dpiBadgeTip && (
                <span className={styles.compactNote} role="note" data-testid="image-dpi-hint">
                  {dpiBadgeTip}
                </span>
              )}
            </div>
          </div>
        </div>
      </div>

      {/* Replace All Staged Review Modal */}
      <ReplaceAllDialog
        report={batchReport}
        bounds={bounds}
        applying={batchApplying}
        onClose={handleCloseBatchDialog}
        onApply={handleApplyBatch}
        onDownloadAll={() => void downloadAllBookAssetsZip()}
      />
      </div>
    </div>
  );
}
