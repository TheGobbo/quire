import { createElement } from 'react';
import type {
  AddedPage,
  AddedPageKind,
  AddedPageStart,
  BookPageEntry,
  ContractBounds,
  ImageDiagnostic,
  PageArtworkFit,
  PageArtworkFraming,
  VolumeSettingsView,
} from '@/client/types';
import {
  isDefaultPageFraming,
  rotationDegrees,
  stepRotation,
} from '@/features/panels/artworkFraming';
import { shortAssetName } from '@/features/panels/assetNames';
import { imageWarningHint } from '@/features/panels/inspectorWarnings';
import type { Translate } from '@/i18n';
import type { PageDesignTarget } from '@/state/store/types';
import {
  type OptionsSectionDef,
  QBadge,
  QButton,
  QInput,
  QNumberInput,
  QSelect,
  type QSelectOption,
  QTextarea,
} from '@/ui';
import { ChevronDown, ChevronUp, RotateCcw, RotateCw, Trash2, Upload } from '@/ui/icons';
import {
  ADDED_KIND_LABEL_KEYS,
  ADDED_PAGE_KINDS,
  type BookPagesView,
  buildAddedPagePositionOptions,
  canMoveAddedPage,
  halfTitleFallbackText,
  optionValueToPosition,
  pageArtworkMinZoom,
} from './bookPagesModel';
import styles from './BookPages.module.css';

export type BookPagesFocusField = 'title' | 'divider' | 'endTitle' | 'addedName';

export interface BookPagesTextDrafts {
  title: string;
  subtitle: string;
  author: string;
  dividerTitle: string;
  endTitle: string;
  endSubtitle: string;
  addedName: string;
  addedText: string;
  addedSource: string;
}

export interface BookPagesFormValues {
  targetKind: PageDesignTarget['kind'];
  hasArtwork: boolean;
  fit: PageArtworkFit;
  rotation: PageArtworkFraming['rotation'];
  zoom: number;
  offset_x: number;
  offset_y: number;
  addedKind: AddedPageKind;
  addedPosition: string;
  addedStartsOn: AddedPageStart;
  addedListInContents: boolean;
}

export interface BookPagesOptionsContext {
  activeTarget: PageDesignTarget;
  activeAddedPage: AddedPage | null;
  volumeSettings: VolumeSettingsView;
  bookPages: readonly BookPageEntry[];
  addedPages: readonly AddedPage[];
  images: readonly ImageDiagnostic[];
  savedPageAssets: readonly string[];
  bounds: ContractBounds;
  textDrafts: BookPagesTextDrafts;
  textError: string | null;
  onRegisterInput: (field: BookPagesFocusField, el: HTMLInputElement | null) => void;
  currentAssetId: string | null;
  currentFraming: PageArtworkFraming;
  artworkDiagnostic: ImageDiagnostic | null;
  frameBoundHit: 'min' | 'max' | null;
  canPanX: boolean;
  canPanY: boolean;
  uploading: boolean;
  t: Translate;
  onTextChange: (patch: Partial<BookPagesTextDrafts>) => void;
  onCommitText: () => Promise<boolean>;
  onAssignArtwork: (assetId: string | null) => void;
  onTriggerUpload: () => void;
  onChangeFramingImmediate: (patch: Partial<PageArtworkFraming>) => void;
  onChangeFramingDebounced: (patch: Partial<PageArtworkFraming>) => void;
  onResetFraming: () => void;
  onUpdateAddedPage: (patch: Partial<AddedPage>, bringSpreadForward?: boolean) => void;
  onMoveAddedPage: (dir: -1 | 1) => void;
  onRequestRemoveAddedPage: () => void;
}

export type BookPagesSection = OptionsSectionDef<BookPagesFormValues, never, BookPagesView>;

/**
 * Pure Book Pages sections definition (`Text`, `Artwork`, `Placement`) for `QOptionsDialog`.
 * Every numeric framing input binds `ContractBounds.page_artwork` without hardcoded bounds.
 */
