import {
  clearTutorialProgress,
  matchesTutorialBook,
  readTutorialProgress,
  type TutorialProgress,
  writeTutorialProgress,
} from '@/features/tutorial/progress';
import { closeModalPatch } from './helpers';
import type { SliceSet, StorageLike, StoreGet } from './types';

type SavedProgress = TutorialProgress | null;

// Only a new run or a change to the saved record invalidates this tab's view. Compare
// the actual fields as two presses, including the last step and Finish, can share a timestamp.
function sameRecord(a: SavedProgress, b: SavedProgress): boolean {
  return a === b || (!!a && !!b && a.bookId === b.bookId && a.bookKey === b.bookKey &&
    a.status === b.status && a.step === b.step && a.updatedAt === b.updatedAt);
}

/** The shared record and the claim on the open document have different lifetimes.
 * A failed write keeps this tab's progress in memory. A missing previously saved
 * record means another tab retired it, even if we still have the book open. */
export function createTutorialSession(
  set: SliceSet, get: StoreGet, storage: StorageLike | null, notifyChanged: () => void,
) {
  const initial = readTutorialProgress(storage);
  let persisted = initial;

  // Also checked inside the draft's exclusive delete transaction, without mutating the store.
  const current = () => sameRecord(persisted, readTutorialProgress(storage));

  const sync = (notify = true) => {
    const live = readTutorialProgress(storage);
    if (sameRecord(persisted, live)) return true;
    persisted = live;
    set((s) => ({
      tutorialProgress: live, tutorialStep: null, tutorialBookOpen: false,
      ...closeModalPatch(s, 'tutorialRemove'),
    }));
    if (notify) notifyChanged();
    return false;
  };

  const update = (progress: TutorialProgress) => {
    if (!sync()) return false;
    if (writeTutorialProgress(storage, progress)) persisted = progress;
    set({ tutorialProgress: progress });
    return true;
  };

  const retire = () => {
    if (!sync()) return false;
    clearTutorialProgress(storage);
    persisted = null;
    set({ tutorialProgress: null, tutorialBookOpen: false, tutorialStep: null });
    return true;
  };

  // A detached open sample can still be saved. A finished record survives deletion
  // without its id so a later book under the same native slug cannot be mistaken for it.
  const forget = (id: string, bookKey?: string, keepOpen = false) => {
    const progress = get().tutorialProgress;
    if (!progress || !matchesTutorialBook(progress, id, bookKey)) return;
    if (progress.status === 'active' && !keepOpen) retire();
    else update({ ...progress, bookId: '', bookKey: undefined, updatedAt: Date.now() });
  };

  return { initial, current, sync, update, retire, forget };
}
