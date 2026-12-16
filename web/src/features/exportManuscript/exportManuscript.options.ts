import { createElement, type ReactNode } from 'react';
import type { VolumeEstimate } from '@/client/types';
import type { useI18n } from '@/i18n';
import type { OptionsSectionDef } from '@/ui';
import { ExportFormatCards, ExportTypstScope } from './ExportManuscriptControls';
import { type ExportManuscriptFormState, resolveEffectiveScope } from './exportManuscriptModel';

type I18n = ReturnType<typeof useI18n>;

export interface ExportManuscriptBuilderContext {
  t: I18n['t'];
  tp: I18n['tp'];
  formatNumber: I18n['formatNumber'];
  volumes: readonly VolumeEstimate[];
  excludedCount: number;
  /** Typst system-font bundling reads the host's font licenses: Local Native only. */
  showSystemFontsOption: boolean;
  /** True while an export runs: every control is off without a reason. */
  submitting: boolean;
  /** Format note, unsaved-draft notice and the last export report, under the options. */
  renderNotes: (values: ExportManuscriptFormState) => ReactNode;
}

export type ExportManuscriptSection = OptionsSectionDef<ExportManuscriptFormState>;

const isTypst = (v: ExportManuscriptFormState) => v.format === 'typst_bundle';

/**
 * Export Manuscript as an options dialog without a preview: one section, so no rail. Scope and
 * the options follow the format, and a switch shows only while its payload field is sent.
 */
export function buildExportManuscriptSections(
  ctx: ExportManuscriptBuilderContext,
): ExportManuscriptSection[] {
  const { t, tp, formatNumber, volumes, excludedCount, showSystemFontsOption } = ctx;
  const multiVolume = volumes.length > 1;
  const off = () => ctx.submitting;
  const volumeScopeLabel = multiVolume
    ? t('exportManuscript.scope.volume')
    : t('exportManuscript.scope.activeVolume');

  return [
    {
      id: 'export',
      label: t('exportManuscript.title'),
      items: [
        {
          id: 'format',
          label: t('exportManuscript.formatHeading'),
          control: 'custom',
          wide: true,
          off,
          render: ({ values, disabled, onChange }) =>
            createElement(ExportFormatCards, {
              format: values.format,
              bundleImages: values.bundleImages,
              disabled,
              onSelect: (format) => onChange({ format }),
            }),
        },
        {
          id: 'scope',
          label: t('exportManuscript.scopeHeading'),
          control: 'segment',
          testId: 'export-scope-control',
          show: (v) => !isTypst(v),
          off,
          options: [
            { value: 'work', label: t('exportManuscript.scope.work'), testId: 'export-scope-work' },
            { value: 'volume', label: volumeScopeLabel, testId: 'export-scope-volume' },
          ],
        },
        {
          id: 'scopeTypst',
          label: t('exportManuscript.scopeHeading'),
          control: 'custom',
          testId: 'export-scope-typst-note',
          show: isTypst,
          render: () =>
            createElement(ExportTypstScope, {
              label: volumeScopeLabel,
              tip: t('exportManuscript.scopeTypstSingleVolume'),
            }),
        },
        {
          id: 'volumeId',
          label: t('exportManuscript.volumeLabel'),
          control: 'select',
          testId: 'export-volume-select',
          show: (v) => multiVolume && resolveEffectiveScope(v.format, v.scope) === 'volume',
          off,
          get: (v) => String(v.volumeId),
          set: (next) => ({ volumeId: Number(next) }),
          options: volumes.map((v) => {
            const badge = t('pane.volBadge', { id: v.volume_id });
            const parts = new Set([badge, v.title.trim(), v.subtitle?.trim()]);
            return { value: String(v.volume_id), label: [...parts].filter(Boolean).join(' · ') };
          }),
        },
        {
          kind: 'group',
          id: 'options',
          label: t('exportManuscript.optionsHeading'),
          off,
          fields: [
            {
              id: 'includeExcluded',
              label:
                excludedCount > 0
                  ? tp('exportManuscript.includeExcludedCount', excludedCount, {
                      count: formatNumber(excludedCount, 0),
                    })
                  : t('exportManuscript.includeExcluded'),
              control: 'switch',
              testId: 'export-opt-include-excluded',
              show: (v) => resolveEffectiveScope(v.format, v.scope) === 'work',
            },
            {
              id: 'includeHiddenImages',
              label: t('exportManuscript.includeHiddenImages'),
              control: 'switch',
              testId: 'export-opt-include-hidden',
              show: (v) => !isTypst(v),
            },
            {
              id: 'bundleImages',
              label: t('exportManuscript.bundleImages'),
              title: t('exportManuscript.bundleImagesTip'),
              control: 'switch',
              testId: 'export-opt-bundle-images',
              show: (v) => v.format === 'markdown',
            },
            {
              id: 'includeSystemFonts',
              label: t('exportManuscript.includeSystemFonts'),
              title: t('exportManuscript.includeSystemFontsHint'),
              control: 'switch',
              testId: 'export-opt-system-fonts',
              show: (v) => isTypst(v) && showSystemFontsOption,
            },
          ],
        },
      ],
      after: ctx.renderNotes,
    },
  ];
}
