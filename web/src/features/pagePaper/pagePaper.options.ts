import { createElement } from 'react';
import { inchesFromMm } from '@/client/sheetPresets';
import { marginsHeldText } from '@/client/humanizeError';
import type {
  ImpositionFormat,
  ImpositionSpec,
  ImpositionSummary,
  LayoutSpec,
  MarginsHeld,
  PageDirection,
  PageFitFixes,
  PagePositioning,
  ScalingMode,
  SettingResetFields,
  SourceRotation,
  TextDirection,
  TrimPreset,
  TrimPresetFit,
  VolumeSettingsView,
} from '@/client/types';
import { type MarginLink, MARGIN_LINKS } from '@/features/bookOptions/bookOptionsModel';
import { pageFit, printMm, printMmPrecision, sheetAndFold } from '@/features/printSummary';
import type { I18nContextValue, MessageKey } from '@/i18n';
import type { OptionsFieldDef, OptionsNote, OptionsSectionDef, QSelectOption } from '@/ui';
import { PageFrame, SheetFold } from '@/ui/icons';
import {
  buildSheetFields,
  type SheetFieldPart,
  type SheetFieldsContext,
  type SheetFieldValues,
} from './sheetFields';

export type PagePaperView = 'sheet' | 'pages';

/**
 * The parts the fields light up: on the sheet, the paper and fold, its margin and the page cells;
 * on the page spread, the spine, the text blocks and the page margins.
 */
export type PagePaperPart = SheetFieldPart | 'sheetMargin' | 'cells' | 'binding' | 'textFlow' | MarginLink;

export const PAGE_PAPER_PARTS: readonly PagePaperPart[] = [
  'sheet',
  'format',
  'sheetMargin',
  'cells',
  'binding',
  'textFlow',
  ...MARGIN_LINKS,
];

const PAGES_PARTS: readonly PagePaperPart[] = ['textFlow', ...MARGIN_LINKS];

/**
 * The view to outline while a field's part is pointed at from the other view, or `null` when the
 * current view draws it. The binding shows on both: the spine of the spread, and the page order
 * of the fold on the sheet.
 */
export function viewForPagePaperPart(part: PagePaperPart, currentView: PagePaperView): PagePaperView | null {
  if (part === 'binding') return null;
  const home: PagePaperView = PAGES_PARTS.includes(part) ? 'pages' : 'sheet';
  return home === currentView ? null : home;
}

/** The labels a PDF's source pages turn by, in the order Page & Paper lists them. */
export const SOURCE_ROTATION_LABELS = {
  none: 'impose.rotNone',
  cw90: 'impose.rotCw',
  ccw90: 'impose.rotCcw',
  odd_cw_even_ccw: 'impose.rotOddCw',
  odd_ccw_even_cw: 'impose.rotOddCcw',
} as const satisfies Record<SourceRotation, MessageKey>;

const PAPER_FIT_IMPOSITION = [
  'sheet_width_mm',
  'sheet_height_mm',
  'format',
  'sheet_margin_mm',
  'scaling_mode',
  'page_positioning',
  'page_direction',
] as const;

/**
 * What each section's reset puts back. A PDF's page is its source's: it has no page size, text
 * direction or margins to reset, and turns its source pages instead.
 */
export const PAGE_PAPER_RESET_FIELDS = {
  paper: {
    imposition: PAPER_FIT_IMPOSITION,
    typography: ['page_size', 'trim_width_mm', 'trim_height_mm', 'text_direction'],
  },
  paperPdf: {
    imposition: [...PAPER_FIT_IMPOSITION, 'source_rotation'],
    typography: [],
  },
  margins: {
    typography: ['margin_inner_mm', 'margin_outer_mm', 'margin_top_mm', 'margin_bottom_mm'],
  },
} as const satisfies Record<string, SettingResetFields>;

/** The reset of the section `id`, for a manuscript or for a PDF. */
export function pagePaperResetFields(id: string, canTypeset: boolean): SettingResetFields | null {
  if (id === 'paper') return canTypeset ? PAGE_PAPER_RESET_FIELDS.paper : PAGE_PAPER_RESET_FIELDS.paperPdf;
  if (id === 'margins') return PAGE_PAPER_RESET_FIELDS.margins;
  return null;
}

export type PagePaperValues = SheetFieldValues &
  Pick<ImpositionSpec, 'sheet_margin_mm' | 'page_positioning' | 'page_direction' | 'source_rotation'> &
  Pick<
    LayoutSpec,
    | 'trim_width_mm'
    | 'trim_height_mm'
    | 'margin_inner_mm'
    | 'margin_outer_mm'
    | 'margin_top_mm'
    | 'margin_bottom_mm'
    | 'page_size'
    | 'text_direction'
  >;

