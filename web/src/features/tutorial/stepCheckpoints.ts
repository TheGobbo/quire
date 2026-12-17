import type { StudioStore } from '@/state/studioStore';
import { maxUndoDepthOf } from '@/state/store/helpers';

/**
 * Where a step began in the book's Undo history, so a finished step can be undone and done again.
 * `depth` names a point in history only while every entry below it stays in place: undoing past
 * it or filling history to its cap (the engine then drops the oldest entry) retires it.
 */
export interface StepCheckpoint {
  projectGen: number;
  tutorialRunId: number;
  depth: number;
  /** The book's settings at that point, to confirm a rewind arrived there. */
  settings: string;
  /** The learner finished the step after it began here. */
  finished?: true;
  /** History above this point holds a change made while the learner was on this step. */
  worked?: true;
}

type CheckpointSource = Pick<StudioStore, 'projectGen' | 'tutorialRunId' | 'tutorialStep' | 'structure' | 'volumeSettings'>;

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

export function stepCheckpoint(s: CheckpointSource): StepCheckpoint | null {
  if (!s.structure || !s.volumeSettings) return null;
  return {
    projectGen: s.projectGen,
    tutorialRunId: s.tutorialRunId,
    depth: s.structure.undo_depth,
    settings: settingsKey(s),
  };
}

/** True while history still reaches the checkpoint. */
export function reaches(cp: StepCheckpoint, s: CheckpointSource): boolean {
  const depth = s.structure?.undo_depth;
  return s.projectGen === cp.projectGen && s.tutorialRunId === cp.tutorialRunId &&
    depth !== undefined && depth >= cp.depth && depth < maxUndoDepthOf(s.structure);
}

/**
 * Each step's checkpoint in one tutorial run, taken the first time the learner arrives there.
 * An arrival that finds the step finished takes none: its work is already in the book, so that
 * arrival is not the step's start. A retired checkpoint is taken again on a later arrival to the
 * unfinished step, as after an earlier step was undone.
 */
export class StepCheckpoints {
  private run = '';
  private depth: number | undefined;
  private readonly at = new Map<number, StepCheckpoint | null>();

  private sync(s: CheckpointSource) {
    const run = `${s.projectGen}:${s.tutorialRunId}`;
    if (run === this.run) return;
    this.run = run;
    this.depth = undefined;
    this.at.clear();
  }

  /**
   * Records `index`'s start on its first arrival or an arrival after its checkpoint retired,
   * either one only while the step is unfinished, or when the step restarts from it, and says
   * whether it did: the book is then where the step begins.
   */
  arrive(index: number, s: CheckpointSource, { restart = false, finished = false } = {}): boolean {
    this.sync(s);
    const retired = this.at.has(index) && !this.get(index, s);
    if (!restart && (finished || (this.at.has(index) && !retired))) return false;
    this.at.set(index, stepCheckpoint(s));
    return true;
  }

  /** Marks `index` finished since its checkpoint, so a revisit shows its result. */
  finish(index: number, s: CheckpointSource) {
    const cp = this.get(index, s);
    if (cp) cp.finished = true;
  }

  /**
   * Retires every checkpoint history no longer reaches, and notes which step each new change was
   * made on. Undo back to a checkpoint takes away everything done since, so the step is neither
   * finished nor worked on there. Call on each store change.
   */
  observe(s: CheckpointSource) {
    this.sync(s);
    const depth = s.structure?.undo_depth;
    const moved = depth !== undefined && this.depth !== undefined ? depth - this.depth : 0;
    this.depth = depth;
    for (const [index, cp] of this.at) {
      if (!cp) continue;
      if (!reaches(cp, s)) {
        this.at.set(index, null);
      } else if (moved < 0 && depth === cp.depth) {
        delete cp.finished;
        delete cp.worked;
      } else if (moved > 0 && s.tutorialStep === index) {
        cp.worked = true;
      }
    }
  }

  /** `index`'s checkpoint while history still reaches it. */
  get(index: number, s: CheckpointSource): StepCheckpoint | null {
    this.sync(s);
    const cp = this.at.get(index);
    return cp && reaches(cp, s) ? cp : null;
  }
}
