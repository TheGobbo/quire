import { createElement } from 'react';
import { ADDED_KIND_LABEL_KEYS } from '@/client/humanizeError';
import type {
  AddedPage,
  AddedPageKind,
  AddedPageStart,
  BookPageEntry,
  ContractBounds,
  ImageDiagnostic,
  LayoutSpec,
  PageArtworkFit,
  PageArtworkFraming,
  SettingResetFields,
  TypographyPatch,
  VolumeSettingsView,
} from '@/client/types';
import { titleOrnamentField } from '@/features/bookOptions/titleOrnament';
import { changedMembers } from '@/features/changedMembers';
import {
  isDefaultPageFraming,
  rotationDegrees,
  stepRotation,
} from '@/features/panels/artworkFraming';
import { assetLabels } from '@/features/panels/assetNames';
import { imageWarningHint } from '@/features/panels/inspectorWarnings';
import type { Translate } from '@/i18n';
import type { PageDesignTarget } from '@/state/store/types';
import {
  type OptionsSectionDef,
  type OptionsSectionReset,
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
  ADDED_PAGE_KINDS,
  type BookPagesView,
  buildAddedPagePositionOptions,
  canMoveAddedPage,
  halfTitleFallbackText,
  optionValueToPosition,
  pageArtworkMinZoom,
  pageStackHasGap,
} from './bookPagesModel';
import styles from './BookPages.module.css';

export type BookPagesFocusField = keyof BookPagesTextDrafts;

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

/** The Ornament section edits and resets one layout setting per built-in page kind. */
export const BOOK_PAGES_RESET_FIELDS = {
  title_page: { typography: ['title_page_ornament'] },
  divider_page: { typography: ['divider_ornament'] },
  end_page: { typography: ['end_page_ornament'] },
} as const satisfies Record<Exclude<PageDesignTarget['kind'], 'added_page'>, SettingResetFields>;

function ornamentRole(kind: PageDesignTarget['kind']) {
  return kind === 'added_page' ? null : BOOK_PAGES_RESET_FIELDS[kind].typography[0];
}

/** The ranges of the numeric rows: the page's own artwork framing, and its ornament. */
export function bookPagesBounds({ page_artwork, page_ornament }: ContractBounds) {
  return { ...page_artwork, ...page_ornament };
}

/**
 * What an Ornament row changed, or `null` when nothing did. The form edits the ornament as a whole,
 * so only the settings changed from this render are sent, and a pending edit of another row stays.
 */
export function ornamentPatch(
  values: BookPagesFormValues,
  change: Partial<BookPagesFormValues>,
): TypographyPatch | null {
  const role = ornamentRole(values.targetKind);
  if (!role) return null;
  const next = change[role];
  const patch = next && changedMembers(values[role], next);
  return patch ? { [role]: patch } : null;
}

/** The page's own state beside the book's layout, which the Ornament section edits. */
export interface BookPagesFormValues extends LayoutSpec {
  targetKind: PageDesignTarget['kind'];
  hasArtwork: boolean;
  /** The assigned artwork prints. When its file does not load, the page prints its words instead. */
  artworkPrints: boolean;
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
  /** The ornament library's ids. */
  ornaments: readonly string[];
  bounds: ContractBounds;
  textDrafts: BookPagesTextDrafts;
  textError: { field: BookPagesFocusField; message: string } | null;
  onRegisterInput: (field: BookPagesFocusField, el: HTMLInputElement | HTMLTextAreaElement | null) => void;
  currentAssetId: string | null;
  artworkPrints: boolean;
  currentFraming: PageArtworkFraming;
  artworkDiagnostic: ImageDiagnostic | null;
  frameBoundHit: 'min' | 'max' | null;
  canPanX: boolean | undefined;
  canPanY: boolean | undefined;
  uploading: boolean;
  t: Translate;
  onTextChange: (field: BookPagesFocusField, value: string) => void;
  onCommitText: () => Promise<boolean>;
  onAssignArtwork: (assetId: string | null) => void;
  onTriggerUpload: () => void;
  onChangeFramingImmediate: (patch: Partial<PageArtworkFraming>) => void;
  onChangeFramingDebounced: (patch: Partial<PageArtworkFraming>) => void;
  onResetFraming: () => void;
  onUpdateAddedPage: (patch: Partial<AddedPage>, bringSpreadForward?: boolean) => void;
  onMoveAddedPage: (dir: -1 | 1) => void;
  onRequestRemoveAddedPage: () => void;
  onManageOrnaments: () => void;
  ornamentReset?: OptionsSectionReset;
}