const NUM_EPS = 1e-6;

/**
 * The bounds Page & Paper's fields step within. A page narrower than its margins and the text
 * block is refused, so the page size fields stop at the core's page floor for these margins.
 */
export function pagePaperBounds(
  settings: Pick<VolumeSettingsView, 'bounds' | 'page_floor_width_mm' | 'page_floor_height_mm'>,
) {
  const { imposition, layout } = settings.bounds;
  return {
    ...imposition,
    ...layout,
    trim_width_mm: {
      ...layout.trim_width_mm,
      min: Math.max(layout.trim_width_mm.min, settings.page_floor_width_mm),
    },
    trim_height_mm: {
      ...layout.trim_height_mm,
      min: Math.max(layout.trim_height_mm.min, settings.page_floor_height_mm),
    },
  };
}

export type PagePaperField = OptionsFieldDef<PagePaperValues, PagePaperPart, PagePaperView>;

/** The page size option that follows the paper and fold. */
export const FIT_PAGE_SIZE = 'fit';

export type PageSizePick = TrimPreset | typeof FIT_PAGE_SIZE | 'custom';

/** The page size choices; the core gives their sizes and how each lands on the sheet. */
export const TRIM_PRESET_LABELS = {
  a5: 'typeset.trimA5',
  trade: 'typeset.trimTrade',
  pocket: 'typeset.trimPocket',
  royal: 'typeset.trimRoyal',
} as const satisfies Record<TrimPreset, MessageKey>;

type Labels = Pick<I18nContextValue, 't' | 'formatNumber'>;

/** The preset a page size is, by its exact width and height; a turned size is custom. */
export function matchedTrimPreset(
  presets: readonly TrimPresetFit[],
  size: Pick<LayoutSpec, 'trim_width_mm' | 'trim_height_mm'>,
): TrimPreset | null {
  return (
    presets.find((p) => p.width_mm === size.trim_width_mm && p.height_mm === size.trim_height_mm)
      ?.preset ?? null
  );
}

/** "fits", "prints at 94%" (Fit scaling) or "too big" (Original scaling, which would shrink it). */
export function trimFitWord({ t, formatNumber }: Labels, scale: number, mode: ScalingMode): string {
  const { percent, shrunk } = pageFit(scale, mode);
  if (percent === null) return t('pagePaper.fits');
  return shrunk ? t('pagePaper.tooBig') : t('pagePaper.printsAt', { pct: formatNumber(percent, 0) });
}

/**
 * Fit paper & fold first, with the page this paper and fold give, then each page size with how it
 * lands on them. The current size reads the summary's `page_scale`, so its option and the fold's
 * fit line always agree.
 */
export function trimPresetOptions(
  labels: Labels,
  presets: readonly TrimPresetFit[],
  values: PagePaperValues,
  summary: Pick<ImpositionSummary, 'page_scale' | 'page_room_width_mm' | 'page_room_height_mm'> | null,
): QSelectOption[] {
  const { t, formatNumber } = labels;
  const current = values.page_size === 'fit_sheet' ? null : matchedTrimPreset(presets, values);
  // Without a summary only a Fit page knows the room: it is the page.
  const room = t('pane.pdfSize', {
    w: printMm(formatNumber, summary?.page_room_width_mm ?? values.trim_width_mm),
    h: printMm(formatNumber, summary?.page_room_height_mm ?? values.trim_height_mm),
  });
  return [
    { value: FIT_PAGE_SIZE, label: t('pagePaper.fitOption', { size: room }) },
    ...presets.map((p) => {
      const size = t(TRIM_PRESET_LABELS[p.preset], {
        w: formatNumber(p.width_mm),
        h: formatNumber(p.height_mm),
        inchW: formatNumber(inchesFromMm(p.width_mm), 2),
        inchH: formatNumber(inchesFromMm(p.height_mm), 2),
      });
      const scale = p.preset === current && summary ? summary.page_scale : p.page_scale;
      return { value: p.preset, label: `${size} · ${trimFitWord(labels, scale, values.scaling_mode)}` };
    }),
    { value: 'custom', label: t('common.customMm') },
  ];
}

