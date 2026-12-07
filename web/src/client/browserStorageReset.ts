import { BROWSER_ASSETS_DB_NAME } from './browserAssetStore';
import { DRAFT_DB_NAME, releaseBrowserDraftTabLock } from './draftStore';

function deleteIndexedDb(name: string): Promise<void> {
  return new Promise((resolve) => {
    if (typeof indexedDB === 'undefined') {
      resolve();
      return;
    }
    try {
      const req = indexedDB.deleteDatabase(name);
      req.onsuccess = () => resolve();
      req.onerror = () => resolve();
      req.onblocked = () => resolve();
    } catch {
      resolve();
    }
  });
}

function safeStorage(getter: () => Storage): Storage | null {
  try {
    return getter();
  } catch {
    return null;
  }
}

/**
 * Best-effort last-resort browser storage reset invoked from the Studio error boundary:
 * deletes Quire's browser draft and asset IndexedDB databases and clears `quire.*` keys
 * from `localStorage` and `sessionStorage`.
 */
export async function resetQuireBrowserStorage(): Promise<void> {
  releaseBrowserDraftTabLock();
  await Promise.all([deleteIndexedDb(DRAFT_DB_NAME), deleteIndexedDb(BROWSER_ASSETS_DB_NAME)]);
  if (typeof window === 'undefined') return;
  for (const storage of [
    safeStorage(() => window.localStorage),
    safeStorage(() => window.sessionStorage),
  ]) {
    if (!storage) continue;
    try {
      const keysToRemove: string[] = [];
      for (let i = 0; i < storage.length; i += 1) {
        const key = storage.key(i);
        if (key && key.startsWith('quire.')) {
          keysToRemove.push(key);
        }
      }
      for (const key of keysToRemove) {
        storage.removeItem(key);
      }
    } catch {
      // Best-effort cleanup.
    }
  }
}
