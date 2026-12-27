import type {
  ChapterBreakCandidate,
  ChapterBreakMatch,
  ChapterBreakReport,
  ChapterBreakRule,
  FormatBreakSignal,
  SplitChapterFact,
  SplitChapterUnavailableReason,
  SplitLiteraryResult,
} from '@/client/types';
import type { MessageKey } from '@/i18n';
import { splitCandidateKey } from '@/state/store/helpers';
import type { ChapterBreakRuleKind } from '@/state/store/types';

export const RULE_KINDS: readonly ChapterBreakRuleKind[] = [
  'chapter_label',
  'numeral',
  'starts_with',
  'headings',
  'format',
  'regex',
];

export const RULE_LABELS: Record<ChapterBreakRuleKind, MessageKey> = {
  chapter_label: 'chapterSplit.rule.chapterLabel',
  numeral: 'chapterSplit.rule.numeral',
  starts_with: 'chapterSplit.rule.startsWith',
  headings: 'chapterSplit.rule.headings',
  format: 'chapterSplit.rule.format',
  regex: 'chapterSplit.rule.regex',
};

export const RULE_HINTS: Record<ChapterBreakRuleKind, MessageKey> = {
  chapter_label: 'chapterSplit.ruleHint.chapterLabel',
  numeral: 'chapterSplit.ruleHint.numeral',
  starts_with: 'chapterSplit.ruleHint.startsWith',
  headings: 'chapterSplit.ruleHint.headings',
  format: 'chapterSplit.ruleHint.format',
  regex: 'chapterSplit.ruleHint.regex',
};

export const SIGNAL_LABELS: Record<FormatBreakSignal, MessageKey> = {
  centered: 'chapterSplit.signal.centered',
  bold: 'chapterSplit.signal.bold',
  scene_breaks: 'chapterSplit.signal.sceneBreaks',
};

/** Why a candidate cannot open a chapter, short enough for a list row. */
export const UNAVAILABLE_REASONS: Record<SplitChapterUnavailableReason, MessageKey> = {
  title_too_long: 'chapterSplit.unavailable.titleTooLong',
  empty_chapter: 'chapterSplit.unavailable.emptyChapter',
  at_chapter_start: 'chapterSplit.unavailable.atChapterStart',
};

export const HEADING_LEVELS = [1, 2, 3, 4, 5, 6] as const;

/** The rule a kind starts with before the reader adjusts it. */
export function defaultRule(kind: ChapterBreakRuleKind): ChapterBreakRule {
  switch (kind) {
    case 'chapter_label':
    case 'numeral':
      return kind;
    case 'starts_with':
      return { starts_with: { prefix: '', case_sensitive: false } };
    case 'headings':
      return { headings: {} };
    case 'format':
      return { format: { signal: 'centered' } };
    case 'regex':
      return { regex: { pattern: '', case_sensitive: false } };
  }
}

/** What the core's `text_matches` bound names a rule by: its kind, or a format rule's signal. */
export function chapterBreakMatch(rule: ChapterBreakRule): ChapterBreakMatch {
  if (typeof rule === 'string') return rule;
  if ('format' in rule) return rule.format.signal;
  if ('headings' in rule) return 'headings';
  if ('starts_with' in rule) return 'starts_with';
  return 'regex';
}

/**
 * Whether the length limit and the headings switch change what the rule finds, as the core's
 * `ChapterSplitBounds.text_matches` says.
 */
export function readsBlockText(rule: ChapterBreakRule, textMatches: readonly ChapterBreakMatch[]): boolean {
  return textMatches.includes(chapterBreakMatch(rule));
}

/** A split chapter as the dry run plans it: what stays behind, then the chapters cut from it. */
export interface PlannedChapter {
  source: SplitChapterFact;
  created: SplitChapterFact[];
}

