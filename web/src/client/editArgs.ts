import type { ReplaceTextArgs, SmartTypographyArgs } from './generated/core';
import type { ReplaceTextOptions, SmartTypographyOptions } from './types';

/** Scope ids for an edit command; none means the whole book. */
function scopeIds(ids: number[] | undefined): number[] | undefined {
  return ids && ids.length > 0 ? ids : undefined;
}

// Both runtimes hand core the same arguments: one in a command, the other on the Studio's own route.
export function replaceTextArgs(opts: ReplaceTextOptions): ReplaceTextArgs {
  return {
    scope_node_ids: scopeIds(opts.scopeNodeIds),
    find: opts.find,
    replace: opts.replace,
    options: {
      case_sensitive: opts.caseSensitive,
      include_titles: opts.includeTitles,
      caption_placements: opts.captionPlacements,
      own_only: opts.ownOnly,
      whole_word: opts.wholeWord,
      regex: opts.regex,
      samples: opts.samples,
      skip: opts.skip,
      only: opts.only,
    },
    dry_run: opts.dryRun,
    expected_state_version: opts.expectedStateVersion,
  };
}

export function smartTypographyArgs(opts: SmartTypographyOptions): SmartTypographyArgs {
  return {
    scope_node_ids: scopeIds(opts.scopeNodeIds),
    options: {
      rules: opts.rules,
      caption_placements: opts.captionPlacements,
      own_only: opts.ownOnly,
      samples: opts.samples,
      skip: opts.skip,
      only: opts.only,
    },
    dry_run: opts.dryRun,
    expected_state_version: opts.expectedStateVersion,
  };
}
