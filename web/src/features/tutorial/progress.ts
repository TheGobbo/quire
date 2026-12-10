import type { StorageLike } from '@/state/store/types';

export const TUTORIAL_PROGRESS_KEY = 'quire.tutorial';

/** Where the guided tutorial stands, persisted so the landing can offer Continue. */
export interface TutorialProgress {
  v: 1;
  /** Shelf id of the tutorial book, '' when unknown. */
  bookId: string;
  /** 1-based current step, within 1..total. */
  step: number;
  /** Step count when the record was written. */
  total: number;
  status: 'active' | 'done';
  /** Date.now() in milliseconds. */
  updatedAt: number;
}

function isPositiveInteger(value: unknown): value is number {
  return typeof value === 'number' && Number.isInteger(value) && value >= 1;
}

/** Returns a record only when every field is valid; any doubt yields null, never a partial object. */
export function readTutorialProgress(storage: StorageLike | null): TutorialProgress | null {
  try {
    const raw = storage?.getItem(TUTORIAL_PROGRESS_KEY);
    if (!raw) return null;
    const parsed: unknown = JSON.parse(raw);
    if (typeof parsed !== 'object' || parsed === null) return null;
    const p = parsed as Record<string, unknown>;
    if (p.v !== 1 || typeof p.bookId !== 'string') return null;
    if (!isPositiveInteger(p.total) || !isPositiveInteger(p.step) || p.step > p.total) return null;
    if (p.status !== 'active' && p.status !== 'done') return null;
    if (typeof p.updatedAt !== 'number' || !Number.isFinite(p.updatedAt)) return null;
    return {
      v: 1,
      bookId: p.bookId,
      step: p.step,
      total: p.total,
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
      v: 1,
      bookId: p.bookId,
      step: p.step,
      total: p.total,
      status: p.status,
      updatedAt: p.updatedAt,
    };
    storage?.setItem(TUTORIAL_PROGRESS_KEY, JSON.stringify(record));
  } catch {
    // Storage unavailable (private mode, blocked site data): keep in-memory state only.
  }
}
