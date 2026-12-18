import { createElement } from 'react';
import { inchesFromMm } from '@/client/sheetPresets';
import { marginsHeldText } from '@/client/humanizeError';
import type {
  ImpositionFormat,
  ImpositionSummary,
  LayoutSpec,
  MarginsHeld,
  PageFitFixes,
  ScalingMode,
  TrimPreset,
  TrimPresetFit,
  VolumeSettingsView,
} from '@/client/types';
import { type MarginLink, MARGIN_LINKS } from '@/features/bookOptions/bookOptionsModel';
import {
  buildSheetFields,
  type SheetFieldPart,
  type SheetFieldsContext,
  type SheetFieldValues,
} from '@/features/imposeOptions/sheetFields';
import { pageFit, printMm, sheetAndFold } from '@/features/printSummary';
import type { I18nContextValue, MessageKey } from '@/i18n';
import type { OptionsFieldDef, OptionsNote, OptionsSectionDef, QSelectOption } from '@/ui';
import { PageFrame } from '@/ui/icons';

export type PagePaperView = 'sheet' | 'pages';

/** The parts the fields light up: the paper and fold, the page in its cell, and the margins. */
export type PagePaperPart = SheetFieldPart | 'cells' | MarginLink;

export const PAGE_PAPER_PARTS: readonly PagePaperPart[] = ['sheet', 'format', 'cells', ...MARGIN_LINKS];

export type PagePaperValues = SheetFieldValues &
  Pick<
    LayoutSpec,
    | 'trim_width_mm'
    | 'trim_height_mm'
    | 'margin_inner_mm'
    | 'margin_outer_mm'
    | 'margin_top_mm'
    | 'margin_bottom_mm'
    | 'page_size'
  >;

const NUM_EPS = 1e-6;

/**
 * True while every setting the core's Page & Paper reset puts back is at a new book's value: the
 * paper, fold and sheet margin of `imposition_defaults`, a Fit page and the default margins.
 * Disables Reset Defaults. A Fit page's size follows the paper, so it is not compared.
 */
export function isPagePaperAtDefaults(
  settings: Pick<VolumeSettingsView, 'layout' | 'imposition' | 'imposition_defaults' | 'bounds'>,
): boolean {
  const { layout, imposition, imposition_defaults: imp, bounds } = settings;
  const same = (a: number, b: number) => Math.abs(a - b) <= NUM_EPS;
  return (
    same(imposition.sheet_width_mm, imp.sheet_width_mm) &&
    same(imposition.sheet_height_mm, imp.sheet_height_mm) &&
    same(imposition.sheet_margin_mm, imp.sheet_margin_mm) &&
    imposition.format === imp.format &&
    layout.page_size === 'fit_sheet' &&
    MARGIN_FIELDS.every((id) => same(layout[id], bounds.layout[id].default))
  );
}

const MARGIN_FIELDS = ['margin_inner_mm', 'margin_outer_mm', 'margin_top_mm', 'margin_bottom_mm'] as const;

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
 * Page & Paper: the paper and its fold, the page size on it, then the page's margins, in the
 * order a binder decides them. Paper and page show the sheet; margins show the page spread.
 */
export function buildPagePaperSections(
  ctx: PagePaperBuilderContext,
): readonly OptionsSectionDef<PagePaperValues, PagePaperPart, PagePaperView>[] {
  const {
    t, formatNumber, summary, trimPresets, pageFitFixes, customTrimForced, onSelectTrim, pageFloor, marginsHeld,
  } = ctx;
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
    unit: t('unit.mm'),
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
  return [
    {
      id: 'page-paper',
      label: t('typeset.pagePaper'),
      icon: createElement(PageFrame, { size: 15, 'aria-hidden': true }),
      view: 'sheet',
      items: [
        {
          kind: 'group',
          id: 'paper',
          label: t('pagePaper.paper'),
          fields: buildSheetFields<PagePaperValues, PagePaperView>({ ...ctx, formatView: 'sheet' }),
        },
        {
          kind: 'group',
          id: 'page',
          label: t('pagePaper.page'),
          fields: [
            {
              id: 'trim_preset',
              label: t('pagePaper.pageSize'),
              title: t('tip.trimPreset'),
              control: 'select',
              part: 'cells',
              partTarget: true,
              view: 'sheet',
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
            },
          ],
        },
        {
          kind: 'group',
          id: 'margins',
          label: t('pagePaper.margins'),
          fields: MARGINS.map(({ id, part, label, title, ariaLabel, testId }, i): PagePaperField => ({
            id,
            label: t(label),
            ariaLabel: t(ariaLabel),
            title: t(title),
            control: 'number',
            step: 0.5,
            unit: t('unit.mm'),
            part,
            partTarget: true,
            view: 'pages',
            testId,
            ...(i === MARGINS.length - 1 ? { note: heldNote, notePlacement: 'below' as const } : {}),
          })),
        },
      ],
    },
  ];
}