/** Groups the dry run's chapters (each source followed by its cuts) by source chapter. */
export function plannedChapters(plan: SplitLiteraryResult | null): Map<number, PlannedChapter> {
  const out = new Map<number, PlannedChapter>();
  let current: PlannedChapter | null = null;
  for (const fact of plan?.chapters ?? []) {
    if (!fact.created) {
      current = { source: fact, created: [] };
      out.set(fact.node_id, current);
    } else {
      current?.created.push(fact);
    }
  }
  return out;
}

/** Candidates by chapter, in reading order. */
export function candidatesByChapter(report: ChapterBreakReport | null): Map<number, ChapterBreakCandidate[]> {
  const out = new Map<number, ChapterBreakCandidate[]>();
  for (const c of report?.candidates ?? []) {
    const list = out.get(c.node_id);
    if (list) list.push(c);
    else out.set(c.node_id, [c]);
  }
  return out;
}

export type SplitReviewRow =
  | {
      kind: 'group';
      key: string;
      nodeId: number;
      open: boolean;
      total: number;
      checked: number;
      /** Keys of the candidates that can be checked. */
      availableKeys: string[];
    }
  | {
      kind: 'opening';
      key: string;
      nodeId: number;
      /** Checked candidates in the chapter; none leaves it whole. */
      checked: number;
      /** What the dry run leaves of the chapter, once it is known. */
      fact: SplitChapterFact | null;
    }
  | {
      kind: 'candidate';
      key: string;
      candidate: ChapterBreakCandidate;
      checked: boolean;
      /** Words of the chapter it opens: the dry run's count, else the scan's estimate. */
      words: number | null;
    };

/**
 * Flattens the review into rows: a group per chapter, and for an open chapter an opening row
 * and its candidates. The opening row says what stays before the first break; a checked break
 * on the opening block renames the chapter, and its own row already shows that title and words.
 * A lone candidate needs no group controls. Its opening count goes beside the total.
 * Words come from the dry run when its chapters line up with the checked candidates (the core
 * lists the chapters each split leaves in the same reading order).
 */
export function buildSplitRows(
  byChapter: Map<number, ChapterBreakCandidate[]>,
  excludedKeys: ReadonlySet<string>,
  plan: Map<number, PlannedChapter>,
  openNodes: ReadonlySet<number>,
): SplitReviewRow[] {
  const rows: SplitReviewRow[] = [];
  for (const [nodeId, candidates] of byChapter) {
    const isChecked = (c: ChapterBreakCandidate) => !c.unavailable && !excludedKeys.has(splitCandidateKey(c));
    const checked = candidates.filter(isChecked);
    const single = byChapter.size === 1 && candidates.length === 1;
    if (!single) {
      const open = openNodes.has(nodeId);
      rows.push({
        kind: 'group',
        key: `group-${nodeId}`,
        nodeId,
        open,
        total: candidates.length,
        checked: checked.length,
        availableKeys: candidates.filter((c) => !c.unavailable).map(splitCandidateKey),
      });
      if (!open) continue;
    }

    const planned = plan.get(nodeId);
    const cuts = checked.filter((c) => !c.retitles_opening);
    const matches = planned !== undefined && planned.created.length === cuts.length;
    const words = new Map<string, number>();
    if (matches) {
      cuts.forEach((c, i) => words.set(splitCandidateKey(c), planned.created[i].words));
      for (const c of checked) {
        if (c.retitles_opening) words.set(splitCandidateKey(c), planned.source.words);
      }
    }
    if (!single && !checked.some((c) => c.retitles_opening)) {
      rows.push({
        kind: 'opening',
        key: `opening-${nodeId}`,
        nodeId,
        checked: checked.length,
        fact: matches ? planned.source : null,
      });
    }
    for (const candidate of candidates) {
      const key = splitCandidateKey(candidate);
      const on = isChecked(candidate);
      rows.push({
        kind: 'candidate',
        key,
        candidate,
        checked: on,
        words: on ? (words.get(key) ?? candidate.resulting_words) : null,
      });
    }
  }
  return rows;
}
