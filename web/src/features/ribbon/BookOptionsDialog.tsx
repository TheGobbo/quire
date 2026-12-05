import { BookOpen, DropCap, PageFrame, Palette, RotateCcw } from '@/ui/icons';
import { useCallback, useEffect, useRef, useState } from 'react';
import type {
  ChapterHeadingStyle,
  ChapterStart,
  PageNumberPosition,
  PageDirection,
  TextDirection,
  TocConfig,
  TocStyle,
  TypographyPatch,
} from '@/client/types';
import studioStyles from '@/components/studio.module.css';
import styles from './OptionsDialog.module.css';
import { inferInitialLetter } from '@/features/panels/inspectorWarnings';
import { useI18n } from '@/i18n';
import { useStudioShallow, useStudioStoreApi } from '@/state/studioStore';
import {
  QButton,
  QDialog,
  QInput,
  QNumberInput,
  QScrollCue,
  QSectionHeading,
  QSelect,
  QSwitch,
  usePreviewLinks,
  useRevealScroll,
  useVerticalScrollEdges,
} from '@/ui';
import {
  BOOK_PREVIEW_LINKS,
  BookOptionsPreview,
  type BookPreviewLink,
  type BookPreviewTab,
  hasBookContainers,
} from './BookOptionsPreview';

// mirrors crates/quire-core/src/model/layout.rs (LayoutSpec::default, TocConfig::default)
export const BOOK_OPTIONS_DEFAULTS = {
  chapter_start: 'recto',
  chapter_heading_style: 'centered',
  page_direction: 'ltr',
  text_direction: 'ltr',
  page_number_position: 'bottom_center',
  scene_break_glyph: '* * *',
  scene_break_asset: null,
  scene_break_height_mm: 10,
  chapter_top_space_mm: 14,
  chapter_break_space_mm: 12,
  drop_cap: { mode: 'none' },
  running_headers: true,
  include_title_page: true,
  include_end_page: false,
  toc: {
    enabled: false,
    title: 'Contents',
    style: 'classic',
    depth: 1,
  },
} satisfies TypographyPatch & { toc: TocConfig };

const TEXT_PATCH_DEBOUNCE_MS = 250;

function useDebouncedTypographyField(commit: (value: string, volumeId: number) => void) {
  const storeApi = useStudioStoreApi();
  const [draft, setDraft] = useState<string | null>(null);
  const timerRef = useRef<number | null>(null);
  const pendingRef = useRef<{ value: string; gen: number; volId: number } | null>(null);
  const commitRef = useRef(commit);
  useEffect(() => {
    commitRef.current = commit;
  }, [commit]);

  const cancel = useCallback(() => {
    if (timerRef.current !== null) {
      window.clearTimeout(timerRef.current);
      timerRef.current = null;
    }
    pendingRef.current = null;
    setDraft(null);
  }, []);

  const flush = useCallback(() => {
    if (timerRef.current !== null) {
      window.clearTimeout(timerRef.current);
      timerRef.current = null;
    }
    const pending = pendingRef.current;
    if (pending === null) return;
    pendingRef.current = null;
    setDraft((cur) => (cur === pending.value ? null : cur));
    const curState = storeApi.getState();
    if (curState.projectGen !== pending.gen || curState.activeVolumeId !== pending.volId) return;
    commitRef.current(pending.value, pending.volId);
  }, [storeApi]);

  const schedule = useCallback(
    (value: string) => {
      setDraft(value);
      const cur = storeApi.getState();
      pendingRef.current = { value, gen: cur.projectGen, volId: cur.activeVolumeId };
      if (timerRef.current !== null) window.clearTimeout(timerRef.current);
      timerRef.current = window.setTimeout(flush, TEXT_PATCH_DEBOUNCE_MS);
    },
    [flush, storeApi],
  );

  useEffect(() => () => flush(), [flush]);

  return { draft, schedule, flush, cancel };
}

