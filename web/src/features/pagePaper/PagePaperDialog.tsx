import { useCallback, useState } from 'react';
import { formatStructuredWarning } from '@/client/humanizeError';
import type {
  ImpositionPatch,
  ImpositionPreviewQuery,
  StructuredWarning,
  TrimPreset,
  TypographyPatch,
} from '@/client/types';
import type { BookOptionsFormValues } from '@/features/bookOptions/bookOptionsModel';
import { renderBookOptionsPreview } from '@/features/bookOptions/BookOptionsPreview';
import type { ImposeFigureValues } from '@/features/imposeFigures/imposeFigureModel';
import { renderImposePreview } from '@/features/imposeFigures/ImposePreview';
import { canStageImposition, useImpositionPreview } from '@/features/imposeFigures/useImpositionPreview';
import { useAssetObjectUrl } from '@/features/useAssetObjectUrl';
import { useSectionReset } from '@/features/useSectionReset';
import { useI18n } from '@/i18n';
import { useStudioShallow, useStudioStoreApi } from '@/state/studioStore';
import {
  normalizeLinkParts,
  type OptionsPreviewRenderContext,
  QOptionsDialog,
} from '@/ui';
import { BookOpen, RotateCcw, SheetFold } from '@/ui/icons';
import {
  buildPagePaperSections,
  FIT_PAGE_SIZE,
  matchedTrimPreset,
  PAGE_PAPER_PARTS,
  type PageSizePick,
  pagePaperBounds,
  type PagePaperPart,
  pagePaperResetFields,
  type PagePaperValues,
  type PagePaperView,
  viewForPagePaperPart,
} from './pagePaper.options';
import { useSheetPicks } from './sheetFields';

type PagePaperContext = OptionsPreviewRenderContext<PagePaperValues, PagePaperPart, PagePaperView>;

const IMPOSITION_KEYS = [
  'sheet_width_mm',
  'sheet_height_mm',
  'format',
  'sheet_margin_mm',
  'scaling_mode',
  'page_positioning',
  'page_direction',
  'source_rotation',
] as const satisfies readonly (keyof ImpositionPatch & keyof PagePaperValues)[];

const isOwnPart = (part: string): part is PagePaperPart =>
  (PAGE_PAPER_PARTS as readonly string[]).includes(part);

/** On the sheet, the fold's page order is where the binding direction shows. */
const SHEET_SHARED_PARTS: Readonly<Record<string, PagePaperPart>> = { format: 'binding' };

/** The core's warning that the text direction runs against the binding, for this volume. */
function isDirectionMismatch(warning: StructuredWarning, volumeId: number): boolean {
  const detail = warning.detail;
  if (detail?.kind === 'text_page_direction_mismatch') return true;
  return detail?.kind === 'book_rtl_direction_mismatch' && detail.volume_id === volumeId;
}

/**
 * The dialog's context, as one of the reused drawings expects it. The drawings name parts this
 * dialog has no field for; those never light up, carry no link and take no click, so nothing
 * in the drawing looks clickable unless it leads to a field here. A drawn part in `shared` also
 * lights up for the field of the part it stands for.
 */
