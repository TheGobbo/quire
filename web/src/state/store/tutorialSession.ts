import {
  clearTutorialProgress,
  currentTutorialProgress,
  matchesTutorialBook,
  readTutorialProgress,
  type TutorialProgress,
  writeTutorialProgress,
} from '@/features/tutorial/progress';
import type { ShelfEntry } from '@/client/shelf';
import { closeModalPatch } from './helpers';
import type { SliceSet, StorageLike, StoreGet } from './types';

type SavedProgress = ReturnType<typeof readTutorialProgress>;

// Only a new run or a change to the saved record invalidates this tab's view. Compare
// the actual fields as two presses, including the last step and Finish, can share a timestamp.
function sameRecord(a: SavedProgress, b: SavedProgress): boolean {
  return a === b || (!!a && !!b && a.v === b.v && a.bookId === b.bookId && a.bookKey === b.bookKey &&
    a.status === b.status && a.step === b.step && a.updatedAt === b.updatedAt);
}

/** The shared record and the claim on the open document have different lifetimes.
 * A failed write keeps this tab's progress in memory. A missing previously saved
 * record means another tab retired it, even if we still have the book open. */
export function createTutorialSession(
  set: SliceSet, get: StoreGet, storage: StorageLike | null, notifyChanged: () => void,
) {
  // Compare the record as written. Two distinct old steps can map to the same new lesson.
  let persisted = readTutorialProgress(storage);
  const initial = currentTutorialProgress(persisted);

  // Also checked inside the draft's exclusive delete transaction, without mutating the store.
  const current = () => sameRecord(persisted, readTutorialProgress(storage));

  const sync = (notify = true) => {
    const stored = readTutorialProgress(storage);
    if (sameRecord(persisted, stored)) return true;
    persisted = stored;
    const live = currentTutorialProgress(stored);
    set((s) => ({
      tutorialProgress: live, tutorialStep: null,
      // Another reader advancing the lesson invalidates the step, not the open book's identity.
      tutorialBookOpen: s.tutorialBookOpen && matchesTutorialBook(live, s.tutorialProgress?.bookId, s.tutorialProgress?.bookKey),
      ...closeModalPatch(s, 'tutorialRemove'),
    }));
    if (notify) notifyChanged();
    return false;
  };

  // When a frozen tab loses its lock it gets a separate working copy. The lesson
  // stays with the original. A native library identity is independent of its draft.
  const releaseDraft = () => {
    const s = get();
    if (!s.tutorialBookOpen || !matchesTutorialBook(s.tutorialProgress, s.activeShelfDocId)) return;
    set({ tutorialBookOpen: false, tutorialStep: null, ...closeModalPatch(s, 'tutorialRemove') });
    sync(false);
    notifyChanged();
  };

  const update = (progress: TutorialProgress) => {
    if (!sync()) return false;
    if (writeTutorialProgress(storage, progress)) persisted = progress;
    set({ tutorialProgress: progress });
    return true;
  };

  const saved = (entry: ShelfEntry) => {
    const { tutorialBookOpen, tutorialProgress: progress } = get();
    if (!tutorialBookOpen || !progress || matchesTutorialBook(progress, entry.id, entry.bookKey)) return;
    update({ ...progress, bookId: entry.id, bookKey: entry.bookKey, updatedAt: Date.now() });
  };

  const clear = () => {
    clearTutorialProgress(storage);
    persisted = null;
    set({ tutorialProgress: null, tutorialBookOpen: false, tutorialStep: null });
  };

  const retire = () => {
    if (!sync()) return false;
    clear();
    return true;
  };

  // Replacing a source ends every step on that book, even a newer step from another tab.
  // A newer run attached to a different book has its own lifetime.
  const sourceReplaced = () => {
    if (!get().tutorialBookOpen) return;
    sync(false);
    if (get().tutorialBookOpen) clear();
  };

  // A detached open sample can still be saved. A finished record survives deletion
  // without its id so a later book under the same native slug cannot be mistaken for it.
  const forget = (id: string, bookKey?: string, keepOpen = false) => {
    // Deletion follows the book even when its lesson began in another tab.
    // Explain a peer change if reconciling it closes a visible guide.
    sync(get().tutorialStep !== null);
    const { tutorialProgress: progress, tutorialBookOpen } = get();
    if (!progress || !matchesTutorialBook(progress, id, bookKey)) return;
    if (progress.status === 'active' && !(keepOpen && tutorialBookOpen)) retire();
    else update({ ...progress, bookId: '', bookKey: undefined, updatedAt: Date.now() });
  };

  return { initial, current, sync, update, saved, retire, sourceReplaced, releaseDraft, forget };
}
