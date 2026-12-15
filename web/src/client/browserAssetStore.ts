/**
 * Best-effort Browser Mode asset persistence (IndexedDB) for user-uploaded fonts,
 * woodcut initials, and scene-break ornaments so they survive reloads and can be
 * uploaded before opening a book or removed later, matching Local Native Mode.
 */

export const BROWSER_ASSETS_DB_NAME = 'quire-browser-assets';
const DB_VERSION = 1;
const STORE_NAME = 'assets';
const VALID_CATEGORIES: ReadonlySet<string> = new Set([
  'fonts',
  'initials',
  'ornaments',
  'pages',
]);

export function toNonEmptyUint8Array(raw: unknown): Uint8Array | null {
  if (raw instanceof Uint8Array) return raw.byteLength > 0 ? raw : null;
  if (raw instanceof ArrayBuffer) return raw.byteLength > 0 ? new Uint8Array(raw) : null;
  return null;
}

function parseValidBrowserAsset(raw: unknown): StoredBrowserAsset | null {
  if (!raw || typeof raw !== 'object') return null;
  const obj = raw as Record<string, unknown>;
  if (typeof obj.key !== 'string' || obj.key.length === 0) return null;
  if (typeof obj.category !== 'string' || !VALID_CATEGORIES.has(obj.category)) return null;
  if (typeof obj.id !== 'string' || obj.id.trim().length === 0) return null;
  if (typeof obj.mime !== 'string') return null;
  const bytes = toNonEmptyUint8Array(obj.bytes);
  if (!bytes) return null;
  return {
    key: obj.key,
    category: obj.category as BrowserAssetCategory,
    id: obj.id,
    mime: obj.mime,
    bytes,
  };
}

export type BrowserAssetCategory = 'fonts' | 'initials' | 'ornaments' | 'pages';

/** The IDB row a session-only font replaced, retained for a retry after worker restart. */
export interface StoredFontIdentity {
  id: string;
  digest: string;
}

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

const assetDbCache = new WeakMap<IDBFactory, Promise<IDBDatabase>>();

function isInvalidStateError(err: unknown): boolean {
  return (
    typeof err === 'object' &&
    err !== null &&
    'name' in err &&
    (err as { name?: unknown }).name === 'InvalidStateError'
  );
}

function defaultIdb(): IDBFactory | undefined {
  return typeof indexedDB !== 'undefined' ? indexedDB : undefined;
}

function openAssetDb(idb: IDBFactory): Promise<IDBDatabase> {
  const cached = assetDbCache.get(idb);
  if (cached) return cached;

  let req: IDBOpenDBRequest;
  try {
    req = idb.open(BROWSER_ASSETS_DB_NAME, DB_VERSION);
  } catch (err) {
    return Promise.reject(err);
  }

  const promise = new Promise<IDBDatabase>((resolve, reject) => {
    req.onupgradeneeded = () => {
      const db = req.result;
      if (!db.objectStoreNames.contains(STORE_NAME)) {
        db.createObjectStore(STORE_NAME, { keyPath: 'key' });
      }
    };
    req.onsuccess = () => {
      const db = req.result;
      db.onversionchange = () => {
        if (assetDbCache.get(idb) === promise) assetDbCache.delete(idb);
        db.close();
      };
      db.onclose = () => {
        if (assetDbCache.get(idb) === promise) assetDbCache.delete(idb);
      };
      if (assetDbCache.get(idb) !== promise) {
        db.close();
        reject(new Error('IndexedDB connection closed while opening'));
        return;
      }
      resolve(db);
    };
    req.onblocked = () => {
      if (assetDbCache.get(idb) === promise) assetDbCache.delete(idb);
      reject(new Error('IndexedDB upgrade blocked by another tab'));
    };
    req.onerror = () => {
      if (assetDbCache.get(idb) === promise) assetDbCache.delete(idb);
      reject(req.error ?? new Error('Failed to open IndexedDB'));
    };
  });

  assetDbCache.set(idb, promise);
  return promise;
}

/** Closes and evicts any cached browser asset IndexedDB handle (for storage reset or cleanup). */
export async function closeBrowserAssetDb(idb?: IDBFactory): Promise<void> {
  const target = idb ?? defaultIdb();
  if (!target) return;
  const cached = assetDbCache.get(target);
  if (!cached) return;
  assetDbCache.delete(target);
  try {
    const db = await cached;
    db.close();
  } catch {
    // Failed or already closed during open.
  }
}