export function buildBookPagesSections(ctx: BookPagesOptionsContext): readonly BookPagesSection[] {
  const {
    activeTarget,
    activeAddedPage,
    volumeSettings,
    bookPages,
    addedPages,
    images,
    savedPageAssets,
    bounds,
    textDrafts,
    textError,
    onRegisterInput,
    currentAssetId,
    currentFraming,
    artworkDiagnostic,
    frameBoundHit,
    canPanX,
    canPanY,
    uploading,
    t,
    onTextChange,
    onCommitText,
    onAssignArtwork,
    onTriggerUpload,
    onChangeFramingImmediate,
    onChangeFramingDebounced,
    onResetFraming,
    onUpdateAddedPage,
    onMoveAddedPage,
    onRequestRemoveAddedPage,
  } = ctx;

  const hasArtwork = Boolean(currentAssetId);
  const paBounds = bounds.page_artwork;
  const minZoomPct = Math.round(pageArtworkMinZoom(currentFraming.fit, paBounds) * 100);
  const maxZoomPct = Math.round(paBounds.zoom.max * 100);
  const offsetMinPct = Math.round(paBounds.offset_x.min * 100);
  const offsetMaxPct = Math.round(paBounds.offset_x.max * 100);

  const artworkOptions: QSelectOption<string>[] = [
    { value: '', label: t('pageDesign.noArtwork') },
    ...images.map((img) => ({
      value: img.asset_id,
      label: shortAssetName(img.export_name || img.asset_id),
      group: t('pageDesign.bookImages'),
    })),
    ...savedPageAssets.map((asset) => ({
      value: asset,
      label: shortAssetName(asset),
      group: t('pageDesign.savedArtwork'),
    })),
  ];
  if (currentAssetId && !artworkOptions.some((o) => o.value === currentAssetId)) {
    artworkOptions.push({
      value: currentAssetId,
      label: shortAssetName(currentAssetId),
      group: t('pageDesign.savedArtwork'),
    });
  }

  const positionOptions = buildAddedPagePositionOptions({
    bookPages,
    activeTarget,
    activeAddedPage,
    t,
  });

  const endLines = volumeSettings.end_page_lines;
  const endHeadingPlaceholder = endLines?.default_title ?? '';
  const endSubtitlePlaceholder =
    !textDrafts.endTitle.trim() && endLines?.default_subtitle
      ? endLines.default_subtitle
      : t('pageDesign.endSubtitlePlaceholder');

  const halfTitlePlaceholder =
    activeAddedPage?.kind === 'half_title'
      ? halfTitleFallbackText(volumeSettings.title, textDrafts.addedName)
      : undefined;

  let textReason: string | null = null;
  if (textError) {
    textReason = textError;
  } else if (activeTarget.kind === 'title_page' && hasArtwork) {
    textReason = t('pageDesign.reasonTitleHidden');
  } else if (activeTarget.kind === 'divider_page' && hasArtwork) {
    textReason = t('pageDesign.reasonDividerHidden');
  } else if (activeTarget.kind === 'end_page' && hasArtwork) {
    textReason = t('pageDesign.reasonEndReplaced');
  } else if (activeAddedPage) {
    if (activeAddedPage.kind === 'blank_leaf') {
      textReason = t('pageDesign.reasonBlankNoText');
    } else if (hasArtwork) {
      textReason = t('pageDesign.reasonEndReplaced');
    } else if (!textDrafts.addedText.trim() && !halfTitlePlaceholder) {
      textReason = t('pageDesign.reasonEmpty');
    }
  }

  const zoomPct = Math.round(currentFraming.zoom * 100);
  let frameReason: string | null = null;
  if (hasArtwork) {
    if (frameBoundHit === 'max' || zoomPct >= maxZoomPct) {
      frameReason = t('pageDesign.reasonScaleMax', { pct: maxZoomPct });
    } else if (frameBoundHit === 'min' || zoomPct <= minZoomPct) {
      frameReason =
        currentFraming.fit === 'cover'
          ? t('pageDesign.reasonScaleMin', { pct: minZoomPct })
          : t('pageDesign.reasonScaleFloor', { pct: minZoomPct });
    } else if (!canPanX && !canPanY) {
      frameReason = t('pageDesign.reasonNoRoom');
    }
  }

  const framingIsDefault = isDefaultPageFraming(currentFraming);
  const dpiHint = artworkDiagnostic ? imageWarningHint(artworkDiagnostic, t) : null;
  const dpiTone = !artworkDiagnostic
    ? 'neutral'
    : artworkDiagnostic.severity === 'critical'
      ? 'danger'
      : artworkDiagnostic.severity === 'low'
        ? 'warn'
        : 'ok';
  const dpiLabel = !artworkDiagnostic
    ? ''
    : artworkDiagnostic.mime.toLowerCase() === 'image/svg+xml'
      ? t('images.vector')
      : artworkDiagnostic.effective_dpi != null
        ? t('images.dpiValue', { dpi: Math.floor(artworkDiagnostic.effective_dpi) })
        : t('images.dpiLow');

  const canMoveUp =
    activeAddedPage !== null && canMoveAddedPage(addedPages, bookPages, activeAddedPage.id, -1);
  const canMoveDown =
    activeAddedPage !== null && canMoveAddedPage(addedPages, bookPages, activeAddedPage.id, 1);

  const textSection: BookPagesSection = {
    id: 'text',
    label: t('pageDesign.tabText'),
    railTestId: 'book-pages-tab-text',
    view: 'page',
    items: [
      // Title page fields
      {
        id: 'bookTitle',
        label: t('pageDesign.bookTitle'),
        title: t('pageDesign.bookTitleTip'),
        wide: true,
        control: 'custom',
        show: (v) => v.targetKind === 'title_page',
        render: () =>
          createElement(QInput, {
            inputRef: (el: HTMLInputElement | null) => onRegisterInput('title', el),
            ariaLabel: t('pageDesign.bookTitle'),
            title: t('pageDesign.bookTitleTip'),
            value: textDrafts.title,
            invalid: textError !== null && !textDrafts.title.trim(),
            testId: 'page-design-title-input',
            onChange: (title: string) => onTextChange({ title }),
            onBlur: () => void onCommitText(),
            onEnter: () => void onCommitText(),
          }),
      },
      {
        id: 'subtitle',
        label: t('pageDesign.subtitle'),
        title: t('pageDesign.subtitleTip'),
        wide: true,
        control: 'custom',
        show: (v) => v.targetKind === 'title_page',
        render: () =>
          createElement(QInput, {
            ariaLabel: t('pageDesign.subtitle'),
            title: t('pageDesign.subtitleTip'),
            placeholder: t('pageDesign.subtitlePlaceholder'),
            value: textDrafts.subtitle,
            testId: 'page-design-subtitle-input',
            onChange: (subtitle: string) => onTextChange({ subtitle }),
            onBlur: () => void onCommitText(),
            onEnter: () => void onCommitText(),
          }),
      },
      {
        id: 'author',
        label: t('pageDesign.authorLine'),
        title: t('pageDesign.authorLineTip'),
        wide: true,
        control: 'custom',
        show: (v) => v.targetKind === 'title_page',
        render: () =>
          createElement(QInput, {
            ariaLabel: t('pageDesign.authorLine'),
            title: t('pageDesign.authorLineTip'),
            placeholder: t('pageDesign.authorPlaceholder'),
            value: textDrafts.author,
            testId: 'page-design-author-input',
            onChange: (author: string) => onTextChange({ author }),
            onBlur: () => void onCommitText(),
            onEnter: () => void onCommitText(),
          }),
      },
      // Divider page heading
      {
        id: 'dividerTitle',
        label: t('pageDesign.dividerTitle'),
        title: t('pageDesign.dividerTitleTip'),
        wide: true,
        control: 'custom',
        show: (v) => v.targetKind === 'divider_page',
        render: () =>
          createElement(QInput, {
            inputRef: (el: HTMLInputElement | null) => onRegisterInput('divider', el),
            ariaLabel: t('pageDesign.dividerTitle'),
            title: t('pageDesign.dividerTitleTip'),
            value: textDrafts.dividerTitle,
            invalid: textError !== null && !textDrafts.dividerTitle.trim(),
            testId: 'page-design-divider-input',
            onChange: (dividerTitle: string) => onTextChange({ dividerTitle }),
            onBlur: () => void onCommitText(),
            onEnter: () => void onCommitText(),
          }),
      },
      // End page fields
      {
        id: 'endTitle',
        label: t('pageDesign.endTitle'),
        title: t('pageDesign.endTitleTip'),
        wide: true,
        control: 'custom',
        show: (v) => v.targetKind === 'end_page',
        off: (v) => v.hasArtwork,
        render: ({ disabled }) =>
          createElement(QInput, {
            inputRef: (el: HTMLInputElement | null) => onRegisterInput('endTitle', el),
            ariaLabel: t('pageDesign.endTitle'),
            title: t('pageDesign.endTitleTip'),
            placeholder: endHeadingPlaceholder,
            disabled,
            value: textDrafts.endTitle,
            testId: 'page-design-end-title-input',
            onChange: (endTitle: string) => onTextChange({ endTitle }),
            onBlur: () => void onCommitText(),
            onEnter: () => void onCommitText(),
          }),
      },
      {
        id: 'endSubtitle',
        label: t('pageDesign.endSubtitle'),
        title: t('pageDesign.endSubtitleTip'),
        wide: true,
        control: 'custom',
        show: (v) => v.targetKind === 'end_page',
        off: (v) => v.hasArtwork,
        render: ({ disabled }) =>
          createElement(QInput, {
            ariaLabel: t('pageDesign.endSubtitle'),
            title: t('pageDesign.endSubtitleTip'),
            placeholder: endSubtitlePlaceholder,
            disabled,
            value: textDrafts.endSubtitle,
            testId: 'page-design-end-subtitle-input',
            onChange: (endSubtitle: string) => onTextChange({ endSubtitle }),
            onBlur: () => void onCommitText(),
            onEnter: () => void onCommitText(),
          }),
      },
      // Added page fields
      {
        id: 'addedKind',
        label: t('pageDesign.kind'),
        control: 'select',
        testId: 'page-design-added-kind',
        show: (v) => v.targetKind === 'added_page' && activeAddedPage !== null,
        options: ADDED_PAGE_KINDS.map((k) => ({
          value: k,
          label: t(ADDED_KIND_LABEL_KEYS[k]),
        })),
        get: (v) => v.addedKind,
        set: (next) => {
          const kind = next as AddedPageKind;
          onUpdateAddedPage({
            kind,
            starts_on: kind === 'blank_leaf' ? 'recto' : activeAddedPage?.starts_on ?? 'recto',
          });
          return {};
        },
      },
      {
        id: 'addedName',
        label: t('pageDesign.name'),
        title: t('pageDesign.nameTip'),
        wide: true,
        control: 'custom',
        show: (v) => v.targetKind === 'added_page' && activeAddedPage !== null,
        render: () =>
          createElement(QInput, {
            inputRef: (el: HTMLInputElement | null) => onRegisterInput('addedName', el),
            ariaLabel: t('pageDesign.name'),
            title: t('pageDesign.nameTip'),
            value: textDrafts.addedName,
            invalid: textError !== null && !textDrafts.addedName.trim(),
            testId: 'page-design-added-name',
            onChange: (addedName: string) => onTextChange({ addedName }),
            onBlur: () => void onCommitText(),
            onEnter: () => void onCommitText(),
          }),
      },
      {
        id: 'addedText',
        label: t('pageDesign.tabText'),
        title: t('pageDesign.textTip'),
        wide: true,
        control: 'custom',
        show: (v) => v.targetKind === 'added_page' && activeAddedPage !== null,
        off: (v) => v.addedKind === 'blank_leaf' || v.hasArtwork,
        render: ({ disabled }) =>
          createElement(QTextarea, {
            ariaLabel: t('pageDesign.tabText'),
            title: t('pageDesign.textTip'),
            placeholder: halfTitlePlaceholder,
            rows: 5,
            disabled,
            value: textDrafts.addedText,
            testId: 'page-design-added-text',
            onChange: (addedText: string) => onTextChange({ addedText }),
            onBlur: () => void onCommitText(),
          }),
      },
      {
        id: 'addedSource',
        label: t('pageDesign.source'),
        title: (v) =>
          v.addedKind === 'epigraph'
            ? t('pageDesign.sourceTip')
            : t('pageDesign.reasonEpigraphOnly'),
        wide: true,
        control: 'custom',
        show: (v) => v.targetKind === 'added_page' && activeAddedPage !== null,
        off: (v) => v.addedKind !== 'epigraph' || v.hasArtwork,
        render: ({ disabled }) =>
          createElement(QInput, {
            ariaLabel: t('pageDesign.source'),
            title:
              activeAddedPage?.kind === 'epigraph'
                ? t('pageDesign.sourceTip')
                : t('pageDesign.reasonEpigraphOnly'),
            disabled,
            value: textDrafts.addedSource,
            testId: 'page-design-added-source',
            onChange: (addedSource: string) => onTextChange({ addedSource }),
            onBlur: () => void onCommitText(),
            onEnter: () => void onCommitText(),
          }),
      },
    ],
    after: () =>
      createElement(
        'div',
        {
          className: `${styles.reasonSlot} ${textError ? styles.reasonSlotError : ''}`,
          role: textError ? 'alert' : 'note',
          'data-testid': 'page-design-text-reason',
        },
        textReason ?? '\u00a0',
      ),
  };

  const artworkSection: BookPagesSection = {
    id: 'artwork',
    label: t('pageDesign.tabArtwork'),
    railTestId: 'book-pages-tab-artwork',
    view: 'page',
    items: [
      {
        id: 'artworkAsset',
        label: t('pageDesign.assignedArtwork'),
        title: t('pageDesign.assignedArtworkTip'),
        wide: true,
        control: 'custom',
        subOff: (v) => (!v.hasArtwork ? t('pageDesign.reasonNoArtwork') : false),
        render: () =>
          createElement(
            'div',
            { className: styles.artworkPickerRow },
            createElement(QSelect<string>, {
              ariaLabel: t('pageDesign.assignedArtwork'),
              title: t('pageDesign.assignedArtworkTip'),
              value: currentAssetId ?? '',
              options: artworkOptions,
              testId: 'page-design-artwork-select',
              onChange: (val: string) => onAssignArtwork(val || null),
            }),
            createElement(QButton, {
              variant: 'secondary',
              size: 'xs',
              icon: createElement(Upload, { size: 13 }),
              busy: uploading,
              ariaLabel: t('pageDesign.importArtwork'),
              title: t('pageDesign.importArtworkTip'),
              testId: 'page-design-upload-btn',
              className: styles.uploadAlignBtn,
              onClick: onTriggerUpload,
            }),
          ),
        sub: [
          {
            id: 'fit',
            label: t('images.fit'),
            control: 'segment',
            testId: 'page-design-fit-control',
            options: [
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
            ],
            get: (v) => v.fit,
            set: (next) => {
              onChangeFramingImmediate({ fit: next as PageArtworkFit });
              return {};
            },
          },
          {
            id: 'rotation',
            label: t('images.rotation'),
            control: 'custom',
            render: ({ disabled }) =>
              createElement(
                'div',
                { className: styles.rotGroup },
                createElement(QButton, {
                  variant: 'secondary',
                  size: 'xs',
                  icon: createElement(RotateCcw, { size: 13 }),
                  disabled,
                  ariaLabel: t('images.rotateCcw'),
                  title: t('images.rotateCcw'),
                  testId: 'page-design-rotate-ccw',
                  onClick: () =>
                    onChangeFramingImmediate({
                      rotation: stepRotation(currentFraming.rotation, -1),
                    }),
                }),
                createElement(
                  'span',
                  {
                    className: `${styles.rotAngle} q-mono`,
                    'data-testid': 'page-design-rotation-value',
                  },
                  t('images.rotationAngle', { deg: rotationDegrees(currentFraming.rotation) }),
                ),
                createElement(QButton, {
                  variant: 'secondary',
                  size: 'xs',
                  icon: createElement(RotateCw, { size: 13 }),
                  disabled,
                  ariaLabel: t('images.rotateCw'),
                  title: t('images.rotateCw'),
                  testId: 'page-design-rotate-cw',
                  onClick: () =>
                    onChangeFramingImmediate({
                      rotation: stepRotation(currentFraming.rotation, 1),
                    }),
                }),
              ),
          },
          {
            id: 'zoom',
            boundKey: 'zoom',
            label: t('images.scale'),
            title: t('images.scaleTip'),
            control: 'custom',
            render: ({ disabled }) =>
              createElement(QNumberInput, {
                ariaLabel: t('images.scale'),
                title: t('images.scaleTip'),
                value: zoomPct,
                min: minZoomPct,
                max: maxZoomPct,
                step: 5,
                unit: '%',
                disabled,
                testId: 'page-design-scale-input',
                onChange: (pct: number) =>
                  onChangeFramingDebounced({ zoom: Math.round(pct) / 100 }),
              }),
          },
          {
            id: 'offset_x',
            boundKey: 'offset_x',
            label: t('images.offsetX'),
            title: t('images.offsetXTip'),
            control: 'custom',
            off: () => !canPanX,
            render: ({ disabled }) =>
              createElement(QNumberInput, {
                ariaLabel: t('images.offsetX'),
                title: t('images.offsetXTip'),
                value: Math.round(currentFraming.offset_x * 100),
                min: offsetMinPct,
                max: offsetMaxPct,
                step: 5,
                unit: '%',
                disabled,
                testId: 'page-design-offset-x-input',
                onChange: (pct: number) =>
                  onChangeFramingDebounced({ offset_x: Math.round(pct) / 100 }),
              }),
          },
          {
            id: 'offset_y',
            boundKey: 'offset_y',
            label: t('images.offsetY'),
            title: t('images.offsetYTip'),
            control: 'custom',
            off: () => !canPanY,
            render: ({ disabled }) =>
              createElement(QNumberInput, {
                ariaLabel: t('images.offsetY'),
                title: t('images.offsetYTip'),
                value: Math.round(currentFraming.offset_y * 100),
                min: offsetMinPct,
                max: offsetMaxPct,
                step: 5,
                unit: '%',
                disabled,
                testId: 'page-design-offset-y-input',
                onChange: (pct: number) =>
                  onChangeFramingDebounced({ offset_y: Math.round(pct) / 100 }),
              }),
          },
          {
            id: 'frame',
            label: t('pageDesign.frameLabel'),
            title: t('pageDesign.frameTip'),
            control: 'custom',
            render: ({ disabled }) =>
              createElement(
                'div',
                { className: styles.frameActionCell },
                createElement(
                  QButton,
                  {
                    variant: 'secondary',
                    size: 'xs',
                    disabled: disabled || framingIsDefault,
                    title: t('images.resetFramingTip'),
                    testId: 'page-design-reset-framing',
                    onClick: onResetFraming,
                  },
                  t('images.resetFraming'),
                ),
                frameReason
                  ? createElement(
                      'span',
                      {
                        className: styles.reasonSlot,
                        role: 'note',
                        'data-q-tip': frameReason,
                        'data-testid': 'page-design-frame-reason',
                      },
                      frameReason,
                    )
                  : null,
              ),
          },
          {
            id: 'resolution',
            label: t('images.resolution'),
            control: 'custom',
            show: (v) => v.hasArtwork && Boolean(artworkDiagnostic),
            render: () =>
              createElement(
                'div',
                { className: styles.dpiCell },
                createElement(
                  'span',
                  {
                    tabIndex: dpiHint ? 0 : undefined,
                    'data-q-tip': dpiHint ?? undefined,
                    'data-testid': 'page-design-artwork-dpi',
                  },
                  createElement(QBadge, { tone: dpiTone, children: dpiLabel }),
                ),
                dpiHint
                  ? createElement(
                      'span',
                      {
                        className: styles.reasonSlot,
                        role: 'note',
                        'data-testid': 'page-design-artwork-dpi-note',
                      },
                      dpiHint,
                    )
                  : null,
              ),
          },
        ],
      },
    ],
  };

  const placementSection: BookPagesSection = {
    id: 'placement',
    label: t('pageDesign.tabPlacement'),
    railTestId: 'book-pages-tab-placement',
    view: 'spread',
    items: [
      {
        id: 'addedPosition',
        label: t('common.position'),
        control: 'select',
        testId: 'page-design-added-position',
        show: () => activeAddedPage !== null,
        options: positionOptions,
        get: (v) => v.addedPosition,
        set: (next) => {
          onUpdateAddedPage({ position: optionValueToPosition(String(next)) }, true);
          return {};
        },
      },
      {
        id: 'addedStartsOn',
        label: t('pageDesign.startsOn'),
        title: t('pageDesign.startsOnTip'),
        control: 'segment',
        testId: 'page-design-added-starts-on',
        show: () => activeAddedPage !== null,
        off: (v) => (v.addedKind === 'blank_leaf' ? t('pageDesign.reasonLeafBothSides') : false),
        options: [
          { value: 'recto', label: t('typeset.chapterStartRecto') },
          { value: 'next_page', label: t('typeset.chapterStartNext') },
        ],
        get: (v) => (v.addedKind === 'blank_leaf' ? 'recto' : v.addedStartsOn),
        set: (next) => {
          onUpdateAddedPage({ starts_on: next as AddedPageStart }, true);
          return {};
        },
      },
      {
        id: 'addedListInContents',
        label: t('pageDesign.listInContents'),
        control: 'switch',
        testId: 'page-design-added-toc-switch',
        show: () => activeAddedPage !== null,
        get: (v) => v.addedListInContents,
        set: (next) => {
          onUpdateAddedPage({ list_in_contents: Boolean(next) });
          return {};
        },
        note: (v) =>
          v.addedListInContents && activeAddedPage
            ? {
                text: volumeSettings.toc.enabled
                  ? t('pageDesign.contentsEntry', { name: activeAddedPage.name })
                  : t('pageDesign.contentsOff'),
              }
            : null,
      },
      {
        id: 'addedOrder',
        wide: true,
        control: 'custom',
        show: () => activeAddedPage !== null,
        render: () =>
          createElement(
            'div',
            { className: styles.orderRow },
            createElement(
              'div',
              { className: styles.orderMoves },
              createElement(QButton, {
                variant: 'secondary',
                size: 'xs',
                icon: createElement(ChevronUp, { size: 13 }),
                disabled: !canMoveUp,
                ariaLabel: t('pageDesign.moveEarlier'),
                title: t('pageDesign.moveEarlier'),
                testId: 'page-design-move-earlier',
                onClick: () => onMoveAddedPage(-1),
              }),
              createElement(QButton, {
                variant: 'secondary',
                size: 'xs',
                icon: createElement(ChevronDown, { size: 13 }),
                disabled: !canMoveDown,
                ariaLabel: t('pageDesign.moveLater'),
                title: t('pageDesign.moveLater'),
                testId: 'page-design-move-later',
                onClick: () => onMoveAddedPage(1),
              }),
            ),
            createElement(
              QButton,
              {
                variant: 'ghost',
                size: 'xs',
                icon: createElement(Trash2, { size: 13 }),
                className: styles.removeDangerBtn,
                testId: 'page-design-remove-added',
                onClick: onRequestRemoveAddedPage,
              },
              t('common.remove'),
            ),
          ),
      },
    ],
    after: () =>
      activeAddedPage
        ? null
        : createElement(
            'p',
            {
              className: styles.generatedPlacementSummary,
              'data-testid': 'page-design-generated-placement',
            },
            activeTarget.kind === 'divider_page'
              ? `${t('pageDesign.reasonFixedPlace')} · ${t('pageDesign.reasonAlwaysRecto')} · ${t('pageDesign.reasonDividersListed')}`
              : `${t('pageDesign.reasonFixedPlace')} · ${t('pageDesign.reasonAlwaysRecto')} · ${t('pageDesign.reasonNeverListed')}`,
          ),
  };

  return [textSection, artworkSection, placementSection];
}
