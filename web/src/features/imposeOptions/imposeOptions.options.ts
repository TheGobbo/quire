import { createElement } from 'react';
import type {
  ContractBounds,
  CreepMode,
  DuplexMode,
  FlipEdge,
  ImpositionFormat,
  ImpositionSummary,
  MarkLineStyle,
  MarkTone,
  PageDirection,
  PagePositioning,
  ScalingMode,
  SewingMarkStyle,
  SewingMarksMode,
  SourceRotation,
} from '@/client/types';
import { SHEET_PRESETS } from '@/features/ribbon/SheetControls';
import type { I18nContextValue } from '@/i18n';
import type {
  OptionsFieldDef,
  OptionsSectionDef,
  QDialogActions,
  QSelectOption,
  QSegmentedOption,
  TextCommitField,
} from '@/ui';
import { Creep, CropMarks, Layers, Printer, SheetFold } from '@/ui/icons';
import {
  CreepMmInput,
  ImposeBlurCommitInput,
  StackHeightInput,
  StackSheetsInput,
} from './ImposeOptionsControls';
import {
  buildDefaultSewing,
  gatheringMode,
  hasCustomSignatures,
  type ImposeOptionsFormValues,
  type ImposePreviewLink,
  type ImposePreviewTab,
  PRESET_PERFECT_SHEETS,
  PRESET_STANDARD_SHEETS,
  resolveSigPreset,
  type SigPresetId,
} from './imposeOptionsModel';

const MM_PER_INCH = 25.4;

type Translate = I18nContextValue['t'];
type FormatNumber = I18nContextValue['formatNumber'];

export interface ImposeOptionsBuilderContext {
  bounds: ContractBounds['imposition'];
  summary: ImpositionSummary | null;
  unsafeCut?: { trim: boolean; spine: boolean; reason: string };
  minimumSheets: number;
  previewFresh: boolean;
  uprightSource: boolean;
  customSheetForced: boolean;
  stackSheets: number;
  stackMm: number;
  stackRangeError: string | null;
  customSigsField: TextCommitField;
  pageRangeField: TextCommitField;
  t: Translate;
  formatNumber: FormatNumber;
  onSelectPreset: (preset: SigPresetId) => void;
  onSelectSheetPreset: (presetId: string, values: ImposeOptionsFormValues) => void;
  onSelectOrientation: (orientation: 'portrait' | 'landscape', values: ImposeOptionsFormValues) => void;
  onEditStack: (mm: number, sheets: number) => void;
  onCaliperChange: (caliperMm: number) => void;
  onCustomSigsDraftChange: (next: string) => void;
  onPageRangeDraftChange: (next: string) => void;
  /** Opens the Signatures Map, which replaces this dialog, through the dialog's guard. */
  onOpenSignaturesMap: (dialog: QDialogActions) => void;
}

export type ImposeOptionsSection = OptionsSectionDef<
  ImposeOptionsFormValues,
  ImposePreviewLink,
  ImposePreviewTab
>;

export type ImposeOptionsField = OptionsFieldDef<
  ImposeOptionsFormValues,
  ImposePreviewLink,
  ImposePreviewTab
>;

function nearMm(a: number, b: number): boolean {
  return Math.abs(a - b) < 0.5;
}

/** Matches `sheet_width_mm x sheet_height_mm` against `SHEET_PRESETS` regardless of orientation. */
export function matchedSheetPresetId(
  v: Pick<ImposeOptionsFormValues, 'sheet_width_mm' | 'sheet_height_mm'>,
): string {
  return (
    SHEET_PRESETS.find(
      (p) =>
        (nearMm(p.long, v.sheet_width_mm) && nearMm(p.short, v.sheet_height_mm)) ||
        (nearMm(p.short, v.sheet_width_mm) && nearMm(p.long, v.sheet_height_mm)),
    )?.id ?? 'custom'
  );
}

/**
 * Pure Impose Options sections definition typed against `ImpositionSpec`,
 * `ContractBounds['imposition']`, `ImposePreviewLink`, and `ImposePreviewTab`.
 * Zero hardcoded core `min`/`max` literals: every core numeric field binds `ContractBounds`.
 */
