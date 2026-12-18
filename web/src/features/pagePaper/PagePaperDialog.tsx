import { useCallback, useRef, useState } from 'react';
import type {
  ImpositionPatch,
  ImpositionPreviewQuery,
  TrimPreset,
  TypographyPatch,
} from '@/client/types';
import type { BookOptionsFormValues } from '@/features/bookOptions/bookOptionsModel';
import { renderBookOptionsPreview } from '@/features/bookOptions/BookOptionsPreview';
import type { ImposeOptionsFormValues } from '@/features/imposeOptions/imposeOptionsModel';
import { renderImposeOptionsPreview } from '@/features/imposeOptions/ImposePreview';
import { useSheetPicks } from '@/features/imposeOptions/sheetFields';
import { useImpositionPreview } from '@/features/imposeOptions/useImpositionPreview';
import { useAssetObjectUrl } from '@/features/useAssetObjectUrl';
import { useI18n } from '@/i18n';
import { useStudioShallow, useStudioStoreApi } from '@/state/studioStore';
import {
  flushFocusedNumberInput,
  normalizeLinkParts,
  type OptionsPreviewRenderContext,
  QOptionsDialog,
} from '@/ui';
import { BookOpen, RotateCcw, SheetFold } from '@/ui/icons';
import {
  buildPagePaperSections,
  FIT_PAGE_SIZE,
  isPagePaperAtDefaults,
  matchedTrimPreset,
  PAGE_PAPER_PARTS,
  type PageSizePick,
  pagePaperBounds,
  type PagePaperPart,
  type PagePaperValues,
  type PagePaperView,
} from './pagePaper.options';

type PagePaperContext = OptionsPreviewRenderContext<PagePaperValues, PagePaperPart, PagePaperView>;

const IMPOSITION_KEYS = ['sheet_width_mm', 'sheet_height_mm', 'format'] as const;

const isOwnPart = (part: string): part is PagePaperPart =>
  (PAGE_PAPER_PARTS as readonly string[]).includes(part);

/**
 * The dialog's context, as one of the reused drawings expects it. The drawings name parts this
 * dialog has no field for; those never light up, carry no link and take no click, so nothing
 * in the drawing looks clickable unless it leads to a field here.
 */
function drawingContext<V, TPart extends string, TView extends string>(
  ctx: PagePaperContext,
  view: TView,
  values: V,
): OptionsPreviewRenderContext<V, TPart, TView> {
  const isLinked = (part: TPart | readonly TPart[]) =>
    normalizeLinkParts<string>(part).some((p) => isOwnPart(p) && ctx.isLinked(p));
  const onPartClick = (part: TPart) => {
    if (isOwnPart(part)) ctx.onPartClick(part);
  };
  return {
    view,
    sectionId: ctx.sectionId,
    values,
    box: ctx.box,
    phone: ctx.phone,
    // Every part of this dialog is a part of both drawings.
    activePart: ctx.activePart as TPart | null,
    isLinked,
    onPartClick,
    partClick: (part) => (isOwnPart(part) ? () => ctx.onPartClick(part) : undefined),
    linkPartProps: (part) =>
      isOwnPart(part)
        ? {
            'data-part': part,
            'data-link': part,
            ...(isLinked(part) ? { 'data-linked': '' as const } : {}),
            onClick: () => ctx.onPartClick(part),
          }
        : { 'data-part': part },
  };
}

const noop = () => {};

/**
 * Page & Paper: the paper, its fold, the page size and the margins of a manuscript, in the order
 * a binder decides them, over the Impose Options sheet drawing and the Book Options page spread.
 * The paper fields edit the one imposition spec the Impose ribbon and Impose Options edit.
 */
