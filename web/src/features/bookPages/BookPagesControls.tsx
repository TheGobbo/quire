import { useMemo } from 'react';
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
import { useI18n } from '@/i18n';
import type { PageDesignTarget } from '@/state/store/types';
import {
  QBadge,
  QButton,
  QInput,
  QNumberInput,
  QSegmentedControl,
  QSelect,
  type QSelectOption,
  QSwitch,
  QTabs,
  QTabsList,
  QTabsPanel,
  QTabsTab,
  QTextarea,
} from '@/ui';
import {
  ChevronDown,
  ChevronUp,
  PageFrame,
  RotateCcw,
  RotateCw,
  Trash2,
  Upload,
} from '@/ui/icons';
import {
  ADDED_KIND_LABEL_KEYS,
  ADDED_PAGE_KINDS,
  type BookPagesTab,
  buildAddedPagePositionOptions,
  canMoveAddedPage,
  optionValueToPosition,
  pageArtworkMinZoom,
  positionToOptionValue,
} from './bookPagesModel';
import styles from './BookPages.module.css';

export interface BookPagesFieldRefs {
  title: React.RefObject<HTMLInputElement | null>;
  divider: React.RefObject<HTMLInputElement | null>;
  endTitle: React.RefObject<HTMLInputElement | null>;
  addedName: React.RefObject<HTMLInputElement | null>;
}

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

export interface BookPagesControlsProps {
  activeTarget: PageDesignTarget;
  activeEntry: BookPageEntry | null;
  activeAddedPage: AddedPage | null;
  volumeSettings: VolumeSettingsView;
  bookPages: readonly BookPageEntry[];
  addedPages: readonly AddedPage[];
  images: readonly ImageDiagnostic[];
  savedPageAssets: readonly string[];
  bounds: ContractBounds;
  activeTab: BookPagesTab;
  onTabChange: (tab: BookPagesTab) => void;
  textDrafts: BookPagesTextDrafts;
  textError: string | null;
  fieldRefs: BookPagesFieldRefs;
  onTextChange: (patch: Partial<BookPagesTextDrafts>) => void;
  onCommitText: () => Promise<boolean>;
  onToggleInclude: (enabled: boolean) => void;
  currentAssetId: string | null;
  currentFraming: PageArtworkFraming;
  artworkDiagnostic: ImageDiagnostic | null;
  frameBoundHit: 'min' | 'max' | null;
  canPanX: boolean;
  canPanY: boolean;
  uploading: boolean;
  onAssignArtwork: (assetId: string | null) => void;
  onTriggerUpload: () => void;
  onChangeFramingImmediate: (patch: Partial<PageArtworkFraming>) => void;
  onChangeFramingDebounced: (patch: Partial<PageArtworkFraming>) => void;
  onResetFraming: () => void;
  onUpdateAddedPage: (patch: Partial<AddedPage>, bringSpreadForward?: boolean) => void;
  onMoveAddedPage: (dir: -1 | 1) => void;
  onRequestRemoveAddedPage: () => void;
}

/**
 * Book Pages right controls column (`bookpages/spec.md` §2.6):
 * Identity + Include switch, Text / Artwork / Placement tabs, commit-on-blur fields,
 * number inputs bounded by `ContractBounds`, and inline reason slots.
 */
