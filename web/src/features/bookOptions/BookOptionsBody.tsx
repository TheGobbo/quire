import { useCallback, useEffect, useImperativeHandle, useMemo, useRef, useState } from 'react';
import type {
  ChapterHeadingOrnamentPosition,
  ChapterHeadingStyle,
  ChapterStart,
  PageDirection,
  PageNumberPosition,
  TextDirection,
  TocConfig,
  TocStyle,
} from '@/client/types';
import studioStyles from '@/components/studio.module.css';
import {
  dpiSeverityLabel,
  imageWarningHint,
  inferInitialLetter,
} from '@/features/panels/inspectorWarnings';
import optStyles from '@/features/ribbon/OptionsDialog.module.css';
import { useI18n } from '@/i18n';
import { useStudioShallow, useStudioStoreApi } from '@/state/studioStore';
import {
  QBadge,
  QButton,
  QInput,
  QNumberInput,
  QScrollCue,
  QSectionHeading,
  QSelect,
  QSwitch,
  usePreviewLinks,
  useVerticalScrollEdges,
} from '@/ui';
import { BookOpen, DropCap, PageFrame, Palette } from '@/ui/icons';
import {
  BOOK_PREVIEW_LINKS,
  type BookPreviewLink,
  type BookPreviewTab,
  hasBookContainers,
  highestTocLevel,
  linkForBookOptionsSelector,
  viewForBookLink,
} from './bookOptionsModel';
import { BookOptionsPreview } from './BookOptionsPreview';
import styles from './BookOptions.module.css';

export interface BookOptionsBodyHandle {
  flushAllTextDrafts: () => Promise<void>;
  cancelPendingTextDrafts: () => void;
}

export interface BookOptionsBodyProps {
  fontFamilies: string[];
  bodyRef?: React.Ref<BookOptionsBodyHandle>;
  /** Called when navigating to Assets or Book Pages so the enclosing dialog or phone sheet closes cleanly. */
  onClose?: () => void;
}

interface TextCommitField {
  draft: string | null;
  error: string | null;
  setDraft: (value: string) => void;
  commit: () => Promise<void>;
  cancel: () => void;
}

/**
 * Commit-on-blur / Enter / close text field (`Book Options` spec 2.10):
 * Shows the typed draft live in the preview, commits without a typing debounce, and on a refused
 * commit keeps the typed text with an inline reason while reverting the preview to the committed
 * value.
 */
function useBlurCommitField(
  committedValue: string,
  save: (value: string, volumeId: number) => Promise<boolean>,
  fallbackError: string,
): TextCommitField {
  const storeApi = useStudioStoreApi();
  const [draft, setDraftState] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const draftRef = useRef<string | null>(null);
  const committedRef = useRef(committedValue);
  const saveRef = useRef(save);
  const fallbackErrorRef = useRef(fallbackError);
  useEffect(() => {
    committedRef.current = committedValue;
    saveRef.current = save;
    fallbackErrorRef.current = fallbackError;
  });

  const setDraft = useCallback((value: string) => {
    draftRef.current = value;
    setDraftState(value);
    setError(null);
  }, []);

  const cancel = useCallback(() => {
    draftRef.current = null;
    setDraftState(null);
    setError(null);
  }, []);

  const commit = useCallback(async () => {
    const val = draftRef.current;
    if (val === null) return;
    if (val === committedRef.current) {
      draftRef.current = null;
      setDraftState(null);
      setError(null);
      return;
    }
    const { projectGen, activeVolumeId } = storeApi.getState();
    const ok = await saveRef.current(val, activeVolumeId);
    const cur = storeApi.getState();
    if (cur.projectGen !== projectGen || cur.activeVolumeId !== activeVolumeId) return;
    if (ok) {
      if (draftRef.current === val) {
        draftRef.current = null;
        setDraftState(null);
      }
      setError(null);
    } else {
      setError(cur.lastError || fallbackErrorRef.current);
    }
  }, [storeApi]);

  return { draft, error, setDraft, commit, cancel };
}

/**
 * Pure reusable Book Options workspace body (`DA-10`): mounted by desktop `BookOptionsDialog` and
 * reusable by Wave 3's phone sheet with zero duplicated state or business logic.
 */
