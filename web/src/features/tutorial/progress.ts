import type { StorageLike, StudioState } from '@/state/store/types';

export const TUTORIAL_PROGRESS_KEY = 'quire.tutorial';
/** Must match `STEPS.length` in steps.ts (a test there holds them equal). */
export const TUTORIAL_STEP_COUNT = 8;

/** Where the guided tutorial stands, persisted so the landing can offer Continue. */
export interface TutorialProgress {
  v: 3;
  /** Shelf id of the tutorial book, '' when unknown. */
  bookId: string;
  /** Native library identity, absent for drafts and older library entries. */
  bookKey?: string;
  /** 1-based current step, within 1..total. */
  step: number;
  /** Step count when the record was written. */
  total: number;
  status: 'active' | 'done';
  /** Date.now() in milliseconds. */
  updatedAt: number;
}

type StoredProgress = Omit<TutorialProgress, 'v'> & { v: 1 | 2 | 3 };

/** Versions 1 and 2 counted seven steps; version 3 counts eight. */
const OLD_STEP_COUNT = 7;

// Version 1 step 4 covered both breaks and endings. Sheets moved to 6, and
// Download and Search came to share 7.
const V1_STEPS = [1, 2, 3, 4, 6, 7, 7] as const;
// Version 3 split the paragraph fix from Smart Typography. A step 2 record resumes at the fix,
// and the row checks then pass what the book already shows.
const V2_STEPS = [1, 2, 4, 5, 6, 7, 8] as const;

/** The stored record in the current numbering. Opening the shelf must never write progress. */
export function currentTutorialProgress(stored: StoredProgress | null): TutorialProgress | null {
  if (!stored) return null;
  if (stored.v === 3) return { ...stored, v: 3 };
  const v2 = stored.v === 1 ? V1_STEPS[stored.step - 1] : stored.step;
  return { ...stored, v: 3, step: V2_STEPS[v2 - 1], total: TUTORIAL_STEP_COUNT };
}

/** A native slug can be reused. Legacy records match only entries that also lack a key. */
export function matchesTutorialBook(
  progress: TutorialProgress | null,
  id: string | null | undefined,
  bookKey?: string,
): boolean {
  return Boolean(id) && progress?.bookId === id && progress?.bookKey === bookKey;
}

// A shelf id alone cannot tell whether another tab has replaced the sample's source.
export function onTutorialBook(
  s: Pick<StudioState, 'structure' | 'isPdfProject' | 'tutorialProgress' | 'tutorialBookOpen'>,
): boolean {
  return !!s.structure && !s.isPdfProject && !!s.tutorialProgress && s.tutorialBookOpen;
}

function isPositiveInteger(value: unknown): value is number {
  return typeof value === 'number' && Number.isInteger(value) && value >= 1;
}

/**
 * Returns a record only when every field is valid; any doubt yields null, never a partial object.
 * A record whose step count does not match its version belongs to no known tutorial, so it
 * reads as none.
 */
export function readTutorialProgress(storage: StorageLike | null): StoredProgress | null {
  try {
    const raw = storage?.getItem(TUTORIAL_PROGRESS_KEY);
    if (!raw) return null;
    const parsed: unknown = JSON.parse(raw);
    if (typeof parsed !== 'object' || parsed === null) return null;
    const p = parsed as Record<string, unknown>;
    if ((p.v !== 1 && p.v !== 2 && p.v !== 3) || typeof p.bookId !== 'string') return null;
    if (p.bookKey !== undefined && (typeof p.bookKey !== 'string' || !p.bookKey || !p.bookId)) return null;
    const total = p.v === 3 ? TUTORIAL_STEP_COUNT : OLD_STEP_COUNT;
    if (p.total !== total || !isPositiveInteger(p.step) || p.step > p.total) return null;
    if (p.status !== 'active' && p.status !== 'done') return null;
    if (typeof p.updatedAt !== 'number' || !Number.isFinite(p.updatedAt)) return null;
    return {
      v: p.v,
      bookId: p.bookId,
      bookKey: p.bookKey,
      step: p.step,
      total,
      status: p.status,
      updatedAt: p.updatedAt,
    };
  } catch {
    return null;
  }
}

export function writeTutorialProgress(storage: StorageLike | null, p: TutorialProgress) {
  try {
    const record: TutorialProgress = {
      v: 3,
      bookId: p.bookId,
      bookKey: p.bookKey,
      step: p.step,
      total: p.total,
      status: p.status,
      updatedAt: p.updatedAt,
    };
    if (!storage) return false;
    storage.setItem(TUTORIAL_PROGRESS_KEY, JSON.stringify(record));
    return true;
  } catch {
    return false;
  }
}

export function clearTutorialProgress(storage: StorageLike | null) {
  try {
    storage?.removeItem(TUTORIAL_PROGRESS_KEY);
  } catch {
    // Storage unavailable: the in-memory record is cleared all the same.
  }
}
