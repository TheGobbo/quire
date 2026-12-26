import { toNonEmptyUint8Array } from './browserAssetStore';
import { browserLibraryDb } from './browserLibraryDb';
import type { DictionaryInfo } from './types';

export const BROWSER_DICTIONARIES_DB_NAME = 'quire-browser-dictionaries';
const STORE = 'dictionaries';
const { run, close } = browserLibraryDb(BROWSER_DICTIONARIES_DB_NAME, STORE, 'id');
export { close as closeBrowserDictionaryDb };

export interface StoredBrowserDictionary {
  id: string;
  info: DictionaryInfo;
  aff_utf8: Uint8Array;
  dic_utf8: Uint8Array;
}

// Rows can outlive the client that wrote them. Only Rust admits a dictionary or verifies its digest.
function parseRow(value: unknown): StoredBrowserDictionary | null {
  if (!value || typeof value !== 'object') return null;
  const { id, info, aff_utf8, dic_utf8 } = value as StoredBrowserDictionary;
  const aff = toNonEmptyUint8Array(aff_utf8);
  const dic = toNonEmptyUint8Array(dic_utf8);
  if (typeof id !== 'string' || !id || info?.id !== id ||
      typeof info.name !== 'string' || !info.name || typeof info.encoding !== 'string' ||
      typeof info.sha256 !== 'string' || !info.sha256 ||
      [info.language, info.source, info.license].some((v) => v != null && typeof v !== 'string') ||
      !aff || !dic || info.aff_bytes !== aff.length || info.dic_bytes !== dic.length) return null;
  return { id, info, aff_utf8: aff, dic_utf8: dic };
}

function transaction<T>(mode: IDBTransactionMode, start: (store: IDBObjectStore) => () => T): Promise<T> {
  return run((db) => new Promise((resolve, reject) => {
    const tx = db.transaction(STORE, mode);
    tx.onabort = () => reject(tx.error ?? new Error('Dictionary transaction aborted'));
    const result = start(tx.objectStore(STORE));
    tx.oncomplete = () => resolve(result());
  }));
}

export function listBrowserDictionaries(): Promise<DictionaryInfo[]> {
  return transaction('readonly', (store) => {
    // Iterate one pack at a time instead of holding every dictionary's bytes in memory.
    const entries: DictionaryInfo[] = [];
    const keys = store.getAllKeys();
    keys.onsuccess = () => {
      const read = (i: number) => {
        if (i === keys.result.length) return;
        const request = store.get(keys.result[i]);
        request.onsuccess = () => {
          const row = parseRow(request.result);
          if (row) entries.push(row.info);
          read(i + 1);
        };
      };
      read(0);
    };
    return () =>
      entries.sort(
        (a, b) =>
          a.name.toLowerCase().localeCompare(b.name.toLowerCase()) || a.id.localeCompare(b.id),
      );
  });
}

export function getBrowserDictionary(id: string): Promise<StoredBrowserDictionary | null> {
  return transaction('readonly', (store) => {
    const request = store.get(id);
    return () => parseRow(request.result);
  });
}

export function putBrowserDictionary(row: StoredBrowserDictionary): Promise<void> {
  return transaction('readwrite', (store) => {
    store.put(row);
    return () => undefined;
  });
}

export function deleteBrowserDictionary(id: string): Promise<boolean> {
  return transaction('readwrite', (store) => {
    const prior = store.getKey(id);
    store.delete(id);
    return () => prior.result !== undefined;
  });
}
