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
import { STEPS, type StepId } from './steps';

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
  v: 3,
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

  // Each old step and the lesson it covered, in the current numbering. Version 1 and version 2
  // records counted seven steps.
  const OLD_STEPS: Record<1 | 2, readonly StepId[]> = {
    1: ['spreads', 'edit', 'typeset', 'inspect', 'impose', 'export', 'export'],
    2: ['spreads', 'edit', 'typeset', 'inspect', 'endings', 'impose', 'export'],
  };

  it.each([undefined, 'native-book'])('maps every old step to its lesson once without writing or changing identity (key %s)', (bookKey) => {
    for (const v of [1, 2] as const) {
      for (const [index, lesson] of OLD_STEPS[v].entries()) {
        for (const status of ['active', 'done'] as const) {
          const raw = withField({ v, step: index + 1, total: 7, status, bookKey });
          const storage = memoryStorage(raw);
          const progress = currentTutorialProgress(readTutorialProgress(storage));
          const where = `v${v} step ${index + 1}`;
          expect(STEPS[progress!.step - 1].id, where).toBe(lesson);
          expect(progress, where).toEqual({ ...VALID, step: progress!.step, status, bookKey });
          expect(storage.data.get(TUTORIAL_PROGRESS_KEY)).toBe(raw);
          expect(writeTutorialProgress(storage, progress!)).toBe(true);
          expect(currentTutorialProgress(readTutorialProgress(storage))).toEqual(progress);
        }
      }
      // A finished record stays finished at the last step.
      const done = currentTutorialProgress(readTutorialProgress(memoryStorage(withField({ v, step: 7, total: 7, status: 'done' }))));
      expect(done).toMatchObject({ step: TUTORIAL_STEP_COUNT, total: TUTORIAL_STEP_COUNT, status: 'done' });
    }
  });

  it.each([undefined, 0, 4, '1', '2', '3'])('rejects an unknown version %s', (v) => {
    expect(readTutorialProgress(memoryStorage(withField({ v })))).toBeNull();
  });

  it.each([[1, 7], [2, 7], [3, TUTORIAL_STEP_COUNT]])('rejects invalid steps and counts before mapping v%s', (v, total) => {
    for (const patch of [
      { step: 0 },
      { step: total + 1 },
      { step: 2.5 },
      { total: 0, step: 0 },
      { total: 'x' },
      { step: null },
    ]) {
      expect(readTutorialProgress(memoryStorage(withField({ total, ...patch, v })))).toBeNull();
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

  it('reads a record whose step count does not match its version as none', () => {
    for (const [v, total] of [[3, 7], [3, 10], [2, 8], [1, 8], [2, 6]]) {
      for (const status of ['active', 'done'] as const) {
        const stale = withField({ v, total, step: Math.min(3, total), status });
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
