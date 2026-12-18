import { useCallback, useState } from 'react';
import { inchesFromMm, matchedSheetPresetId, SHEET_PRESETS } from '@/client/sheetPresets';
import type {
  ImpositionFormat,
  ImpositionPatch,
  ImpositionSpec,
  ImpositionSummary,
} from '@/client/types';
import { pageFitLine } from '@/features/printSummary';
import type { I18nContextValue } from '@/i18n';
import {
  flushFocusedNumberInput,
  type OptionsFieldDef,
  type OptionsViewResolver,
  type QSegmentedOption,
  type QSelectOption,
} from '@/ui';

export type SheetFieldValues = Pick<
  ImpositionSpec,
  'sheet_width_mm' | 'sheet_height_mm' | 'format' | 'scaling_mode'
>;

/** The drawing parts the paper fields light up in the sheet figure. */
export type SheetFieldPart = 'sheet' | 'format';

type Orientation = 'portrait' | 'landscape';

type SheetSize = Pick<ImpositionSpec, 'sheet_width_mm' | 'sheet_height_mm'>;

/**
 * The paper turned to `orientation`. A sheet width or height still being typed inside `root` is
 * saved first: some browsers keep focus in the field when a button is pressed, so the turn would
 * otherwise drop it. `readSheet` then reads the paper with that size saved. The Impose ribbon and
 * both dialogs turn the paper through this.
 */
export function turnSheet(
  orientation: Orientation,
  root: Element | null,
  readSheet: () => SheetSize,
): ImpositionPatch {
  flushFocusedNumberInput(root);
  const { sheet_width_mm: w, sheet_height_mm: h } = readSheet();
  const short = Math.min(w, h);
  const long = Math.max(w, h);
  return {
    sheet_width_mm: orientation === 'portrait' ? short : long,
    sheet_height_mm: orientation === 'portrait' ? long : short,
  };
}

export interface SheetFieldsContext<V extends SheetFieldValues, TView extends string> {
  t: I18nContextValue['t'];
  formatNumber: I18nContextValue['formatNumber'];
  /** The fold's note says how the pages land; it waits for the core's summary. */
  summary: Pick<ImpositionSummary, 'page_scale'> | null;
  /** Custom stays picked, with its width and height, until the paper changes. */
  customSheetForced: boolean;
  onSelectSheetPreset: (presetId: string, values: V) => void;
  onSelectOrientation: (orientation: Orientation, values: V) => void;
  /** The drawing the fold brings forward (defaults to the section's). */
  formatView?: OptionsViewResolver<V, TView>;
}

/**
 * The paper sizes with their dimensions the way the sheet lies now, then Custom. The Impose
 * ribbon and both dialogs list the same entries.
 */
export function sheetPresetOptions(
  t: I18nContextValue['t'],
  formatNumber: I18nContextValue['formatNumber'],
  portrait: boolean,
): QSelectOption[] {
  const inch = (mm: number) => formatNumber(inchesFromMm(mm), 2);
  return [
    ...SHEET_PRESETS.map((p) => {
      const w = portrait ? p.short : p.long;
      const h = portrait ? p.long : p.short;
      const size = p.inches
        ? t('impose.sheetSizeIn', { w: inch(w), h: inch(h) })
        : t('pane.pdfSize', { w: Math.round(w), h: Math.round(h) });
      return { value: p.id, label: `${p.name} (${size})` };
    }),
    { value: 'custom', label: t('common.customMm') },
  ];
}

/**
 * Paper size (custom width and height beneath it), orientation and fold. Impose Options and
 * Page & Paper show these same fields for the one imposition spec, so they read and behave alike.
 * Both are modals and never open together, so the fields keep one set of `-dialog` test ids.
 */
