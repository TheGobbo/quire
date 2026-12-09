import type {
  ImageAlignment,
  ImageBounds,
  ImageDiagnostic,
  ImagePlacement,
  ImageSpecPatch,
  PageArtworkFit,
} from '@/client/types';
import { formatByteLimit } from '@/client/humanizeError';
import {
  type ImagePreviewLayout,
  rotationDegrees,
  stepRotation,
} from '@/features/panels/artworkFraming';
import { shortAssetName } from '@/features/panels/assetNames';
import { useI18n } from '@/i18n';
import {
  previewLinkAttrs,
  QButton,
  QSegmentedControl,
  QSlider,
  QSwitch,
  QTabs,
  QTabsList,
  QTabsPanel,
  QTabsTab,
} from '@/ui';
import { AlignCenter, AlignLeft, AlignRight, Download, RotateCcw, RotateCw, Upload } from '@/ui/icons';
import {
  computeCropRect,
  cropPixelDimensions,
  type ImageControlTab,
  type ImageDrafts,
  type ImagePreviewLink,
  type ImageSpecValues,
  type ImageStageView,
  type LiveImageMetrics,
} from './illustrationsModel';
import { IllustrationsCaptionField } from './IllustrationsCaptionField';
import { type ImageDpiBadge, type ImageReadoutFlags, ResolutionBlock } from './IllustrationsResolution';
import type { IllustrationCaptions } from './useIllustrationCaptions';
import { WidthTrackControl } from './WidthTrackControl';
import styles from './Illustrations.module.css';

const linkAttrs = previewLinkAttrs<ImagePreviewLink>;

export interface IllustrationsControlsProps {
  item: ImageDiagnostic;
  values: ImageSpecValues;
  metrics: LiveImageMetrics;
  imageBounds: ImageBounds;
  layout: ImagePreviewLayout;
  flags: ImageReadoutFlags;
  isPlate: boolean;
  dpiBadge: ImageDpiBadge;
  cropHitMax: boolean;
  tab: ImageControlTab;
  onTabChange: (tab: ImageControlTab) => void;
  linked: ImagePreviewLink | null;
  controlsRef: (el: HTMLDivElement | null) => void;
  controlsHandlers: React.HTMLAttributes<HTMLDivElement>;
  pinnedBlockRef: React.RefObject<HTMLDivElement | null>;
  /** Holds per-image file actions while a structural edit or batch runs. */
  held: boolean;
  captions: IllustrationCaptions;
  /** Moves the stage to `home` unless the user pinned a view. */
  onFollowView: (home: ImageStageView) => void;
  onCommit: (patch: ImageSpecPatch) => void;
  onStepCommit: (patch: ImageSpecPatch) => void;
  onDraft: (drafts: ImageDrafts) => void;
  onCropHitMaxChange: (hitMax: boolean) => void;
  onDownload: () => void;
  onReplace: () => void;
}

/**
 * Right controls column: identity row with per-image download and replace, the Layout, Crop, and
 * Tone tabs, and the pinned Width and Resolution block shown on every tab.
 */
