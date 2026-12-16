import type { ShelfEntry } from '@/client/shelf';
import { matchesTutorialBook, type TutorialProgress } from '@/features/tutorial/progress';

/** One row of four cells keeps the Import cell above the fold at 768 px. */
export const SHELF_CELLS = 4;

export interface LandingInput {
  entries: readonly ShelfEntry[];
  progress: TutorialProgress | null;
  recoveredDraft: ShelfEntry | null;
  usage: { atCapacity: boolean };
  /** The native library never caps; only the browser shelf has a capacity. */
  native: boolean;
}

export interface GridBook {
  entry: ShelfEntry;
  /** `tutorial`: the finished tutorial's book, which keeps the sample cover. Other books fall back to a title leaf. */
  cover: 'tutorial' | 'leaf';
}

export interface LandingModel {
  mode: 'first-visit' | 'shelf';
  tutorial: 'start' | 'active' | null;
  books: GridBook[];
  recovered: ShelfEntry | null;
  /** `hidden` counts entries shown nowhere on screen; `total` is every entry. */
  viewAll: { hidden: number; total: number } | null;
  trailing: 'import' | 'full';
  head: { formatGuide: boolean; tutorial: boolean; manage: boolean };
}

export function deriveLanding(input: LandingInput): LandingModel {
  const { entries, progress, recoveredDraft, usage, native } = input;

  // A finished tutorial leaves a done record. With nothing on the shelf, that is a first visit again.
  if (entries.length === 0 && progress?.status !== 'active' && !recoveredDraft) {
    return {
      mode: 'first-visit',
      tutorial: 'start',
      books: [],
      recovered: null,
      viewAll: null,
      trailing: 'import',
      head: { formatGuide: true, tutorial: false, manage: false },
    };
  }

  const tutorialActive = progress?.status === 'active';
  const full = !native && usage.atCapacity;
  const trailing = full ? 'full' : 'import';

  // When the recovered draft is the active tutorial book, one stand-in shows it. After an
  // out-of-memory crash the bar wins, so its memory hint and Settings link stay on screen.
  // Otherwise the tutorial card wins, and its Continue restores the draft at the saved step.
  const recoveredTutorial =
    tutorialActive && recoveredDraft !== null && matchesTutorialBook(progress, recoveredDraft.id);
  const tutorialCard = tutorialActive && !(recoveredTutorial && recoveredDraft.afterOom);
  const recovered = recoveredTutorial && tutorialCard ? null : recoveredDraft;

  // A book never shows twice: the active tutorial card and the recovery bar stand in for theirs.
  const candidates = entries.filter(
    (e) => (native || e.id !== recoveredDraft?.id) &&
      !(tutorialActive && matchesTutorialBook(progress, e.id, e.bookKey)),
  );
  const slots = SHELF_CELLS - 1 - (tutorialCard ? 1 : 0);
  const overflow = candidates.length > slots;
  const shown = overflow ? candidates.slice(0, Math.max(0, slots - 1)) : candidates;

  return {
    mode: 'shelf',
    tutorial: tutorialCard ? 'active' : null,
    books: shown.map((entry) => ({
      entry,
      cover: progress?.status === 'done' && matchesTutorialBook(progress, entry.id, entry.bookKey)
        ? 'tutorial' : 'leaf',
    })),
    recovered,
    viewAll: overflow ? { hidden: candidates.length - shown.length, total: entries.length } : null,
    trailing,
    head: {
      formatGuide: false,
      tutorial: !tutorialActive && !full,
      manage: entries.length > 0 && (!tutorialCard || full || candidates.length > 0),
    },
  };
}
