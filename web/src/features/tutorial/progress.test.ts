import { describe, expect, it } from 'vitest';
import type { StorageLike } from '@/state/store/types';
import {
  readTutorialProgress,
  TUTORIAL_PROGRESS_KEY,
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
  v: 1,
  bookId: 'doc-1',
  step: 3,
  total: 10,
  status: 'active',
  updatedAt: 1_700_000_000_000,
};

const withField = (patch: Record<string, unknown>) => JSON.stringify({ ...VALID, ...patch });

describe('tutorial progress persistence', () => {
  it('round-trips a written record unchanged', () => {
    const storage = memoryStorage();
    writeTutorialProgress(storage, VALID);
    expect(readTutorialProgress(storage)).toEqual(VALID);
  });

  it('serialises exactly the six record fields', () => {
    const storage = memoryStorage();
    writeTutorialProgress(storage, { ...VALID, extra: 1 } as TutorialProgress);
    expect(Object.keys(JSON.parse(storage.data.get(TUTORIAL_PROGRESS_KEY) ?? '{}')).sort()).toEqual(
      ['bookId', 'status', 'step', 'total', 'updatedAt', 'v'],
    );
  });

  it('reads null for empty, corrupt, or non-object storage content', () => {
    expect(readTutorialProgress(memoryStorage())).toBeNull();
    expect(readTutorialProgress(memoryStorage('{not json'))).toBeNull();
    expect(readTutorialProgress(memoryStorage('null'))).toBeNull();
    expect(readTutorialProgress(memoryStorage('7'))).toBeNull();
  });

  it('rejects any record that is not exactly version 1', () => {
    expect(readTutorialProgress(memoryStorage(withField({ v: 2 })))).toBeNull();
    expect(readTutorialProgress(memoryStorage(withField({ v: undefined })))).toBeNull();
  });

  it('rejects steps outside 1..total and non-integer counts', () => {
    for (const patch of [
      { step: 0 },
      { step: 11 },
      { step: 2.5 },
      { total: 0, step: 0 },
      { total: 'x' },
      { step: null },
    ]) {
      expect(readTutorialProgress(memoryStorage(withField(patch)))).toBeNull();
    }
  });

  it('rejects unknown status, non-string bookId, and non-finite timestamps', () => {
    expect(readTutorialProgress(memoryStorage(withField({ status: 'paused' })))).toBeNull();
    expect(readTutorialProgress(memoryStorage(withField({ bookId: 4 })))).toBeNull();
    expect(readTutorialProgress(memoryStorage(withField({ updatedAt: '1' })))).toBeNull();
    expect(readTutorialProgress(memoryStorage(withField({ updatedAt: null })))).toBeNull();
  });

  it('accepts a done record at its last step', () => {
    const done = { ...VALID, status: 'done' as const, step: 10 };
    expect(readTutorialProgress(memoryStorage(JSON.stringify(done)))).toEqual(done);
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
