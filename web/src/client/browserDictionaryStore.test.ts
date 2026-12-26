import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import {
  BROWSER_DICTIONARIES_DB_NAME, closeBrowserDictionaryDb, deleteBrowserDictionary, getBrowserDictionary,
  listBrowserDictionaries, putBrowserDictionary, type StoredBrowserDictionary,
} from './browserDictionaryStore';
import { resetQuireBrowserStorage } from './browserStorageReset';
import { VirtualIndexedDb } from './testBrowserStorage';

function row(id: string): StoredBrowserDictionary {
  return {
    id, info: { id, name: id, encoding: 'ISO8859-1', aff_bytes: 2, dic_bytes: 1, sha256: 'a'.repeat(64) },
    aff_utf8: Uint8Array.of(1, 2), dic_utf8: Uint8Array.of(3),
  };
}

let db: VirtualIndexedDb;
beforeEach(() => {
  db = new VirtualIndexedDb();
  vi.stubGlobal('indexedDB', db.factory);
});
afterEach(async () => {
  await closeBrowserDictionaryDb();
  vi.unstubAllGlobals();
});

it('round-trips normalized files independently and reports only committed deletes', async () => {
  const pack = row('en');
  await putBrowserDictionary(pack);
  pack.dic_utf8.fill(0);
  await closeBrowserDictionaryDb();
  expect(await getBrowserDictionary('en')).toEqual(row('en'));
  expect(await listBrowserDictionaries()).toEqual([pack.info]);
  db.failNext('delete', 'error');
  await expect(deleteBrowserDictionary('en')).rejects.toThrow();
  expect(await deleteBrowserDictionary('en')).toBe(true);
  expect(await deleteBrowserDictionary('en')).toBe(false);
  expect(await getBrowserDictionary('en')).toBeNull();
});

it('isolates malformed rows and preserves the previous pack on a failed write', async () => {
  await putBrowserDictionary(row('fr'));
  for (const broken of [
    { ...row('split'), info: row('mismatch').info }, { ...row('missing'), info: undefined },
    { ...row('short'), dic_utf8: new Uint8Array() }, { ...row('bad'), aff_utf8: 'bad' },
    { ...row('source'), info: { ...row('source').info, source: {} } },
  ]) {
    db.committed('dictionaries').set(broken.id, broken);
    expect(await getBrowserDictionary(broken.id)).toBeNull();
  }
  db.failNext('put', 'error');
  await expect(putBrowserDictionary({ ...row('fr'), dic_utf8: Uint8Array.of(9) })).rejects.toThrow();
  expect(await listBrowserDictionaries()).toEqual([row('fr').info]);
  expect(await getBrowserDictionary('fr')).toEqual(row('fr'));
});

it('closes the cached handle before storage reset and reopens an empty database', async () => {
  const events: string[] = [];
  vi.stubGlobal('indexedDB', {
    open: (name: string) => {
      const req = db.factory.open(name);
      queueMicrotask(() => { (req.result as IDBDatabase).close = () => events.push('close'); });
      return req;
    },
    deleteDatabase: (name: string) => {
      if (name === BROWSER_DICTIONARIES_DB_NAME) {
        events.push('delete');
        db = new VirtualIndexedDb();
      }
      const req = {} as IDBOpenDBRequest;
      queueMicrotask(() => req.onsuccess?.call(req, {} as Event));
      return req;
    },
  });
  await putBrowserDictionary(row('en'));
  await resetQuireBrowserStorage();
  expect(events).toEqual(['close', 'delete']);
  expect(await listBrowserDictionaries()).toEqual([]);
});
