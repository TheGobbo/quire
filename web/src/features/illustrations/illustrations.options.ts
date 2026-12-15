import { createElement, type ReactNode } from 'react';
import type {
  ImageAlignment,
  ImageBounds,
  ImageDiagnostic,
  ImagePlacement,
  ImageSpecPatch,
  PageArtworkFit,
} from '@/client/types';
import {
  type ImagePreviewLayout,
  rotationDegrees,
  stepRotation,
} from '@/features/panels/artworkFraming';
import type { I18nContextValue, Translate } from '@/i18n';
import { type OptionsFieldDef, type OptionsSectionDef, QButton } from '@/ui';
import { RotateCcw, RotateCw } from '@/ui/icons';
import {
  computeCropRect,
  cropDefaults,
  isCropModified,
  cropPixelDimensions,
  type ImageDrafts,
  type ImagePreviewLink,
  type ImageReadoutFlags,
  type ImageSpecValues,
  type ImageStageView,
  type LiveImageMetrics,
} from './illustrationsModel';
import { IllustrationsCaptionField } from './IllustrationsCaptionField';
import type { IllustrationCaptions } from './useIllustrationCaptions';
import styles from './Illustrations.module.css';

export interface IllustrationsOptionsContext {
  item: ImageDiagnostic;
  values: ImageSpecValues;
  imageBounds: ImageBounds;
  layout: ImagePreviewLayout;
  plateFrame?: LiveImageMetrics['plateFrame'];
  flags: ImageReadoutFlags;
  /** The last crop drag or step tried to shrink the frame past the largest zoom. */
  cropHitMax: boolean;
  /** Live DPI at the current crop/width. An explicit null means this use has no reading. */
  effectiveDpi?: number | null;
  captions: IllustrationCaptions;
  t: Translate;
  formatNumber: I18nContextValue['formatNumber'];
  /** Moves the stage to `home` unless the user picked a view by hand. */
  onFollowView: (home: ImageStageView) => void;
  onCommit: (patch: ImageSpecPatch) => void;
  /** Queues a keyboard or slider step patch on the shared debounce. */
  onStepCommit: (patch: ImageSpecPatch) => void;
  onDraft: (drafts: ImageDrafts) => void;
  onCropHitMaxChange: (hitMax: boolean) => void;
  /** The zoned Width track; the dialog owns its drafts and hover links. */
  widthTrack: ReactNode;
  /** The Resolution meter and the natural-size cap switch. */
  resolution: ReactNode;
  /** The DPI badge, echoed beside the crop size: cropping changes the resolution too. */
  dpiBadge: ReactNode;
}

export type IllustrationsSection = OptionsSectionDef<
  ImageSpecValues,
  ImagePreviewLink,
  ImageStageView
>;
type IllustrationsField = OptionsFieldDef<ImageSpecValues, ImagePreviewLink, ImageStageView>;

const TONE_STEP = 0.05;

/**
 * Illustrations sections for `QOptionsDialog`, one per stage view: `Page` holds what places the
 * picture on the page (placement, width, resolution, caption) and `Image` what changes the
 * picture itself (crop and tone). Every control applies live; Tone sliders bind
 * `ContractBounds.image` through `boundKey`. A group whose controls are off dims them once and
 * says why once.
 */
