import type { LineBounds, WidowOrphanIssue } from '@/client/types';
import { spreadStart } from '@/features/canvas/spreadMath';
import type { ChangeCue, changedEndings, TutorialSlice } from './steps';

/** The cues still to show: the step's cues less those the learner dismissed on this visit. */
export function shownCues(cues: readonly ChangeCue[], dismissed: readonly string[]): readonly ChangeCue[] {
  return dismissed.length ? cues.filter((cue) => !dismissed.includes(cue.key)) : cues;
}

/**
 * The page to turn to so a cue that just arrived is in view, or null. Each cue is brought into
 * view once per visit: after that the learner may turn pages freely. Nothing turns while a cue
 * that just arrived is on the shown page itself. A cue on the facing page still turns to it: a
 * phone shows one page at a time, and on a two-page spread the turn changes nothing on screen.
 */
export function pageToReveal(
  cues: readonly ChangeCue[],
  revealed: ReadonlySet<string>,
  shownPage: number,
  totalPages: number,
): number | null {
  const pages = cues.flatMap((cue) => !revealed.has(cue.key) && 'page' in cue.anchor ? [cue.anchor.page] : []);
  if (!pages.length) return null;
  const shown = Math.max(1, Math.min(totalPages, shownPage));
  return pages.includes(shown) ? null : pages[0];
}

/** Same lines, same pages: the learner saw these isolated lines already. */
export function sameBreaks(a: readonly WidowOrphanIssue[] | undefined, b: readonly WidowOrphanIssue[]): boolean {
  return !!a && a.length === b.length && a.every((line, i) => line.kind === b[i].kind && line.page === b[i].page);
}

/** Where a tightened chapter now ends, and whether its old short page now prints blank. */
export interface EndingMove {
  nodeId: number;
  chapter: string;
  from: number;
  to: number;
  /** The old page is left blank so the next chapter still opens on a right-hand page. */
  blank: boolean;
  /** How many lines the short page held. */
  lines: number;
  /** Where those lines printed on the old page. */
  bounds?: LineBounds;
}

/**
 * Each fixed chapter's move, the one whose short page was in view when Tighten ran first. The
 * starter is the layout just before that Tighten, so its spread is the one the learner saw.
 */
export function movedEndings(
  starter: Pick<TutorialSlice, 'diagnostics' | 'activeSpreadPage'>,
  s: Pick<TutorialSlice, 'diagnostics' | 'volumeSettings'>,
  fixed: NonNullable<ReturnType<typeof changedEndings>>,
): EndingMove[] {
  const total = starter.diagnostics?.total_pages ?? 0;
  const seen = spreadStart(starter.activeSpreadPage, total);
  const recto = s.volumeSettings?.layout.chapter_start === 'recto';
  const moves = fixed.chapters.flatMap((id) => {
    const was = starter.diagnostics?.short_trailing_pages.find((p) => p.node_id === id);
    const now = s.diagnostics?.chapters.find((c) => c.node_id === id);
    return was && now ? [{
      nodeId: id,
      chapter: now.title,
      from: was.page,
      to: now.end_page,
      blank: recto && !!s.diagnostics?.blank_verso_pages.includes(was.page),
      lines: was.trailing_lines,
      ...(was.bounds ? { bounds: was.bounds } : {}),
    }] : [];
  });
  const first = moves.findIndex((move) => spreadStart(move.from, total) === seen);
  return first > 0 ? [moves[first], ...moves.slice(0, first), ...moves.slice(first + 1)] : moves;
}