function drawingContext<V, TPart extends string, TView extends string>(
  ctx: PagePaperContext,
  view: TView,
  values: V,
  shared: Readonly<Record<string, PagePaperPart>> = {},
): OptionsPreviewRenderContext<V, TPart, TView> {
  const fieldsOf = (part: string): PagePaperPart[] => [
    ...(isOwnPart(part) ? [part] : []),
    ...(shared[part] ? [shared[part]] : []),
  ];
  const isLinked = (part: TPart | readonly TPart[]) =>
    normalizeLinkParts<string>(part).some((p) => fieldsOf(p).some((own) => ctx.isLinked(own)));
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
 * Page & Paper: the paper, its fold and how the pages sit on it, then the page margins, in the
 * order a binder decides them, over the imposition sheet figure and the Book Options page spread.
 * Every sheet and page geometry setting of the book lives here, for a manuscript and for a PDF;
 * the paper fields edit the one imposition spec the Impose ribbon edits too.
 */
export function PagePaperDialog() {
  const i18n = useI18n();
  const { t, formatNumber, locale } = i18n;
  const {
    open,
    projectGen,
    activeVolumeId,
    structure,
    canTypeset,
    volumeSettings,
    diagnostics,
    typographyPending,
    spotlight,
    setPagePaperOpen,
    updateTypography,
    updateImposition,
    stageImposition,
  } = useStudioShallow((s) => ({
    open: s.activeModal?.kind === 'pagePaper',
    projectGen: s.projectGen,
    activeVolumeId: s.activeVolumeId,
    structure: s.structure,
    canTypeset: s.capabilities.can_typeset,
    volumeSettings: s.volumeSettings,
    diagnostics: s.diagnostics,
    typographyPending: s.typographyPending,
    spotlight: s.spotlight,
    setPagePaperOpen: s.setPagePaperOpen,
    updateTypography: s.updateTypography,
    updateImposition: s.updateImposition,
    stageImposition: s.stageImposition,
  }));

  const imp = volumeSettings?.imposition;
  const layout = volumeSettings?.layout;
  // Settings the live sheet already shows step without a round trip, as in Impose Options.
  const patchImposition = useCallback(
    (patch: ImpositionPatch) => {
      if (canStageImposition(patch)) stageImposition(patch);
      else void updateImposition(patch);
    },
    [stageImposition, updateImposition],
  );
  const storeApi = useStudioStoreApi();
  const readSheet = useCallback(() => storeApi.getState().volumeSettings?.imposition, [storeApi]);
  const sheetPicks = useSheetPicks(imp, patchImposition, readSheet);
  const sectionReset = useSectionReset();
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

  // The sheet figure reads the book as Impose Options does: a PDF's pages and their boxes come
  // from the session, a manuscript sends its page size, page count and margins.
  const pdf = structure?.source_kind === 'pdf' ? structure.pdf_source : null;
  const vol = structure?.volumes.find((v) => v.volume_id === activeVolumeId);
  const compiledPages = diagnostics?.total_pages ?? structure?.pdf_source?.page_count ?? null;
  const sourcePage = pdf ? null : layout;
  const previewQuery: ImpositionPreviewQuery = {
    logical_pages: pdf ? null : diagnostics?.total_pages ?? vol?.estimated_pages ?? null,
    source_page_w_mm: sourcePage?.trim_width_mm ?? null,
    source_page_h_mm: sourcePage?.trim_height_mm ?? null,
    upright_source: !pdf,
    caliper_mm: volumeSettings?.paper_caliper_mm,
    margin_inner_mm: canTypeset && layout ? layout.margin_inner_mm : null,
    margin_outer_mm: canTypeset && layout ? layout.margin_outer_mm : null,
    include_light_table: false,
  };
  // Only the compiled book knows which versos and inserted leaves are blank.
  const sheet = useImpositionPreview(
    open ? imp ?? null : null,
    previewQuery,
    pdf || compiledPages ? activeVolumeId : undefined,
  );
  const sceneArtUrl = useAssetObjectUrl(canTypeset ? layout?.scene_break_asset ?? null : null, 'ornaments');
  // Off at each opening: the sheet here shows the pages first, and the fold lines on request.
  const [showGuides, setShowGuides] = useState(false);
  if (!open && showGuides) setShowGuides(false);

  if (!imp || !layout || !volumeSettings) return null;
  const caliperMm = volumeSettings.paper_caliper_mm;

  const summary = sheet.preview?.summary ?? volumeSettings.imposition_summary;
  const mismatch = canTypeset
    ? volumeSettings.structured_warnings?.find((w) => isDirectionMismatch(w, activeVolumeId))
    : undefined;
  const sections = buildPagePaperSections({
    t,
    formatNumber,
    canTypeset,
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
    directionNote: mismatch ? formatStructuredWarning(mismatch, i18n) : null,
  }).map((section) => {
    const fields = pagePaperResetFields(section.id, canTypeset);
    if (!fields) return section;
    return {
      ...section,
      // The paper section also puts back the size pickers it keeps outside the book.
      reset: sectionReset(
        fields,
        section.id === 'paper'
          ? {
              onAfterReset: () => {
                sheetPicks.clearCustom();
                setCustomTrim(null);
              },
            }
          : {},
      ),
    };
  });

  const values: PagePaperValues = {
    sheet_width_mm: imp.sheet_width_mm,
    sheet_height_mm: imp.sheet_height_mm,
    format: imp.format,
    sheet_margin_mm: imp.sheet_margin_mm,
    scaling_mode: imp.scaling_mode,
    page_positioning: imp.page_positioning,
    page_direction: imp.page_direction,
    source_rotation: imp.source_rotation,
    trim_width_mm: layout.trim_width_mm,
    trim_height_mm: layout.trim_height_mm,
    margin_inner_mm: layout.margin_inner_mm,
    margin_outer_mm: layout.margin_outer_mm,
    margin_top_mm: layout.margin_top_mm,
    margin_bottom_mm: layout.margin_bottom_mm,
    page_size: layout.page_size,
    text_direction: layout.text_direction,
  };

  // The binding direction is written as the imposition's, the one name core keeps for it.
  const handleChange = (patch: Partial<PagePaperValues>) => {
    const imposition: ImpositionPatch = {};
    const typography: TypographyPatch = {};
    for (const [key, value] of Object.entries(patch)) {
      if ((IMPOSITION_KEYS as readonly string[]).includes(key)) Object.assign(imposition, { [key]: value });
      else Object.assign(typography, { [key]: value });
    }
    if (Object.keys(imposition).length) patchImposition(imposition);
    if (Object.keys(typography).length) void updateTypography(typography);
  };

  const bounds = pagePaperBounds(volumeSettings);

  const renderSheet = (ctx: PagePaperContext) => {
    const shown: ImposeFigureValues = {
      ...imp,
      sheet_width_mm: ctx.values.sheet_width_mm,
      sheet_height_mm: ctx.values.sheet_height_mm,
      format: ctx.values.format,
      sheet_margin_mm: ctx.values.sheet_margin_mm,
      scaling_mode: ctx.values.scaling_mode,
      page_positioning: ctx.values.page_positioning,
      page_direction: ctx.values.page_direction,
      source_rotation: ctx.values.source_rotation,
      paper_caliper_mm: caliperMm,
    };
    return renderImposePreview({
      ctx: drawingContext(ctx, 'sheet', shown, SHEET_SHARED_PARTS),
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
      page_direction: ctx.values.page_direction,
      text_direction: ctx.values.text_direction,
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
      pagePaperParts: true,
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
        offViewForPart: (part, currentView) =>
          canTypeset ? viewForPagePaperPart(part, currentView) : null,
        views: [
          {
            id: 'sheet',
            label: t('pagePaper.viewSheet'),
            icon: <SheetFold size={15} />,
            testId: 'page-paper-preview-sheet',
          },
          ...(canTypeset
            ? [
                {
                  id: 'pages' as const,
                  label: t('pagePaper.viewPages'),
                  icon: <BookOpen size={15} />,
                  testId: 'page-paper-preview-pages',
                },
              ]
            : []),
        ],
        render: (ctx) => (ctx.view === 'pages' ? renderPages(ctx) : renderSheet(ctx)),
      }}
      footer={{
        reset: {
          label: (section) => t('common.resetSection', { section }),
          compactLabel: t('common.reset'),
          icon: <RotateCcw size={13} />,
          testId: 'page-paper-reset',
        },
        closeLabel: t('common.close'),
        closeTestId: 'page-paper-close',
      }}
    />
  );
}
