import { BookOpen, Download, FileText, RotateCcw, RotateCw, Upload } from '@/ui/icons';
import { type FocusEvent, type PointerEvent, useMemo, useRef } from 'react';
import type {
  ImageAlignment,
  ImageDiagnostic,
  ImagePlacement,
  ImageRotation,
  ImageSpecPatch,
  PageArtworkFit,
} from '@/client/types';
import studioStyles from '@/components/studio.module.css';
import { useI18n } from '@/i18n';
import { useStudioShallow } from '@/state/studioStore';
import {
  QButton,
  QCheckbox,
  QInput,
  QScrollCue,
  QSegmentedControl,
  QSlider,
  QSwitch,
  useVerticalScrollEdges,
} from '@/ui';
import {
  formatSignedPercent,
  type PreviewFramePlacement,
  rotationDegrees,
  stepRotation,
} from './artworkFraming';
import { pickIllustrationTargetNodeId, shortAssetName } from './assetNames';
import type { ImagePreviewLink } from './ImagePreviewStage';
import styles from './ImagesDialog.module.css';

/** The image settings on screen: each slider's live draft over the saved value. */
export interface ImageSpecValues {
  widthPercent: number;
  contrast: number;
  brightness: number;
  rotation: ImageRotation;
  alignment: ImageAlignment;
  plateFit: PageArtworkFit;
  zoom: number;
  offsetX: number;
  offsetY: number;
}

/** The settings a slider drags: shown at once as drafts, committed after a short pause. */
export type ImageSliderPatch = Pick<
  ImageSpecPatch,
  'width_percent' | 'contrast' | 'brightness' | 'zoom' | 'offset_x' | 'offset_y'
>;

/**
 * The Images dialog controls column: placement, framing, tone, caption, and the per-image file
 * and navigation actions.
 */
