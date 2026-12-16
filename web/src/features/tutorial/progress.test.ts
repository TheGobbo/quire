import { describe, expect, it } from 'vitest';
import type { StorageLike } from '@/state/store/types';
import {
  clearTutorialProgress,
  currentTutorialProgress,
  readTutorialProgress,
  TUTORIAL_PROGRESS_KEY,
  TUTORIAL_STEP_COUNT,
  type TutorialProgress,
  writeTutorialProgress,
} from './progress';

function memoryStorage(initial?: string): StorageLike & { data: Map<string, string> } {
  const data = new Map<string, string>();
  if (initial !== undefined) data.set(TUTORIAL_PROGRESS_KEY, initial);
  return {
    data,
    getItem: (k) => data.get(k) ?? null,
    setItem: (k, v) => void data.set(k, v),
    removeItem: (k) => void data.delete(k),
  } as StorageLike & { data: Map<string, string> };
}

const VALID: TutorialProgress = {
  v: 2,
  bookId: 'doc-1',
  step: 3,
  total: TUTORIAL_STEP_COUNT,
  status: 'active',
  updatedAt: 1_700_000_000_000,
};

const withField = (patch: Record<string, unknown>) => JSON.stringify({ ...VALID, ...patch });

describe('tutorial progress persistence', () => {
  it.each([undefined, 'native-book'])('round-trips progress with book key %s', (bookKey) => {
    const storage = memoryStorage();
    const record = { ...VALID, bookKey };
    writeTutorialProgress(storage, record);
    expect(readTutorialProgress(storage)).toEqual(record);
  });

  it('keeps the original record shape for browser and recovery drafts', () => {
    const storage = memoryStorage();
    writeTutorialProgress(storage, { ...VALID, extra: 1 } as TutorialProgress);
    expect(Object.keys(JSON.parse(storage.data.get(TUTORIAL_PROGRESS_KEY) ?? '{}')).sort()).toEqual(
      ['bookId', 'status', 'step', 'total', 'updatedAt', 'v'],
    );
  });

  it('never downgrades an invalid key to a legacy id-only record', () => {
    for (const bookKey of ['', null, 42, []]) {
      expect(readTutorialProgress(memoryStorage(withField({ bookKey })))).toBeNull();
    }
    expect(readTutorialProgress(memoryStorage(withField({ bookId: '', bookKey: 'native' })))).toBeNull();
  });

  it('reads null for empty, corrupt, or non-object storage content', () => {
    expect(readTutorialProgress(memoryStorage())).toBeNull();
    expect(readTutorialProgress(memoryStorage('{not json'))).toBeNull();
    expect(readTutorialProgress(memoryStorage('null'))).toBeNull();
    expect(readTutorialProgress(memoryStorage('7'))).toBeNull();
  });

  it.each([undefined, 'native-book'])('maps earlier lessons once without writing or changing identity (key %s)', (bookKey) => {
    for (const [index, step] of [1, 2, 3, 4, 6, 7, 7].entries()) {
      for (const status of ['active', 'done'] as const) {
        const raw = withField({ v: 1, step: index + 1, status, bookKey });
        const storage = memoryStorage(raw);
        const progress = currentTutorialProgress(readTutorialProgress(storage));
        expect(progress).toEqual({ ...VALID, step, status, bookKey });
        expect(storage.data.get(TUTORIAL_PROGRESS_KEY)).toBe(raw);
        expect(writeTutorialProgress(storage, progress!)).toBe(true);
        expect(currentTutorialProgress(readTutorialProgress(storage))).toEqual(progress);
      }
    }
  });

  it.each([undefined, 0, 3, '1', '2'])('rejects an unknown version %s', (v) => {
    expect(readTutorialProgress(memoryStorage(withField({ v })))).toBeNull();
  });

  it.each([1, 2])('rejects invalid steps and counts before mapping v%s', (v) => {
    for (const patch of [
      { step: 0 },
      { step: TUTORIAL_STEP_COUNT + 1 },
      { step: 2.5 },
      { total: 0, step: 0 },
      { total: 'x' },
      { step: null },
    ]) {
      expect(readTutorialProgress(memoryStorage(withField({ ...patch, v })))).toBeNull();
    }
  });

  it('rejects unknown status, non-string bookId, and non-finite timestamps', () => {
    expect(readTutorialProgress(memoryStorage(withField({ status: 'paused' })))).toBeNull();
    expect(readTutorialProgress(memoryStorage(withField({ bookId: 4 })))).toBeNull();
    expect(readTutorialProgress(memoryStorage(withField({ updatedAt: '1' })))).toBeNull();
    expect(readTutorialProgress(memoryStorage(withField({ updatedAt: null })))).toBeNull();
  });

  it('accepts a done record at its last step', () => {
    const done = { ...VALID, status: 'done' as const, step: TUTORIAL_STEP_COUNT };
    expect(readTutorialProgress(memoryStorage(JSON.stringify(done)))).toEqual(done);
  });

  it('reads a record written for another step count as none', () => {
    for (const total of [TUTORIAL_STEP_COUNT - 1, TUTORIAL_STEP_COUNT + 1, 10]) {
      for (const status of ['active', 'done'] as const) {
        const stale = withField({ total, step: Math.min(3, total), status });
        expect(readTutorialProgress(memoryStorage(stale))).toBeNull();
      }
    }
  });

  it('clears the stored record', () => {
    const storage = memoryStorage(JSON.stringify(VALID));
    clearTutorialProgress(storage);
    expect(readTutorialProgress(storage)).toBeNull();
    expect(() => clearTutorialProgress(null)).not.toThrow();
  });

  it('never throws when storage is missing or its methods throw', () => {
    const throwing = {
      getItem: () => {
        throw new Error('blocked');
      },
      setItem: () => {
        throw new Error('quota');
      },
      removeItem: () => {},
    } as StorageLike;
    expect(readTutorialProgress(null)).toBeNull();
    expect(readTutorialProgress(throwing)).toBeNull();
    expect(() => writeTutorialProgress(null, VALID)).not.toThrow();
    expect(() => writeTutorialProgress(throwing, VALID)).not.toThrow();
  });
});