export function BookPagesControls({
  activeTarget,
  activeEntry,
  activeAddedPage,
  volumeSettings,
  bookPages,
  addedPages,
  images,
  savedPageAssets,
  bounds,
  activeTab,
  onTabChange,
  textDrafts,
  textError,
  fieldRefs,
  onTextChange,
  onCommitText,
  onToggleInclude,
  currentAssetId,
  currentFraming,
  artworkDiagnostic,
  frameBoundHit,
  canPanX,
  canPanY,
  uploading,
  onAssignArtwork,
  onTriggerUpload,
  onChangeFramingImmediate,
  onChangeFramingDebounced,
  onResetFraming,
  onUpdateAddedPage,
  onMoveAddedPage,
  onRequestRemoveAddedPage,
}: BookPagesControlsProps) {
  const { t } = useI18n();
  const hasArtwork = Boolean(currentAssetId);
  const paBounds = bounds.page_artwork;
  const minZoomPct = Math.round(pageArtworkMinZoom(currentFraming.fit, paBounds) * 100);
  const maxZoomPct = Math.round(paBounds.zoom.max * 100);
  const offsetMinPct = Math.round(paBounds.offset_x.min * 100);
  const offsetMaxPct = Math.round(paBounds.offset_x.max * 100);

  const pageName =
    activeTarget.kind === 'title_page'
      ? t('pageDesign.slotTitle')
      : activeTarget.kind === 'end_page'
        ? t('pageDesign.slotEnd')
        : activeTarget.kind === 'divider_page'
          ? activeEntry?.title ?? activeTarget.title
          : activeAddedPage?.name ?? '';

  const includeChecked =
    activeTarget.kind === 'title_page'
      ? volumeSettings.layout.include_title_page
      : activeTarget.kind === 'end_page'
        ? volumeSettings.layout.include_end_page
        : activeTarget.kind === 'divider_page'
          ? true
          : (activeAddedPage?.enabled ?? true);

  const includeTip =
    activeTarget.kind === 'title_page'
      ? t('pageDesign.includeTitleTip')
      : activeTarget.kind === 'end_page'
        ? t('pageDesign.includeEndTip')
        : activeTarget.kind === 'divider_page'
          ? t('pageDesign.includeDividerTip')
          : t('pageDesign.includeAddedTip');

  const identityLine2 = activeEntry?.inactive_reason
    ? activeEntry.inactive_reason === 'divider_continued'
      ? t('pageDesign.inactiveContinued')
      : t('pageDesign.inactiveMissingDivider')
    : !includeChecked
      ? t('pageDesign.notPrinted')
      : activeEntry?.page != null
        ? `${activeEntry.exact ? '' : '~'}${t('canvas.pageNum', { page: activeEntry.page })}`
        : '';

  // Artwork picker options (None, This book's images, Saved page artwork)
  const artworkOptions = useMemo<QSelectOption<string>[]>(() => {
    const opts: QSelectOption<string>[] = [{ value: '', label: t('pageDesign.noArtwork') }];
    for (const img of images) {
      opts.push({
        value: img.asset_id,
        label: shortAssetName(img.export_name || img.asset_id),
        group: t('pageDesign.bookImages'),
      });
    }
    for (const asset of savedPageAssets) {
      opts.push({
        value: asset,
        label: shortAssetName(asset),
        group: t('pageDesign.savedArtwork'),
      });
    }
    if (currentAssetId && !opts.some((o) => o.value === currentAssetId)) {
      opts.push({
        value: currentAssetId,
        label: shortAssetName(currentAssetId),
        group: t('pageDesign.savedArtwork'),
      });
    }
    return opts;
  }, [images, savedPageAssets, currentAssetId, t]);

  // Placement position options for added pages
  const positionOptions = useMemo<QSelectOption<string>[]>(
    () => buildAddedPagePositionOptions({ bookPages, activeTarget, activeAddedPage, t }),
    [bookPages, activeTarget, activeAddedPage, t],
  );

  // End page placeholders strictly from core `end_page_lines` (BP-3)
  const endLines = volumeSettings.end_page_lines;
  const endHeadingPlaceholder = endLines?.default_title ?? '';
  const endSubtitlePlaceholder =
    !textDrafts.endTitle.trim() && endLines?.default_subtitle
      ? endLines.default_subtitle
      : t('pageDesign.endSubtitlePlaceholder');

  // Text tab reason slot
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
    } else if (!textDrafts.addedText.trim()) {
      textReason = t('pageDesign.reasonEmpty');
    }
  }

  // Frame reason slot (scale floor/min/max or no room)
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
  const dpiTone =
    !artworkDiagnostic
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

  return (
    <div className={styles.controlsCol} data-testid="book-pages-controls">
      {/* Identity Header (44px) */}
      <div className={styles.identityHeader}>
        <div className={styles.identityLine1}>
          <h3 className={styles.identityTitle}>
            <PageFrame size={15} aria-hidden="true" />
            <span data-testid="book-pages-active-title">{pageName}</span>
          </h3>
          <QSwitch
            label={t('pageDesign.include')}
            checked={includeChecked}
            disabled={activeTarget.kind === 'divider_page'}
            title={includeTip}
            testId="page-design-include-switch"
            onChange={onToggleInclude}
          />
        </div>
        <span className={`${styles.identityLine2} q-mono`}>{identityLine2}</span>
      </div>

      {/* Tabs: Text, Artwork, Placement */}
      <QTabs value={activeTab} className={styles.controlsTabs} onChange={(v) => onTabChange(v as BookPagesTab)}>
        <QTabsList ariaLabel={t('images.tabsLabel')}>
          <QTabsTab value="text" testId="book-pages-tab-text">
            {t('pageDesign.tabText')}
          </QTabsTab>
          <QTabsTab value="artwork" testId="book-pages-tab-artwork">
            {t('pageDesign.tabArtwork')}
          </QTabsTab>
          <QTabsTab value="placement" testId="book-pages-tab-placement">
            {t('pageDesign.tabPlacement')}
          </QTabsTab>
        </QTabsList>

        <div className={styles.tabPanelScroll}>
          {/* TEXT TAB */}
          <QTabsPanel value="text" className={styles.tabPanel}>
            {activeTarget.kind === 'title_page' && (
              <>
                <QInput
                  inputRef={fieldRefs.title}
                  label={t('pageDesign.bookTitle')}
                  title={t('pageDesign.bookTitleTip')}
                  value={textDrafts.title}
                  invalid={textError !== null && !textDrafts.title.trim()}
                  testId="page-design-title-input"
                  onChange={(title) => onTextChange({ title })}
                  onBlur={() => void onCommitText()}
                  onEnter={() => void onCommitText()}
                />
                <QInput
                  label={t('pageDesign.subtitle')}
                  title={t('pageDesign.subtitleTip')}
                  placeholder={t('pageDesign.subtitlePlaceholder')}
                  value={textDrafts.subtitle}
                  testId="page-design-subtitle-input"
                  onChange={(subtitle) => onTextChange({ subtitle })}
                  onBlur={() => void onCommitText()}
                  onEnter={() => void onCommitText()}
                />
                <QInput
                  label={t('pageDesign.authorLine')}
                  title={t('pageDesign.authorLineTip')}
                  placeholder={t('pageDesign.authorPlaceholder')}
                  value={textDrafts.author}
                  testId="page-design-author-input"
                  onChange={(author) => onTextChange({ author })}
                  onBlur={() => void onCommitText()}
                  onEnter={() => void onCommitText()}
                />
              </>
            )}

            {activeTarget.kind === 'divider_page' && (
              <QInput
                inputRef={fieldRefs.divider}
                label={t('pageDesign.dividerTitle')}
                title={t('pageDesign.dividerTitleTip')}
                value={textDrafts.dividerTitle}
                invalid={textError !== null && !textDrafts.dividerTitle.trim()}
                testId="page-design-divider-input"
                onChange={(dividerTitle) => onTextChange({ dividerTitle })}
                onBlur={() => void onCommitText()}
                onEnter={() => void onCommitText()}
              />
            )}

            {activeTarget.kind === 'end_page' && (
              <>
                <QInput
                  inputRef={fieldRefs.endTitle}
                  label={t('pageDesign.endTitle')}
                  title={t('pageDesign.endTitleTip')}
                  placeholder={endHeadingPlaceholder}
                  disabled={hasArtwork}
                  value={textDrafts.endTitle}
                  testId="page-design-end-title-input"
                  onChange={(endTitle) => onTextChange({ endTitle })}
                  onBlur={() => void onCommitText()}
                  onEnter={() => void onCommitText()}
                />
                <QInput
                  label={t('pageDesign.endSubtitle')}
                  title={t('pageDesign.endSubtitleTip')}
                  placeholder={endSubtitlePlaceholder}
                  disabled={hasArtwork}
                  value={textDrafts.endSubtitle}
                  testId="page-design-end-subtitle-input"
                  onChange={(endSubtitle) => onTextChange({ endSubtitle })}
                  onBlur={() => void onCommitText()}
                  onEnter={() => void onCommitText()}
                />
              </>
            )}

            {activeAddedPage && (
              <>
                <QSelect<AddedPageKind>
                  label={t('pageDesign.kind')}
                  value={activeAddedPage.kind}
                  testId="page-design-added-kind"
                  options={ADDED_PAGE_KINDS.map((k) => ({
                    value: k,
                    label: t(ADDED_KIND_LABEL_KEYS[k]),
                  }))}
                  onChange={(kind) =>
                    onUpdateAddedPage({
                      kind,
                      starts_on: kind === 'blank_leaf' ? 'recto' : activeAddedPage.starts_on,
                    })
                  }
                />
                <QInput
                  inputRef={fieldRefs.addedName}
                  label={t('pageDesign.name')}
                  title={t('pageDesign.nameTip')}
                  value={textDrafts.addedName}
                  invalid={textError !== null && !textDrafts.addedName.trim()}
                  testId="page-design-added-name"
                  onChange={(addedName) => onTextChange({ addedName })}
                  onBlur={() => void onCommitText()}
                  onEnter={() => void onCommitText()}
                />
                <QTextarea
                  label={t('pageDesign.tabText')}
                  title={t('pageDesign.textTip')}
                  rows={5}
                  disabled={activeAddedPage.kind === 'blank_leaf' || hasArtwork}
                  value={textDrafts.addedText}
                  testId="page-design-added-text"
                  onChange={(addedText) => onTextChange({ addedText })}
                  onBlur={() => void onCommitText()}
                />
                <QInput
                  label={t('pageDesign.source')}
                  title={
                    activeAddedPage.kind === 'epigraph'
                      ? t('pageDesign.sourceTip')
                      : t('pageDesign.reasonEpigraphOnly')
                  }
                  disabled={activeAddedPage.kind !== 'epigraph' || hasArtwork}
                  value={textDrafts.addedSource}
                  testId="page-design-added-source"
                  onChange={(addedSource) => onTextChange({ addedSource })}
                  onBlur={() => void onCommitText()}
                  onEnter={() => void onCommitText()}
                />
              </>
            )}

            {/* Reserved 16px reason slot */}
            <div
              className={`${styles.reasonSlot} ${textError ? styles.reasonSlotError : ''}`}
              role={textError ? 'alert' : 'note'}
              data-testid="page-design-text-reason"
            >
              {textReason ?? '\u00a0'}
            </div>
          </QTabsPanel>

          {/* ARTWORK TAB */}
          <QTabsPanel value="artwork" className={styles.tabPanel}>
            <div className={styles.artworkPickerRow}>
              <QSelect<string>
                label={t('pageDesign.assignedArtwork')}
                title={t('pageDesign.assignedArtworkTip')}
                value={currentAssetId ?? ''}
                options={artworkOptions}
                testId="page-design-artwork-select"
                onChange={(val) => onAssignArtwork(val || null)}
              />
              <QButton
                variant="secondary"
                size="xs"
                icon={<Upload size={13} />}
                busy={uploading}
                ariaLabel={t('pageDesign.importArtwork')}
                title={t('pageDesign.importArtworkTip')}
                testId="page-design-upload-btn"
                className={styles.uploadAlignBtn}
                onClick={onTriggerUpload}
              />
            </div>

            <div className={styles.reasonSlot} role="note">
              {!hasArtwork ? t('pageDesign.reasonNoArtwork') : '\u00a0'}
            </div>

            <QSegmentedControl<PageArtworkFit>
              label={t('images.fit')}
              ariaLabel={t('images.fit')}
              value={currentFraming.fit}
              disabled={!hasArtwork}
              testId="page-design-fit-control"
              onChange={(fit) => onChangeFramingImmediate({ fit })}
              options={[
                { value: 'contain', label: t('images.fitContain'), title: t('images.fitContainTip') },
                { value: 'cover', label: t('images.fitCover'), title: t('images.fitCoverTip') },
                { value: 'margins', label: t('images.fitMargins'), title: t('images.fitMarginsTip') },
              ]}
            />

            <div className={styles.inlineRow}>
              <span className={styles.rowLabel}>{t('images.rotation')}</span>
              <div className={styles.rotGroup}>
                <QButton
                  variant="secondary"
                  size="xs"
                  icon={<RotateCcw size={13} />}
                  disabled={!hasArtwork}
                  ariaLabel={t('images.rotateCcw')}
                  title={t('images.rotateCcw')}
                  testId="page-design-rotate-ccw"
                  onClick={() =>
                    onChangeFramingImmediate({
                      rotation: stepRotation(currentFraming.rotation, -1),
                    })
                  }
                />
                <span className={`${styles.rotAngle} q-mono`} data-testid="page-design-rotation-value">
                  {t('images.rotationAngle', { deg: rotationDegrees(currentFraming.rotation) })}
                </span>
                <QButton
                  variant="secondary"
                  size="xs"
                  icon={<RotateCw size={13} />}
                  disabled={!hasArtwork}
                  ariaLabel={t('images.rotateCw')}
                  title={t('images.rotateCw')}
                  testId="page-design-rotate-cw"
                  onClick={() =>
                    onChangeFramingImmediate({
                      rotation: stepRotation(currentFraming.rotation, 1),
                    })
                  }
                />
              </div>
            </div>

            <div className={styles.frameNumbersGrid}>
              <QNumberInput
                label={t('images.scale')}
                title={t('images.scaleTip')}
                value={zoomPct}
                min={minZoomPct}
                max={maxZoomPct}
                step={5}
                unit="%"
                disabled={!hasArtwork}
                testId="page-design-scale-input"
                onChange={(pct) => onChangeFramingDebounced({ zoom: Math.round(pct) / 100 })}
              />
              <QNumberInput
                label={t('images.offsetX')}
                title={t('images.offsetXTip')}
                value={Math.round(currentFraming.offset_x * 100)}
                min={offsetMinPct}
                max={offsetMaxPct}
                step={5}
                unit="%"
                disabled={!hasArtwork || !canPanX}
                testId="page-design-offset-x-input"
                onChange={(pct) => onChangeFramingDebounced({ offset_x: Math.round(pct) / 100 })}
              />
              <QNumberInput
                label={t('images.offsetY')}
                title={t('images.offsetYTip')}
                value={Math.round(currentFraming.offset_y * 100)}
                min={offsetMinPct}
                max={offsetMaxPct}
                step={5}
                unit="%"
                disabled={!hasArtwork || !canPanY}
                testId="page-design-offset-y-input"
                onChange={(pct) => onChangeFramingDebounced({ offset_y: Math.round(pct) / 100 })}
              />
            </div>

            <div className={styles.frameReasonRow}>
              <span
                className={`${styles.reasonSlot} ${styles.frameReasonGrow}`}
                role="note"
                data-q-tip={frameReason ?? undefined}
                data-testid="page-design-frame-reason"
              >
                {frameReason ?? '\u00a0'}
              </span>
              <QButton
                variant="ghost"
                size="xs"
                disabled={!hasArtwork || framingIsDefault}
                title={t('images.resetFramingTip')}
                testId="page-design-reset-framing"
                onClick={onResetFraming}
              >
                {t('images.resetFraming')}
              </QButton>
            </div>

            <div className={styles.inlineRow}>
              <span className={styles.rowLabel}>{t('images.resolution')}</span>
              <span
                style={{ visibility: hasArtwork && artworkDiagnostic ? 'visible' : 'hidden' }}
                tabIndex={hasArtwork && dpiHint ? 0 : undefined}
                data-q-tip={dpiHint ?? undefined}
                data-testid="page-design-artwork-dpi"
              >
                <QBadge tone={dpiTone}>{dpiLabel || '\u00a0'}</QBadge>
              </span>
            </div>
            {hasArtwork && dpiHint && (
              <span className={styles.reasonSlot} role="note" data-testid="page-design-artwork-dpi-note">
                {dpiHint}
              </span>
            )}
          </QTabsPanel>

          {/* PLACEMENT TAB */}
          <QTabsPanel value="placement" className={styles.tabPanel}>
            {!activeAddedPage ? (
              <p className={styles.generatedPlacementSummary} data-testid="page-design-generated-placement">
                {activeTarget.kind === 'divider_page'
                  ? `${t('pageDesign.reasonFixedPlace')} · ${t('pageDesign.reasonAlwaysRecto')} · ${t('pageDesign.reasonDividersListed')}`
                  : `${t('pageDesign.reasonFixedPlace')} · ${t('pageDesign.reasonAlwaysRecto')} · ${t('pageDesign.reasonNeverListed')}`}
              </p>
            ) : (
              <>
                <QSelect<string>
                  label={t('common.position')}
                  value={positionToOptionValue(activeAddedPage.position)}
                  options={positionOptions}
                  testId="page-design-added-position"
                  onChange={(val) =>
                    onUpdateAddedPage({ position: optionValueToPosition(val) }, true)
                  }
                />

                <QSegmentedControl<AddedPageStart>
                  label={t('pageDesign.startsOn')}
                  ariaLabel={t('pageDesign.startsOn')}
                  title={t('pageDesign.startsOnTip')}
                  value={activeAddedPage.kind === 'blank_leaf' ? 'recto' : activeAddedPage.starts_on}
                  disabled={activeAddedPage.kind === 'blank_leaf'}
                  testId="page-design-added-starts-on"
                  onChange={(starts_on) => onUpdateAddedPage({ starts_on }, true)}
                  options={[
                    { value: 'recto', label: t('typeset.chapterStartRecto') },
                    { value: 'next_page', label: t('typeset.chapterStartNext') },
                  ]}
                />

                <div className={styles.reasonSlot} role="note">
                  {activeAddedPage.kind === 'blank_leaf'
                    ? t('pageDesign.reasonLeafBothSides')
                    : '\u00a0'}
                </div>

                <QSwitch
                  label={t('pageDesign.listInContents')}
                  checked={activeAddedPage.list_in_contents}
                  testId="page-design-added-toc-switch"
                  onChange={(list_in_contents) => onUpdateAddedPage({ list_in_contents })}
                />

                <div className={styles.reasonSlot} role="note" data-testid="page-design-toc-echo">
                  {activeAddedPage.list_in_contents
                    ? volumeSettings.toc.enabled
                      ? t('pageDesign.contentsEntry', { name: activeAddedPage.name })
                      : t('pageDesign.contentsOff')
                    : '\u00a0'}
                </div>

                <div className={styles.orderRow}>
                  <div className={styles.orderMoves}>
                    <QButton
                      variant="secondary"
                      size="xs"
                      icon={<ChevronUp size={13} />}
                      disabled={!canMoveUp}
                      ariaLabel={t('pageDesign.moveEarlier')}
                      title={t('pageDesign.moveEarlier')}
                      testId="page-design-move-earlier"
                      onClick={() => onMoveAddedPage(-1)}
                    />
                    <QButton
                      variant="secondary"
                      size="xs"
                      icon={<ChevronDown size={13} />}
                      disabled={!canMoveDown}
                      ariaLabel={t('pageDesign.moveLater')}
                      title={t('pageDesign.moveLater')}
                      testId="page-design-move-later"
                      onClick={() => onMoveAddedPage(1)}
                    />
                  </div>
                  <QButton
                    variant="ghost"
                    size="xs"
                    icon={<Trash2 size={13} />}
                    className={styles.removeDangerBtn}
                    testId="page-design-remove-added"
                    onClick={onRequestRemoveAddedPage}
                  >
                    {t('common.remove')}
                  </QButton>
                </div>
              </>
            )}
          </QTabsPanel>
        </div>
      </QTabs>
    </div>
  );
}