/** Book Options: spacious 2-column studio with large live Spread + TOC preview. */
export function BookOptionsDialog({ fontFamilies }: { fontFamilies: string[] }) {
  const { t, tp } = useI18n();
  const {
    structure,
    volumeSettings,
    localAssets,
    bookOptionsOpen,
    setBookOptionsOpen,
    setAssetsOpen,
    setPageDesignTarget,
    updateTypography,
  } = useStudioShallow((s) => ({
    structure: s.structure,
    volumeSettings: s.volumeSettings,
    localAssets: s.localAssets,
    bookOptionsOpen: s.bookOptionsOpen,
    setBookOptionsOpen: s.setBookOptionsOpen,
    setAssetsOpen: s.setAssetsOpen,
    setPageDesignTarget: s.setPageDesignTarget,
    updateTypography: s.updateTypography,
  }));

  const [previewMode, setPreviewMode] = useState<BookPreviewTab>('chapter');
  const [controlsEl, setControlsEl] = useState<HTMLDivElement | null>(null);
  const { canScrollBottom: hasMoreControls } = useVerticalScrollEdges(controlsEl);
  const {
    linked,
    linkAttrs,
    controlsHandlers,
    stageHandlers,
  } = usePreviewLinks(BOOK_PREVIEW_LINKS, controlsEl);
  const linkProps = (link: BookPreviewLink, target = false) => ({
    className: styles.linkField,
    ...linkAttrs(link, target),
  });
  const bookHasGroups = Boolean(structure && hasBookContainers(structure.tree));
  const layout = volumeSettings?.layout;
  const toc = volumeSettings?.toc;
  const tocFieldsRef = useRevealScroll<HTMLDivElement>(Boolean(toc?.enabled));

  // Debounce text inputs so rapid typing updates the live preview immediately without flooding
  // the engine with per-keystroke set_typography patches. Pending drafts flush with autoPreview=true:
  // while the dialog is open layoutSlice defers the refresh into pendingPreviewRefresh, and if the
  // flush lands after close it still schedules the quick preview so the canvas never stays stale.
  const sceneBreakField = useDebouncedTypographyField((scene_break_glyph, volumeId) => {
    void updateTypography({ scene_break_glyph }, true, { volumeId });
  });
  const tocTitleField = useDebouncedTypographyField((title, volumeId) => {
    void updateTypography({ toc: { title } }, true, { volumeId });
  });

  const cancelPendingTextDrafts = useCallback(() => {
    sceneBreakField.cancel();
    tocTitleField.cancel();
  }, [sceneBreakField, tocTitleField]);

  const flushAllTextDrafts = useCallback(() => {
    sceneBreakField.flush();
    tocTitleField.flush();
  }, [sceneBreakField, tocTitleField]);

  const handleOpenChange = useCallback(
    (next: boolean) => {
      if (!next) flushAllTextDrafts();
      setBookOptionsOpen(next);
    },
    [flushAllTextDrafts, setBookOptionsOpen],
  );

  const customPageCount = layout
    ? [
        layout.title_page_asset,
        layout.end_page_asset,
        ...Object.values(layout.divider_page_assets ?? {}),
      ].filter(Boolean).length
    : 0;
  const shownSceneBreak = sceneBreakField.draft ?? layout?.scene_break_glyph ?? '';
  const shownTocTitle = tocTitleField.draft ?? toc?.title ?? '';

  return (
    <QDialog
      open={bookOptionsOpen}
      onOpenChange={handleOpenChange}
      title={t('typeset.bookOptionsTitle')}
      size="xl"
      testId="typeset-craft-dialog"
      footer={({ requestClose }) => (
        <div className={studioStyles.dialogFooterSpread}>
          <QButton
            variant="ghost"
            size="sm"
            icon={<RotateCcw size={13} />}
            testId="book-options-reset"
            onClick={() => {
              cancelPendingTextDrafts();
              void updateTypography({
                ...BOOK_OPTIONS_DEFAULTS,
                toc: {
                  ...BOOK_OPTIONS_DEFAULTS.toc,
                  depth: bookHasGroups ? 2 : BOOK_OPTIONS_DEFAULTS.toc.depth,
                },
              });
            }}
          >
            {t('bookOpt.resetDefaults')}
          </QButton>
          <QButton
            variant="secondary"
            size="sm"
            ariaLabel={t('bookOpt.closeAria')}
            onClick={requestClose}
          >
            {t('common.close')}
          </QButton>
        </div>
      )}
    >
      {layout && toc && (
        <div className={styles.bookOptLayout}>
          <div className={styles.bookOptControlsWrap}>
          <div ref={setControlsEl} className={styles.bookOptControls} {...controlsHandlers}>
            <div className={styles.bookOptSection}>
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

                <div {...linkProps('direction', true)}>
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

                <div {...linkProps('direction')}>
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

                <div
                  {...(layout.chapter_start === 'same_page'
                    ? { className: styles.linkField }
                    : linkProps('chapterSpacing', true))}
                >
                  <QNumberInput
                    label={t('typeset.chapterTopSpace')}
                    title={t('bookOpt.chapterTopSpaceHint')}
                    value={layout.chapter_top_space_mm}
                    min={0}
                    max={80}
                    step={2}
                    unit={t('unit.mm')}
                    testId="input-chapter-top-space"
                    onChange={(chapter_top_space_mm) => {
                      setPreviewMode('chapter');
                      void updateTypography({ chapter_top_space_mm });
                    }}
                  />
                </div>

                {layout.chapter_start === 'same_page' && (
                  <div {...linkProps('chapterSpacing', true)}>
                    <QNumberInput
                      label={t('typeset.chapterBreakSpace')}
                      title={t('bookOpt.chapterBreakSpaceHint')}
                      value={layout.chapter_break_space_mm}
                      min={0}
                      max={60}
                      step={2}
                      unit={t('unit.mm')}
                      testId="input-chapter-break-space"
                      onChange={(chapter_break_space_mm) => {
                        setPreviewMode('chapter');
                        void updateTypography({ chapter_break_space_mm });
                      }}
                    />
                  </div>
                )}
              </div>
            </div>

            <div className={styles.bookOptSection}>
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
                      layout.drop_cap.mode === 'woodcut_images'
                        ? 'woodcut'
                        : layout.drop_cap.mode === 'typographic'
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
                            lines: 3,
                            gap_mm: 2.0,
                          },
                        });
                        return;
                      }
                      void updateTypography({
                        drop_cap:
                          mode === 'typographic'
                            ? { mode: 'typographic', lines: 3, gap_mm: 2.0 }
                            : { mode: 'none' },
                      });
                    }}
                    options={[
                      { value: 'none', label: t('typeset.dropCapNone') },
                      { value: 'typographic', label: t('typeset.dropCapTypographic') },
                      ...((localAssets?.initials.length ?? 0) > 0 ||
                      layout.drop_cap.mode === 'woodcut_images'
                        ? [{ value: 'woodcut' as const, label: t('typeset.dropCapWoodcut') }]
                        : []),
                    ]}
                  />
                </div>

                {layout.drop_cap.mode !== 'none' && (
                  <div className={studioStyles.formRow} style={{ alignItems: 'flex-start' }} {...linkAttrs('dropCap')}>
                    <QNumberInput
                      label={t('bookOpt.dropCapLines')}
                      title={t('bookOpt.dropCapLinesHint')}
                      value={layout.drop_cap.lines}
                      min={2}
                      max={5}
                      step={1}
                      integer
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
                      value={layout.drop_cap.gap_mm}
                      min={0}
                      max={8}
                      step={0.5}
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
                )}
              </div>

              {layout.drop_cap.mode === 'typographic' && (
                <div {...linkProps('dropCap')}>
                  <QSelect
                    label={t('bookOpt.dropCapFont')}
                    title={t('bookOpt.dropCapFontHint')}
                    value={layout.drop_cap.font_family ?? '__body__'}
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
              )}

              <div className={studioStyles.formGrid} style={{ alignItems: 'flex-start' }}>
                {((localAssets?.ornaments.length ?? 0) > 0 || Boolean(layout.scene_break_asset)) && (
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

                {layout.scene_break_asset ? (
                  <div {...linkProps('sceneBreak', true)}>
                    <QNumberInput
                      label={t('bookOpt.ornamentHeight')}
                      title={t('bookOpt.ornamentHeightHint')}
                      value={layout.scene_break_height_mm ?? 10}
                      min={4}
                      max={35}
                      step={1}
                      unit={t('unit.mm')}
                      testId="input-scene-break-height"
                      onChange={(scene_break_height_mm) => {
                        setPreviewMode('body');
                        void updateTypography({ scene_break_height_mm });
                      }}
                    />
                  </div>
                ) : (
                  <div {...linkProps('sceneBreak', true)}>
                    <QInput
                      label={t('typeset.sceneBreak')}
                      title={t('bookOpt.sceneBreakHint')}
                      value={shownSceneBreak}
                      testId="input-scene-break-glyph"
                      onChange={(scene_break_glyph) => {
                        setPreviewMode('body');
                        sceneBreakField.schedule(scene_break_glyph);
                      }}
                      onBlur={sceneBreakField.flush}
                      onEnter={sceneBreakField.flush}
                    />
                  </div>
                )}
              </div>

              <div className={styles.bookOptAssetsBanner}>
                <span>{t('bookOpt.customAssetsBanner')}</span>
                <QButton
                  variant="secondary"
                  size="xs"
                  icon={<Palette size={12} />}
                  testId="book-options-open-assets"
                  onClick={() => {
                    flushAllTextDrafts();
                    setBookOptionsOpen(false);
                    setAssetsOpen(true, { returnToBookOptions: true });
                  }}
                >
                  {t('bookOpt.manageAssets')}
                </QButton>
              </div>
            </div>

            <div className={styles.bookOptSection}>
              <QSectionHeading ruled icon={<BookOpen size={15} aria-hidden="true" />}>
                {t('bookOpt.sectionChrome')}
              </QSectionHeading>
              <div className={studioStyles.formRow}>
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
                <div {...linkProps('titlePage', true)}>
                  <QSwitch
                    label={t('typeset.titlePage')}
                    title={t('bookOpt.titlePageHint')}
                    checked={layout.include_title_page}
                    testId="switch-title-page"
                    onChange={(include_title_page) => {
                      setPreviewMode('toc');
                      void updateTypography({ include_title_page });
                    }}
                  />
                </div>
                <div {...linkProps('toc', true)}>
                  <QSwitch
                    label={t('typeset.toc')}
                    title={t('bookOpt.tocHint')}
                    checked={toc.enabled}
                    testId="switch-toc-enabled"
                    onChange={(enabled) => {
                      setPreviewMode(enabled ? 'toc' : 'chapter');
                      const nextToc: Partial<TocConfig> = { enabled };
                      if (enabled && bookHasGroups && toc.depth === 1) {
                        nextToc.depth = 2;
                      }
                      void updateTypography({ toc: nextToc });
                    }}
                  />
                </div>
                <div {...linkProps('endPage', true)}>
                  <QSwitch
                    label={t('bookOpt.endPageLabel')}
                    title={t('bookOpt.endPageHint')}
                    checked={Boolean(layout.include_end_page)}
                    testId="switch-end-page"
                    onChange={(include_end_page) => {
                      void updateTypography({ include_end_page });
                    }}
                  />
                </div>
              </div>

              {toc.enabled && (
                <div ref={tocFieldsRef} className={studioStyles.formGrid}>
                  <div {...linkProps('tocTitle', true)}>
                    <QInput
                      label={t('typeset.tocTitle')}
                      title={t('bookOpt.tocTitleHint')}
                      value={shownTocTitle}
                      testId="input-toc-title"
                      onChange={(title) => {
                        setPreviewMode('toc');
                        tocTitleField.schedule(title);
                      }}
                      onBlur={tocTitleField.flush}
                      onEnter={tocTitleField.flush}
                    />
                  </div>
                  <div {...linkProps('tocStyle', true)}>
                    <QSelect<TocStyle>
                      label={t('typeset.tocStyle')}
                      title={t('bookOpt.tocStyleHint')}
                      value={toc.style}
                      testId="select-toc-style"
                      onChange={(style) => {
                        setPreviewMode('toc');
                        void updateTypography({ toc: { style } });
                      }}
                      options={[
                        { value: 'classic', label: t('bookOpt.tocStyleClassic') },
                        { value: 'clean', label: t('bookOpt.tocStyleClean') },
                        { value: 'compact', label: t('bookOpt.tocStyleCompact') },
                      ]}
                    />
                  </div>
                  <div {...linkProps('tocStyle')}>
                    <QSelect<string>
                      label={t('typeset.tocDepth')}
                      title={t('bookOpt.tocDepthHint')}
                      value={String(toc.depth)}
                      testId="select-toc-depth"
                      onChange={(val) => {
                        setPreviewMode('toc');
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
                </div>
              )}

              <div className={styles.bookOptAssetsBanner}>
                <span>
                  {t('bookOpt.customPagesBanner')}
                  {customPageCount > 0 && ` · ${tp('bookOpt.customPagesCount', customPageCount)}`}
                </span>
                <QButton
                  variant="secondary"
                  size="xs"
                  icon={<PageFrame size={12} />}
                  title={t('bookOpt.customPagesHint')}
                  testId="book-options-customize-pages"
                  onClick={() => {
                    flushAllTextDrafts();
                    setBookOptionsOpen(false);
                    setPageDesignTarget({ kind: 'title_page', returnToBookOptions: true });
                  }}
                >
                  {t('bookOpt.customizePages')}
                </QButton>
              </div>
            </div>
          </div>
          <QScrollCue visible={hasMoreControls} />
          </div>

          <BookOptionsPreview
            layout={
              sceneBreakField.draft !== null
                ? { ...layout, scene_break_glyph: sceneBreakField.draft }
                : layout
            }
            toc={tocTitleField.draft !== null ? { ...toc, title: tocTitleField.draft } : toc}
            tocPreview={volumeSettings?.toc_preview ?? []}
            structure={structure}
            mode={previewMode}
            onModeChange={setPreviewMode}
            linked={linked}
            stageHandlers={stageHandlers}
          />
        </div>
      )}
    </QDialog>
  );
}