export function buildSheetFields<V extends SheetFieldValues, TView extends string>({
  t,
  formatNumber,
  summary,
  customSheetForced,
  onSelectSheetPreset,
  onSelectOrientation,
  formatView,
}: SheetFieldsContext<V, TView>): OptionsFieldDef<V, SheetFieldPart, TView>[] {
  const custom = (v: V) => customSheetForced || matchedSheetPresetId(v) === 'custom';
  return [
    {
      id: 'sheet_preset',
      label: t('impose.sheetPreset'),
      title: t('tip.sheetPreset'),
      control: 'select',
      part: 'sheet',
      partTarget: true,
      testId: 'select-sheet-preset-dialog',
      fitOptions: true,
      get: (v) => (customSheetForced ? 'custom' : matchedSheetPresetId(v)),
      set: (next, v) => {
        onSelectSheetPreset(String(next), v);
        return {};
      },
      options: (v) => sheetPresetOptions(t, formatNumber, v.sheet_height_mm > v.sheet_width_mm),
      sub: [
        {
          id: 'sheet_width_mm',
          label: t('impose.sheetWidth'),
          title: t('tip.sheetWidth'),
          control: 'number',
          boundKey: 'sheet_width_mm',
          step: 1,
          unit: t('unit.mm'),
          part: 'sheet',
          testId: 'input-sheet-width-dialog',
          show: custom,
        },
        {
          id: 'sheet_height_mm',
          label: t('impose.sheetHeight'),
          title: t('tip.sheetHeight'),
          control: 'number',
          boundKey: 'sheet_height_mm',
          step: 1,
          unit: t('unit.mm'),
          part: 'sheet',
          testId: 'input-sheet-height-dialog',
          show: custom,
        },
      ],
    },
    {
      id: 'sheet_orientation',
      label: t('impose.orientation'),
      control: 'segment',
      part: 'sheet',
      testId: 'sheet-orientation-control-dialog',
      get: (v) => (v.sheet_height_mm > v.sheet_width_mm ? 'portrait' : 'landscape'),
      set: (next, v) => {
        onSelectOrientation(next as Orientation, v);
        return {};
      },
      options: [
        {
          value: 'portrait',
          label: t('impose.orientationPortrait'),
          testId: 'sheet-orientation-portrait-dialog',
        },
        {
          value: 'landscape',
          label: t('impose.orientationLandscape'),
          testId: 'sheet-orientation-landscape-dialog',
        },
      ] satisfies readonly QSegmentedOption[],
    },
    {
      id: 'format',
      label: t('impose.format'),
      title: t('tip.imposeFormat'),
      control: 'select',
      part: 'format',
      partTarget: true,
      view: formatView,
      testId: 'select-impose-format-dialog',
      fitOptions: true,
      notePlacement: 'below',
      note: (v) => (summary ? pageFitLine({ t, formatNumber }, v, summary) : null),
      options: [
        { value: 'folio', label: t('impose.formatFolioShort') },
        { value: 'quarto', label: t('impose.formatQuartoShort') },
        { value: 'octavo', label: t('impose.formatOctavoShort') },
        { value: 'sextodecimo', label: t('impose.formatSextodecimoShort') },
      ] satisfies readonly QSelectOption<ImpositionFormat>[],
    },
  ];
}

/**
 * The sheet size and orientation picks behind `buildSheetFields`. Picking Custom shows the
 * current size's width and height until the paper changes; `onPatch` writes a new paper.
 * `readSheet` reads the paper as saved, so a turn sees a size its field saved a moment before.
 */
export function useSheetPicks(
  imp: SheetFieldValues | undefined,
  onPatch: (patch: ImpositionPatch) => void,
  readSheet: () => SheetSize | undefined,
) {
  const [editedPreset, setEditedPreset] = useState<string | null>(null);
  const sheetPreset = imp ? matchedSheetPresetId(imp) : null;
  if (editedPreset !== null && editedPreset !== sheetPreset) setEditedPreset(null);

  const onSelectSheetPreset = useCallback(
    (presetId: string, values: SheetFieldValues) => {
      if (presetId === 'custom') {
        setEditedPreset(matchedSheetPresetId(values));
        return;
      }
      setEditedPreset(null);
      const preset = SHEET_PRESETS.find((p) => p.id === presetId);
      if (!preset) return;
      const portrait = values.sheet_height_mm > values.sheet_width_mm;
      onPatch({
        sheet_width_mm: portrait ? preset.short : preset.long,
        sheet_height_mm: portrait ? preset.long : preset.short,
      });
    },
    [onPatch],
  );

  const onSelectOrientation = useCallback(
    (orientation: Orientation, values: SheetFieldValues) => {
      const dialog = document.activeElement?.closest('[role="dialog"]') ?? null;
      onPatch(turnSheet(orientation, dialog, () => readSheet() ?? values));
    },
    [onPatch, readSheet],
  );

  return {
    customSheetForced: editedPreset !== null && editedPreset === sheetPreset,
    onSelectSheetPreset,
    onSelectOrientation,
    clearCustom: useCallback(() => setEditedPreset(null), []),
  };
}