export function buildIllustrationsSections(
  ctx: IllustrationsOptionsContext,
): readonly IllustrationsSection[] {
  const {
    item,
    values,
    imageBounds,
    layout,
    flags,
    cropHitMax,
    effectiveDpi,
    captions,
    t,
    formatNumber,
    onFollowView,
    onCommit,
    onStepCommit,
    onDraft,
    onCropHitMaxChange,
    widthTrack,
    resolution,
    dpiBadge,
  } = ctx;
  const { isSvg, isHidden, isUnreadable } = flags;
  const zoomBounds = imageBounds.zoom;

  // A hidden or unreadable image turns off alignment, caption, crop, and tone. The stage already
  // marks it, so Page dims without a sentence; the Crop and Tone groups say why.
  const layoutOff = isHidden || isUnreadable;
  const offReason = isUnreadable
    ? t(item.raster_overflow ? 'images.statusTooLarge' : 'images.unreadable')
    : isHidden
      ? t('images.hiddenLabel')
      : null;

  const cropRect = computeCropRect({
    placement: values.placement,
    plateFit: values.plateFit,
    rotation: values.rotation,
    srcW: item.width_px ?? item.limits?.svg_viewport?.[0] ?? 4,
    srcH: item.height_px ?? item.limits?.svg_viewport?.[1] ?? 3,
    layout,
    plateFrame: ctx.plateFrame,
    caption: captions.stageCaption,
    zoom: values.zoom,
    offsetX: values.offsetX,
    offsetY: values.offsetY,
    minZoom: zoomBounds.min,
  });
  const cropPx = cropPixelDimensions(item, values.rotation, cropRect);
  const cropModified = isCropModified(values, imageBounds);
  const atSmallestCrop = cropHitMax || values.zoom >= zoomBounds.max - 1e-4;
  const toneReason = offReason ?? (isSvg ? t('images.toneVector') : null);
  const cropOff = () => layoutOff;
  const toneOff = () => Boolean(toneReason);

  const pageFields: IllustrationsField[] = [
    {
      id: 'placement',
      label: t('images.placement'),
      control: 'segment',
      part: 'placement',
      testId: 'image-placement-control',
      options: [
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
      ],
      get: (v) => v.placement,
      set: (next) => {
        onFollowView('page');
        onCommit({ placement: next as ImagePlacement });
        return {};
      },
    },
    {
      id: 'plateFit',
      label: t('images.fit'),
      control: 'segment',
      part: 'fit',
      testId: 'image-plate-fit-control',
      show: (v) => v.placement === 'full_page_plate',
      off: () => isUnreadable,
      options: [
        { value: 'margins', label: t('images.fitMargins'), title: t('images.fitMarginsTip') },
        { value: 'contain', label: t('images.fitContain'), title: t('images.fitContainTip') },
        { value: 'cover', label: t('images.fitCover'), title: t('images.fitCoverTip') },
      ],
      get: (v) => v.plateFit,
      set: (next) => {
        onFollowView('page');
        onCommit({ plate_fit: next as PageArtworkFit });
        return {};
      },
    },
    {
      id: 'alignment',
      label: t('images.alignment'),
      control: 'segment',
      part: 'align',
      testId: 'image-alignment-control',
      show: (v) => v.placement !== 'full_page_plate',
      off: () => layoutOff,
      options: [
        { value: 'left', label: t('images.alignLeft') },
        { value: 'center', label: t('images.alignCenter') },
        { value: 'right', label: t('images.alignRight') },
      ],
      get: (v) => v.alignment,
      set: (next) => {
        onFollowView('page');
        onCommit({ alignment: next as ImageAlignment });
        return {};
      },
    },
    {
      // The caption field draws its own label line: the usage badge and the refusal note sit on it.
      id: 'caption',
      ariaLabel: t('images.caption'),
      control: 'custom',
      part: 'caption',
      wide: true,
      off: () => layoutOff,
      render: ({ disabled }) =>
        createElement(IllustrationsCaptionField, {
          item,
          captions,
          disabled,
          onEdit: () => onFollowView('page'),
        }),
    },
  ];

  const cropFields: IllustrationsField[] = [
    {
      id: 'rotation',
      label: t('images.rotation'),
      control: 'custom',
      part: 'rotation',
      off: cropOff,
      render: ({ disabled }) =>
        createElement(
          'div',
          { className: styles.rotationGroup },
          createElement(QButton, {
            variant: 'secondary',
            size: 'xs',
            icon: createElement(RotateCcw, { size: 13 }),
            disabled,
            ariaLabel: t('images.rotateCcw'),
            title: t('images.rotateCcw'),
            testId: 'image-rotate-ccw',
            onClick: () => {
              onFollowView('image');
              onCommit({ rotation: stepRotation(values.rotation, -1) });
            },
          }),
          createElement(
            'span',
            {
              className: `${styles.rotationAngle} q-mono`,
              'data-testid': 'image-rotation-value',
            },
            t('images.rotationAngle', { deg: rotationDegrees(values.rotation) }),
          ),
          createElement(QButton, {
            variant: 'secondary',
            size: 'xs',
            icon: createElement(RotateCw, { size: 13 }),
            disabled,
            ariaLabel: t('images.rotateCw'),
            title: t('images.rotateCw'),
            testId: 'image-rotate-cw',
            onClick: () => {
              onFollowView('image');
              onCommit({ rotation: stepRotation(values.rotation, 1) });
            },
          }),
        ),
    },
    {
      id: 'crop',
      label: t('images.tabCrop'),
      control: 'custom',
      part: 'crop',
      off: cropOff,
      render: ({ disabled }) =>
        createElement(
          'div',
          { className: styles.cropReadoutGroup },
          createElement(
            'span',
            {
              className: `${styles.cropPxReadout} q-mono`,
              'data-testid': 'image-crop-px',
            },
            cropPx
              ? t('images.pixelSize', {
                  width: formatNumber(cropPx.width, 0),
                  height: formatNumber(cropPx.height, 0),
                })
              : '',
          ),
          createElement(
            QButton,
            {
              variant: 'secondary',
              size: 'xs',
              disabled: disabled || !cropModified,
              title: t('images.cropResetTip'),
              testId: 'image-crop-reset',
              onClick: () => {
                onFollowView('image');
                onCropHitMaxChange(false);
                onCommit(cropDefaults(imageBounds));
              },
            },
            t('common.reset'),
          ),
        ),
    },
  ];

  const toneFields: IllustrationsField[] = [
    {
      id: 'grayscale',
      label: t('images.grayscale'),
      title: t('images.grayscaleTip'),
      control: 'switch',
      part: 'tone',
      testId: 'image-grayscale-switch',
      off: toneOff,
      get: (v) => v.grayscale,
      set: (next) => {
        onCommit({ grayscale: Boolean(next) });
        return {};
      },
    },
    {
      id: 'contrast',
      boundKey: 'contrast',
      label: t('images.contrast'),
      title: t('images.contrastTip'),
      control: 'slider',
      step: TONE_STEP,
      part: 'tone',
      testId: 'image-slider-contrast',
      off: toneOff,
      displayValue: (value) => `${formatNumber(value, 2, 2)}×`,
      get: (v) => v.contrast,
      set: (next) => {
        const contrast = Number(next);
        onDraft({ contrast });
        onStepCommit({ contrast });
        return {};
      },
    },
    {
      id: 'brightness',
      boundKey: 'brightness',
      label: t('images.brightness'),
      title: t('images.brightnessTip'),
      control: 'slider',
      step: TONE_STEP,
      part: 'tone',
      testId: 'image-slider-brightness',
      off: toneOff,
      displayValue: (value) =>
        value > 0 ? `+${formatNumber(value, 2, 2)}` : formatNumber(value, 2, 2),
      get: (v) => v.brightness,
      set: (next) => {
        const brightness = Number(next);
        onDraft({ brightness });
        onStepCommit({ brightness });
        return {};
      },
    },
  ];

  const [placement, plateFit, alignment, caption] = pageFields;
  const [rotation, cropBase] = cropFields;
  const cropDpi = effectiveDpi === undefined ? item.effective_dpi : effectiveDpi;
  // Cropping to the smallest frame is allowed, so it is a note on the crop row, not an off state.
  const crop: IllustrationsField = {
    ...cropBase,
    after: () => dpiBadge,
    note: () =>
      !offReason && atSmallestCrop && cropDpi != null
        ? { text: t('images.cropMin', { dpi: Math.floor(cropDpi) }) }
        : null,
    notePlacement: 'below',
  };

  return [
    {
      id: 'page' satisfies ImageStageView,
      label: t('images.viewPage'),
      railTestId: 'image-tab-page',
      items: [
        placement,
        plateFit,
        alignment,
        {
          id: 'width',
          ariaLabel: t('images.widthPercent'),
          control: 'custom',
          part: 'width',
          wide: true,
          // The track dims itself and says why it holds; a second dim here would stack.
          render: () => widthTrack,
        },
        {
          id: 'resolution',
          ariaLabel: t('images.resolution'),
          control: 'custom',
          part: 'cap',
          show: () => !item.raster_overflow,
          wide: true,
          render: () => resolution,
        },
        caption,
      ],
    },
    {
      id: 'image' satisfies ImageStageView,
      label: t('images.viewImage'),
      railTestId: 'image-tab-image',
      items: [
        {
          kind: 'group',
          id: 'crop',
          label: t('images.tabCrop'),
          off: () => offReason ?? false,
          fields: [rotation, crop],
        },
        {
          kind: 'group',
          id: 'tone',
          label: t('images.tabTone'),
          off: () => toneReason ?? false,
          fields: toneFields,
        },
      ],
    },
  ];
}
