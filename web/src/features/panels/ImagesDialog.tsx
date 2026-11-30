import { RotateCcw, ZoomIn } from '@/ui/icons';
import { useEffect, useRef, useState } from 'react';
import type { ImageDiagnostic, ImagePlacement, ImageSpecPatch } from '@/client/types';
import studioStyles from '@/components/studio.module.css';
import { shortAssetName } from './assetNames';
import styles from './ImagesDialog.module.css';
import { CanvasPill, ZoomControls } from '@/features/canvas/CanvasPill';
import { fitScale, useElementSize, useFitZoom } from '@/features/canvas/canvasHooks';
import { useDirtyGuard, useReportDirty } from '@/features/useDirtyGuard';
import { useI18n } from '@/i18n';
import { useStudio } from '@/state/studioStore';
import {
  QBadge,
  QButton,
  QCheckbox,
  QDialog,
  QInput,
  QLightbox,
  QSegmentedControl,
  QSlider,
  QSwitch,
} from '@/ui';

/** `ImageSpec::default().width_percent` in quire-core. */
const DEFAULT_WIDTH_PERCENT = 85;

function useAssetObjectUrl(assetId: string | null): string | null {
  const { client } = useStudio();
  const [url, setUrl] = useState<string | null>(null);

  useEffect(() => {
    if (!client || !assetId) {
      return;
    }
    let active = true;
    let objectUrl: string | null = null;
    (async () => {
      try {
        const bin = await client.getAssetBytes(assetId);
        if (!active) return;
        const blob = new Blob([bin.bytes as BlobPart], { type: bin.mime });
        objectUrl = URL.createObjectURL(blob);
        setUrl(objectUrl);
      } catch {
        if (active) setUrl(null);
      }
    })();
    return () => {
      active = false;
      if (objectUrl) URL.revokeObjectURL(objectUrl);
    };
  }, [client, assetId]);

  return assetId ? url : null;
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
          }}
        />
      ) : (
        <span className={styles.imageRailThumb} aria-hidden="true" />
      )}
      <span className={styles.imageRailMeta}>
        <span className={styles.imageRailName} title={item.asset_id}>
          {shortAssetName(item.asset_id)}
        </span>
        <span className={styles.imageRailSub}>
          <QBadge tone={tone} testId={`image-dpi-${item.asset_id}`}>
            {item.effective_dpi
              ? t('images.dpiValue', { dpi: Math.floor(item.effective_dpi) })
              : item.severity}
          </QBadge>
          {item.placement === 'hidden' && <span>{t('images.placementHidden')}</span>}
          {item.placement === 'full_page_plate' && <span>{t('images.placementPlateShort')}</span>}
        </span>
      </span>
    </button>
  );
}

