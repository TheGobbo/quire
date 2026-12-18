import { createElement } from 'react';
import { inchesFromMm } from '@/client/sheetPresets';
import type {
  ContractBounds,
  ImpositionFormat,
  ImpositionSummary,
  LayoutSpec,
  PageFitFixes,
  ScalingMode,
  TrimPreset,
  TrimPresetFit,
} from '@/client/types';
import { type MarginLink, MARGIN_LINKS } from '@/features/bookOptions/bookOptionsModel';
import {
  buildSheetFields,
  buildSheetResetPatch,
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
  >;

/** Reset Defaults for every field Page & Paper shows: the paper, its fold, the page size and the margins. */
export function buildPagePaperResetPatch(bounds: ContractBounds): Partial<PagePaperValues> {
  const { layout } = bounds;
  return {
    ...buildSheetResetPatch(bounds.imposition),
    trim_width_mm: layout.trim_width_mm.default,
    trim_height_mm: layout.trim_height_mm.default,
    margin_inner_mm: layout.margin_inner_mm.default,
    margin_outer_mm: layout.margin_outer_mm.default,
    margin_top_mm: layout.margin_top_mm.default,
    margin_bottom_mm: layout.margin_bottom_mm.default,
  };
}

const NUM_EPS = 1e-6;

/** True while every field Page & Paper resets is at its default (disables Reset Defaults). */
export function isPagePaperAtDefaults(values: PagePaperValues, bounds: ContractBounds): boolean {
  return Object.entries(buildPagePaperResetPatch(bounds)).every(([key, expected]) => {
    const actual = values[key as keyof PagePaperValues];
    return typeof expected === 'number' && typeof actual === 'number'
      ? Math.abs(actual - expected) <= NUM_EPS
      : actual === expected;
  });
}

export type PagePaperField = OptionsFieldDef<PagePaperValues, PagePaperPart, PagePaperView>;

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
 * Each page size with how it lands on this paper and fold. The current size reads the summary's
 * `page_scale`, so its option and the fold's fit line always agree.
 */
export function trimPresetOptions(
  labels: Labels,
  presets: readonly TrimPresetFit[],
  values: PagePaperValues,
  summary: Pick<ImpositionSummary, 'page_scale'> | null,
): QSelectOption[] {
  const { t, formatNumber } = labels;
  const current = matchedTrimPreset(presets, values);
  return [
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
  onSelectTrim: (preset: TrimPreset | 'custom') => void;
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
  const { t, formatNumber, summary, trimPresets, pageFitFixes, customTrimForced, onSelectTrim } = ctx;
  const custom = (v: PagePaperValues) => customTrimForced || matchedTrimPreset(trimPresets, v) === null;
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
  });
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
              get: (v) => (custom(v) ? 'custom' : matchedTrimPreset(trimPresets, v)),
              set: (next) => {
                onSelectTrim(next as TrimPreset | 'custom');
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
          fields: MARGINS.map(({ id, part, label, title, ariaLabel, testId }): PagePaperField => ({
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
          })),
        },
      ],
    },
  ];
}
