import { browserLibraryDb } from './browserLibraryDb';

/**
 * Best-effort Browser Mode asset persistence (IndexedDB) for user-uploaded fonts,
 * woodcut initials, ornaments and page artwork so they survive reloads and can be
 * uploaded before opening a book or removed later, matching Local Native Mode.
 */

export const BROWSER_ASSETS_DB_NAME = 'quire-browser-assets';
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

/** The IDB row a session-only asset replaced, retained for a retry after worker restart. */
export interface StoredAssetIdentity {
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

/** Only uploads that did not reach IndexedDB need a recovery copy outside the worker. */
export interface UnsavedArtwork extends Pick<StoredBrowserAsset, 'id' | 'mime' | 'bytes'> {
  category: Exclude<BrowserAssetCategory, 'fonts'>;
  prior?: StoredAssetIdentity;
}

function assetKey(category: BrowserAssetCategory, id: string): string {
  return `${category}:${id}`;
}

const { run: withAssetDb, close } = browserLibraryDb(BROWSER_ASSETS_DB_NAME, STORE_NAME, 'key');
export { close as closeBrowserAssetDb };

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
  conflictsWithName(id: string, category: BrowserAssetCategory): boolean;
  conflictsWithBytes?(id: string, bytes: Uint8Array): boolean;
}

export class BrowserAssetConflict extends Error {}

/** Check and replace all affected names in the same IndexedDB write transaction. */
export async function replaceBrowserAssets(
  category: BrowserAssetCategory,
  assets: readonly Pick<StoredBrowserAsset, 'id' | 'mime' | 'bytes'>[],
  replacedIds: readonly string[] = [],
  guard?: AssetGuard,
): Promise<boolean> {
  if (!assets.length && !replacedIds.length && !guard?.conflictsWithBytes) return false;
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
            if (assets.length || category === 'fonts') {
              const keys = store.getAllKeys();
              keys.onsuccess = () => {
                const check = guard.conflictsWithBytes;
                const remaining: string[] = [];
                for (const key of keys.result) {
                  if (typeof key !== 'string') continue;
                  const split = key.indexOf(':');
                  const other = key.slice(0, split) as BrowserAssetCategory;
                  if (split < 0 || !VALID_CATEGORIES.has(other)) continue;
                  const id = key.slice(split + 1);
                  if (other === category && ids.has(id)) continue;
                  if (guard.conflictsWithName(id, other)) return conflict();
                  if (other === category && check) remaining.push(id);
                }
                // A digest comparison needs the other rows in this transaction.
                // Fetch one file at a time to bound temporary font bytes.
                if (!check) return;
                const inspectNext = () => {
                  const id = remaining.pop();
                  if (id === undefined) return;
                  try {
                    const req = store.get(assetKey(category, id));
                    req.onsuccess = () => {
                      const row = parseValidBrowserAsset(req.result);
                      if (!row || row.id !== id || row.category !== category || check(id, row.bytes)) {
                        return conflict();
                      }
                      inspectNext();
                    };
                  } catch {
                    tx.abort();
                  }
                };
                inspectNext();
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