function ImageInspectorPane({
  item,
  onDirtyChange,
}: {
  item: ImageDiagnostic;
  onDirtyChange: (dirty: boolean) => void;
}) {
  const { t } = useI18n();
  const { configureImage, volumeSettings } = useStudio();
  const previewUrl = useAssetObjectUrl(item.asset_id);

  // Instant local drafts keep sliders buttery 60fps; commits coalesce onto the engine.
  const [draftWidth, setDraftWidth] = useState<number | null>(null);
  const [draftContrast, setDraftContrast] = useState<number | null>(null);
  const [draftBrightness, setDraftBrightness] = useState<number | null>(null);
  const [captionDraft, setCaptionDraft] = useState<string | null>(null);
  const [showOriginal, setShowOriginal] = useState(false);
  const [inspectOpen, setInspectOpen] = useState(false);
  const [inspectActualSize, setInspectActualSize] = useState(false);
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

  const cancelPendingPatch = () => {
    if (commitTimerRef.current !== null) window.clearTimeout(commitTimerRef.current);
    commitTimerRef.current = null;
    pendingPatchRef.current = {};
    editSeqRef.current += 1;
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
        setDraftWidth(null);
        setDraftContrast(null);
        setDraftBrightness(null);
      });
    }, 180);
  };

  const widthPercent = draftWidth ?? item.width_percent;
  const contrast = draftContrast ?? item.contrast;
  const brightness = draftBrightness ?? item.brightness;
  // A null override prints the source caption, a blank one hides it, any other text replaces it.
  const sourceCaption = item.source_caption ?? '';
  const savedOverride = item.caption_override ?? null;
  const savedCaption = savedOverride ?? sourceCaption;
  const caption = captionDraft ?? savedCaption;
  const isCaptionDirty = caption.trim() !== savedCaption.trim();
  useReportDirty(isCaptionDirty, onDirtyChange);

  const saveCaption = async () => {
    if (!isCaptionDirty) return;
    const next = caption.trim();
    await configureImage(item.asset_id, {
      caption_override: next === sourceCaption.trim() ? null : next,
    });
    setCaptionDraft(null);
  };

  const restoreSourceCaption = async () => {
    await configureImage(item.asset_id, { caption_override: null });
    setCaptionDraft(null);
  };

  const layout = volumeSettings?.layout;
  const trimWmm = layout?.trim_width_mm ?? 148;
  const trimHmm = layout?.trim_height_mm ?? 210;
  const pagePt = { width: (trimWmm * 72) / 25.4, height: (trimHmm * 72) / 25.4 };
  const stagePad = { top: 16, inline: 16, bottom: 52 };
  const scale = fitScale(stageSize, pagePt, stagePad, zoomState.zoom, zoomState.mode);
  const baseScale = fitScale(stageSize, pagePt, stagePad, 1, 'spread');
  const relativeZoom = baseScale > 0 ? scale / baseScale : 1;
  const mockW = scale > 0 ? Math.round(pagePt.width * scale) : 260;
  const mockH = scale > 0 ? Math.round(pagePt.height * scale) : Math.round((260 * trimHmm) / trimWmm);

  // The core reports the printed width after the natural-size cap and the height budget. While
  // dragging, a capped image keeps that ceiling so the preview never grows past what prints.
  const effectivePct = item.effective_width_percent ?? null;
  const capBinds =
    item.cap_to_natural_size && effectivePct != null && effectivePct < item.width_percent - 0.5;
  const visualWidthPct =
    item.placement === 'full_page_plate'
      ? 100
      : draftWidth !== null
        ? Math.max(12, capBinds ? Math.min(draftWidth, effectivePct) : draftWidth)
        : Math.max(12, Math.min(100, effectivePct ?? widthPercent));
  const showCappedHint =
    item.placement === 'inline' &&
    item.severity === 'low' &&
    item.cap_to_natural_size &&
    effectivePct != null &&
    widthPercent > effectivePct + 0.5;

  const filterCss = showOriginal
    ? 'none'
    : item.grayscale
      ? `grayscale(1) contrast(${contrast}) brightness(${1 + brightness})`
      : `contrast(${contrast}) brightness(${1 + brightness})`;

  const severityTone =
    item.severity === 'critical' ? 'danger' : item.severity === 'low' ? 'warn' : 'ok';
  const severityLabel =
    item.severity === 'critical'
      ? t('images.dpiCritical')
      : item.severity === 'low'
        ? t('images.dpiLow')
        : t('images.dpiOk');

  const isModified =
    item.placement !== 'inline' ||
    item.grayscale ||
    Math.abs(contrast - 1) > 0.01 ||
    Math.abs(brightness) > 0.01 ||
    widthPercent !== DEFAULT_WIDTH_PERCENT ||
    !item.cap_to_natural_size ||
    savedOverride !== null;

  const resetDefaults = async () => {
    cancelPendingPatch();
    setDraftWidth(null);
    setDraftContrast(null);
    setDraftBrightness(null);
    setCaptionDraft(null);
    await configureImage(item.asset_id, {
      placement: 'inline',
      grayscale: false,
      contrast: 1.0,
      brightness: 0.0,
      width_percent: DEFAULT_WIDTH_PERCENT,
      cap_to_natural_size: true,
      caption_override: null,
    });
  };

  return (
    <div className={styles.imageWorkspace} data-testid="image-preview-workspace">
      <div className={styles.imageStagePane}>
        <div className={styles.imageStageTop}>
          <div className={studioStyles.ribbonRow}>
            <strong className={styles.imageTitle} title={item.asset_id}>
              {shortAssetName(item.asset_id)}
            </strong>
            <QBadge tone={severityTone}>
              {item.effective_dpi ? `${Math.floor(item.effective_dpi)} DPI` : severityLabel}
            </QBadge>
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

        {/* Live zoomable book page mockup showing real placement, scale, filter, and caption */}
        <div className={styles.imageStageShell} ref={stageRef} data-agent-watch="">
          <div className={styles.imagePageStage}>
            <div
              className={`${styles.imageMockPage} ${
                item.placement === 'full_page_plate' ? styles.imageMockPlate : ''
              }`}
              style={{ width: mockW, height: mockH }}
              data-testid="image-page-preview"
              data-placement={item.placement}
            >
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
                style={{ width: `${visualWidthPct}%` }}
              >
                {previewUrl ? (
                  <img
                    src={previewUrl}
                    alt={caption.trim() || shortAssetName(item.asset_id)}
                    className={styles.imagePreviewImg}
                    style={{ filter: filterCss }}
                    data-testid="image-live-preview"
                    title={t('images.inspectOriginalTip')}
                    onClick={() => setInspectOpen(true)}
                  />
                ) : (
                  <div className={styles.imagePreviewPlaceholder}>{item.mime}</div>
                )}
                {item.placement === 'hidden' && (
                  <span className={styles.mockHiddenBadge}>{t('images.hiddenLabel')}</span>
                )}
              </div>
              {item.placement !== 'hidden' && caption.trim() && (
                <span
                  className={styles.mockCaption}
                  style={{ fontSize: `${Math.max(7, 8.5 * scale)}px` }}
                  data-testid="image-preview-caption"
                >
                  {caption.trim()}
                </span>
              )}

              {item.placement === 'inline' && (
                <div className={styles.mockLines} aria-hidden="true">
                  <span style={{ width: '92%' }} />
                  <span style={{ width: '100%' }} />
                  <span style={{ width: '88%' }} />
                </div>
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

        {item.severity !== 'ok' && item.placement !== 'hidden' && (
          <div className={styles.imageDpiHint}>
            {item.placement !== 'inline'
              ? // Width % is inline-only, so these hints never name it.
                item.severity === 'critical'
                ? t('images.dpiHintCriticalFixed')
                : t('images.dpiHintLowFixed')
              : item.severity === 'critical'
                ? t('images.dpiHintCritical')
                : showCappedHint
                  ? t('images.dpiHintBorderlineCapped', {
                      pct: Math.floor(effectivePct ?? widthPercent),
                      dpi: Math.floor(item.effective_dpi ?? 150),
                    })
                  : item.cap_to_natural_size
                    ? t('images.dpiHintBorderline')
                    : t('images.dpiHintLow')}
          </div>
        )}
      </div>

      <div className={styles.imageControlsPane}>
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
            onChange={(placement) => void configureImage(item.asset_id, { placement })}
          />
        </div>

        <QSwitch
          label={t('images.grayscale')}
          checked={item.grayscale}
          title={t('images.grayscaleTip')}
          onChange={(grayscale) => void configureImage(item.asset_id, { grayscale })}
        />

        <QSlider
          label={t('images.widthPercent')}
          value={widthPercent}
          min={5}
          max={100}
          step={5}
          disabled={item.placement !== 'inline'}
          displayValue={`${widthPercent}%`}
          title={t('images.widthPercentTip')}
          testId="image-slider-width"
          onChange={(v) => {
            setDraftWidth(v);
            schedulePatch({ width_percent: v });
          }}
        />

        <QSlider
          label={t('images.contrast')}
          value={contrast}
          min={0.1}
          max={5.0}
          step={0.05}
          displayValue={`${contrast.toFixed(2)}×`}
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
          displayValue={brightness >= 0 ? `+${brightness.toFixed(2)}` : brightness.toFixed(2)}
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
            void configureImage(item.asset_id, { cap_to_natural_size })
          }
        />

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
            onChange={setCaptionDraft}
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
  } = useStudio();

  const activeItem =
    images.find((i) => i.asset_id === selectedImageAssetId) ?? images[0] ?? null;
  // The inspector pane owns the caption draft; it unmounts on close or image switch, dropping it.
  const [captionDirty, setCaptionDirty] = useState(false);
  const dirtyGuard = useDirtyGuard(captionDirty);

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
      {images.length === 0 ? (
        <div style={{ color: 'var(--q-ink-muted)', fontSize: 'var(--q-text-sm)' }}>
          {t('images.empty')}
        </div>
      ) : (
        <div className={styles.imagesStudio}>
          <div className={styles.imageRail} role="list" aria-label={t('images.openGallery')}>
            {images.map((item) => (
              <FilmstripItem
                key={item.asset_id}
                item={item}
                selected={activeItem?.asset_id === item.asset_id}
                onSelect={() => setSelectedImageAssetId(item.asset_id)}
              />
            ))}
          </div>
          {activeItem && <ImageInspectorPane
              key={activeItem.asset_id}
              item={activeItem}
              onDirtyChange={setCaptionDirty}
            />}
        </div>
      )}
    </QDialog>
  );
}