export function PagePaperDialog() {
  const i18n = useI18n();
  const { t, formatNumber, locale } = i18n;
  const {
    open,
    projectGen,
    activeVolumeId,
    structure,
    volumeSettings,
    diagnostics,
    typographyPending,
    spotlight,
    setPagePaperOpen,
    updateTypography,
    updateImposition,
    resetPagePaper,
  } = useStudioShallow((s) => ({
    open: s.activeModal?.kind === 'pagePaper',
    projectGen: s.projectGen,
    activeVolumeId: s.activeVolumeId,
    structure: s.structure,
    volumeSettings: s.volumeSettings,
    diagnostics: s.diagnostics,
    typographyPending: s.typographyPending,
    spotlight: s.spotlight,
    setPagePaperOpen: s.setPagePaperOpen,
    updateTypography: s.updateTypography,
    updateImposition: s.updateImposition,
    resetPagePaper: s.resetPagePaper,
  }));

  const imp = volumeSettings?.imposition;
  const layout = volumeSettings?.layout;
  const patchImposition = useCallback(
    (patch: ImpositionPatch) => void updateImposition(patch),
    [updateImposition],
  );
  const storeApi = useStudioStoreApi();
  const readSheet = useCallback(() => storeApi.getState().volumeSettings?.imposition, [storeApi]);
  const sheetPicks = useSheetPicks(imp, patchImposition, readSheet);
  const resetPending = useRef(false);
  // Custom shows the width and height of a preset size while the page size stays the one it was
  // chosen at, in the same book: an undo or any other change of size ends it, as on the sheet.
  const [customTrim, setCustomTrim] = useState<{
    projectGen: number;
    volumeId: number;
    preset: TrimPreset | null;
  } | null>(null);
  const trimPreset = layout && volumeSettings ? matchedTrimPreset(volumeSettings.trim_presets, layout) : null;
  if (
    customTrim &&
    (customTrim.projectGen !== projectGen || customTrim.volumeId !== activeVolumeId || customTrim.preset !== trimPreset)
  ) {
    setCustomTrim(null);
  }
  const customTrimForced = customTrim !== null;

  const caliperMm = volumeSettings?.paper_caliper_mm ?? 0;
  const vol = structure?.volumes.find((v) => v.volume_id === activeVolumeId);
  const compiledPages = diagnostics?.total_pages ?? null;
  const previewQuery: ImpositionPreviewQuery = {
    logical_pages: compiledPages ?? vol?.estimated_pages ?? null,
    source_page_w_mm: layout?.trim_width_mm ?? null,
    source_page_h_mm: layout?.trim_height_mm ?? null,
    upright_source: true,
    caliper_mm: caliperMm,
    margin_inner_mm: layout?.margin_inner_mm ?? null,
    margin_outer_mm: layout?.margin_outer_mm ?? null,
    include_light_table: false,
  };
  // Only the compiled book knows which versos and inserted leaves are blank.
  const sheet = useImpositionPreview(
    open ? imp ?? null : null,
    previewQuery,
    compiledPages ? activeVolumeId : undefined,
  );
  const sceneArtUrl = useAssetObjectUrl(layout?.scene_break_asset ?? null, 'ornaments');
  // Off at each opening: the sheet here shows the pages first, and the fold lines on request.
  const [showGuides, setShowGuides] = useState(false);
  if (!open && showGuides) setShowGuides(false);

  if (!imp || !layout || !volumeSettings) return null;

  const summary = sheet.preview?.summary ?? volumeSettings.imposition_summary;
  const sections = buildPagePaperSections({
    t,
    formatNumber,
    summary: volumeSettings.imposition_summary,
    trimPresets: volumeSettings.trim_presets,
    pageFitFixes: volumeSettings.page_fit_fixes ?? null,
    customTrimForced,
    customSheetForced: sheetPicks.customSheetForced,
    onSelectSheetPreset: sheetPicks.onSelectSheetPreset,
    onSelectOrientation: sheetPicks.onSelectOrientation,
    onSelectTrim: (pick: PageSizePick) => {
      if (pick === 'custom') {
        setCustomTrim({ projectGen, volumeId: activeVolumeId, preset: trimPreset });
        return;
      }
      setCustomTrim(null);
      if (pick === FIT_PAGE_SIZE) {
        void updateTypography({ page_size: 'fit_sheet' });
        return;
      }
      const size = volumeSettings.trim_presets.find((p) => p.preset === pick);
      if (size) void updateTypography({ trim_width_mm: size.width_mm, trim_height_mm: size.height_mm });
    },
    pageFloor: {
      width_mm: volumeSettings.page_floor_width_mm,
      height_mm: volumeSettings.page_floor_height_mm,
    },
    marginsHeld: volumeSettings.margins_held ?? null,
  });

  const values: PagePaperValues = {
    sheet_width_mm: imp.sheet_width_mm,
    sheet_height_mm: imp.sheet_height_mm,
    format: imp.format,
    scaling_mode: imp.scaling_mode,
    trim_width_mm: layout.trim_width_mm,
    trim_height_mm: layout.trim_height_mm,
    margin_inner_mm: layout.margin_inner_mm,
    margin_outer_mm: layout.margin_outer_mm,
    margin_top_mm: layout.margin_top_mm,
    margin_bottom_mm: layout.margin_bottom_mm,
    page_size: layout.page_size,
  };

  const handleChange = (patch: Partial<PagePaperValues>) => {
    const imposition: ImpositionPatch = {};
    const typography: TypographyPatch = {};
    for (const [key, value] of Object.entries(patch)) {
      if ((IMPOSITION_KEYS as readonly string[]).includes(key)) Object.assign(imposition, { [key]: value });
      else if (key !== 'scaling_mode') Object.assign(typography, { [key]: value });
    }
    if (Object.keys(imposition).length) patchImposition(imposition);
    if (Object.keys(typography).length) void updateTypography(typography);
  };

  const bounds = pagePaperBounds(volumeSettings);

  const renderSheet = (ctx: PagePaperContext) => {
    const shown: ImposeOptionsFormValues = {
      ...imp,
      sheet_width_mm: ctx.values.sheet_width_mm,
      sheet_height_mm: ctx.values.sheet_height_mm,
      format: ctx.values.format,
      paper_caliper_mm: caliperMm,
    };
    return renderImposeOptionsPreview({
      ctx: drawingContext(ctx, 'sheet', shown),
      imp,
      bounds: volumeSettings.bounds.imposition,
      preview: sheet.preview,
      previewError: sheet.error,
      onRetry: sheet.retry,
      summary,
      sheetsPerSig: sheet.preview?.plan.sheets_per_sig ?? [imp.sheets_per_signature],
      caliperMm,
      trialCaliper: null,
      side: 'front',
      onSideChange: noop,
      innerSheet: false,
      onInnerSheetChange: noop,
      rotated: false,
      onToggleRotated: noop,
      showGuides,
      onToggleGuides: () => setShowGuides((on) => !on),
      sheetTools: 'guides',
      creepView: 'sheet',
      onCreepViewChange: noop,
      t,
      formatNumber,
    });
  };

  const renderPages = (ctx: PagePaperContext) => {
    const shown: BookOptionsFormValues = {
      ...layout,
      trim_width_mm: ctx.values.trim_width_mm,
      trim_height_mm: ctx.values.trim_height_mm,
      margin_inner_mm: ctx.values.margin_inner_mm,
      margin_outer_mm: ctx.values.margin_outer_mm,
      margin_top_mm: ctx.values.margin_top_mm,
      margin_bottom_mm: ctx.values.margin_bottom_mm,
      toc: volumeSettings.toc,
    };
    return renderBookOptionsPreview({
      ctx: drawingContext(ctx, 'body', shown),
      bounds: volumeSettings.bounds.layout,
      effectiveChapterBreakSpaceMm: volumeSettings.effective_chapter_break_space_mm,
      defaultChapterLabel: volumeSettings.default_chapter_label,
      defaultTocTitle: volumeSettings.default_toc_title,
      titlePageLines: volumeSettings.title_page_lines ?? null,
      tocPreview: volumeSettings.toc_preview ?? [],
      headingArtUrl: null,
      headingAspect: null,
      sceneArtUrl,
      sceneAspect: null,
      marginParts: true,
      t,
      locale,
    });
  };

  return (
    <QOptionsDialog<PagePaperValues, PagePaperPart, PagePaperView>
      open={open}
      onOpenChange={setPagePaperOpen}
      title={t('typeset.pagePaper')}
      size="xl"
      testId="page-paper-dialog"
      sections={sections}
      values={values}
      bounds={bounds}
      onChange={handleChange}
      revealSelector={spotlight?.selector ?? null}
      labels={{
        showPreview: t('bookOpt.showPreview'),
        hidePreview: t('bookOpt.hidePreview'),
        previewToggleTestId: 'btn-toggle-options-preview',
      }}
      preview={{
        ariaLabel: t('impose.preview.tabsLabel'),
        viewSwitchAriaLabel: t('impose.preview.tabsLabel'),
        viewSwitchTestId: 'page-paper-preview-mode',
        testId: 'page-paper-preview',
        stageTestId: 'page-paper-preview-stage',
        pending: typographyPending || (!sheet.fresh && !sheet.error),
        pendingLabel: t('status.updating'),
        views: [
          {
            id: 'sheet',
            label: t('pagePaper.viewSheet'),
            icon: <SheetFold size={15} />,
            testId: 'page-paper-preview-sheet',
          },
          {
            id: 'pages',
            label: t('pagePaper.viewPages'),
            icon: <BookOpen size={15} />,
            testId: 'page-paper-preview-pages',
          },
        ],
        render: (ctx) => (ctx.view === 'pages' ? renderPages(ctx) : renderSheet(ctx)),
      }}
      footer={{
        reset: {
          label: t('bookOpt.resetDefaults'),
          icon: <RotateCcw size={13} />,
          atDefaults: isPagePaperAtDefaults(volumeSettings),
          testId: 'page-paper-reset',
          onReset: async () => {
            // One reset at a time. A size or margin still being typed is saved first: some
            // browsers keep focus in the field when a button is pressed, and its later blur
            // would write the typed value over the reset.
            if (resetPending.current) return;
            resetPending.current = true;
            try {
              flushFocusedNumberInput(document.activeElement?.closest('[role="dialog"]') ?? null);
              if (!(await resetPagePaper())) return;
              sheetPicks.clearCustom();
              setCustomTrim(null);
            } finally {
              resetPending.current = false;
            }
          },
        },
        closeLabel: t('common.close'),
        closeTestId: 'page-paper-close',
      }}
    />
  );
}