export function buildImposeOptionsSections(
  ctx: ImposeOptionsBuilderContext,
): readonly ImposeOptionsSection[] {
  const {
    bounds,
    summary,
    minimumSheets,
    previewFresh,
    uprightSource,
    customSheetForced,
    stackSheets,
    stackMm,
    stackRangeError,
    customSigsField,
    pageRangeField,
    t,
    formatNumber,
    onSelectPreset,
    onSelectSheetPreset,
    onSelectOrientation,
    onEditStack,
    onCaliperChange,
    onCustomSigsDraftChange,
    onPageRangeDraftChange,
    onOpenSignaturesMap,
  } = ctx;

  const stayOnSignaturesOrSheet = (
    _v: ImposeOptionsFormValues,
    cur: ImposePreviewTab,
  ): ImposePreviewTab => (cur === 'signatures' ? 'signatures' : 'sheet');

  const sewingOf = (v: ImposeOptionsFormValues) => ({
    ...buildDefaultSewing(bounds),
    ...v.sewing_marks,
  });

  const trimWhyFor = (v: ImposeOptionsFormValues): string | null => {
    if (v.trim_marks && ctx.unsafeCut?.trim) return ctx.unsafeCut.reason;
    if (!(v.trim_marks && summary?.trim_suppressed)) return null;
    return t('impose.trimSuppressed', {
      gap: formatNumber(summary.trim_clearance_mm, 1, 1),
      min: formatNumber(summary.trim_min_margin_mm, 1, 1),
    });
  };

  const spineWhyFor = (v: ImposeOptionsFormValues): string | null => {
    if (!v.spine_bounds_marks) return null;
    if (ctx.unsafeCut?.spine) return ctx.unsafeCut.reason;
    return summary?.spine_bounds_suppressed ? t('impose.spineBoundsSuppressed') : null;
  };

  const gatheringLabels = {
    custom: 'impose.gatheringModeCustom',
    uniform: 'impose.gatheringModeUniform',
    balanced: 'impose.gatheringModeBalanced',
    fixed: 'impose.gatheringModeFixed',
  } as const;

  const signaturesSection: ImposeOptionsSection = {
    id: 'signatures',
    label: t('impose.section.signatures'),
    icon: createElement(Layers, { size: 15, 'aria-hidden': true }),
    view: 'signatures',
    items: [
      {
        id: 'sig_preset',
        label: t('impose.sigPresets'),
        title: (v) => {
          if (!minimumSheets) return t('sig.estimatedTip');
          const max = bounds.sheets_per_signature.max;
          return resolveSigPreset(v, minimumSheets, previewFresh, max).bookletUnsupported
            ? t('impose.sigPresetsBookletLimit', { sheets: minimumSheets, max })
            : t('impose.sigPresetsHint');
        },
        control: 'select',
        part: 'gathering',
        testId: 'select-sig-preset',
        get: (v) =>
          resolveSigPreset(v, minimumSheets, previewFresh, bounds.sheets_per_signature.max).activePreset,
        set: (next) => {
          onSelectPreset(next as SigPresetId);
          return {};
        },
        options: (v): readonly QSelectOption<SigPresetId>[] => {
          const { activePreset, bookletDisabled } = resolveSigPreset(
            v,
            minimumSheets,
            previewFresh,
            bounds.sheets_per_signature.max,
          );
          // A one- or four-sheet booklet can be identical to another shortcut.
          // Offer each resulting setting once, under the label the field will keep.
          const options: QSelectOption<SigPresetId>[] = [];
          if (bookletDisabled || minimumSheets !== PRESET_STANDARD_SHEETS) {
            options.push({ value: 'standard', label: t('impose.presetStandard') });
          }
          options.push({ value: 'booklet', label: t('impose.presetBooklet'), disabled: bookletDisabled });
          if (bookletDisabled || minimumSheets !== PRESET_PERFECT_SHEETS) {
            options.push({ value: 'perfect', label: t('impose.presetPerfect') });
          }
          if (activePreset === 'custom') options.push({ value: 'custom', label: t('impose.presetCustom') });
          return options;
        },
      },
      {
        id: 'sheets_per_signature',
        label: t('impose.sheetsPerSig'),
        title: (v) => (hasCustomSignatures(v) ? t('tip.sheetsPerSigCustom') : t('tip.sheetsPerSig')),
        control: 'number',
        boundKey: 'sheets_per_signature',
        step: 1,
        integer: true,
        part: 'gathering',
        partTarget: true,
        testId: 'input-sheets-per-sig',
        off: (v) => (hasCustomSignatures(v) ? t('impose.presetCustom') : false),
      },
      {
        id: 'custom_signatures',
        label: t('impose.customSigs'),
        control: 'custom',
        part: 'gathering',
        testId: 'input-custom-signatures',
        render: ({ values, disabled }) =>
          createElement(ImposeBlurCommitInput, {
            field: customSigsField,
            committedValue: values.custom_signatures?.join(', ') ?? '',
            ariaLabel: t('impose.customSigs'),
            title: t('impose.customSigsHint'),
            placeholder: t('impose.customSigsPlaceholder'),
            disabled,
            testId: 'input-custom-signatures',
            errorTestId: 'custom-sigs-error',
            onDraftChange: onCustomSigsDraftChange,
          }),
      },
      {
        id: 'page_range',
        label: t('impose.pageRange'),
        control: 'custom',
        testId: 'input-page-range',
        render: ({ values, disabled }) =>
          createElement(ImposeBlurCommitInput, {
            field: pageRangeField,
            committedValue: values.page_range ?? '',
            ariaLabel: t('impose.pageRange'),
            title: t('impose.pageRangeHint'),
            placeholder: t('impose.pageRangePlaceholder'),
            disabled,
            testId: 'input-page-range',
            errorTestId: 'page-range-error',
            onDraftChange: onPageRangeDraftChange,
          }),
      },
      {
        id: 'signatures_map',
        label: (v) => t('impose.gatheringBanner', { mode: t(gatheringLabels[gatheringMode(v)]) }),
        ariaLabel: t('impose.signaturesMap'),
        title: t('impose.openSignaturesMapHint'),
        control: 'button',
        buttonLabel: t('impose.signaturesMap'),
        buttonIcon: createElement(Layers, { size: 12, 'aria-hidden': true }),
        part: 'gathering',
        testId: 'impose-options-open-signatures-map',
        rowTestId: 'impose-gathering-banner',
        onAction: (_values, dialog) => onOpenSignaturesMap(dialog),
      },
    ],
  };

  const layoutSection: ImposeOptionsSection = {
    id: 'layout',
    label: t('impose.section.layout'),
    icon: createElement(SheetFold, { size: 15, 'aria-hidden': true }),
    view: 'sheet',
    items: [
      {
        id: 'sheet_preset',
        label: t('impose.sheetPreset'),
        title: t('tip.sheetPreset'),
        control: 'select',
        part: 'sheet',
        partTarget: true,
        testId: 'select-sheet-preset-dialog',
        get: (v) => (customSheetForced ? 'custom' : matchedSheetPresetId(v)),
        set: (next, v) => {
          onSelectSheetPreset(String(next), v);
          return {};
        },
        options: (v): readonly QSelectOption[] => {
          const portrait = v.sheet_height_mm > v.sheet_width_mm;
          return [
            ...SHEET_PRESETS.map((p) => {
              const w = portrait ? p.short : p.long;
              const h = portrait ? p.long : p.short;
              const inch = (mm: number) => formatNumber(mm / MM_PER_INCH, 2);
              const size = p.inches
                ? t('impose.sheetSizeIn', { w: inch(w), h: inch(h) })
                : t('pane.pdfSize', { w: Math.round(w), h: Math.round(h) });
              return { value: p.id, label: `${p.name} (${size})` };
            }),
            { value: 'custom', label: t('common.customMm') },
          ];
        },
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
            show: (v) => customSheetForced || matchedSheetPresetId(v) === 'custom',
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
            show: (v) => customSheetForced || matchedSheetPresetId(v) === 'custom',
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
          onSelectOrientation(next as 'portrait' | 'landscape', v);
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
        view: stayOnSignaturesOrSheet,
        testId: 'select-impose-format-dialog',
        options: [
          { value: 'folio', label: t('impose.formatFolioShort') },
          { value: 'quarto', label: t('impose.formatQuartoShort') },
          { value: 'octavo', label: t('impose.formatOctavoShort') },
          { value: 'sextodecimo', label: t('impose.formatSextodecimoShort') },
        ] satisfies readonly QSelectOption<ImpositionFormat>[],
      },
      {
        id: 'page_direction',
        label: t('impose.bindingDirection'),
        title: t('impose.bindingDirectionHint'),
        control: 'select',
        part: 'format',
        testId: 'select-impose-page-direction',
        options: [
          { value: 'ltr', label: t('typeset.dirLtr') },
          { value: 'rtl', label: t('typeset.dirRtl') },
        ] satisfies readonly QSelectOption<PageDirection>[],
      },
      {
        id: 'sheet_margin_mm',
        label: t('impose.sheetMargin'),
        title: t('impose.sheetMarginHint'),
        control: 'number',
        boundKey: 'sheet_margin_mm',
        step: 0.5,
        unit: t('unit.mm'),
        part: 'sheetMargin',
        partTarget: true,
        testId: 'input-sheet-margin',
      },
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
      {
        id: 'source_rotation',
        label: t('impose.sourceRotation'),
        title: uprightSource ? t('impose.sourceRotationPdfOnly') : undefined,
        control: 'select',
        testId: 'select-source-rotation',
        get: (v) => (uprightSource ? 'none' : (v.source_rotation ?? 'none')),
        off: () => (uprightSource ? t('impose.sourceRotationPdfOnly') : false),
        options: [
          { value: 'none', label: t('impose.rotNone') },
          { value: 'cw90', label: t('impose.rotCw') },
          { value: 'ccw90', label: t('impose.rotCcw') },
          { value: 'odd_cw_even_ccw', label: t('impose.rotOddCw') },
          { value: 'odd_ccw_even_cw', label: t('impose.rotOddCcw') },
        ] satisfies readonly QSelectOption<SourceRotation>[],
      },
    ],
  };

  const duplexSection: ImposeOptionsSection = {
    id: 'duplex',
    label: t('impose.section.duplex'),
    icon: createElement(Printer, { size: 15, 'aria-hidden': true }),
    view: 'duplex',
    items: [
      {
        id: 'duplex_mode',
        label: t('impose.duplexMode'),
        title: t('impose.duplexModeHint'),
        control: 'select',
        part: 'printer',
        partTarget: true,
        testId: 'select-duplex-mode',
        options: [
          { value: 'duplex', label: t('impose.duplexAuto') },
          { value: 'manual_duplex', label: t('impose.duplexManual') },
          { value: 'fronts_only', label: t('impose.duplexFronts') },
          { value: 'backs_only', label: t('impose.duplexBacks') },
        ] satisfies readonly QSelectOption<DuplexMode>[],
        sub: [
          {
            id: 'reverse_manual_backs',
            label: t('impose.reverseManualBacks'),
            title: t('impose.reverseManualBacksHint'),
            control: 'switch',
            part: 'printer',
            testId: 'switch-reverse-manual-backs',
            show: (v) => v.duplex_mode === 'manual_duplex' || v.duplex_mode === 'backs_only',
          },
        ],
      },
      {
        id: 'flip_edge',
        label: t('impose.flipEdge'),
        title: t('tip.flipEdge'),
        control: 'segment',
        part: 'flip',
        partTarget: true,
        testId: 'select-flip-edge',
        options: [
          { value: 'short_edge', label: t('impose.flipShort'), testId: 'flip-edge-short' },
          { value: 'long_edge', label: t('impose.flipLong'), testId: 'flip-edge-long' },
        ] satisfies readonly QSegmentedOption<FlipEdge>[],
      },
      {
        id: 'back_offset_x_mm',
        label: t('impose.offsetX'),
        title: t('tip.offsetX'),
        control: 'number',
        boundKey: 'back_offset_x_mm',
        step: 0.25,
        unit: t('unit.mm'),
        part: 'registration',
        partTarget: true,
        testId: 'input-offset-x',
      },
      {
        id: 'back_offset_y_mm',
        label: t('impose.offsetY'),
        title: t('tip.offsetY'),
        control: 'number',
        boundKey: 'back_offset_y_mm',
        step: 0.25,
        unit: t('unit.mm'),
        part: 'registration',
        testId: 'input-offset-y',
      },
    ],
  };

  const creepSection: ImposeOptionsSection = {
    id: 'creep',
    label: t('impose.section.creep'),
    icon: createElement(Creep, { size: 15, 'aria-hidden': true }),
    view: 'creep',
    items: [
      {
        id: 'paper_caliper_mm',
        label: t('impose.caliper'),
        title: t('tip.caliper'),
        control: 'number',
        boundKey: 'paper_caliper_mm',
        step: 0.005,
        unit: t('unit.mm'),
        part: 'creep',
        testId: 'input-caliper',
        set: (next) => {
          onCaliperChange(Number(next));
          return {};
        },
        sub: [
          {
            id: 'caliper_stack_sheets',
            label: t('impose.caliperStackSheets'),
            control: 'custom',
            part: 'creep',
            testId: 'input-caliper-stack-sheets',
            render: () =>
              createElement(StackSheetsInput, {
                value: stackSheets,
                ariaLabel: t('impose.caliperStackSheets'),
                title: t('impose.caliperFromStackHint'),
                onChange: (sheets) => onEditStack(stackMm, sheets),
              }),
          },
          {
            id: 'caliper_stack_height',
            label: t('impose.caliperStackHeight'),
            control: 'custom',
            part: 'creep',
            testId: 'input-caliper-stack-mm',
            render: () =>
              createElement(StackHeightInput, {
                value: stackMm,
                ariaLabel: t('impose.caliperStackHeight'),
                title: t('impose.caliperFromStackHint'),
                unit: t('unit.mm'),
                rangeError: stackRangeError,
                onChange: (mm) => onEditStack(mm, stackSheets),
              }),
          },
        ],
      },
      {
        id: 'creep_mode',
        label: t('impose.creepMode'),
        title: t('impose.creepModeHint'),
        control: 'segment',
        part: 'creep',
        testId: 'creep-mode-control',
        options: [
          { value: 'manual', label: t('impose.creepManual'), testId: 'creep-mode-manual' },
          { value: 'auto', label: t('impose.creepAuto'), testId: 'creep-mode-auto' },
        ] satisfies readonly QSegmentedOption<CreepMode>[],
      },
      {
        id: 'creep_mm',
        label: t('impose.creep'),
        control: 'custom',
        boundKey: 'creep_mm',
        part: 'creep',
        partTarget: true,
        testId: 'input-creep-mm',
        notePlacement: 'beside',
        note: (v) => ((v.creep_mode ?? 'manual') === 'auto' ? { text: t('impose.creepAuto') } : null),
        render: ({ values, onChange }) => {
          const autoCreep = (values.creep_mode ?? 'manual') === 'auto';
          const shownValue = autoCreep
            ? (summary?.effective_creep_mm ?? 0)
            : (values.creep_mm ?? bounds.creep_mm.default);
          return createElement(CreepMmInput, {
            value: shownValue,
            autoCreep,
            bounds,
            ariaLabel: t('impose.creep'),
            title: autoCreep ? t('impose.creepModeHint') : t('tip.creep'),
            unit: t('unit.mm'),
            onChange: (creep_mm) => onChange({ creep_mm }),
          });
        },
      },
    ],
  };

  const marksSection: ImposeOptionsSection = {
    id: 'marks',
    label: t('impose.section.marks'),
    icon: createElement(CropMarks, { size: 15, 'aria-hidden': true }),
    view: 'sheet',
    items: [
      {
        id: 'fold_marks',
        label: t('impose.foldMarks'),
        title: t('tip.foldMarks'),
        control: 'switch',
        part: 'foldMarks',
        partTarget: true,
        view: stayOnSignaturesOrSheet,
        testId: 'switch-fold-marks-dialog',
      },
      {
        id: 'trim_marks',
        label: t('impose.trimMarks'),
        title: (v) => trimWhyFor(v) ?? t('tip.trimMarks'),
        control: 'switch',
        part: 'trimMarks',
        partTarget: true,
        view: stayOnSignaturesOrSheet,
        testId: 'switch-trim-marks-dialog',
        note: (v) => {
          const why = trimWhyFor(v);
          return why
            ? {
                text: t('impose.trimSuppressedShort'),
                tip: why,
                tone: 'warn',
                testId: 'trim-marks-suppressed-note',
              }
            : null;
        },
      },
      {
        id: 'collation_marks',
        label: t('impose.collationMarks'),
        title: t('tip.collationMarks'),
        control: 'switch',
        part: 'collation',
        partTarget: true,
        view: stayOnSignaturesOrSheet,
        testId: 'switch-collation-marks-dialog',
      },
      {
        id: 'spine_bounds_marks',
        label: t('impose.spineBoundsLabel'),
        title: (v) => spineWhyFor(v) ?? t('impose.spineBoundsHint'),
        control: 'switch',
        part: 'spineTicks',
        partTarget: true,
        view: stayOnSignaturesOrSheet,
        testId: 'switch-spine-bounds',
        note: (v) => {
          const why = spineWhyFor(v);
          return why
            ? {
                text: t('impose.spineBoundsSuppressedShort'),
                tip: why,
                tone: 'warn',
                testId: 'spine-ticks-suppressed-note',
              }
            : null;
        },
      },
      {
        id: 'mark_tone',
        label: t('impose.markTone'),
        title: t('impose.markToneHint'),
        control: 'select',
        part: ['foldMarks', 'trimMarks', 'collation', 'spineTicks'],
        view: stayOnSignaturesOrSheet,
        testId: 'select-mark-tone',
        options: [
          { value: 'black', label: t('impose.markToneBlack') },
          { value: 'dark_gray', label: t('impose.markToneDarkGray') },
          { value: 'light_gray', label: t('impose.markToneLightGray') },
        ] satisfies readonly QSelectOption<MarkTone>[],
      },
      {
        id: 'mark_line_style',
        label: t('impose.markLineStyle'),
        title: t('impose.markLineStyleHelp'),
        control: 'select',
        part: ['foldMarks', 'trimMarks'],
        view: stayOnSignaturesOrSheet,
        testId: 'select-mark-line-style',
        options: [
          { value: 'solid', label: t('impose.markLineSolid') },
          { value: 'dashed', label: t('impose.markLineDashed') },
          { value: 'dotted', label: t('impose.markLineDotted') },
        ] satisfies readonly QSelectOption<MarkLineStyle>[],
      },
      {
        id: 'sewing_marks.mode',
        label: t('impose.sewingMarks'),
        title: t('impose.sewingHint'),
        control: 'select',
        part: 'sewing',
        partTarget: true,
        view: stayOnSignaturesOrSheet,
        testId: 'select-sewing-mode',
        get: (v) => sewingOf(v).mode,
        set: (next, v) => ({ sewing_marks: { ...sewingOf(v), mode: next as SewingMarksMode } }),
        options: [
          { value: 'none', label: t('impose.sewingNone') },
          { value: 'spine_outside', label: t('impose.sewingOutside') },
          { value: 'signature_center', label: t('impose.sewingCenter') },
          { value: 'all_folios', label: t('impose.sewingAll') },
        ] satisfies readonly QSelectOption<SewingMarksMode>[],
        subOff: (v) => sewingOf(v).mode === 'none',
        sub: [
          {
            id: 'sewing_marks.style',
            label: t('impose.sewingStyle'),
            title: t('impose.sewingStyleHint'),
            control: 'select',
            part: 'sewing',
            view: stayOnSignaturesOrSheet,
            testId: 'select-sewing-style',
            get: (v) => sewingOf(v).style,
            set: (next, v) => ({
              sewing_marks: { ...sewingOf(v), style: next as SewingMarkStyle },
            }),
            options: [
              { value: 'ring', label: t('impose.sewingStyleRing') },
              { value: 'crosshair', label: t('impose.sewingStyleCrosshair') },
              { value: 'tick', label: t('impose.sewingStyleTick') },
              { value: 'micro_dot', label: t('impose.sewingStyleMicroDot') },
            ] satisfies readonly QSelectOption<SewingMarkStyle>[],
          },
          {
            id: 'sewing_marks.stations',
            label: t('impose.sewingStations'),
            title: t('impose.sewingStationsHint'),
            control: 'number',
            boundKey: 'sewing_stations',
            step: 1,
            integer: true,
            part: 'sewing',
            view: stayOnSignaturesOrSheet,
            testId: 'input-sewing-stations',
            get: (v) => sewingOf(v).stations,
            set: (next, v) => ({
              sewing_marks: { ...sewingOf(v), stations: Number(next) },
            }),
          },
          {
            id: 'sewing_marks.margin_mm',
            label: t('impose.sewingMargin'),
            title: t('impose.sewingMarginHint'),
            control: 'number',
            boundKey: 'sewing_margin_mm',
            step: 1,
            unit: t('unit.mm'),
            part: 'sewing',
            view: stayOnSignaturesOrSheet,
            testId: 'input-sewing-margin',
            get: (v) => sewingOf(v).margin_mm,
            set: (next, v) => ({
              sewing_marks: { ...sewingOf(v), margin_mm: Number(next) },
            }),
          },
          {
            id: 'sewing_marks.tape_width_mm',
            label: t('impose.sewingTape'),
            title: t('impose.sewingTapeHint'),
            control: 'number',
            boundKey: 'sewing_tape_width_mm',
            step: 0.5,
            unit: t('unit.mm'),
            part: 'sewing',
            view: stayOnSignaturesOrSheet,
            testId: 'input-sewing-tape',
            off: (v) => sewingOf(v).stations === bounds.sewing_stations.min
              ? t('impose.sewingTapeNeedsInner')
              : false,
            get: (v) => sewingOf(v).tape_width_mm,
            set: (next, v) => ({
              sewing_marks: { ...sewingOf(v), tape_width_mm: Number(next) },
            }),
          },
        ],
      },
    ],
  };

  return [signaturesSection, layoutSection, duplexSection, creepSection, marksSection];
}
