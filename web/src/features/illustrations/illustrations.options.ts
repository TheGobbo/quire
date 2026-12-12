import { createElement } from 'react';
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
import { type OptionsSectionDef, QButton, QOptionsNote } from '@/ui';
import { AlignCenter, AlignLeft, AlignRight, RotateCcw, RotateCw } from '@/ui/icons';
import {
  computeCropRect,
  cropPixelDimensions,
  type ImageControlTab,
  type ImageDrafts,
  type ImagePreviewLink,
  type ImageSpecValues,
  type ImageStageView,
} from './illustrationsModel';
import { IllustrationsCaptionField } from './IllustrationsCaptionField';
import type { ImageReadoutFlags } from './IllustrationsResolution';
import type { IllustrationCaptions } from './useIllustrationCaptions';
import styles from './Illustrations.module.css';

export interface IllustrationsOptionsContext {
  item: ImageDiagnostic;
  values: ImageSpecValues;
  imageBounds: ImageBounds;
  layout: ImagePreviewLayout;
  flags: ImageReadoutFlags;
  /** The last crop drag or step tried to shrink the frame past the largest zoom. */
  cropHitMax: boolean;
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
}

export type IllustrationsSection = OptionsSectionDef<
  ImageSpecValues,
  ImagePreviewLink,
  ImageStageView
>;

const TONE_STEP = 0.05;

function sectionNote(text: string | null) {
  return text
    ? createElement(
        'div',
        { className: styles.sectionNote },
        createElement(QOptionsNote, { note: { text } }),
      )
    : null;
}

/**
 * Illustrations sections (`Layout`, `Crop`, `Tone`) for `QOptionsDialog`. Every control applies
 * live; Tone sliders bind `ContractBounds.image` through `boundKey`. A section whose controls are
 * off dims them once and says why once, at its end.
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
    captions,
    t,
    formatNumber,
    onFollowView,
    onCommit,
    onStepCommit,
    onDraft,
    onCropHitMaxChange,
  } = ctx;
  const { isSvg, isHidden, isUnreadable } = flags;
  const zoomBounds = imageBounds.zoom;

  // A hidden or unreadable image turns off alignment, caption, crop, and tone. The stage already
  // marks it, so Layout dims without a sentence; Crop and Tone say why at their end.
  const layoutOff = isHidden || isUnreadable;
  const offReason = isUnreadable
    ? t('images.unreadable')
    : isHidden
      ? t('images.hiddenLabel')
      : null;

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
  const cropReason = offReason ?? (atSmallestCrop ? t('images.cropMin') : null);
  const toneReason = offReason ?? (isSvg ? t('images.toneVector') : null);
  const cropOff = () => layoutOff;
  const toneOff = () => Boolean(toneReason);

  const layoutSection: IllustrationsSection = {
    id: 'layout' satisfies ImageControlTab,
    label: t('images.tabLayout'),
    railTestId: 'image-tab-layout',
    items: [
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
          {
            value: 'left',
            label: t('images.alignLeft'),
            icon: createElement(AlignLeft, { size: 13 }),
          },
          {
            value: 'center',
            label: t('images.alignCenter'),
            icon: createElement(AlignCenter, { size: 13 }),
          },
          {
            value: 'right',
            label: t('images.alignRight'),
            icon: createElement(AlignRight, { size: 13 }),
          },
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
    ],
  };

  const cropSection: IllustrationsSection = {
    id: 'crop' satisfies ImageControlTab,
    label: t('images.tabCrop'),
    railTestId: 'image-tab-crop',
    items: [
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
                  onCommit({ zoom: zoomBounds.default, offset_x: 0, offset_y: 0 });
                },
              },
              t('common.reset'),
            ),
          ),
      },
    ],
    after: () => sectionNote(cropReason),
  };

  const toneSection: IllustrationsSection = {
    id: 'tone' satisfies ImageControlTab,
    label: t('images.tabTone'),
    railTestId: 'image-tab-tone',
    items: [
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
    ],
    after: () => sectionNote(toneReason),
  };

  return [layoutSection, cropSection, toneSection];
}
