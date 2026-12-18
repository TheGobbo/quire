import { useCallback, useState } from 'react';
import { inchesFromMm, matchedSheetPresetId, SHEET_PRESETS } from '@/client/sheetPresets';
import type {
  ContractBounds,
  ImpositionFormat,
  ImpositionPatch,
  ImpositionSpec,
  ImpositionSummary,
} from '@/client/types';
import { pageFitLine } from '@/features/printSummary';
import type { I18nContextValue } from '@/i18n';
import type {
  OptionsFieldDef,
  OptionsViewResolver,
  QSegmentedOption,
  QSelectOption,
} from '@/ui';

export type SheetFieldValues = Pick<
  ImpositionSpec,
  'sheet_width_mm' | 'sheet_height_mm' | 'format' | 'scaling_mode'
>;

/** The drawing parts the paper fields light up in the sheet figure. */
export type SheetFieldPart = 'sheet' | 'format';

type Orientation = 'portrait' | 'landscape';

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

/** The paper and fold a new book starts with, for the Reset of each dialog that shows them. */
export function buildSheetResetPatch(bounds: ContractBounds['imposition']) {
  return {
    sheet_width_mm: bounds.sheet_width_mm.default,
    sheet_height_mm: bounds.sheet_height_mm.default,
    // mirrors crates/quire-core/src/model/imposition.rs (ImpositionSpec::default)
    format: 'folio',
  } as const satisfies ImpositionPatch;
}

/**
 * The sheet size and orientation picks behind `buildSheetFields`. Picking Custom shows the
 * current size's width and height until the paper changes; `onPatch` writes a new paper.
 */
export function useSheetPicks(
  imp: SheetFieldValues | undefined,
  onPatch: (patch: ImpositionPatch) => void,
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
      const short = Math.min(values.sheet_width_mm, values.sheet_height_mm);
      const long = Math.max(values.sheet_width_mm, values.sheet_height_mm);
      onPatch({
        sheet_width_mm: orientation === 'portrait' ? short : long,
        sheet_height_mm: orientation === 'portrait' ? long : short,
      });
    },
    [onPatch],
  );

  return {
    customSheetForced: editedPreset !== null && editedPreset === sheetPreset,
    onSelectSheetPreset,
    onSelectOrientation,
    clearCustom: useCallback(() => setEditedPreset(null), []),
  };
}
