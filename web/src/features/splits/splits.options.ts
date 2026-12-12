import { createElement, type ReactNode } from 'react';
import type { I18nContextValue } from '@/i18n';
import { type OptionsSectionDef, QButton } from '@/ui';
import { Split, TriangleAlert } from '@/ui/icons';
import styles from './Splits.module.css';

/** Volume bar parts a setting marks while hovered or focused. */
export type SplitsPart = 'suggest' | 'groups';
export const SPLITS_PARTS: readonly SplitsPart[] = ['suggest', 'groups'];

/** The volume bar is the dialog's only preview view. */
export type SplitsView = 'bar';

export interface SplitsFormValues {
  targetPages: number;
  keepGroups: boolean;
  subtitlePattern: string;
}

/** The dry-run suggestion as the Suggest row summarises it. */
export interface SplitsSuggestionSummary {
  books: number;
  largestPages: number;
  overshoot: boolean;
  pending: boolean;
}

export interface SplitsOptionsContext {
  i18n: Pick<I18nContextValue, 't' | 'tp' | 'formatNumber'>;
  applying: boolean;
  suggestion: SplitsSuggestionSummary | null;
  /** True while the bar's splits already equal the suggestion. */
  suggestionApplied: boolean;
  /** Title of the first group a split falls inside while Keep groups is on. */
  insideGroupTitle: string | null;
  onSuggest: () => void;
  /** Content under the settings (the chapter list on a phone, where the stage has no room). */
  after?: ReactNode;
}

export type SplitsSection = OptionsSectionDef<SplitsFormValues, SplitsPart, SplitsView>;

/**
 * Split into Books settings for `QOptionsDialog`: one section beside the volume bar. Target pages
 * binds `ContractBounds.split_target_pages`; Suggest is a dry run that moves the bar's handles.
 */
export function buildSplitsSections(ctx: SplitsOptionsContext): readonly SplitsSection[] {
  const { i18n, applying, suggestion, suggestionApplied, insideGroupTitle, onSuggest, after } = ctx;
  const { t, tp, formatNumber } = i18n;

  return [
    {
      id: 'splits',
      label: t('structure.group.splits'),
      view: 'bar',
      after: after === undefined ? undefined : () => after,
      items: [
        {
          id: 'targetPages',
          label: t('structure.targetPages'),
          control: 'number',
          boundKey: 'split_target_pages',
          step: 16,
          integer: true,
          unit: t('unit.pages'),
          part: 'suggest',
          off: () => applying,
          testId: 'split-target-pages',
        },
        {
          id: 'suggest',
          control: 'custom',
          part: 'suggest',
          render: () =>
            createElement(
              'div',
              { className: styles.suggestRow },
              createElement(
                QButton,
                {
                  variant: 'secondary',
                  size: 'sm',
                  icon: createElement(Split, { size: 15 }),
                  disabled: !suggestion || suggestionApplied,
                  held: applying,
                  title: suggestionApplied ? t('structure.splitSameAsSuggestion') : t('tip.autoSplit'),
                  testId: 'split-suggest',
                  onClick: onSuggest,
                },
                t('structure.autoSplit'),
              ),
              createElement(
                'span',
                { className: styles.sugSummary, 'data-testid': 'split-suggestion-summary' },
                suggestion &&
                  createElement('span', null, tp('structure.booksCount', suggestion.books)),
                suggestion &&
                  createElement(
                    'span',
                    {
                      className: `${suggestion.overshoot ? styles.sugSummaryWarn : ''} ${styles.pendingText}`,
                      'data-pending': suggestion.pending ? '' : undefined,
                    },
                    suggestion.overshoot &&
                      createElement(TriangleAlert, { size: 11, 'aria-hidden': true }),
                    t('structure.splitLargest', {
                      pages: t('pane.estPages', { pages: formatNumber(suggestion.largestPages, 0) }),
                    }),
                  ),
              ),
            ),
        },
        {
          id: 'keepGroups',
          label: t('structure.respectContainers'),
          title: t('structure.respectContainersHint'),
          control: 'switch',
          part: 'groups',
          off: () => applying,
          note: (values) =>
            values.keepGroups && insideGroupTitle !== null
              ? { text: t('structure.splitInsideGroup', { group: insideGroupTitle }), tone: 'warn' }
              : null,
          testId: 'split-keep-groups',
        },
        {
          id: 'subtitlePattern',
          label: t('structure.subtitlePattern'),
          title: t('structure.subtitlePatternTip'),
          control: 'text',
          off: () => applying,
          testId: 'split-subtitle-pattern',
        },
      ],
    },
  ];
}
