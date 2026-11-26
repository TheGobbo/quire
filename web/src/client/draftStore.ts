/**
 * Best-effort Browser Mode draft recovery backed by IndexedDB storing portable `.quire` archive bytes.
 * Never promised as permanent storage (browsers can evict IndexedDB under disk pressure).
 */

const DB_NAME = 'quire-browser-drafts';
const DB_VERSION = 1;
const STORE_NAME = 'drafts';
const ACTIVE_KEY = 'active-project';

export interface StoredDraft {
  id: string;
  title: string;
  savedAtUnix: number;
  bytes: Uint8Array;
}

export interface StoredDraftMeta {
  id: string;
  title: string;
  savedAtUnix: number;
  sizeBytes: number;
  afterOom?: boolean;
}

function openDb(): Promise<IDBDatabase> {
  return new Promise((resolve, reject) => {
    if (typeof indexedDB === 'undefined') {
      reject(new Error('IndexedDB unavailable'));
      return;
    }
    const req = indexedDB.open(DB_NAME, DB_VERSION);
    req.onupgradeneeded = () => {
      const db = req.result;
      if (!db.objectStoreNames.contains(STORE_NAME)) {
        db.createObjectStore(STORE_NAME, { keyPath: 'id' });
      }
    };
    req.onsuccess = () => resolve(req.result);
    req.onerror = () => reject(req.error ?? new Error('Failed to open IndexedDB'));
  });
}

export async function saveBrowserDraft(title: string, archiveBytes: Uint8Array): Promise<void> {
  try {
    const db = await openDb();
    await new Promise<void>((resolve, reject) => {
      const tx = db.transaction(STORE_NAME, 'readwrite');
      tx.objectStore(STORE_NAME).put({
        id: ACTIVE_KEY,
        title,
        savedAtUnix: Math.floor(Date.now() / 1000),
        bytes: archiveBytes,
      } satisfies StoredDraft);
      tx.oncomplete = () => resolve();
      tx.onerror = () => reject(tx.error ?? new Error('Draft save failed'));
    });
    db.close();
  } catch {
    // Best-effort only; never crash user workflows on quota/private-mode errors.
  }
}

export async function loadBrowserDraft(): Promise<StoredDraft | null> {
  try {
    const db = await openDb();
    const record = await new Promise<StoredDraft | null>((resolve, reject) => {
      const tx = db.transaction(STORE_NAME, 'readonly');
      const req = tx.objectStore(STORE_NAME).get(ACTIVE_KEY);
      req.onsuccess = () => resolve((req.result as StoredDraft | undefined) ?? null);
      req.onerror = () => reject(req.error ?? new Error('Draft read failed'));
    });
    db.close();
    if (!record || !(record.bytes instanceof Uint8Array) || record.bytes.byteLength === 0) {
      return null;
    }
    return record;
  } catch {
    return null;
  }
}

/** Reads only lightweight metadata so React state never retains large `.quire` buffers while idle. */
export async function loadBrowserDraftMeta(afterOom = false): Promise<StoredDraftMeta | null> {
  const record = await loadBrowserDraft();
  if (!record) return null;
  return {
    id: record.id,
    title: record.title,
    savedAtUnix: record.savedAtUnix,
    sizeBytes: record.bytes.byteLength,
    afterOom,
  };
}

export async function clearBrowserDraft(): Promise<void> {
  try {
    const db = await openDb();
    await new Promise<void>((resolve, reject) => {
      const tx = db.transaction(STORE_NAME, 'readwrite');
      tx.objectStore(STORE_NAME).delete(ACTIVE_KEY);
      tx.oncomplete = () => resolve();
      tx.onerror = () => reject(tx.error ?? new Error('Draft clear failed'));
    });
    db.close();
  } catch {
    // Best-effort only.
  }
}
