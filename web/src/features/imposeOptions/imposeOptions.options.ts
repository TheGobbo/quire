import { createElement } from 'react';
import type {
  ContractBounds,
  CreepMode,
  ImpositionSummary,
  MarkLineStyle,
  MarkTone,
  SettingResetFields,
  SewingMarkStyle,
  SewingMarksMode,
} from '@/client/types';
import {
  DUPLEX_MODES,
  FLIP_EDGES,
  printMmPrecision,
  trimClearanceLabels,
} from '@/features/printSummary';
import type { I18nContextValue, MessageKey } from '@/i18n';
import type {
  OptionsFieldDef,
  OptionsSectionDef,
  QSelectOption,
  QSegmentedOption,
} from '@/ui';
import { Creep, CropMarks, Printer, Ruler } from '@/ui/icons';
import { CreepMmInput, StackHeightInput, StackSheetsInput } from './ImposeOptionsControls';
import type { ImposeFigureValues } from '@/features/imposeFigures/imposeFigureModel';
import type { ImposePreviewLink, ImposePreviewTab } from '@/features/imposeFigures/imposePreviewStage';
import { buildDefaultSewing } from './imposeOptionsModel';

type Translate = I18nContextValue['t'];
type FormatNumber = I18nContextValue['formatNumber'];

/** What each section's reset puts back, by section id. */
export const IMPOSE_OPTIONS_RESET_FIELDS: Readonly<Record<string, SettingResetFields>> = {
  duplex: {
    imposition: [
      'duplex_mode',
      'reverse_manual_backs',
      'flip_edge',
      'print_offset_x_mm',
      'print_offset_y_mm',
      'back_offset_x_mm',
      'back_offset_y_mm',
      'printer_checked',
    ],
  },
  creep: { imposition: ['paper_caliper_mm', 'creep_mode', 'creep_mm'] },
  marks: {
    imposition: [
      'fold_marks',
      'trim_marks',
      'collation_marks',
      'spine_bounds_marks',
      'mark_tone',
      'mark_line_style',
      'sewing_marks',
    ],
  },
};

/** The sewing mark choices and their labels, also named by the tutorial. */
export const SEWING_MODES = [
  { value: 'none', label: 'impose.sewingNone' },
  { value: 'spine_outside', label: 'impose.sewingOutside' },
  { value: 'signature_center', label: 'impose.sewingCenter' },
  { value: 'all_folios', label: 'impose.sewingAll' },
] as const satisfies readonly { value: SewingMarksMode; label: MessageKey }[];

export interface ImposeOptionsBuilderContext {
  bounds: ContractBounds['imposition'];
  summary: ImpositionSummary | null;
  unsafeCut?: { trim: boolean; spine: boolean; reason: string };
  stackSheets: number;
  stackMm: number;
  stackNote: { text: string; error: boolean } | null;
  t: Translate;
  formatNumber: FormatNumber;
  onEditStack: (mm: number, sheets: number) => void;
  onCaliperChange: (caliperMm: number) => void;
  /** True while another command holds the output buttons. */
  outputHeld: boolean;
  onDownloadCalibrationSheet: () => void;
  /** Marks the printer checked when the calibration sheet needs no correction. */
  onPrinterTrue: () => void;
}

export type ImposeOptionsSection = OptionsSectionDef<
  ImposeFigureValues,
  ImposePreviewLink,
  ImposePreviewTab
>;

export type ImposeOptionsField = OptionsFieldDef<
  ImposeFigureValues,
  ImposePreviewLink,
  ImposePreviewTab
>;

/**
 * Pure Impose Options sections definition (Printer & duplex, Folding & creep, Printed marks) typed
 * against `ImpositionSpec`,
 * `ContractBounds['imposition']`, `ImposePreviewLink`, and `ImposePreviewTab`.
 * Zero hardcoded core `min`/`max` literals: every core numeric field binds `ContractBounds`.
 */