export function BookOptionsBody({ fontFamilies, bodyRef, onClose }: BookOptionsBodyProps) {
  const { t, tp } = useI18n();
  const {
    structure,
    volumeSettings,
    localAssets,
    typographyPending,
    spotlight,
    setAssetsOpen,
    setPageDesignTarget,
    updateTypography,
  } = useStudioShallow((s) => ({
    structure: s.structure,
    volumeSettings: s.volumeSettings,
    localAssets: s.localAssets,
    typographyPending: s.typographyPending,
    spotlight: s.spotlight,
    setAssetsOpen: s.setAssetsOpen,
    setPageDesignTarget: s.setPageDesignTarget,
    updateTypography: s.updateTypography,
  }));

  const [previewMode, setPreviewMode] = useState<BookPreviewTab>('chapter');
  const [controlsEl, setControlsEl] = useState<HTMLDivElement | null>(null);
  const { canScrollBottom: hasMoreControls } = useVerticalScrollEdges(controlsEl);

  const layout = volumeSettings?.layout;
  const toc = volumeSettings?.toc;
  const bounds = volumeSettings?.bounds.layout;
  const tocEnabled = Boolean(toc?.enabled);

  const previewModeRef = useRef(previewMode);
  useEffect(() => {
    previewModeRef.current = previewMode;
  });

  const followViewForLink = useCallback(
    (link: BookPreviewLink) => {
      const targetView = viewForBookLink(link, previewModeRef.current, tocEnabled);
      if (targetView) setPreviewMode(targetView);
    },
    [tocEnabled],
  );

  const {
    linked,
    hoverLink,
    linkAttrs,
    controlsHandlers,
    stageHandlers,
  } = usePreviewLinks(BOOK_PREVIEW_LINKS, controlsEl, {
    onFocusLink: followViewForLink,
  });

  // Command Palette spotlight switches the stage to the owning view.
  useEffect(() => {
    if (!spotlight?.selector) return;
    const link = linkForBookOptionsSelector(spotlight.selector);
    if (link) followViewForLink(link);
  }, [spotlight, followViewForLink]);

  const linkProps = (link: BookPreviewLink, target = false) => ({
    className: `${styles.linkField} ${linked === link ? styles.linkFieldActive : ''}`,
    ...linkAttrs(link, target),
  });

  const bookHasGroups = Boolean(structure && hasBookContainers(structure.tree));
  const tocPreview = useMemo(() => volumeSettings?.toc_preview ?? [], [volumeSettings?.toc_preview]);
  const maxTocLevel = useMemo(() => highestTocLevel(tocPreview), [tocPreview]);
  // Keep R3 stable while a typography reply is in flight so it never flashes.
  const [stableMaxTocLevel, setStableMaxTocLevel] = useState(maxTocLevel);
  if (!typographyPending && stableMaxTocLevel !== maxTocLevel) {
    setStableMaxTocLevel(maxTocLevel);
  }

  const fallbackFieldError = t('errors.invalidSettings');
  const sceneBreakField = useBlurCommitField(
    layout?.scene_break_glyph ?? '',
    (scene_break_glyph, volumeId) => updateTypography({ scene_break_glyph }, true, { volumeId }),
    fallbackFieldError,
  );
  const tocTitleField = useBlurCommitField(
    toc?.title ?? '',
    (title, volumeId) => updateTypography({ toc: { title } }, true, { volumeId }),
    fallbackFieldError,
  );

  const flushAllTextDrafts = useCallback(async () => {
    await Promise.all([sceneBreakField.commit(), tocTitleField.commit()]);
  }, [sceneBreakField, tocTitleField]);

  const cancelPendingTextDrafts = useCallback(() => {
    sceneBreakField.cancel();
    tocTitleField.cancel();
  }, [sceneBreakField, tocTitleField]);

  useImperativeHandle(
    bodyRef,
    () => ({ flushAllTextDrafts, cancelPendingTextDrafts }),
    [flushAllTextDrafts, cancelPendingTextDrafts],
  );

  if (!layout || !toc || !bounds) return null;

  const customPageCount = [
    layout.title_page_asset,
    layout.end_page_asset,
    ...Object.values(layout.divider_page_assets ?? {}),
  ].filter(Boolean).length;

  const shownSceneBreak = sceneBreakField.draft ?? layout.scene_break_glyph;
  const shownTocTitle = tocTitleField.draft ?? toc.title;

  // When a text commit was refused, the preview shows the last committed value again.
  const previewLayout =
    sceneBreakField.draft !== null && !sceneBreakField.error
      ? { ...layout, scene_break_glyph: sceneBreakField.draft }
      : layout;
  const previewToc =
    tocTitleField.draft !== null && !tocTitleField.error
      ? { ...toc, title: tocTitleField.draft }
      : toc;

  const isSamePage = layout.chapter_start === 'same_page';
  const dropMode = layout.drop_cap.mode;
  const dropLines = dropMode === 'none' ? bounds.drop_cap_lines.default : layout.drop_cap.lines;
  const dropGap = dropMode === 'none' ? bounds.drop_cap_gap_mm.default : layout.drop_cap.gap_mm;
  const hasOrnaments =
    (localAssets?.ornaments.length ?? 0) > 0 || Boolean(layout.scene_break_asset);
  const hasOrnamentSelected = Boolean(layout.scene_break_asset);
  const hasHeadingOrnaments =
    (localAssets?.ornaments.length ?? 0) > 0 || Boolean(layout.chapter_heading_ornament_asset);
  const hasHeadingOrnamentSelected = Boolean(layout.chapter_heading_ornament_asset);
  const headingOrnamentDpi = layout.chapter_heading_ornament_asset
    ? (volumeSettings?.artwork_diagnostics?.find(
        (d) =>
          d.role === 'chapter_heading_ornament' &&
          d.asset_id === layout.chapter_heading_ornament_asset &&
          d.severity !== 'ok',
      ) ?? null)
    : null;

  const showR3 = toc.enabled && stableMaxTocLevel > 0 && stableMaxTocLevel < toc.depth;

  return (
    <div className={optStyles.bookOptLayout}>
      <div className={optStyles.bookOptControlsWrap}>
        <div ref={setControlsEl} className={optStyles.bookOptControls} {...controlsHandlers}>
          {/* Section 1: Page & Chapter Layout */}
          <div className={optStyles.bookOptSection}>
            <QSectionHeading ruled icon={<PageFrame size={15} aria-hidden="true" />}>
              {t('bookOpt.sectionLayout')}
            </QSectionHeading>
            <div className={studioStyles.formGrid}>
              <div {...linkProps('chapterStart', true)}>
                <QSelect<ChapterStart>
                  label={t('typeset.chapterStart')}
                  title={t('bookOpt.chapterStartHint')}
                  value={layout.chapter_start}
                  testId="select-chapter-start"
                  options={[
                    { value: 'recto', label: t('typeset.chapterStartRecto') },
                    { value: 'next_page', label: t('typeset.chapterStartNext') },
                    { value: 'same_page', label: t('typeset.chapterStartSame') },
                  ]}
                  onChange={(chapter_start) => {
                    setPreviewMode('chapter');
                    void updateTypography({ chapter_start });
                  }}
                />
              </div>

              <div {...linkProps('chapterHeading', true)}>
                <QSelect<ChapterHeadingStyle>
                  label={t('typeset.headingStyle')}
                  title={t('bookOpt.headingHint')}
                  value={layout.chapter_heading_style}
                  testId="select-heading-style"
                  onChange={(chapter_heading_style) => {
                    setPreviewMode('chapter');
                    void updateTypography({ chapter_heading_style });
                  }}
                  options={[
                    { value: 'centered', label: t('typeset.headingCentered') },
                    { value: 'left', label: t('typeset.headingLeft') },
                    { value: 'ornamental', label: t('typeset.headingOrnamental') },
                  ]}
                />
              </div>

              <div {...linkProps('chapterHeading')}>
                <QSelect
                  label={t('bookOpt.headingFont')}
                  title={t('bookOpt.headingFontHint')}
                  testId="select-heading-font"
                  value={layout.chapter_heading_font ?? '__body__'}
                  onChange={(val) => {
                    void updateTypography({
                      chapter_heading_font: val === '__body__' ? null : val,
                    });
                  }}
                  options={[
                    { value: '__body__', label: t('bookOpt.matchBodyFont') },
                    ...fontFamilies.map((f) => ({ value: f, label: f })),
                    ...(layout.chapter_heading_font &&
                    !fontFamilies.includes(layout.chapter_heading_font)
                      ? [{ value: layout.chapter_heading_font, label: layout.chapter_heading_font }]
                      : []),
                  ]}
                />
              </div>

              <div className={styles.fieldReasonCellBottom}>
                <span
                  className={styles.fieldReason}
                  role="note"
                  tabIndex={0}
                  data-q-tip={t('bookOpt.headingFontNoPreviewTip')}
                  data-testid="book-opt-reason-heading-font"
                >
                  {t('bookOpt.headingFontNoPreview')}
                </span>
              </div>

              {/* Same field layout as its siblings; the schematic preview has no code text to link. */}
              <div className={styles.linkField}>
                <QSelect
                  label={t('bookOpt.codeFont')}
                  title={t('bookOpt.codeFontHint')}
                  testId="select-code-font"
                  value={layout.code_font_family ?? '__body__'}
                  onChange={(val) => {
                    void updateTypography({
                      code_font_family: val === '__body__' ? null : val,
                    });
                  }}
                  options={[
                    { value: '__body__', label: t('bookOpt.matchBodyFont') },
                    ...fontFamilies.map((f) => ({ value: f, label: f })),
                    ...(layout.code_font_family && !fontFamilies.includes(layout.code_font_family)
                      ? [{ value: layout.code_font_family, label: layout.code_font_family }]
                      : []),
                  ]}
                />
              </div>

              <div className={styles.fieldReasonCellBottom}>
                <span
                  className={styles.fieldReason}
                  role="note"
                  tabIndex={0}
                  data-q-tip={t('bookOpt.codeFontNoPreviewTip')}
                  data-testid="book-opt-reason-code-font"
                >
                  {t('bookOpt.headingFontNoPreview')}
                </span>
              </div>

              <div {...linkProps('chapterHeadingOrnament', true)}>
                <QSelect
                  label={t('bookOpt.headingOrnament')}
                  title={t('bookOpt.headingOrnamentHint')}
                  disabled={!hasHeadingOrnaments}
                  testId="select-heading-ornament"
                  value={layout.chapter_heading_ornament_asset ?? '__none__'}
                  onChange={(val) => {
                    setPreviewMode('chapter');
                    void updateTypography({
                      chapter_heading_ornament_asset: val === '__none__' ? null : val,
                    });
                  }}
                  options={[
                    { value: '__none__', label: t('bookOpt.headingOrnamentNone') },
                    ...(localAssets?.ornaments ?? []).map((id) => ({ value: id, label: id })),
                    ...(layout.chapter_heading_ornament_asset &&
                    !(localAssets?.ornaments ?? []).includes(layout.chapter_heading_ornament_asset)
                      ? [
                          {
                            value: layout.chapter_heading_ornament_asset,
                            label: layout.chapter_heading_ornament_asset,
                          },
                        ]
                      : []),
                  ]}
                />
              </div>

              <div className={styles.fieldReasonCellBottom}>
                {!hasHeadingOrnaments ? (
                  <QButton
                    variant="secondary"
                    size="sm"
                    icon={<Palette size={13} />}
                    title={t('bookOpt.addOrnamentInAssetsTip')}
                    testId="book-options-add-heading-ornament"
                    onClick={() => {
                      void flushAllTextDrafts();
                      onClose?.();
                      setAssetsOpen(true, { returnToBookOptions: true });
                    }}
                  >
                    {t('bookOpt.addOrnamentInAssets')}
                  </QButton>
                ) : headingOrnamentDpi ? (
                  <QBadge
                    tone={headingOrnamentDpi.severity === 'critical' ? 'danger' : 'warn'}
                    focusable
                    title={
                      imageWarningHint(headingOrnamentDpi, t) ??
                      dpiSeverityLabel(headingOrnamentDpi.severity, t)
                    }
                    testId="book-opt-heading-ornament-dpi"
                  >
                    {headingOrnamentDpi.effective_dpi != null
                      ? t('images.dpiValue', { dpi: Math.floor(headingOrnamentDpi.effective_dpi) })
                      : dpiSeverityLabel(headingOrnamentDpi.severity, t)}
                  </QBadge>
                ) : !hasHeadingOrnamentSelected ? (
                  <span
                    className={styles.fieldReason}
                    role="note"
                    data-testid="book-opt-reason-heading-ornament"
                  >
                    {t('bookOpt.headingOrnamentPickReason')}
                  </span>
                ) : layout.chapter_heading_style === 'ornamental' &&
                  layout.chapter_heading_ornament_position === 'below' ? (
                  <span
                    className={styles.fieldReason}
                    role="note"
                    tabIndex={0}
                    data-q-tip={t('bookOpt.headingOrnamentReplacesRuleTip')}
                    data-testid="book-opt-reason-heading-ornament-rule"
                  >
                    {t('bookOpt.headingOrnamentReplacesRule')}
                  </span>
                ) : null}
              </div>

              {hasHeadingOrnaments && (
                <>
                  <div {...linkProps('chapterHeadingOrnament')}>
                    <QSelect<ChapterHeadingOrnamentPosition>
                      label={t('bookOpt.headingOrnamentPosition')}
                      title={t('bookOpt.headingOrnamentPositionHint')}
                      disabled={!hasHeadingOrnamentSelected}
                      testId="select-heading-ornament-position"
                      value={layout.chapter_heading_ornament_position}
                      onChange={(chapter_heading_ornament_position) => {
                        setPreviewMode('chapter');
                        void updateTypography({ chapter_heading_ornament_position });
                      }}
                      options={[
                        { value: 'above', label: t('bookOpt.headingOrnamentAbove') },
                        { value: 'below', label: t('bookOpt.headingOrnamentBelow') },
                      ]}
                    />
                  </div>

                  <div {...linkProps('chapterHeadingOrnament')}>
                    <QNumberInput
                      label={t('bookOpt.headingOrnamentHeight')}
                      title={t('bookOpt.headingOrnamentHeightHint', {
                        min: bounds.chapter_heading_ornament_height_mm.min,
                        max: bounds.chapter_heading_ornament_height_mm.max,
                      })}
                      value={
                        layout.chapter_heading_ornament_height_mm ??
                        bounds.chapter_heading_ornament_height_mm.default
                      }
                      min={bounds.chapter_heading_ornament_height_mm.min}
                      max={bounds.chapter_heading_ornament_height_mm.max}
                      step={1}
                      disabled={!hasHeadingOrnamentSelected}
                      unit={t('unit.mm')}
                      testId="input-heading-ornament-height"
                      onChange={(chapter_heading_ornament_height_mm) => {
                        setPreviewMode('chapter');
                        void updateTypography({ chapter_heading_ornament_height_mm });
                      }}
                    />
                  </div>
                </>
              )}

              <div {...linkProps('binding', true)}>
                <QSelect<PageDirection>
                  label={t('typeset.direction')}
                  title={t('bookOpt.directionHint')}
                  value={layout.page_direction}
                  testId="select-page-direction"
                  options={[
                    { value: 'ltr', label: t('typeset.dirLtr') },
                    { value: 'rtl', label: t('typeset.dirRtl') },
                  ]}
                  onChange={(page_direction) => {
                    void updateTypography({ page_direction });
                  }}
                />
              </div>

              <div {...linkProps('textFlow', true)}>
                <QSelect<TextDirection>
                  label={t('typeset.textDirection')}
                  title={t('bookOpt.textDirHint')}
                  value={layout.text_direction}
                  testId="select-text-direction"
                  options={[
                    { value: 'ltr', label: t('typeset.textLtr') },
                    { value: 'rtl', label: t('typeset.textRtl') },
                  ]}
                  onChange={(text_direction) => {
                    followViewForLink('textFlow');
                    void updateTypography({ text_direction });
                  }}
                />
              </div>

              <div {...linkProps('pageNumbers', true)}>
                <QSelect<PageNumberPosition>
                  label={t('typeset.pageNumberPosition')}
                  title={t('bookOpt.pageNumberHint')}
                  value={layout.page_number_position}
                  testId="select-page-number-position"
                  options={[
                    { value: 'bottom_center', label: t('typeset.pageNumberBottomCenter') },
                    { value: 'bottom_outer', label: t('typeset.pageNumberBottomOuter') },
                    { value: 'top_outer', label: t('typeset.pageNumberTopOuter') },
                  ]}
                  onChange={(page_number_position) => {
                    setPreviewMode('body');
                    void updateTypography({ page_number_position });
                  }}
                />
              </div>

              <div {...linkProps('chapterSink', true)}>
                <QNumberInput
                  label={t('typeset.chapterTopSpace')}
                  title={t('bookOpt.chapterTopSpaceHint')}
                  value={layout.chapter_top_space_mm}
                  min={bounds.chapter_top_space_mm.min}
                  max={bounds.chapter_top_space_mm.max}
                  step={2}
                  unit={t('unit.mm')}
                  testId="input-chapter-top-space"
                  onChange={(chapter_top_space_mm) => {
                    setPreviewMode('chapter');
                    void updateTypography({ chapter_top_space_mm });
                  }}
                />
              </div>

              {/* Q10: Always render Inline gap (disabled with inline reason when not Same page) */}
              <div {...linkProps('inlineGap', true)}>
                <QNumberInput
                  label={t('typeset.chapterBreakSpace')}
                  title={
                    isSamePage ? t('bookOpt.chapterBreakSpaceHint') : t('bookOpt.inlineGapDisabledTip')
                  }
                  value={layout.chapter_break_space_mm}
                  min={bounds.chapter_break_space_mm.min}
                  max={bounds.chapter_break_space_mm.max}
                  step={2}
                  unit={t('unit.mm')}
                  disabled={!isSamePage}
                  testId="input-chapter-break-space"
                  onChange={(chapter_break_space_mm) => {
                    setPreviewMode('chapter');
                    void updateTypography({ chapter_break_space_mm });
                  }}
                />
              </div>

              {/* Reason cell directly under Chapter sink (row 4 col 2): R1 when Same page, else inline gap reason */}
              <div className={styles.fieldReasonCellTop}>
                {isSamePage ? (
                  <span
                    className={styles.fieldReason}
                    role="note"
                    tabIndex={0}
                    data-q-tip={t('bookOpt.sinkNoEffectTip')}
                    data-testid="book-opt-reason-sink"
                  >
                    {t('bookOpt.sinkNoEffect')}
                  </span>
                ) : (
                  <span
                    className={styles.fieldReason}
                    role="note"
                    tabIndex={0}
                    data-q-tip={t('bookOpt.inlineGapDisabledTip')}
                    data-testid="book-opt-reason-inline-gap"
                  >
                    {t('bookOpt.inlineGapOnlySamePage')}
                  </span>
                )}
              </div>
            </div>
          </div>

          {/* Section 2: Drop Caps & Scene Breaks */}
          <div className={optStyles.bookOptSection}>
            <QSectionHeading ruled icon={<DropCap size={15} aria-hidden="true" />}>
              {t('bookOpt.sectionDropCaps')}
            </QSectionHeading>

            <div className={studioStyles.formGrid} style={{ alignItems: 'flex-start' }}>
              <div {...linkProps('dropCap', true)}>
                <QSelect<'none' | 'typographic' | 'woodcut'>
                  label={t('typeset.dropCap')}
                  title={t('bookOpt.dropCapHint')}
                  testId="select-drop-cap"
                  value={
                    dropMode === 'woodcut_images'
                      ? 'woodcut'
                      : dropMode === 'typographic'
                        ? 'typographic'
                        : 'none'
                  }
                  onChange={(mode) => {
                    setPreviewMode('chapter');
                    if (mode === 'woodcut') {
                      const byLetter: Record<string, string> =
                        layout.drop_cap.mode === 'woodcut_images'
                          ? { ...layout.drop_cap.assets_by_letter }
                          : {};
                      for (const id of localAssets?.initials ?? []) {
                        const letter = inferInitialLetter(id);
                        if (letter) byLetter[letter] = id;
                      }
                      void updateTypography({
                        drop_cap: {
                          mode: 'woodcut_images',
                          assets_by_letter: byLetter,
                          lines: bounds.drop_cap_lines.default,
                          gap_mm: bounds.drop_cap_gap_mm.default,
                        },
                      });
                      return;
                    }
                    void updateTypography({
                      drop_cap:
                        mode === 'typographic'
                          ? {
                              mode: 'typographic',
                              lines: bounds.drop_cap_lines.default,
                              gap_mm: bounds.drop_cap_gap_mm.default,
                            }
                          : { mode: 'none' },
                    });
                  }}
                  options={[
                    { value: 'none', label: t('typeset.dropCapNone') },
                    { value: 'typographic', label: t('typeset.dropCapTypographic') },
                    ...((localAssets?.initials.length ?? 0) > 0 || dropMode === 'woodcut_images'
                      ? [{ value: 'woodcut' as const, label: t('typeset.dropCapWoodcut') }]
                      : []),
                  ]}
                />
              </div>

              {/* Q10: Always render Lines and Gap side-by-side (disabled when drop cap is None) */}
              <div
                className={`${styles.linkField} ${styles.linkFieldRow} ${
                  linked === 'dropCap' ? styles.linkFieldActive : ''
                }`}
                {...linkAttrs('dropCap')}
              >
                <QNumberInput
                  label={t('bookOpt.dropCapLines')}
                  title={t('bookOpt.dropCapLinesHint', {
                    min: bounds.drop_cap_lines.min,
                    max: bounds.drop_cap_lines.max,
                  })}
                  value={dropLines}
                  min={bounds.drop_cap_lines.min}
                  max={bounds.drop_cap_lines.max}
                  step={1}
                  integer
                  disabled={dropMode === 'none'}
                  width={46}
                  testId="input-drop-cap-lines"
                  onChange={(lines) => {
                    setPreviewMode('chapter');
                    if (layout.drop_cap.mode === 'none') return;
                    void updateTypography({
                      drop_cap: { ...layout.drop_cap, lines },
                    });
                  }}
                />
                <QNumberInput
                  label={t('bookOpt.dropCapGap')}
                  title={t('bookOpt.dropCapGapHint')}
                  value={dropGap}
                  min={bounds.drop_cap_gap_mm.min}
                  max={bounds.drop_cap_gap_mm.max}
                  step={0.5}
                  disabled={dropMode === 'none'}
                  unit={t('unit.mm')}
                  width={52}
                  testId="input-drop-cap-gap"
                  onChange={(gap_mm) => {
                    setPreviewMode('chapter');
                    if (layout.drop_cap.mode === 'none') return;
                    void updateTypography({
                      drop_cap: { ...layout.drop_cap, gap_mm },
                    });
                  }}
                />
              </div>

              {/* Q10: Always render Drop cap font in a grid row with R2 reason in col 2 */}
              <div {...linkProps('dropCap')}>
                <QSelect
                  label={t('bookOpt.dropCapFont')}
                  title={t('bookOpt.dropCapFontHint')}
                  disabled={dropMode !== 'typographic'}
                  testId="select-drop-cap-font"
                  value={
                    layout.drop_cap.mode === 'typographic'
                      ? (layout.drop_cap.font_family ?? '__body__')
                      : '__body__'
                  }
                  onChange={(val) => {
                    if (layout.drop_cap.mode !== 'typographic') return;
                    void updateTypography({
                      drop_cap: {
                        ...layout.drop_cap,
                        font_family: val === '__body__' ? null : val,
                      },
                    });
                  }}
                  options={[
                    { value: '__body__', label: t('bookOpt.matchBodyFont') },
                    ...fontFamilies.map((f) => ({ value: f, label: f })),
                  ]}
                />
              </div>

              <div className={styles.fieldReasonCellBottom}>
                {dropMode === 'typographic' ? (
                  <span
                    className={styles.fieldReason}
                    role="note"
                    tabIndex={0}
                    data-q-tip={t('bookOpt.dropCapFontNoPreviewTip')}
                    data-testid="book-opt-reason-drop-cap-font"
                  >
                    {t('bookOpt.dropCapFontNoPreview')}
                  </span>
                ) : (
                  <span className={styles.fieldReason} role="note">
                    {t('bookOpt.dropCapTypographicOnly')}
                  </span>
                )}
              </div>
            </div>

            <div className={studioStyles.formGrid} style={{ alignItems: 'flex-start' }}>
              {hasOrnaments && (
                <div {...linkProps('sceneBreak')}>
                  <QSelect
                    label={t('bookOpt.sceneBreakOrnament')}
                    title={t('bookOpt.ornamentHint')}
                    testId="select-scene-break-ornament"
                    value={layout.scene_break_asset ?? '__none__'}
                    onChange={(val) => {
                      setPreviewMode('body');
                      void updateTypography({
                        scene_break_asset: val === '__none__' ? null : val,
                      });
                    }}
                    options={[
                      { value: '__none__', label: t('bookOpt.textGlyphFallback') },
                      ...(localAssets?.ornaments ?? []).map((id) => ({ value: id, label: id })),
                      ...(layout.scene_break_asset &&
                      !(localAssets?.ornaments ?? []).includes(layout.scene_break_asset)
                        ? [{ value: layout.scene_break_asset, label: layout.scene_break_asset }]
                        : []),
                    ]}
                  />
                </div>
              )}

              <div {...linkProps('sceneBreak', !hasOrnamentSelected)}>
                <QInput
                  label={t('typeset.sceneBreak')}
                  title={t('bookOpt.sceneBreakHint')}
                  value={shownSceneBreak}
                  disabled={hasOrnamentSelected}
                  invalid={Boolean(sceneBreakField.error)}
                  testId="input-scene-break-glyph"
                  onChange={(val) => {
                    setPreviewMode('body');
                    sceneBreakField.setDraft(val);
                  }}
                  onBlur={() => void sceneBreakField.commit()}
                  onEnter={() => void sceneBreakField.commit()}
                />
                {sceneBreakField.error && (
                  <span
                    className={styles.fieldError}
                    role="alert"
                    data-testid="scene-break-glyph-error"
                  >
                    {sceneBreakField.error}
                  </span>
                )}
              </div>

              {hasOrnaments && (
                <div {...linkProps('sceneBreak', hasOrnamentSelected)}>
                  <QNumberInput
                    label={t('bookOpt.ornamentHeight')}
                    title={t('bookOpt.ornamentHeightHint', {
                      min: bounds.scene_break_height_mm.min,
                      max: bounds.scene_break_height_mm.max,
                    })}
                    value={layout.scene_break_height_mm ?? bounds.scene_break_height_mm.default}
                    min={bounds.scene_break_height_mm.min}
                    max={bounds.scene_break_height_mm.max}
                    step={1}
                    disabled={!hasOrnamentSelected}
                    unit={t('unit.mm')}
                    testId="input-scene-break-height"
                    onChange={(scene_break_height_mm) => {
                      setPreviewMode('body');
                      void updateTypography({ scene_break_height_mm });
                    }}
                  />
                </div>
              )}
            </div>

            {/* Plain Assets button (replaces dashed banner) */}
            <div className={styles.actionRow}>
              <QButton
                variant="secondary"
                size="sm"
                icon={<Palette size={13} />}
                title={t('tip.assets')}
                testId="book-options-open-assets"
                onClick={() => {
                  void flushAllTextDrafts();
                  onClose?.();
                  setAssetsOpen(true, { returnToBookOptions: true });
                }}
              >
                {t('file.manageAssets')}
              </QButton>
            </div>
          </div>

          {/* Section 3: Running Heads, Front & Back Pages */}
          <div className={optStyles.bookOptSection}>
            <QSectionHeading ruled icon={<BookOpen size={15} aria-hidden="true" />}>
              {t('bookOpt.sectionChrome')}
            </QSectionHeading>

            {/* 2x2 switch grid (replaces wrapping flex row) */}
            <div className={optStyles.bookOptSwitchGrid}>
              <div className={optStyles.markCell}>
                <div {...linkProps('runningHeaders', true)}>
                  <QSwitch
                    label={t('typeset.runningHeaders')}
                    title={t('bookOpt.headersHint')}
                    checked={layout.running_headers}
                    testId="switch-headers"
                    onChange={(running_headers) => {
                      setPreviewMode('body');
                      void updateTypography({ running_headers });
                    }}
                  />
                </div>
              </div>
              <div className={optStyles.markCell}>
                <div {...linkProps('titlePage', true)}>
                  <QSwitch
                    label={t('typeset.titlePage')}
                    title={t('bookOpt.titlePageHint')}
                    checked={layout.include_title_page}
                    testId="switch-title-page"
                    onChange={(include_title_page) => {
                      setPreviewMode('pages');
                      void updateTypography({ include_title_page });
                    }}
                  />
                </div>
              </div>
              <div className={optStyles.markCell}>
                <div {...linkProps('toc', true)}>
                  <QSwitch
                    label={t('typeset.toc')}
                    title={t('bookOpt.tocHint')}
                    checked={toc.enabled}
                    testId="switch-toc-enabled"
                    onChange={(enabled) => {
                      setPreviewMode('pages');
                      const nextToc: Partial<TocConfig> = { enabled };
                      if (enabled && bookHasGroups && toc.depth === 1) {
                        nextToc.depth = 2;
                      }
                      void updateTypography({ toc: nextToc });
                    }}
                  />
                </div>
              </div>
              <div className={optStyles.markCell}>
                <div {...linkProps('endPage', true)}>
                  <QSwitch
                    label={t('bookOpt.endPageLabel')}
                    title={t('bookOpt.endPageHint')}
                    checked={Boolean(layout.include_end_page)}
                    testId="switch-end-page"
                    onChange={(include_end_page) => {
                      setPreviewMode('pages');
                      void updateTypography({ include_end_page });
                    }}
                  />
                </div>
              </div>
            </div>

            {/* Q10: Always render TOC fields (disabled when TOC is off) so the form never jumps */}
            <div className={studioStyles.formGrid}>
              <div {...linkProps('tocTitle', true)}>
                <QInput
                  label={t('typeset.tocTitle')}
                  title={t('bookOpt.tocTitleHint')}
                  value={shownTocTitle}
                  disabled={!toc.enabled}
                  invalid={Boolean(tocTitleField.error)}
                  testId="input-toc-title"
                  onChange={(val) => {
                    setPreviewMode('pages');
                    tocTitleField.setDraft(val);
                  }}
                  onBlur={() => void tocTitleField.commit()}
                  onEnter={() => void tocTitleField.commit()}
                />
                {tocTitleField.error && (
                  <span
                    className={styles.fieldError}
                    role="alert"
                    data-testid="toc-title-error"
                  >
                    {tocTitleField.error}
                  </span>
                )}
              </div>

              <div {...linkProps('tocStyle', true)}>
                <QSelect<TocStyle>
                  label={t('typeset.tocStyle')}
                  title={t('bookOpt.tocStyleHint')}
                  value={toc.style}
                  disabled={!toc.enabled}
                  testId="select-toc-style"
                  onChange={(style) => {
                    setPreviewMode('pages');
                    void updateTypography({ toc: { style } });
                  }}
                  options={[
                    { value: 'classic', label: t('bookOpt.tocStyleClassic') },
                    { value: 'clean', label: t('bookOpt.tocStyleClean') },
                    { value: 'compact', label: t('bookOpt.tocStyleCompact') },
                  ]}
                />
              </div>

              <div {...linkProps('tocDepth', true)}>
                <QSelect<string>
                  label={t('typeset.tocDepth')}
                  title={t('bookOpt.tocDepthHint')}
                  value={String(toc.depth)}
                  disabled={!toc.enabled}
                  testId="select-toc-depth"
                  onChange={(val) => {
                    setPreviewMode('pages');
                    void updateTypography({ toc: { depth: Number(val) } });
                  }}
                  options={
                    bookHasGroups
                      ? [
                          { value: '1', label: t('bookOpt.tocDepthGrouped1') },
                          { value: '2', label: t('bookOpt.tocDepthGrouped2') },
                          { value: '3', label: t('bookOpt.tocDepthGrouped3') },
                        ]
                      : [
                          { value: '1', label: t('bookOpt.tocDepthFlat1') },
                          { value: '2', label: t('bookOpt.tocDepthFlat2') },
                          { value: '3', label: t('bookOpt.tocDepthFlat3') },
                        ]
                  }
                />
              </div>

              {/* Reason cell beside Depth: R3 when TOC is on with no deeper levels, else TOC-off reason */}
              <div className={styles.fieldReasonCellBottom}>
                {showR3 ? (
                  <span
                    className={styles.fieldReason}
                    role="note"
                    tabIndex={0}
                    data-q-tip={t('bookOpt.tocDepthNoEffectTip', { level: stableMaxTocLevel })}
                    data-testid="book-opt-reason-toc-depth"
                  >
                    {t('bookOpt.tocDepthNoEffect')}
                  </span>
                ) : !toc.enabled ? (
                  <span className={styles.fieldReason} role="note">
                    {t('bookOpt.tocDisabledReason')}
                  </span>
                ) : null}
              </div>
            </div>

            {/* Plain Book Pages button + artwork count (replaces dashed banner) */}
            <div className={styles.actionRow}>
              <QButton
                variant="secondary"
                size="sm"
                icon={<PageFrame size={13} />}
                title={t('tip.bookPages')}
                testId="book-options-customize-pages"
                onClick={() => {
                  void flushAllTextDrafts();
                  onClose?.();
                  setPageDesignTarget({ kind: 'title_page', returnToBookOptions: true });
                }}
              >
                {t('pageDesign.dialogTitle')}
              </QButton>
              {customPageCount > 0 && (
                <span className={styles.artworkCountHint}>
                  {tp('bookOpt.customPagesCount', customPageCount)}
                </span>
              )}
            </div>
          </div>
        </div>
        <QScrollCue visible={hasMoreControls} />
      </div>

      <BookOptionsPreview
        layout={previewLayout}
        toc={previewToc}
        tocPreview={tocPreview}
        bounds={bounds}
        effectiveChapterBreakSpaceMm={volumeSettings.effective_chapter_break_space_mm}
        titlePageLines={volumeSettings.title_page_lines ?? null}
        pending={typographyPending}
        mode={previewMode}
        onModeChange={setPreviewMode}
        linked={linked}
        hoverLink={hoverLink}
        stageHandlers={stageHandlers}
      />
    </div>
  );
}