export function ImageControlsForm({
  item,
  values,
  capBinds,
  pan,
  caption,
  isCaptionDirty,
  onCommit,
  onSlide,
  onCaptionChange,
  onCaptionSave,
  onCaptionReset,
  guardCaptionDraft,
  requestCloseAnd,
  controlsEl,
  onControlsEl,
  linkAttrs,
  controlsHandlers,
}: {
  item: ImageDiagnostic;
  values: ImageSpecValues;
  /** The natural-size cap prints the image narrower than the width setting. */
  capBinds: boolean;
  /** Which axes the framing leaves room to pan on. */
  pan: Pick<PreviewFramePlacement, 'canPan' | 'canPanX' | 'canPanY'>;
  caption: string;
  isCaptionDirty: boolean;
  /** Applies a setting at once. */
  onCommit: (patch: ImageSpecPatch) => void;
  onSlide: (patch: ImageSliderPatch) => void;
  onCaptionChange: (next: string) => void;
  onCaptionSave: () => void;
  onCaptionReset: () => void;
  /** Runs `action` at once, or after the user agrees to discard an unsaved caption draft. */
  guardCaptionDraft: (action: () => void) => void;
  requestCloseAnd: (afterClose: () => void) => void;
  controlsEl: HTMLDivElement | null;
  onControlsEl: (el: HTMLDivElement | null) => void;
  linkAttrs: (link: ImagePreviewLink, target?: boolean) => {
    readonly 'data-link': ImagePreviewLink;
    readonly 'data-link-target': '' | undefined;
  };
  controlsHandlers: {
    onPointerDown: () => void;
    onPointerOver: (e: PointerEvent) => void;
    onPointerLeave: () => void;
    onFocus: (e: FocusEvent) => void;
    onBlur: () => void;
  };
}) {
  const { t, formatNumber } = useI18n();
  const { replaceBookAsset, downloadBookAsset, showImageInView, structure, activeVolumeId, structuralBusy } =
    useStudioShallow((s) => ({
      replaceBookAsset: s.replaceBookAsset,
      downloadBookAsset: s.downloadBookAsset,
      showImageInView: s.showImageInView,
      structure: s.structure,
      activeVolumeId: s.activeVolumeId,
      structuralBusy: s.structuralBusy,
    }));
  const replaceInputRef = useRef<HTMLInputElement | null>(null);
  const { canScrollBottom: hasMoreControls } = useVerticalScrollEdges(controlsEl);

  const targetNodeId = useMemo(() => {
    const activeVol = structure?.volumes.find((v) => v.volume_id === activeVolumeId);
    const activeIds = new Set(activeVol?.node_ids ?? []);
    return pickIllustrationTargetNodeId(item, activeIds);
  }, [item, structure, activeVolumeId]);

  const { widthPercent, contrast, brightness, rotation, alignment, plateFit, zoom, offsetX, offsetY } =
    values;
  const effectivePct = item.effective_width_percent ?? null;
  // A null override prints the source caption, a blank one hides it, any other text replaces it.
  const sourceCaption = item.source_caption ?? '';
  const savedOverride = item.caption_override ?? null;

  return (
    <div className={styles.imageControlsWrap}>
      {/* One-way hover/focus link on artwork & plateFit protects drag-to-pan and click-to-inspect lightbox. */}
      <div ref={onControlsEl} className={styles.imageControlsPane} {...controlsHandlers}>
        <div className={styles.fieldGroup} {...linkAttrs('artwork')}>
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
            onChange={(placement) => onCommit({ placement })}
          />
        </div>

        {item.placement !== 'hidden' && (
          <div className={styles.controlSection} {...linkAttrs('artwork')}>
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
                    onCommit({ rotation: stepRotation(rotation, -1) })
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
                    onCommit({ rotation: stepRotation(rotation, 1) })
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
                      onCommit({ alignment: nextAlignment })
                    }
                  />
                </div>

                {/* mirrors crates/quire-core/src/model/layout.rs (ImageSpecPatch schemars ranges) */}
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
                  onChange={(v) => onSlide({ width_percent: v })}
                />
              </>
            )}

            {item.placement === 'full_page_plate' && (
              <div className={styles.fieldGroup} {...linkAttrs('plateFit')}>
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
                  onChange={(nextFit) => onCommit({ plate_fit: nextFit })}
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
              onChange={(v) => onSlide({ zoom: Math.round(v) / 100 })}
            />

            {pan.canPan && (
              <div className={styles.offsetSection}>
                <div className={styles.offsetGrid}>
                  <QSlider
                    label={t('images.offsetX')}
                    value={Math.round(offsetX * 100)}
                    min={-100}
                    max={100}
                    step={5}
                    disabled={!pan.canPanX}
                    displayValue={formatSignedPercent(offsetX)}
                    title={t('images.offsetXTip')}
                    testId="image-slider-offset-x"
                    onChange={(v) => onSlide({ offset_x: Math.round(v) / 100 })}
                  />
                  <QSlider
                    label={t('images.offsetY')}
                    value={Math.round(offsetY * 100)}
                    min={-100}
                    max={100}
                    step={5}
                    disabled={!pan.canPanY}
                    displayValue={formatSignedPercent(offsetY)}
                    title={t('images.offsetYTip')}
                    testId="image-slider-offset-y"
                    onChange={(v) => onSlide({ offset_y: Math.round(v) / 100 })}
                  />
                </div>
                <span className={styles.panHint}>{t('images.dragToPanHint')}</span>
              </div>
            )}
          </div>
        )}

        <div className={styles.controlSection} {...linkAttrs('artwork')}>
          <h3 className={studioStyles.optSectionTitle}>{t('images.sectionTone')}</h3>

          <QSwitch
            label={t('images.grayscale')}
            checked={item.grayscale}
            title={t('images.grayscaleTip')}
            onChange={(grayscale) => onCommit({ grayscale })}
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
            onChange={(v) => onSlide({ contrast: v })}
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
            onChange={(v) => onSlide({ brightness: v })}
          />

          <QCheckbox
            label={t('images.capNatural')}
            checked={item.cap_to_natural_size}
            title={t('images.capNaturalTip')}
            onChange={(cap_to_natural_size) =>
              onCommit({ cap_to_natural_size })
            }
          />
        </div>

        <div className={styles.controlSection} {...linkAttrs('caption', true)}>
          <form
            className={styles.captionRow}
            onSubmit={(e) => {
              e.preventDefault();
              onCaptionSave();
            }}
          >
            <QInput
              label={t('images.caption')}
              value={caption}
              onChange={onCaptionChange}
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
              onClick={onCaptionReset}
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
                  onClick={() => guardCaptionDraft(() => replaceInputRef.current?.click())}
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
  );
}
