import { useCallback, useEffect, useImperativeHandle, useMemo, useRef, useState } from 'react';
import type { TypographyPatch } from '@/client/types';
import { useI18n } from '@/i18n';
import { useStudioShallow, useStudioStoreApi } from '@/state/studioStore';
import { QScrollCue, useBlurCommitField, usePreviewLinks, useVerticalScrollEdges } from '@/ui';
import optStyles from '@/ui/options/options.module.css';
import { AccentInkSection } from './AccentInkSection';
import {
  BOOK_PREVIEW_LINKS,
  type BookPreviewLink,
  type BookPreviewTab,
  hasBookContainers,
  highestTocLevel,
  customInkInput,
  linkForBookOptionsSelector,
  viewForBookLink,
} from './bookOptionsModel';
import { BookOptionsPreview } from './BookOptionsPreview';
import { BookPagesSection } from './BookPagesSection';
import { ChapterOpenerSection } from './ChapterOpenerSection';
import { OpeningsSection } from './OpeningsSection';
import { PreformattedSection } from './PreformattedSection';
import { RunningHeadSection } from './RunningHeadSection';
import type { BookOptionsSectionProps } from './sectionKit';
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

/**
 * Book Options workspace body (`DA-10`), mounted by the desktop `BookOptionsDialog` and reusable
 * by a phone sheet. It owns the preview links, the preview view, and the typed text drafts; each
 * section renders its own controls.
 */
