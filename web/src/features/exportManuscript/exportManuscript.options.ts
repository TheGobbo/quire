import { createElement, type ReactNode } from 'react';
import type { VolumeEstimate } from '@/client/types';
import type { useI18n } from '@/i18n';
import type { OptionsSectionDef } from '@/ui';
import { ExportFormatCards, ExportTypstScope } from './ExportManuscriptControls';
import {
  type ExportManuscriptFormState,
  isManuscriptFormat,
  resolveEffectiveScope,
} from './exportManuscriptModel';

type I18n = ReturnType<typeof useI18n>;

export interface ExportManuscriptBuilderContext {
  t: I18n['t'];
  tp: I18n['tp'];
  formatNumber: I18n['formatNumber'];
  volumes: readonly VolumeEstimate[];
  excludedCount: number;
  /** Typst system-font bundling reads the host's font licenses: Local Native only. */
  showSystemFontsOption: boolean;
  /** False for an imported PDF, which can only be exported as a `.quire` file. */
  canTypeset: boolean;
  /** True while an export runs: every control is off without a reason. */
  submitting: boolean;
  /** Format note, unsaved-draft notice and the last export report, under the options. */
  renderNotes: (values: ExportManuscriptFormState) => ReactNode;
}

export type ExportManuscriptSection = OptionsSectionDef<ExportManuscriptFormState>;

const isTypst = (v: ExportManuscriptFormState) => v.format === 'typst_bundle';
const isManuscript = (v: ExportManuscriptFormState) => isManuscriptFormat(v.format);
/** The scope the payload sends, or null for the `.quire` file and the Reading PDF. */
const scopeOf = (v: ExportManuscriptFormState) =>
  isManuscriptFormat(v.format) ? resolveEffectiveScope(v.format, v.scope) : null;

/**
 * Export as an options dialog without a preview: one section, so no rail. Scope and the options
 * follow the manuscript format, and a switch shows only while its payload field is sent. The
 * `.quire` file and the Reading PDF have no options.
 */
export function buildExportManuscriptSections(
  ctx: ExportManuscriptBuilderContext,
): ExportManuscriptSection[] {
  const { t, tp, formatNumber, volumes, excludedCount, showSystemFontsOption, canTypeset } = ctx;
  const multiVolume = volumes.length > 1;
  const off = () => ctx.submitting;
  const volumeScopeLabel = multiVolume
    ? t('exportManuscript.scope.volume')
    : t('exportManuscript.scope.activeVolume');

  return [
    {
      id: 'export',
      label: t('file.export'),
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
              canTypeset,
              onSelect: (format) => onChange({ format }),
            }),
        },
        {
          id: 'scope',
          label: t('exportManuscript.scopeHeading'),
          control: 'segment',
          testId: 'export-scope-control',
          show: (v) => isManuscript(v) && !isTypst(v),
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
          show: (v) => multiVolume && scopeOf(v) === 'volume',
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
          show: isManuscript,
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
              show: (v) => scopeOf(v) === 'work',
            },
            {
              id: 'includeHiddenImages',
              label: t('exportManuscript.includeHiddenImages'),
              control: 'switch',
              testId: 'export-opt-include-hidden',
              show: (v) => isManuscript(v) && !isTypst(v),
            },
            {
              id: 'includeBookLayout',
              label: t('exportManuscript.includeBookLayout'),
              title: t('exportManuscript.bookLayoutReimport'),
              control: 'switch',
              testId: 'export-opt-book-layout',
              show: (v) => v.format === 'docx',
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
