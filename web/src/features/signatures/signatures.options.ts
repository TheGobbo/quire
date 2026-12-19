import { createElement } from 'react';
import type { BlankPlacement, ContractBounds, ImpositionSpec } from '@/client/types';
import { gatheringMode, hasCustomSignatures } from '@/features/imposeFigures/imposeFigureModel';
import type { I18nContextValue } from '@/i18n';
import { type OptionsSectionDef, QBlurCommitInput, type QSelectOption, type TextCommitField } from '@/ui';
import { Layers, SinglePage } from '@/ui/icons';
import {
  PRESET_PERFECT_SHEETS,
  PRESET_STANDARD_SHEETS,
  resolveSigPreset,
  type SignaturesPart,
  type SignaturesView,
  type SigPresetId,
} from './signaturesModel';

type Translate = I18nContextValue['t'];

export type SignaturesSection = OptionsSectionDef<ImpositionSpec, SignaturesPart, SignaturesView>;

export interface SignaturesBuilderContext {
  bounds: ContractBounds['imposition'];
  /** The sheets of one gathering holding the whole book, or 0 while the core has not counted them. */
  minimumSheets: number;
  previewFresh: boolean;
  customSigsField: TextCommitField;
  pageRangeField: TextCommitField;
  t: Translate;
  onSelectPreset: (preset: SigPresetId) => void;
  onCustomSigsDraftChange: (next: string) => void;
}

export const BLANK_PLACEMENTS = [
  { value: 'all_at_back', label: 'impose.blanksBack' },
  { value: 'more_in_back', label: 'impose.blanksMoreBack' },
  { value: 'split', label: 'impose.blanksSplit' },
  { value: 'more_in_front', label: 'impose.blanksMoreFront' },
  { value: 'all_at_front', label: 'impose.blanksFront' },
] as const satisfies readonly { value: BlankPlacement; label: string }[];

/**
 * The Signatures dialog: how sheets gather into signatures and which pages they print, then the
 * blank pages and flyleaves the gatherings carry. Every core number binds `ContractBounds`.
 */
export function buildSignaturesSections(ctx: SignaturesBuilderContext): readonly SignaturesSection[] {
  const { bounds, minimumSheets, previewFresh, customSigsField, pageRangeField, t } = ctx;
  const sheetsMax = bounds.sheets_per_signature.max;

  const gatherings: SignaturesSection = {
    id: 'gatherings',
    label: t('sig.groupGatherings'),
    icon: createElement(Layers, { size: 15, 'aria-hidden': true }),
    view: 'folding',
    items: [
      {
        id: 'sig_preset',
        label: t('impose.sigPresets'),
        title: (v) => {
          if (!minimumSheets) return t('sig.estimatedTip');
          return resolveSigPreset(v, minimumSheets, previewFresh, sheetsMax).bookletUnsupported
            ? t('impose.sigPresetsBookletLimit', { sheets: minimumSheets, max: sheetsMax })
            : t('impose.sigPresetsHint');
        },
        control: 'select',
        part: 'gathering',
        testId: 'select-sig-preset',
        get: (v) => resolveSigPreset(v, minimumSheets, previewFresh, sheetsMax).activePreset,
        set: (next) => {
          ctx.onSelectPreset(next as SigPresetId);
          return {};
        },
        options: (v): readonly QSelectOption<SigPresetId>[] => {
          const { activePreset, bookletDisabled } = resolveSigPreset(v, minimumSheets, previewFresh, sheetsMax);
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
          createElement(QBlurCommitInput, {
            field: customSigsField,
            committedValue: values.custom_signatures?.join(', ') ?? '',
            ariaLabel: t('impose.customSigs'),
            title: t('impose.customSigsHint'),
            placeholder: t('impose.customSigsPlaceholder'),
            disabled,
            testId: 'input-custom-signatures',
            errorTestId: 'custom-sigs-error',
            onDraftChange: ctx.onCustomSigsDraftChange,
          }),
      },
      {
        id: 'uniform_signatures',
        label: t('sig.uniform'),
        title: (v) => (hasCustomSignatures(v) ? t('sig.customSizesActive') : t('sig.uniformTip')),
        control: 'switch',
        part: 'gathering',
        testId: 'sig-dialog-uniform-sigs',
        off: (v) => (hasCustomSignatures(v) ? t('sig.customSizesActive') : false),
        get: (v) => gatheringMode(v) === 'uniform',
        set: (next) => ({ uniform_signatures: Boolean(next) }),
      },
      {
        id: 'balance_signatures',
        label: t('impose.balanceSigs'),
        title: (v) =>
          hasCustomSignatures(v)
            ? t('sig.customSizesActive')
            : v.uniform_signatures
              ? t('sig.balanceOffUniform')
              : t('sig.balanceTip'),
        control: 'switch',
        part: 'gathering',
        testId: 'sig-dialog-balance-sigs',
        // Uniform, just above, already states why custom sizes turn both off.
        off: (v) =>
          hasCustomSignatures(v) ? true : gatheringMode(v) === 'uniform' ? t('sig.balanceOffUniform') : false,
        get: (v) => gatheringMode(v) === 'balanced',
        set: (next) => ({ balance_signatures: Boolean(next) }),
      },
      {
        id: 'page_range',
        label: t('impose.pageRange'),
        control: 'custom',
        // The map shows which pages each signature prints; the folding does not.
        view: 'map',
        testId: 'input-page-range',
        render: ({ values, disabled }) =>
          createElement(QBlurCommitInput, {
            field: pageRangeField,
            committedValue: values.page_range ?? '',
            ariaLabel: t('impose.pageRange'),
            title: t('impose.pageRangeHint'),
            placeholder: t('impose.pageRangePlaceholder'),
            disabled,
            testId: 'input-page-range',
            errorTestId: 'page-range-error',
          }),
      },
    ],
  };

  const blanks: SignaturesSection = {
    id: 'blanks',
    label: t('sig.section.blanks'),
    icon: createElement(SinglePage, { size: 15, 'aria-hidden': true }),
    view: 'map',
    items: [
      {
        id: 'blank_placement',
        label: t('sig.blankPlacementLabel'),
        title: t('tip.blankPlacement'),
        control: 'select',
        part: 'blank',
        partTarget: true,
        testId: 'sig-map-blank-placement',
        options: BLANK_PLACEMENTS.map(({ value, label }) => ({ value, label: t(label) })),
        get: (v) => v.blank_placement ?? 'all_at_back',
      },
      {
        id: 'front_flyleaves',
        boundKey: 'front_flyleaves',
        label: t('impose.frontFlyleaves'),
        title: t('tip.frontFlyleaves'),
        control: 'number',
        step: 1,
        integer: true,
        part: 'frontFlyleaf',
        partTarget: true,
        testId: 'sig-dialog-front-flyleaves',
      },
      {
        id: 'back_flyleaves',
        boundKey: 'back_flyleaves',
        label: t('impose.backFlyleaves'),
        title: t('tip.backFlyleaves'),
        control: 'number',
        step: 1,
        integer: true,
        part: 'backFlyleaf',
        partTarget: true,
        testId: 'sig-dialog-back-flyleaves',
      },
    ],
  };

  return [gatherings, blanks];
}
