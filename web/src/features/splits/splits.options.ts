import { createElement, type ReactNode } from 'react';
import type { I18nContextValue } from '@/i18n';
import type { OptionsSectionDef } from '@/ui';
import { Split } from '@/ui/icons';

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

/** The dry-run suggestion as the Suggested split row summarises it. */
export interface SplitsSuggestionSummary {
  books: number;
  largestPages: number;
  overshoot: boolean;
  /** True while this suggestion was worked out for other settings, and the request for these runs. */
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
  /** Content under the settings: the Split Chapters note, and the chapter list on a phone, where the stage has no room. */
  after?: ReactNode;
}

export type SplitsSection = OptionsSectionDef<SplitsFormValues, SplitsPart, SplitsView>;

/**
 * Split into Books settings for `QOptionsDialog`: one section beside the volume bar. Target pages
 * binds `ContractBounds.split_target_pages`; the Suggested split row's button moves the bar's
 * handles to a dry run's suggestion, and its note reads that suggestion out.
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
          title: t('structure.targetPagesTip'),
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
          label: t('structure.splitSuggested'),
          control: 'button',
          buttonLabel: t('structure.autoSplit'),
          buttonIcon: createElement(Split, { size: 15, 'aria-hidden': true }),
          title: () => (suggestionApplied ? t('structure.splitSameAsSuggestion') : t('tip.autoSplit')),
          part: 'suggest',
          // Off with no suggestion or once the bar matches it; busy until the suggestion matches the
          // settings shown, so a press never applies a split worked out for an earlier target.
          off: () => !suggestion || suggestionApplied,
          buttonBusy: () => suggestion?.pending ?? false,
          buttonHeld: () => applying,
          onAction: onSuggest,
          testId: 'split-suggest',
          note: () =>
            suggestion
              ? {
                  text: `${tp('structure.booksCount', suggestion.books)} · ${t('structure.splitLargest', {
                    pages: t('pane.estPages', { pages: formatNumber(suggestion.largestPages, 0) }),
                  })}`,
                  // A stale suggestion reads as muted, never as a current warning.
                  tone: suggestion.overshoot && !suggestion.pending ? 'warn' : 'muted',
                  testId: 'split-suggestion-summary',
                }
              : null,
          notePlacement: 'below',
          reserveNoteSlot: true,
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