export function IllustrationsControls({
  item,
  values,
  metrics,
  imageBounds,
  layout,
  flags,
  isPlate,
  dpiBadge,
  cropHitMax,
  tab,
  onTabChange,
  linked,
  controlsRef,
  controlsHandlers,
  pinnedBlockRef,
  held,
  captions,
  onFollowView,
  onCommit,
  onStepCommit,
  onDraft,
  onCropHitMaxChange,
  onDownload,
  onReplace,
}: IllustrationsControlsProps) {
  const { t, formatNumber } = useI18n();
  const { isSvg, isHidden, isUnreadable } = flags;
  const {
    width_percent: widthBounds,
    contrast: contrastBounds,
    brightness: brightnessBounds,
    zoom: zoomBounds,
  } = imageBounds;

  // Crop pixel readout for Crop tab
  const cropRect = computeCropRect({
    placement: values.placement,
    plateFit: values.plateFit,
    rotation: values.rotation,
    srcW: item.width_px ?? 4,
    srcH: item.height_px ?? 3,
    frameW: 100,
    frameH: (100 * layout.trim_height_mm) / Math.max(10, layout.trim_width_mm),
    zoom: values.zoom,
    offsetX: values.offsetX,
    offsetY: values.offsetY,
    minZoom: zoomBounds.min,
  });
  const cropPx = cropPixelDimensions(item, values.rotation, cropRect);
  const cropModified =
    Math.abs(values.zoom - zoomBounds.default) > 0.01 ||
    Math.abs(values.offsetX) > 0.01 ||
    Math.abs(values.offsetY) > 0.01;
  const atSmallestCrop = cropHitMax || values.zoom >= zoomBounds.max - 1e-4;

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
    <div
      ref={controlsRef}
      className={styles.controlsCol}
      {...controlsHandlers}
      data-testid="images-controls-column"
    >
      {/* Row 1: Identity (40px) */}
      <div className={styles.identityRow}>
        <div className={styles.identityText}>
          <h3 className={styles.identityName} data-q-tip={item.asset_id} data-testid="image-selected-name">
            {shortAssetName(item.export_name || item.asset_id)}
          </h3>
          <span className={`${styles.identityMeta} q-mono`}>
            {item.width_px != null && item.height_px != null
              ? `${t('images.pixelSize', {
                  width: formatNumber(item.width_px, 0),
                  height: formatNumber(item.height_px, 0),
                })} · ${formatByteLimit(item.size_bytes, t)}`
              : formatByteLimit(item.size_bytes, t)}
          </span>
        </div>
        <div className={styles.identityActions}>
          <QButton
            variant="secondary"
            size="xs"
            icon={<Download size={13} />}
            ariaLabel={t('images.download')}
            title={t('images.downloadTip')}
            held={held}
            testId="image-download-one"
            onClick={onDownload}
          />
          <QButton
            variant="secondary"
            size="xs"
            icon={<Upload size={13} />}
            ariaLabel={t('images.replace')}
            title={t('images.replaceTip')}
            held={held}
            testId="image-replace-one"
            onClick={onReplace}
          />
        </div>
      </div>

      {/* Row 2 & 3: Tabs + Panel */}
      <QTabs
        value={tab}
        onChange={(v) => onTabChange(v as ImageControlTab)}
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
                  onFollowView('page');
                  onCommit({ placement });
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
                    onFollowView('page');
                    onCommit({ plate_fit });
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
                    onFollowView('page');
                    onCommit({ alignment });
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

            <IllustrationsCaptionField
              item={item}
              captions={captions}
              disabled={isHidden || isUnreadable}
              onEdit={() => onFollowView('page')}
            />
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
                    onFollowView('image');
                    onCommit({ rotation: stepRotation(values.rotation, -1) });
                  }}
                />
                <span className={`${styles.rotationAngle} q-mono`} data-testid="image-rotation-value">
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
                    onFollowView('image');
                    onCommit({ rotation: stepRotation(values.rotation, 1) });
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
                    onFollowView('image');
                    onCropHitMaxChange(false);
                    onCommit({ zoom: zoomBounds.default, offset_x: 0, offset_y: 0 });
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
                onChange={(grayscale) => onCommit({ grayscale })}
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
                  onDraft({ contrast });
                  onStepCommit({ contrast });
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
                  onDraft({ brightness });
                  onStepCommit({ brightness });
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
            onDraft={(pct) => onDraft({ width_percent: pct })}
            onCommit={(pct) => onCommit({ width_percent: pct })}
            onStepCommit={(pct) => onStepCommit({ width_percent: pct })}
          />
        </div>

        <ResolutionBlock
          item={item}
          values={values}
          metrics={metrics}
          flags={flags}
          isPlate={isPlate}
          dpiBadge={dpiBadge}
          onCommit={onCommit}
        />
      </div>
    </div>
  );
}