export function BookOptionsBody({ fontFamilies, bodyRef, onClose }: BookOptionsBodyProps) {
  const { t } = useI18n();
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

  const { linked, hoverLink, linkAttrs, controlsHandlers, stageHandlers } = usePreviewLinks(
    BOOK_PREVIEW_LINKS,
    controlsEl,
    { onFocusLink: followViewForLink },
  );

  // Command Palette spotlight switches the stage to the owning view.
  useEffect(() => {
    if (!spotlight?.selector) return;
    const link = linkForBookOptionsSelector(spotlight.selector);
    if (link) followViewForLink(link);
  }, [spotlight, followViewForLink]);

  const bookHasGroups = Boolean(structure && hasBookContainers(structure.tree));
  const tocPreview = useMemo(() => volumeSettings?.toc_preview ?? [], [volumeSettings?.toc_preview]);
  const maxTocLevel = useMemo(() => highestTocLevel(tocPreview), [tocPreview]);
  // Keep the TOC depth reason stable while a typography reply is in flight so it never flashes.
  const [stableMaxTocLevel, setStableMaxTocLevel] = useState(maxTocLevel);
  if (!typographyPending && stableMaxTocLevel !== maxTocLevel) {
    setStableMaxTocLevel(maxTocLevel);
  }

  const storeApi = useStudioStoreApi();
  const studioCommitOpts = {
    captureScope: () => {
      const { projectGen, activeVolumeId } = storeApi.getState();
      return { projectGen, activeVolumeId };
    },
    isScopeCurrent: (cap: { projectGen: number; activeVolumeId: number }) => {
      const cur = storeApi.getState();
      return cur.projectGen === cap.projectGen && cur.activeVolumeId === cap.activeVolumeId;
    },
    readError: () => {
      const cur = storeApi.getState();
      // `lastError` keeps the engine's raw text; the problem log holds its localized message.
      return (cur.lastError && cur.problemLog[0]?.message) || null;
    },
  };

  const fallbackFieldError = t('errors.invalidSettings');
  const sceneBreakField = useBlurCommitField(
    layout?.scene_break_glyph ?? '',
    (scene_break_glyph, scope) =>
      updateTypography({ scene_break_glyph }, true, { volumeId: scope.activeVolumeId }),
    fallbackFieldError,
    studioCommitOpts,
  );
  const tocTitleField = useBlurCommitField(
    toc?.title ?? '',
    (title, scope) => updateTypography({ toc: { title } }, true, { volumeId: scope.activeVolumeId }),
    fallbackFieldError,
    studioCommitOpts,
  );
  const labelTextField = useBlurCommitField(
    layout?.chapter_label_text ?? '',
    (text, scope) =>
      updateTypography(
        { chapter_label_text: text.trim() ? text : null },
        true,
        { volumeId: scope.activeVolumeId },
      ),
    fallbackFieldError,
    studioCommitOpts,
  );
  const inkField = useBlurCommitField(
    layout?.accent_color ?? '',
    // An emptied box keeps the current ink; black is its own swatch. Core validates the color.
    (raw, scope) => {
      const accent_color = customInkInput(raw);
      return accent_color
        ? updateTypography({ accent_color }, true, { volumeId: scope.activeVolumeId })
        : Promise.resolve(true);
    },
    t('errors.invalidColor'),
    studioCommitOpts,
  );
  const flushAllTextDrafts = useCallback(async () => {
    await Promise.all(
      [sceneBreakField, tocTitleField, labelTextField, inkField].map((f) => f.commit()),
    );
  }, [sceneBreakField, tocTitleField, labelTextField, inkField]);

  const cancelPendingTextDrafts = useCallback(() => {
    for (const f of [sceneBreakField, tocTitleField, labelTextField, inkField]) f.cancel();
  }, [sceneBreakField, tocTitleField, labelTextField, inkField]);

  useImperativeHandle(
    bodyRef,
    () => ({ flushAllTextDrafts, cancelPendingTextDrafts }),
    [flushAllTextDrafts, cancelPendingTextDrafts],
  );

  if (!layout || !toc || !bounds) return null;

  const apply = (link: BookPreviewLink | null, patch: TypographyPatch) => {
    if (link) followViewForLink(link);
    void updateTypography(patch);
  };
  const sectionProps: BookOptionsSectionProps = {
    layout,
    bounds,
    apply,
    follow: followViewForLink,
    linkProps: (link, target = false) => ({
      className: `${styles.linkField} ${linked === link ? styles.linkFieldActive : ''}`,
      ...linkAttrs(link, target),
    }),
  };
  const leaveFor = (open: () => void) => () => {
    void flushAllTextDrafts();
    onClose?.();
    open();
  };
  const openAssets = leaveFor(() => setAssetsOpen(true, { returnToBookOptions: true }));
  const ornaments = localAssets?.ornaments ?? [];

  // A typed draft shows in the preview at once and a refused commit shows the committed value
  // again. The custom ink shows once core accepts it.
  const draftOf = (field: typeof sceneBreakField) =>
    field.draft !== null && !field.error ? field.draft : null;
  const sceneDraft = draftOf(sceneBreakField);
  const labelDraft = draftOf(labelTextField);
  const previewLayout = {
    ...layout,
    ...(sceneDraft !== null ? { scene_break_glyph: sceneDraft } : {}),
    ...(labelDraft !== null ? { chapter_label_text: labelDraft.trim() || null } : {}),
  };
  const tocDraft = draftOf(tocTitleField);
  const previewToc = tocDraft !== null ? { ...toc, title: tocDraft } : toc;

  const customPageCount = [
    layout.title_page_asset,
    layout.end_page_asset,
    ...Object.values(layout.divider_page_assets ?? {}),
  ].filter(Boolean).length;

  return (
    <div className={optStyles.bookOptLayout}>
      <div className={optStyles.bookOptControlsWrap}>
        <div ref={setControlsEl} className={optStyles.bookOptControls} {...controlsHandlers}>
          <ChapterOpenerSection
            {...sectionProps}
            fontFamilies={fontFamilies}
            ornaments={ornaments}
            artworkDiagnostics={volumeSettings.artwork_diagnostics ?? []}
            labelTextField={labelTextField}
            defaultChapterLabel={volumeSettings.default_chapter_label}
            onOpenAssets={openAssets}
          />
          <AccentInkSection {...sectionProps} customField={inkField} />
          <RunningHeadSection {...sectionProps} />
          <OpeningsSection
            {...sectionProps}
            fontFamilies={fontFamilies}
            ornaments={ornaments}
            initials={localAssets?.initials ?? []}
            sceneBreakField={sceneBreakField}
            onOpenAssets={openAssets}
          />
          <PreformattedSection layout={layout} apply={apply} fontFamilies={fontFamilies} />
          <BookPagesSection
            {...sectionProps}
            toc={toc}
            tocTitleField={tocTitleField}
            bookHasGroups={bookHasGroups}
            maxTocLevel={stableMaxTocLevel}
            customPageCount={customPageCount}
            onOpenBookPages={leaveFor(() =>
              setPageDesignTarget({ kind: 'title_page', returnToBookOptions: true }),
            )}
          />
        </div>
        <QScrollCue visible={hasMoreControls} />
      </div>

      <BookOptionsPreview
        layout={previewLayout}
        toc={previewToc}
        tocPreview={tocPreview}
        bounds={bounds}
        effectiveChapterBreakSpaceMm={volumeSettings.effective_chapter_break_space_mm}
        defaultChapterLabel={volumeSettings.default_chapter_label}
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