/** A page size's name in the fit note. */
const TRIM_PRESET_NAMES = {
  a5: 'pagePaper.pageA5',
  trade: 'pagePaper.pageTrade',
  pocket: 'pagePaper.pagePocket',
  royal: 'pagePaper.pageRoyal',
} as const satisfies Record<TrimPreset, MessageKey>;

/** A fold with fewer folds than another, as the fix that folds the sheet so. */
const FOLD_IT = {
  folio: 'pagePaper.foldItFolio',
  quarto: 'pagePaper.foldItQuarto',
  octavo: 'pagePaper.foldItOctavo',
} as const satisfies Record<Exclude<ImpositionFormat, 'sextodecimo'>, MessageKey>;

/**
 * The note under Page size. While the page keeps its own size: the largest page this paper and
 * fold hold so, from the core's cell. While Original scaling shrinks it: how much, and the fixes
 * the core found that print it at its own size, a smaller fold or a larger listed paper, or else
 * the largest page size that fits.
 */
export function pageRoomNote(
  labels: Labels,
  values: PagePaperValues,
  summary: Pick<ImpositionSummary, 'page_scale' | 'page_room_width_mm' | 'page_room_height_mm'>,
  trimPresets: readonly TrimPresetFit[],
  fixes: PageFitFixes | null,
): OptionsNote {
  const { t, formatNumber } = labels;
  if (values.page_size === 'fit_sheet') {
    return { text: t('pagePaper.followsSheet'), tone: 'muted', testId: 'page-room-note' };
  }
  const room = {
    w: printMm(formatNumber, summary.page_room_width_mm),
    h: printMm(formatNumber, summary.page_room_height_mm),
  };
  const { percent, shrunk } = pageFit(summary.page_scale, values.scaling_mode);
  if (!shrunk) return { text: t('pagePaper.upTo', room), tone: 'muted', testId: 'page-room-note' };

  const preset = matchedTrimPreset(trimPresets, values);
  const shrunkLine = t('pagePaper.pageShrunk', {
    page: t(preset ? TRIM_PRESET_NAMES[preset] : 'pagePaper.yourPage'),
    pct: formatNumber(percent ?? 0, 0),
    ...sheetAndFold(labels, values),
  });
  const fold = fixes?.format && fixes.format !== 'sextodecimo' ? t(FOLD_IT[fixes.format]) : null;
  const paper = fixes?.sheet?.name ?? null;
  const fix = fold && paper
    ? t('pagePaper.fullSizeFoldOrPaper', { foldFix: fold, paper })
    : fold
      ? t('pagePaper.fullSizeFold', { foldFix: fold })
      : paper
        ? t('pagePaper.fullSizePaper', { paper })
        : t('pagePaper.fullSizePageUpTo', room);
  return { text: `${shrunkLine} ${fix}`, tone: 'warn', testId: 'page-room-note' };
}

export interface PagePaperBuilderContext
  extends Omit<SheetFieldsContext<PagePaperValues, PagePaperView>, 'summary' | 'formatView'> {
  /** A manuscript: Quire sets its pages, so it has a page size, a text direction and margins. */
  canTypeset: boolean;
  summary: Pick<ImpositionSummary, 'page_scale' | 'page_room_width_mm' | 'page_room_height_mm'> | null;
  trimPresets: readonly TrimPresetFit[];
  /** What the core found would print the current page at its own size, when it does not. */
  pageFitFixes: PageFitFixes | null;
  /** Custom stays picked, with its width and height, until the page size changes. */
  customTrimForced: boolean;
  onSelectTrim: (pick: PageSizePick) => void;
  /** The smallest page the current margins allow, from the core. */
  pageFloor: { width_mm: number; height_mm: number };
  /** The margin pairs a Fit page holds back for its text block, from the core. */
  marginsHeld: MarginsHeld | null;
  /** The core's warning that the text runs against the binding, shown under the pair. */
  directionNote: string | null;
}

/**
 * The note under a page side at the core's page floor: the smallest page these margins allow,
 * with the margins and text block that add up to it.
 */
export function pageFloorNote(
  { t, formatNumber }: Labels,
  side: number,
  floor: number,
  margins: readonly [number, number],
): OptionsNote | null {
  if (side > floor + NUM_EPS) return null;
  const [a, b] = margins;
  const mm = (v: number) => formatNumber(v, 2);
  return {
    text: t('pagePaper.pageFloor', { n: mm(floor) }),
    tip: t('pagePaper.pageFloorTip', { a: mm(a), b: mm(b), sum: mm(a + b), text: mm(floor - a - b) }),
    tone: 'warn',
    testId: 'page-floor-note',
  };
}