export type BookPagesSection = OptionsSectionDef<BookPagesFormValues, never, BookPagesView>;

/**
 * Pure Book Pages sections definition (`Text`, `Ornament`, `Artwork`, `Placement`) for
 * `QOptionsDialog`. Every numeric framing input binds `ContractBounds.page_artwork`, and every
 * ornament input `ContractBounds.page_ornament`, without hardcoded bounds.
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
    ornaments,
    bounds,
    textDrafts,
    textError,
    onRegisterInput,
    currentAssetId,
    artworkPrints,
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
    onManageOrnaments,
    ornamentReset,
  } = ctx;

  const hasArtwork = Boolean(currentAssetId);
  const paBounds = bounds.page_artwork;
  const minZoomPct = Math.round(pageArtworkMinZoom(currentFraming.fit, paBounds) * 100);
  const maxZoomPct = Math.round(paBounds.zoom.max * 100);
  const offsetMinPct = Math.round(paBounds.offset_x.min * 100);
  const offsetMaxPct = Math.round(paBounds.offset_x.max * 100);

  const labels = assetLabels([
    ...images,
    ...savedPageAssets.map((asset_id) => ({ asset_id })),
    ...(currentAssetId ? [{ asset_id: currentAssetId }] : []),
  ]);
  const artworkOptions: QSelectOption<string>[] = [
    { value: '', label: t('pageDesign.noArtwork') },
    ...images.map((img) => ({
      value: img.asset_id,
      label: labels.get(img.asset_id)!,
      group: t('pageDesign.bookImages'),
    })),
    ...savedPageAssets.map((asset) => ({
      value: asset,
      label: labels.get(asset)!,
      group: t('pageDesign.savedArtwork'),
    })),
  ];
  if (currentAssetId && !artworkOptions.some((o) => o.value === currentAssetId)) {
    artworkOptions.push({
      value: currentAssetId,
      label: labels.get(currentAssetId)!,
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
  if (activeTarget.kind === 'title_page' && artworkPrints) {
    textReason = t('pageDesign.reasonTitleHidden');
  } else if (
    (activeTarget.kind === 'divider_page' || activeTarget.kind === 'end_page') &&
    artworkPrints
  ) {
    textReason = t('pageDesign.reasonEndReplaced');
  } else if (activeAddedPage) {
    if (activeAddedPage.kind === 'blank_leaf') {
      textReason = t('pageDesign.reasonBlankNoText');
    } else if (artworkPrints) {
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
    } else if (canPanX === false && canPanY === false) {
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

  const textField = (field: BookPagesFocusField) => ({
    inputRef: (el: HTMLInputElement | HTMLTextAreaElement | null) => onRegisterInput(field, el),
    value: textDrafts[field],
    error: {
      text: textError?.field === field ? textError.message : null,
      testId: 'page-design-text-reason',
    },
    onChange: (value: string) => onTextChange(field, value),
    // Leaving a refused draft to correct another field must not resubmit it.
    onBlur: textError ? undefined : () => void onCommitText(),
  });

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
            ariaLabel: t('pageDesign.bookTitle'),
            title: t('pageDesign.bookTitleTip'),
            ...textField('title'),
            testId: 'page-design-title-input',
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
            ...textField('subtitle'),
            testId: 'page-design-subtitle-input',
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
            ...textField('author'),
            testId: 'page-design-author-input',
            onEnter: () => void onCommitText(),
          }),
      },
      // Divider page heading
      {
        id: 'dividerTitle',
        label: t('structure.nodeTitle'),
        title: t('pageDesign.dividerTitleTip'),
        wide: true,
        control: 'custom',
        show: (v) => v.targetKind === 'divider_page',
        render: () =>
          createElement(QInput, {
            ariaLabel: t('structure.nodeTitle'),
            title: t('pageDesign.dividerTitleTip'),
            ...textField('dividerTitle'),
            testId: 'page-design-divider-input',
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
        off: (v) => v.artworkPrints,
        render: ({ disabled }) =>
          createElement(QInput, {
            ariaLabel: t('pageDesign.endTitle'),
            title: t('pageDesign.endTitleTip'),
            placeholder: endHeadingPlaceholder,
            disabled,
            ...textField('endTitle'),
            testId: 'page-design-end-title-input',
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
        off: (v) => v.artworkPrints,
        render: ({ disabled }) =>
          createElement(QInput, {
            ariaLabel: t('pageDesign.endSubtitle'),
            title: t('pageDesign.endSubtitleTip'),
            placeholder: endSubtitlePlaceholder,
            disabled,
            ...textField('endSubtitle'),
            testId: 'page-design-end-subtitle-input',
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
            ariaLabel: t('pageDesign.name'),
            title: t('pageDesign.nameTip'),
            ...textField('addedName'),
            testId: 'page-design-added-name',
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
        off: (v) => v.addedKind === 'blank_leaf' || v.artworkPrints,
        render: ({ disabled }) =>
          createElement(QTextarea, {
            ariaLabel: t('pageDesign.tabText'),
            title: t('pageDesign.textTip'),
            placeholder: halfTitlePlaceholder,
            rows: 5,
            disabled,
            ...textField('addedText'),
            testId: 'page-design-added-text',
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
        off: (v) => v.addedKind !== 'epigraph' || v.artworkPrints,
        render: ({ disabled }) =>
          createElement(QInput, {
            ariaLabel: t('pageDesign.source'),
            title:
              activeAddedPage?.kind === 'epigraph'
                ? t('pageDesign.sourceTip')
                : t('pageDesign.reasonEpigraphOnly'),
            disabled,
            ...textField('addedSource'),
            testId: 'page-design-added-source',
            onEnter: () => void onCommitText(),
          }),
      },
    ],
    after: () =>
      textError ? null : createElement(
        'div',
        {
          className: styles.reasonSlot,
          role: 'note',
          'data-testid': 'page-design-text-reason',
        },
        textReason ?? '\u00a0',
      ),
  };

  const role = ornamentRole(activeTarget.kind);
  const page = activeTarget.kind.replace('_page', '');
  const ornamentSection: BookPagesSection | null = role && {
    id: 'ornament',
    label: t('pageDesign.tabOrnament'),
    railTestId: 'book-pages-tab-ornament',
    view: 'page',
    items: [
      {
        id: 'ornamentScope',
        label: t(role === 'divider_ornament' ? 'pageDesign.ornamentScope' : 'pageDesign.ornamentScopeSingle'),
        control: 'info',
        testId: 'page-design-ornament-scope',
      },
      titleOrnamentField<never, BookPagesView>({
        role,
        bounds: bounds.page_ornament,
        ornaments,
        artworkDiagnostics: volumeSettings.artwork_diagnostics ?? [],
        t,
        onOpenAssets: onManageOrnaments,
        // The first row states the reason for the whole section; the rows under it only dim.
        off: () =>
          artworkPrints && {
            text: t('pageDesign.reasonOrnamentReplaced'),
            testId: 'page-design-ornament-reason',
          },
      }),
      {
        id: `${role}.show_rule`,
        get: (v) => v[role].show_rule,
        set: (next, v) => ({
          [role]: { ...v[role], show_rule: Boolean(next) },
        }),
        label: t('pageDesign.hairlineRule'),
        title: t('pageDesign.hairlineRuleHint'),
        control: 'switch',
        testId: `switch-${page}-rule`,
        off: (v) => v.artworkPrints,
      },
      {
        id: `${role}.gap_mm`,
        boundKey: 'gap_mm',
        get: (v) => v[role].gap_mm,
        set: (next, v) => ({
          [role]: { ...v[role], gap_mm: Number(next) },
        }),
        label: t('bookOpt.gap'),
        title: t('pageDesign.ornamentGapHint'),
        control: 'number',
        step: 0.5,
        unit: t('unit.mm'),
        testId: `input-${page}-ornament-gap`,
        off: (v) =>
          v.artworkPrints ||
          (!pageStackHasGap(v[role]) && {
            text: t('bookOpt.gapStackOnly'),
            tip: t('pageDesign.ornamentGapTip'),
            testId: 'page-design-gap-reason',
          }),
      },
    ],
    reset: artworkPrints ? undefined : ornamentReset,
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
        subOff: (v) => (!v.hasArtwork ? t('pageDesign.reasonNoArtwork') : canPanX === undefined),
        render: () =>
          createElement(
            'div',
            { className: styles.artworkPickerRow },
            createElement(QSelect<string>, {
              ariaLabel: t('pageDesign.assignedArtwork'),
              title: t('pageDesign.assignedArtworkTip'),
              value: currentAssetId ?? '',
              options: artworkOptions,
              userText: true,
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

  return [textSection, ...(ornamentSection ? [ornamentSection] : []), artworkSection, placementSection];
}