async function withAssetDb<T>(fn: (db: IDBDatabase) => Promise<T>): Promise<T> {
  const idb = defaultIdb();
  if (!idb) throw new Error('IndexedDB unavailable');
  const dbPromise = openAssetDb(idb);
  const db = await dbPromise;
  try {
    return await fn(db);
  } catch (err) {
    if (isInvalidStateError(err)) {
      if (assetDbCache.get(idb) === dbPromise) assetDbCache.delete(idb);
      try {
        db.close();
      } catch {
        // Already closed.
      }
      const freshDb = await openAssetDb(idb);
      return await fn(freshDb);
    }
    throw err;
  }
}

export async function loadBrowserAssets(): Promise<StoredBrowserAsset[]> {
  try {
    return await withAssetDb(async (db) => {
      const rows = await new Promise<unknown[]>((resolve, reject) => {
        const tx = db.transaction(STORE_NAME, 'readonly');
        const req = tx.objectStore(STORE_NAME).getAll();
        req.onsuccess = () => resolve(Array.isArray(req.result) ? req.result : []);
        req.onerror = () => reject(req.error ?? new Error('Failed to load browser assets'));
        tx.onabort = () => reject(tx.error ?? new Error('Asset load aborted'));
      });
      const valid: StoredBrowserAsset[] = [];
      for (const row of rows) {
        const parsed = parseValidBrowserAsset(row);
        if (parsed) valid.push(parsed);
      }
      return valid;
    });
  } catch {
    return [];
  }
}

interface AssetGuard {
  matches(id: string, bytes: Uint8Array | undefined): boolean;
  conflictsWithName(id: string): boolean;
}

export class BrowserAssetConflict extends Error {}

/** Check and replace all affected names in the same IndexedDB write transaction. */
export async function replaceBrowserAssets(
  category: BrowserAssetCategory,
  assets: readonly Pick<StoredBrowserAsset, 'id' | 'mime' | 'bytes'>[],
  replacedIds: readonly string[] = [],
  guard?: AssetGuard,
): Promise<boolean> {
  if (!assets.length && !replacedIds.length) return false;
  try {
    await withAssetDb((db) =>
      new Promise<void>((resolve, reject) => {
        const tx = db.transaction(STORE_NAME, 'readwrite');
        tx.oncomplete = () => resolve();
        tx.onerror = () => reject(tx.error ?? new Error('Asset save failed'));
        tx.onabort = () => reject(tx.error ?? new Error('Asset save aborted'));
        const store = tx.objectStore(STORE_NAME);
        try {
          if (guard) {
            // Requests run in order. Aborting a read callback cancels every queued write.
            const conflict = () => {
              reject(new BrowserAssetConflict());
              tx.abort();
            };
            const ids = new Set([...replacedIds, ...assets.map((asset) => asset.id)]);
            for (const id of ids) {
              const req = store.get(assetKey(category, id));
              req.onsuccess = () => {
                const row = parseValidBrowserAsset(req.result);
                if (req.result !== undefined && (!row || row.id !== id || row.category !== category)) {
                  return conflict();
                }
                if (!guard.matches(id, row?.bytes)) conflict();
              };
            }
            if (assets.length) {
              const keys = store.getAllKeys();
              const prefix = assetKey(category, '');
              keys.onsuccess = () => {
                for (const key of keys.result) {
                  if (typeof key !== 'string' || !key.startsWith(prefix)) continue;
                  const id = key.slice(prefix.length);
                  if (!ids.has(id) && guard.conflictsWithName(id)) return conflict();
                }
              };
            }
          }
          for (const id of replacedIds) store.delete(assetKey(category, id));
          for (const { id, mime, bytes } of assets) {
            store.put({
              key: assetKey(category, id),
              category,
              id,
              mime,
              bytes: new Uint8Array(bytes),
            } satisfies StoredBrowserAsset);
          }
        } catch (error) {
          // A synchronous exception does not roll back requests already queued.
          tx.abort();
          reject(error);
        }
      }),
    );
    return true;
  } catch (err) {
    if (err instanceof BrowserAssetConflict) throw err;
    // The worker can still use the upload for this session without storage.
    return false;
  }
}

export async function deleteBrowserAsset(
  category: BrowserAssetCategory,
  id: string,
): Promise<void> {
  try {
    await withAssetDb(async (db) => {
      await new Promise<void>((resolve, reject) => {
        const tx = db.transaction(STORE_NAME, 'readwrite');
        tx.objectStore(STORE_NAME).delete(assetKey(category, id));
        tx.oncomplete = () => resolve();
        tx.onerror = () => reject(tx.error ?? new Error('Asset delete failed'));
        tx.onabort = () => reject(tx.error ?? new Error('Asset delete aborted'));
      });
    });
  } catch {
    // Best-effort only.
  }
}