interface MarginField {
  id: keyof PagePaperValues;
  part: MarginLink;
  label: MessageKey;
  title: MessageKey;
  ariaLabel: MessageKey;
  testId: string;
}

const MARGINS: readonly MarginField[] = [
  {
    id: 'margin_inner_mm', part: 'marginInner', label: 'typeset.marginInner', title: 'tip.marginInner',
    ariaLabel: 'palette.cmd.marginInner.beacon', testId: 'input-margin-inner-dialog',
  },
  {
    id: 'margin_outer_mm', part: 'marginOuter', label: 'typeset.marginOuter', title: 'tip.marginOuter',
    ariaLabel: 'palette.cmd.marginOuter.beacon', testId: 'input-margin-outer-dialog',
  },
  {
    id: 'margin_top_mm', part: 'marginTop', label: 'typeset.marginTop', title: 'tip.marginTop',
    ariaLabel: 'palette.cmd.marginTop.beacon', testId: 'input-margin-top-dialog',
  },
  {
    id: 'margin_bottom_mm', part: 'marginBottom', label: 'typeset.marginBottom', title: 'tip.marginBottom',
    ariaLabel: 'palette.cmd.marginBottom.beacon', testId: 'input-margin-bottom-dialog',
  },
];

/**
 * Page & Paper: the paper, its fold and how the pages sit on it, then the page's margins, in the
 * order a binder decides them. Paper & Fit shows the sheet; Margins shows the page spread. A PDF
 * brings its own pages: it has no page size, text direction or margins, and can turn its source
 * pages instead.
 */
