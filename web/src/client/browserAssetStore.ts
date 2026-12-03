/**
 * Best-effort Browser Mode asset persistence (IndexedDB) for user-uploaded fonts,
 * woodcut initials, and scene-break ornaments so they survive reloads and can be
 * uploaded before opening a book or removed later, matching Local Native Mode.
 */

const DB_NAME = 'quire-browser-assets';
const DB_VERSION = 1;
const STORE_NAME = 'assets';

export type BrowserAssetCategory = 'fonts' | 'initials' | 'ornaments' | 'pages';

export interface StoredBrowserAsset {
  /** Composite key `${category}:${id}` */
  key: string;
  category: BrowserAssetCategory;
  id: string;
  mime: string;
  bytes: Uint8Array;
}

function assetKey(category: BrowserAssetCategory, id: string): string {
  return `${category}:${id}`;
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
        db.createObjectStore(STORE_NAME, { keyPath: 'key' });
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

export async function loadBrowserAssets(): Promise<StoredBrowserAsset[]> {
  try {
    const db = await openDb();
    try {
      const rows = await new Promise<StoredBrowserAsset[]>((resolve, reject) => {
        const tx = db.transaction(STORE_NAME, 'readonly');
        const req = tx.objectStore(STORE_NAME).getAll();
        req.onsuccess = () => resolve((req.result as StoredBrowserAsset[]) ?? []);
        req.onerror = () => reject(req.error ?? new Error('Failed to load browser assets'));
        tx.onabort = () => reject(tx.error ?? new Error('Asset load aborted'));
      });
      return rows.filter(
        (r) => r && r.bytes instanceof Uint8Array && r.bytes.byteLength > 0 && Boolean(r.id),
      );
    } finally {
      db.close();
    }
  } catch {
    return [];
  }
}

export async function saveBrowserAsset(
  category: BrowserAssetCategory,
  id: string,
  mime: string,
  bytes: Uint8Array,
): Promise<void> {
  try {
    const db = await openDb();
    try {
      await new Promise<void>((resolve, reject) => {
        const tx = db.transaction(STORE_NAME, 'readwrite');
        tx.objectStore(STORE_NAME).put({
          key: assetKey(category, id),
          category,
          id,
          mime,
          bytes: new Uint8Array(bytes),
        } satisfies StoredBrowserAsset);
        tx.oncomplete = () => resolve();
        tx.onerror = () => reject(tx.error ?? new Error('Asset save failed'));
        tx.onabort = () => reject(tx.error ?? new Error('Asset save aborted'));
      });
    } finally {
      db.close();
    }
  } catch {
    // Best-effort only.
  }
}

export async function deleteBrowserAsset(
  category: BrowserAssetCategory,
  id: string,
): Promise<void> {
  try {
    const db = await openDb();
    try {
      await new Promise<void>((resolve, reject) => {
        const tx = db.transaction(STORE_NAME, 'readwrite');
        tx.objectStore(STORE_NAME).delete(assetKey(category, id));
        tx.oncomplete = () => resolve();
        tx.onerror = () => reject(tx.error ?? new Error('Asset delete failed'));
        tx.onabort = () => reject(tx.error ?? new Error('Asset delete aborted'));
      });
    } finally {
      db.close();
    }
  } catch {
    // Best-effort only.
  }
}
