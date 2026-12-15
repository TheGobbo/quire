import { useCallback, useEffect, useMemo, useState } from 'react';
import type { TypographyPatch } from '@/client/types';
import { useAssetObjectUrl } from '@/features/useAssetObjectUrl';
import { useI18n } from '@/i18n';
import { suspendedModalOf } from '@/state/store/helpers';
import { useStudioShallow, useStudioStoreApi } from '@/state/studioStore';
import { QOptionsDialog, scrollElementIntoContainer, useBlurCommitField } from '@/ui';
import { BookOpen, FileText, RotateCcw, StackedPages } from '@/ui/icons';
import { woodcutAlphabet } from '@/features/panels/assetNames';
import { buildBookOptionsSections } from './bookOptions.options';
import {
  type BookOptionsFormValues,
  type BookPreviewLink,
  type BookPreviewTab,
  buildBookOptionsResetPatch,
  countCustomBookPages,
  customInkInput,
  hasBookContainers,
  highestTocLevel,
  isBookOptionsAtDefaults,
} from './bookOptionsModel';
import { renderBookOptionsPreview, resolveBookOffView } from './BookOptionsPreview';

/** Width-over-height aspect ratio of a loaded ornament image, or `null` while loading. */
function useImageAspect(url: string | null): number | null {
  const [meta, setMeta] = useState<{ url: string; ratio: number } | null>(null);
  useEffect(() => {
    if (!url) return;
    let cancelled = false;
    const img = new Image();
    img.onload = () => {
      if (!cancelled && img.naturalWidth > 0 && img.naturalHeight > 0) {
        setMeta({ url, ratio: img.naturalWidth / img.naturalHeight });
      }
    };
    img.src = url;
    return () => {
      cancelled = true;
    };
  }, [url]);
  return meta && meta.url === url ? meta.ratio : null;
}

/** Converts a partial `BookOptionsFormValues` change from `QOptionsDialog` into a core patch. */
function toTypographyPatch(patch: Partial<BookOptionsFormValues>): TypographyPatch {
  return patch as TypographyPatch;
}

/**
 * Book Options modal dialog built on the shared `QOptionsDialog` shell (`Sections` pattern,
 * `In the row, cut` values, `Diagram` schematic preview with `Linked part` dimensions).
 */