export function buildPagePaperSections(
  ctx: PagePaperBuilderContext,
): readonly OptionsSectionDef<PagePaperValues, PagePaperPart, PagePaperView>[] {
  const {
    t, formatNumber, canTypeset, summary, trimPresets, pageFitFixes, customTrimForced, onSelectTrim, pageFloor,
    marginsHeld, directionNote,
  } = ctx;
  const unit = t('unit.mm');
  const fit = (v: PagePaperValues) => v.page_size === 'fit_sheet';
  const custom = (v: PagePaperValues) =>
    customTrimForced || (!fit(v) && matchedTrimPreset(trimPresets, v) === null);
  const trimSide = (
    id: 'trim_width_mm' | 'trim_height_mm',
    label: MessageKey,
    title: MessageKey,
    testId: string,
  ): PagePaperField => ({
    id,
    label: t(label),
    title: t(title),
    control: 'number',
    step: 1,
    unit,
    part: 'cells',
    testId,
    show: custom,
    notePlacement: 'below',
    note: (v) => id === 'trim_width_mm'
      ? pageFloorNote({ t, formatNumber }, v.trim_width_mm, pageFloor.width_mm, [v.margin_inner_mm, v.margin_outer_mm])
      : pageFloorNote({ t, formatNumber }, v.trim_height_mm, pageFloor.height_mm, [v.margin_top_mm, v.margin_bottom_mm]),
  });
  const heldNote = (v: PagePaperValues): OptionsNote | null =>
    fit(v) && marginsHeld
      ? {
          text: marginsHeldText(marginsHeld, { t, formatNumber }),
          tip: t('pagePaper.marginsHeldTip'),
          tone: 'warn',
          testId: 'margins-held-note',
        }
      : null;
  const pageSize: PagePaperField = {
    id: 'trim_preset',
    label: t('pagePaper.pageSize'),
    title: t('tip.trimPreset'),
    control: 'select',
    part: 'cells',
    partTarget: true,
    testId: 'select-trim-preset-dialog',
    // The fit after each size changes its label's length.
    fitOptions: true,
    get: (v) => (custom(v) ? 'custom' : fit(v) ? FIT_PAGE_SIZE : matchedTrimPreset(trimPresets, v)),
    set: (next) => {
      onSelectTrim(next as PageSizePick);
      return {};
    },
    options: (v) => trimPresetOptions({ t, formatNumber }, trimPresets, v, summary),
    notePlacement: 'below',
    note: (v) =>
      summary ? pageRoomNote({ t, formatNumber }, v, summary, trimPresets, pageFitFixes) : null,
    sub: [
      trimSide('trim_width_mm', 'common.width', 'tip.trimWidth', 'input-trim-width-dialog'),
      trimSide('trim_height_mm', 'typeset.trimHeight', 'tip.trimHeight', 'input-trim-height-dialog'),
    ],
  };
  // Both drawings show the binding, so pointing at it keeps the view the user is on.
  const bindingDirection: PagePaperField = {
    id: 'page_direction',
    label: t('impose.bindingDirection'),
    title: t('impose.bindingDirectionHint'),
    control: 'select',
    part: 'binding',
    partTarget: true,
    view: (_v, current) => current,
    testId: 'select-page-direction',
    options: [
      { value: 'ltr', label: t('typeset.dirLtr') },
      { value: 'rtl', label: t('typeset.dirRtl') },
    ] satisfies readonly QSelectOption<PageDirection>[],
  };
  // Independent of the binding: the core sets left-to-right text in a right-bound book.
  const textDirection: PagePaperField = {
    id: 'text_direction',
    label: t('typeset.textDirection'),
    title: t('bookOpt.textDirHint'),
    control: 'select',
    part: 'textFlow',
    partTarget: true,
    view: 'pages',
    testId: 'select-text-direction',
    options: [
      { value: 'ltr', label: t('typeset.textLtr') },
      { value: 'rtl', label: t('typeset.textRtl') },
    ] satisfies readonly QSelectOption<TextDirection>[],
    notePlacement: 'below',
    note: () => (directionNote ? { text: directionNote, tone: 'warn', testId: 'direction-mismatch-note' } : null),
  };
  const sourceRotation: PagePaperField = {
    id: 'source_rotation',
    label: t('impose.sourceRotation'),
    title: t('palette.cmd.sourceRotation.hint'),
    control: 'select',
    part: 'cells',
    testId: 'select-source-rotation',
    get: (v) => v.source_rotation ?? 'none',
    options: (Object.keys(SOURCE_ROTATION_LABELS) as SourceRotation[]).map((value) => ({
      value,
      label: t(SOURCE_ROTATION_LABELS[value]),
    })),
  };
  const paper: OptionsSectionDef<PagePaperValues, PagePaperPart, PagePaperView> = {
    id: 'paper',
    label: t('pagePaper.sectionPaperFit'),
    icon: createElement(SheetFold, { size: 15, 'aria-hidden': true }),
    view: 'sheet',
    items: [
      {
        kind: 'group',
        id: 'paper-fold',
        label: t('pagePaper.paperFold'),
        fields: buildSheetFields<PagePaperValues, PagePaperView>({ ...ctx, formatView: 'sheet' }),
      },
      {
        kind: 'group',
        id: 'page-fit',
        label: t('pagePaper.pageFit'),
        fields: [
          {
            id: 'sheet_margin_mm',
            label: t('impose.sheetMargin'),
            title: t('impose.sheetMarginHint'),
            control: 'number',
            boundKey: 'sheet_margin_mm',
            precision: printMmPrecision,
            step: 0.5,
            unit,
            part: 'sheetMargin',
            partTarget: true,
            testId: 'input-sheet-margin',
          },
          ...(canTypeset ? [pageSize] : []),
          {
            id: 'scaling_mode',
            label: t('impose.scalingMode'),
            title: t('impose.scalingHint'),
            control: 'select',
            part: 'cells',
            partTarget: true,
            testId: 'select-scaling-mode',
            options: [
              { value: 'original', label: t('impose.scalingOriginal') },
              { value: 'fit', label: t('impose.scalingFit') },
            ] satisfies readonly QSelectOption<ScalingMode>[],
          },
          {
            id: 'page_positioning',
            label: t('impose.pagePositioning'),
            title: t('impose.posHint'),
            control: 'select',
            part: 'cells',
            testId: 'select-page-positioning',
            options: [
              { value: 'spine_aligned', label: t('impose.posSpine') },
              { value: 'centered', label: t('impose.posCentered') },
            ] satisfies readonly QSelectOption<PagePositioning>[],
          },
          bindingDirection,
          ...(canTypeset ? [textDirection] : [sourceRotation]),
        ],
      },
    ],
  };
  if (!canTypeset) return [paper];
  return [
    paper,
    {
      id: 'margins',
      label: t('pagePaper.margins'),
      icon: createElement(PageFrame, { size: 15, 'aria-hidden': true }),
      view: 'pages',
      items: MARGINS.map(({ id, part, label, title, ariaLabel, testId }, i): PagePaperField => ({
        id,
        label: t(label),
        ariaLabel: t(ariaLabel),
        title: t(title),
        control: 'number',
        step: 0.5,
        unit,
        part,
        partTarget: true,
        testId,
        ...(i === MARGINS.length - 1 ? { note: heldNote, notePlacement: 'below' as const } : {}),
      })),
    },
  ];
}
