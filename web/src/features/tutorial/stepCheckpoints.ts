import type { StudioStore } from '@/state/studioStore';
import { maxUndoDepthOf } from '@/state/store/helpers';

/** A step's marks, each an Undo depth. */
export interface StepCheckpoint {
  /** Where the step began. */
  depth: number;
  /** The book's settings at `depth`, to confirm a rewind arrived there. */
  settings: string;
  /** The depth of the first change made on the step. */
  worked?: number;
  /** The depth at which the step was finished: `depth` when it finished with no change. */
  finished?: number;
}

type CheckpointSource = Pick<
  StudioStore,
  'projectGen' | 'tutorialRunId' | 'tutorialStep' | 'structure' | 'structureFromHistory' | 'volumeSettings'
>;

/**
 * The book's own settings. The view also carries what the last compile measured and a version that
 * every write moves, Undo included; neither returns with the settings.
 */
export function settingsKey(s: Pick<StudioStore, 'volumeSettings'>): string {
  const v = s.volumeSettings;
  if (!v) return 'null';
  const { title, subtitle, author_line, language, toc, layout, imposition, paper_caliper_mm } = v;
  const pages = v.book_pages?.map(({ exact: _exact, ...page }) => page);
  return JSON.stringify({ title, subtitle, author_line, language, toc, layout, imposition, paper_caliper_mm, pages });
}

/** The Undo depth while history can still be walked back, else undefined. */
function walkableDepth(s: CheckpointSource): number | undefined {
  const depth = s.structure?.undo_depth;
  return depth !== undefined && depth < maxUndoDepthOf(s.structure) ? depth : undefined;
}

/**
 * Each step's checkpoint and marks in one tutorial run, as positions in the book's Undo history.
 * A mark counts while the Undo depth is at or above it: Undo below it makes it dormant and Redo
 * brings it back. A new change made at depth d removes every mark above d, since history no longer
 * holds those entries, and becomes the `worked` mark of the step the learner is on. Filling history
 * to its cap (the engine then drops the oldest entry), another book or another run drops them all.
 */
export class StepCheckpoints {
  private run = '';
  private depth: number | undefined;
  private readonly at = new Map<number, StepCheckpoint>();

  private sync(s: CheckpointSource) {
    const run = `${s.projectGen}:${s.tutorialRunId}`;
    if (run === this.run) return;
    this.run = run;
    this.depth = undefined;
    this.at.clear();
  }

  /**
   * Records where `index` begins and says whether it did: the book is then where the step begins.
   * An arrival records it when the step is unfinished and has no checkpoint, or none with a change
   * of its own above it, so a rewind never takes back another step's change. A restart arrives at
   * the checkpoint it rewound to. An arrival that finds the step finished records none: its work is
   * already in the book.
   */
  arrive(index: number, s: CheckpointSource, { restart = false, finished = false } = {}): boolean {
    const cp = this.get(index, s);
    const depth = walkableDepth(s);
    if (depth === undefined) return false;
    if (cp?.depth === depth) return restart;
    if (!restart && (finished || cp?.worked !== undefined)) return false;
    this.at.set(index, { depth, settings: settingsKey(s) });
    return true;
  }

  /** Marks `index` finished here, unless a mark that still counts says so already. */
  finish(index: number, s: CheckpointSource) {
    const cp = this.get(index, s);
    const depth = walkableDepth(s);
    if (cp && cp.finished === undefined && depth !== undefined) this.at.get(index)!.finished = depth;
  }

  /** Follows the Undo depth. Call on each store change. */
  observe(s: CheckpointSource) {
    this.sync(s);
    const before = this.depth;
    const depth = walkableDepth(s);
    this.depth = depth;
    if (depth === undefined) {
      this.at.clear();
      return;
    }
    if (before === undefined || depth <= before || s.structureFromHistory) return;
    for (const [index, cp] of this.at) {
      if (cp.depth > before) {
        this.at.delete(index);
        continue;
      }
      if (cp.worked !== undefined && cp.worked > before) delete cp.worked;
      if (cp.finished !== undefined && cp.finished > before) delete cp.finished;
    }
    const current = s.tutorialStep === null ? undefined : this.at.get(s.tutorialStep);
    if (current && current.worked === undefined) current.worked = before + 1;
  }

  /** `index`'s checkpoint with the marks that count, while the checkpoint itself counts. */
  get(index: number, s: CheckpointSource): StepCheckpoint | null {
    this.sync(s);
    const cp = this.at.get(index);
    const depth = walkableDepth(s);
    if (!cp || depth === undefined || depth < cp.depth) return null;
    const { worked, finished, ...start } = cp;
    return {
      ...start,
      ...(worked !== undefined && worked <= depth && { worked }),
      ...(finished !== undefined && finished <= depth && { finished }),
    };
  }
}