export function BookOptionsDialog({ fontFamilies }: { fontFamilies: string[] }) {
  const { t, tp, locale } = useI18n();
  const {
    structure,
    volumeSettings,
    localAssets,
    typographyPending,
    spotlight,
    bookOptionsOpen,
    bookOptionsSuspended,
    setBookOptionsOpen,
    setAssetsOpen,
    setPageDesignTarget,
    updateTypography,
  } = useStudioShallow((s) => ({
    structure: s.structure,
    volumeSettings: s.volumeSettings,
    localAssets: s.localAssets,
    typographyPending: s.typographyPending,
    spotlight: s.spotlight,
    bookOptionsOpen: s.activeModal?.kind === 'bookOptions',
    bookOptionsSuspended: suspendedModalOf(s) === 'bookOptions',
    setBookOptionsOpen: s.setBookOptionsOpen,
    setAssetsOpen: s.setAssetsOpen,
    setPageDesignTarget: s.setPageDesignTarget,
    updateTypography: s.updateTypography,
  }));

  const layout = volumeSettings?.layout;
  const toc = volumeSettings?.toc;
  const bounds = volumeSettings?.bounds.layout;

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
    (raw, scope) => {
      const accent_color = customInkInput(raw);
      return accent_color
        ? updateTypography({ accent_color }, true, { volumeId: scope.activeVolumeId })
        : Promise.resolve(true);
    },
    t('errors.invalidColor'),
    studioCommitOpts,
  );

  const [refused, setRefused] = useState<{ selector: string; parent: string } | null>(null);
  const flushAllTextDrafts = useCallback(async (): Promise<boolean> => {
    const fields = [
      [sceneBreakField, 'input-scene-break-glyph', 'select-scene-break-ornament'],
      [tocTitleField, 'input-toc-title', 'switch-toc-enabled'],
      [labelTextField, 'input-chapter-label-text', 'select-chapter-label-mode'],
      [inkField, 'accent-custom-picker', 'accent-swatch-none'],
    ] as const;
    const results = await Promise.all(fields.map(([field]) => field.commit()));
    const failed = fields.find((_, i) => !results[i]);
    if (!failed) return true;
    if (storeApi.getState().spotlight) storeApi.getState().clearSpotlight();
    setRefused({ selector: `[data-testid="${failed[1]}"]`, parent: failed[2] });
    return false;
  }, [sceneBreakField, tocTitleField, labelTextField, inkField, storeApi]);

  // A reply can arrive after a section switch or after its parent turned the field off.
  useEffect(() => {
    if (!bookOptionsOpen || !refused) return;
    const frame = window.requestAnimationFrame(() => {
      const dialog = document.querySelector('[data-testid="typeset-craft-dialog"]');
      const target =
        dialog?.querySelector<HTMLElement>(`${refused.selector}:not(:disabled)`) ??
        dialog?.querySelector<HTMLElement>(`[data-testid="${refused.parent}"]`);
      if (target) {
        scrollElementIntoContainer(target.closest('[data-field]') ?? target, { block: 'center' });
        target.focus({ preventScroll: true });
      }
      setRefused(null);
    });
    return () => window.cancelAnimationFrame(frame);
  }, [bookOptionsOpen, refused]);

  const cancelPendingTextDrafts = useCallback(() => {
    for (const f of [sceneBreakField, tocTitleField, labelTextField, inkField]) f.cancel();
  }, [sceneBreakField, tocTitleField, labelTextField, inkField]);

  const headingArtUrl = useAssetObjectUrl(
    layout?.chapter_heading_ornament_asset ?? null,
    'ornaments',
  );
  const sceneArtUrl = useAssetObjectUrl(layout?.scene_break_asset ?? null, 'ornaments');
  const headingAspect = useImageAspect(headingArtUrl);
  const sceneAspect = useImageAspect(sceneArtUrl);

  const leaveFor = useCallback(
    (open: () => void) => () => {
      void flushAllTextDrafts().then((ok) => {
        if (!ok) return;
        setBookOptionsOpen(false);
        open();
      });
    },
    [flushAllTextDrafts, setBookOptionsOpen],
  );

  const openAssets = useMemo(
    () => leaveFor(() => setAssetsOpen(true, { returnToBookOptions: true })),
    [leaveFor, setAssetsOpen],
  );
  const openBookPages = useMemo(
    () =>
      leaveFor(() =>
        setPageDesignTarget({ kind: 'title_page', returnToBookOptions: true }),
      ),
    [leaveFor, setPageDesignTarget],
  );

  // `QOptionsDialog` flushes text drafts via `onFlushDrafts` before invoking `onOpenChange(false)`.
  const handleOpenChange = useCallback(
    (next: boolean) => {
      setBookOptionsOpen(next);
    },
    [setBookOptionsOpen],
  );

  const handleChange = useCallback(
    (patch: Partial<BookOptionsFormValues>) => {
      void updateTypography(toTypographyPatch(patch));
    },
    [updateTypography],
  );

  if (!layout || !toc || !bounds || !volumeSettings) return null;

  const ornaments = localAssets?.ornaments ?? [];
  const customPageCount = countCustomBookPages(layout);

  const sections = buildBookOptionsSections({
    bounds,
    effectiveChapterBreakSpaceMm: typographyPending
      ? undefined
      : volumeSettings.effective_chapter_break_space_mm,
    fontFamilies,
    ornaments,
    initialsByLetter: woodcutAlphabet(localAssets?.initial_letters),
    artworkDiagnostics: volumeSettings.artwork_diagnostics ?? [],
    defaultChapterLabel: volumeSettings.default_chapter_label,
    bookHasGroups,
    maxTocLevel: stableMaxTocLevel,
    customPageCount,
    labelTextField,
    inkField,
    sceneBreakField,
    tocTitleField,
    t,
    tp,
    onOpenAssets: openAssets,
    onOpenBookPages: openBookPages,
  });

  // Live preview reflects valid uncommitted text drafts immediately and snaps back on refused commit.
  const draftOf = (field: typeof sceneBreakField) =>
    field.draft !== null && !field.error ? field.draft : null;
  const sceneDraft = draftOf(sceneBreakField);
  const labelDraft = draftOf(labelTextField);
  const tocDraft = draftOf(tocTitleField);

  const formValues: BookOptionsFormValues = { ...layout, toc };
  const previewValues: BookOptionsFormValues = {
    ...layout,
    ...(sceneDraft !== null ? { scene_break_glyph: sceneDraft } : {}),
    ...(labelDraft !== null ? { chapter_label_text: labelDraft.trim() || null } : {}),
    toc: tocDraft !== null ? { ...toc, title: tocDraft } : toc,
  };

  const hasTextDraft = [sceneBreakField, tocTitleField, labelTextField, inkField].some(
    (f) => f.draft !== null,
  );
  const atDefaults =
    !hasTextDraft && isBookOptionsAtDefaults(layout, toc, bounds, bookHasGroups);

  return (
    <QOptionsDialog<BookOptionsFormValues, BookPreviewLink, BookPreviewTab>
      open={bookOptionsOpen}
      suspended={bookOptionsSuspended}
      onOpenChange={handleOpenChange}
      title={t('typeset.bookOptionsTitle')}
      size="xl"
      testId="typeset-craft-dialog"
      sections={sections}
      values={formValues}
      bounds={bounds}
      onChange={handleChange}
      revealSelector={refused?.selector ?? spotlight?.selector ?? null}
      onFlushDrafts={flushAllTextDrafts}
      labels={{
        showPreview: t('bookOpt.showPreview'),
        hidePreview: t('bookOpt.hidePreview'),
        previewToggleTestId: 'btn-toggle-options-preview',
      }}
      preview={{
        ariaLabel: t('bookOpt.previewLabel'),
        viewSwitchAriaLabel: t('bookOpt.previewModeAria'),
        viewSwitchTestId: 'book-preview-mode',
        testId: 'book-options-preview',
        stageTestId: 'book-options-preview-stage',
        pending: typographyPending,
        pendingLabel: t('status.updating'),
        offViewForPart: resolveBookOffView,
        views: [
          {
            id: 'chapter',
            label: t('bookOpt.previewChapter'),
            icon: <FileText size={15} />,
            testId: 'book-preview-chapter',
          },
          {
            id: 'body',
            label: t('bookOpt.previewBody'),
            icon: <BookOpen size={15} />,
            testId: 'book-preview-body',
          },
          {
            id: 'pages',
            label: t('bookOpt.previewPages'),
            icon: <StackedPages size={15} />,
            testId: 'book-preview-toc',
          },
        ],
        render: (ctx) =>
          renderBookOptionsPreview({
            ctx: { ...ctx, values: previewValues },
            bounds,
            effectiveChapterBreakSpaceMm: volumeSettings.effective_chapter_break_space_mm,
            defaultChapterLabel: volumeSettings.default_chapter_label,
            titlePageLines: volumeSettings.title_page_lines ?? null,
            tocPreview,
            headingArtUrl,
            headingAspect,
            sceneArtUrl,
            sceneAspect,
            t,
            locale,
          }),
      }}
      footer={{
        reset: {
          label: t('bookOpt.resetDefaults'),
          icon: <RotateCcw size={13} />,
          atDefaults,
          testId: 'book-options-reset',
          onReset: () => {
            cancelPendingTextDrafts();
            void updateTypography(buildBookOptionsResetPatch(bounds, bookHasGroups));
          },
        },
        closeLabel: t('common.close'),
        closeAriaLabel: t('bookOpt.closeAria'),
        closeTestId: 'book-options-close',
      }}
    />
  );
}
