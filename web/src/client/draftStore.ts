/**
 * Best-effort Browser Mode draft recovery backed by IndexedDB storing portable `.quire` archive bytes.
 * Never promised as permanent storage (browsers can evict IndexedDB under disk pressure).
 */

const DB_NAME = 'quire-browser-drafts';
const DB_VERSION = 2;
const STORE_NAME = 'drafts';
const META_STORE_NAME = 'draft_meta';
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
      if (!db.objectStoreNames.contains(META_STORE_NAME)) {
        db.createObjectStore(META_STORE_NAME, { keyPath: 'id' });
      }
    };
    req.onsuccess = () => {
      const db = req.result;
      db.onversionchange = () => db.close();
      resolve(db);
    };
    req.onblocked = () => reject(new Error('IndexedDB upgrade blocked by another tab'));
    req.onerror = () => reject(req.error ?? new Error('Failed to open IndexedDB'));
  });
}

export async function saveBrowserDraft(title: string, archiveBytes: Uint8Array): Promise<void> {
  try {
    const db = await openDb();
    try {
      const savedAtUnix = Math.floor(Date.now() / 1000);
      await new Promise<void>((resolve, reject) => {
        const tx = db.transaction([STORE_NAME, META_STORE_NAME], 'readwrite');
        tx.objectStore(STORE_NAME).put({
          id: ACTIVE_KEY,
          title,
          savedAtUnix,
          bytes: archiveBytes,
        } satisfies StoredDraft);
        tx.objectStore(META_STORE_NAME).put({
          id: ACTIVE_KEY,
          title,
          savedAtUnix,
          sizeBytes: archiveBytes.byteLength,
        } satisfies StoredDraftMeta);
        tx.oncomplete = () => resolve();
        tx.onerror = () => reject(tx.error ?? new Error('Draft save failed'));
        tx.onabort = () => reject(tx.error ?? new Error('Draft save aborted'));
      });
    } finally {
      db.close();
    }
  } catch {
    // Best-effort only; never crash user workflows on quota/private-mode errors.
  }
}

export async function loadBrowserDraft(): Promise<StoredDraft | null> {
  try {
    const db = await openDb();
    try {
      const record = await new Promise<StoredDraft | null>((resolve, reject) => {
        const tx = db.transaction(STORE_NAME, 'readonly');
        const req = tx.objectStore(STORE_NAME).get(ACTIVE_KEY);
        req.onsuccess = () => resolve((req.result as StoredDraft | undefined) ?? null);
        req.onerror = () => reject(req.error ?? new Error('Draft read failed'));
        tx.onabort = () => reject(tx.error ?? new Error('Draft read aborted'));
      });
      if (!record || !(record.bytes instanceof Uint8Array) || record.bytes.byteLength === 0) {
        return null;
      }
      return record;
    } finally {
      db.close();
    }
  } catch {
    return null;
  }
}

/** Reads only lightweight metadata so startup/recovery never loads multi-MB `.quire` buffers into RAM. */
export async function loadBrowserDraftMeta(afterOom = false): Promise<StoredDraftMeta | null> {
  try {
    const db = await openDb();
    try {
      const meta = await new Promise<StoredDraftMeta | null>((resolve, reject) => {
        const tx = db.transaction(META_STORE_NAME, 'readonly');
        const req = tx.objectStore(META_STORE_NAME).get(ACTIVE_KEY);
        req.onsuccess = () => resolve((req.result as StoredDraftMeta | undefined) ?? null);
        req.onerror = () => reject(req.error ?? new Error('Draft meta read failed'));
        tx.onabort = () => reject(tx.error ?? new Error('Draft meta read aborted'));
      });
      if (meta && meta.sizeBytes > 0) {
        return { ...meta, afterOom };
      }

      // Check for a legacy v1 draft written before `draft_meta` existed without reading bytes when empty.
      const hasLegacy = await new Promise<boolean>((resolve, reject) => {
        const tx = db.transaction(STORE_NAME, 'readonly');
        const req = tx.objectStore(STORE_NAME).count(ACTIVE_KEY);
        req.onsuccess = () => resolve(req.result > 0);
        req.onerror = () => reject(req.error ?? new Error('Draft count failed'));
        tx.onabort = () => reject(tx.error ?? new Error('Draft count aborted'));
      });
      if (!hasLegacy) return null;

      // Atomically read the legacy record and backfill `draft_meta` in a single readwrite transaction
      // so concurrent save/clear calls can never interleave and leave stale metadata behind.
      const migrated = await new Promise<StoredDraftMeta | null>((resolve, reject) => {
        const tx = db.transaction([STORE_NAME, META_STORE_NAME], 'readwrite');
        const metaStore = tx.objectStore(META_STORE_NAME);
        const draftStore = tx.objectStore(STORE_NAME);
        let result: StoredDraftMeta | null = null;
        const metaReq = metaStore.get(ACTIVE_KEY);
        metaReq.onsuccess = () => {
          const existingMeta = metaReq.result as StoredDraftMeta | undefined;
          if (existingMeta && existingMeta.sizeBytes > 0) {
            result = existingMeta;
            return;
          }
          const recReq = draftStore.get(ACTIVE_KEY);
          recReq.onsuccess = () => {
            const record = recReq.result as StoredDraft | undefined;
            if (!record || !(record.bytes instanceof Uint8Array) || record.bytes.byteLength === 0) {
              result = null;
              return;
            }
            const nextMeta: StoredDraftMeta = {
              id: record.id,
              title: record.title,
              savedAtUnix: record.savedAtUnix,
              sizeBytes: record.bytes.byteLength,
            };
            metaStore.put(nextMeta);
            result = nextMeta;
          };
        };
        tx.oncomplete = () => resolve(result);
        tx.onerror = () => reject(tx.error ?? new Error('Draft meta backfill failed'));
        tx.onabort = () => reject(tx.error ?? new Error('Draft meta backfill aborted'));
      });
      return migrated ? { ...migrated, afterOom } : null;
    } finally {
      db.close();
    }
  } catch {
    return null;
  }
}

export async function clearBrowserDraft(): Promise<void> {
  try {
    const db = await openDb();
    try {
      await new Promise<void>((resolve, reject) => {
        const tx = db.transaction([STORE_NAME, META_STORE_NAME], 'readwrite');
        tx.objectStore(STORE_NAME).delete(ACTIVE_KEY);
        tx.objectStore(META_STORE_NAME).delete(ACTIVE_KEY);
        tx.oncomplete = () => resolve();
        tx.onerror = () => reject(tx.error ?? new Error('Draft clear failed'));
        tx.onabort = () => reject(tx.error ?? new Error('Draft clear aborted'));
      });
    } finally {
      db.close();
    }
  } catch {
    // Best-effort only.
  }
}