export function buildImposeOptionsSections(
  ctx: ImposeOptionsBuilderContext,
): readonly ImposeOptionsSection[] {
  const {
    bounds,
    summary,
    stackSheets,
    stackMm,
    stackNote,
    t,
    formatNumber,
    onEditStack,
    onCaliperChange,
    outputHeld,
    onDownloadCalibrationSheet,
    onPrinterTrue,
  } = ctx;

  const stayOnSignaturesOrSheet = (
    _v: ImposeFigureValues,
    cur: ImposePreviewTab,
  ): ImposePreviewTab => (cur === 'signatures' ? 'signatures' : 'sheet');

  const sewingOf = (v: ImposeFigureValues) => ({
    ...buildDefaultSewing(bounds),
    ...v.sewing_marks,
  });

  const trimWhyFor = (v: ImposeFigureValues): string | null => {
    if (v.trim_marks && ctx.unsafeCut?.trim) return ctx.unsafeCut.reason;
    if (!(v.trim_marks && summary?.trim_suppressed)) return null;
    return t('impose.trimSuppressed', trimClearanceLabels(formatNumber, summary));
  };

  const spineWhyFor = (v: ImposeFigureValues): string | null => {
    if (!v.spine_bounds_marks) return null;
    if (ctx.unsafeCut?.spine) return ctx.unsafeCut.reason;
    return summary?.spine_bounds_suppressed ? t('impose.spineBoundsSuppressed') : null;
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
        testId: 'select-duplex-mode-dialog',
        options: DUPLEX_MODES.map(({ value, label }) => ({ value, label: t(label) })),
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
        testId: 'select-flip-edge-dialog',
        options: FLIP_EDGES.map(({ value, label }) => ({
          value,
          label: t(label),
          testId: `flip-edge-${value === 'short_edge' ? 'short' : 'long'}-dialog`,
        })),
      },
      {
        id: 'print_offset_x_mm',
        label: t('impose.printOffsetX'),
        title: t('tip.printOffsetX'),
        control: 'number',
        boundKey: 'print_offset_x_mm',
        precision: printMmPrecision,
        step: 0.25,
        unit: t('unit.mm'),
        part: 'center',
        partTarget: true,
        testId: 'input-print-offset-x',
      },
      {
        id: 'print_offset_y_mm',
        label: t('impose.printOffsetY'),
        title: t('tip.printOffsetY'),
        control: 'number',
        boundKey: 'print_offset_y_mm',
        precision: printMmPrecision,
        step: 0.25,
        unit: t('unit.mm'),
        part: 'center',
        testId: 'input-print-offset-y',
      },
      {
        id: 'back_offset_x_mm',
        label: t('impose.offsetX'),
        title: t('tip.offsetX'),
        control: 'number',
        boundKey: 'back_offset_x_mm',
        precision: printMmPrecision,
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
        precision: printMmPrecision,
        step: 0.25,
        unit: t('unit.mm'),
        part: 'registration',
        testId: 'input-offset-y',
      },
      {
        id: 'calibration_note',
        label: t('impose.calibrationNote'),
        control: 'info',
        part: 'registration',
        testId: 'impose-options-calibration-note',
      },
      {
        id: 'calibration_sheet',
        label: t('impose.calibrationSheetLabel'),
        title: t('tip.calibrationSheet'),
        control: 'button',
        buttonLabel: t('impose.calibrationSheet'),
        buttonIcon: createElement(Ruler, { size: 12, 'aria-hidden': true }),
        buttonHeld: () => outputHeld,
        part: 'registration',
        testId: 'impose-options-calibration',
        onAction: onDownloadCalibrationSheet,
      },
      {
        id: 'printer_checked',
        label: t('impose.printerTrueNote'),
        title: t('tip.printerTrue'),
        control: 'button',
        buttonLabel: t('impose.printerTrue'),
        part: 'registration',
        testId: 'impose-options-printer-true',
        show: (v) => !v.printer_checked,
        onAction: onPrinterTrue,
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
                note: stackNote,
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
        options: SEWING_MODES.map(({ value, label }) => ({ value, label: t(label) })) satisfies readonly QSelectOption<SewingMarksMode>[],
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

  return [duplexSection, creepSection, marksSection];
}
