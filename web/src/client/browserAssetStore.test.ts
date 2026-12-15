import { afterEach, describe, expect, it, vi } from 'vitest';
import {
  BrowserAssetConflict,
  closeBrowserAssetDb,
  deleteBrowserAsset,
  loadBrowserAssets,
  replaceBrowserAssets,
} from './browserAssetStore';
import { VirtualIndexedDb } from './testBrowserStorage';

interface FakeAssetDb {
  onversionchange: (() => void) | null;
  onclose: (() => void) | null;
  objectStoreNames: { contains: (name: string) => boolean };
  createObjectStore: (name: string) => object;
  transaction: (name: string, mode: IDBTransactionMode) => object;
  close: () => void;
}

function createFakeAssetIndexedDb() {
  const stores = new Map<string, Map<string, Record<string, unknown>>>();
  let openCalls = 0;
  let closeCalls = 0;
  let version = 0;
  let failNextTxInvalidState = false;
  let failPut: { number: number; mode: 'throw' | 'abort' } | null = null;
  let writeTransactions = 0;
  let lastDb: FakeAssetDb | null = null;

  const factory = {
    open: (_name: string, requestedVersion = 1) => {
      openCalls += 1;
      const req: {
        result?: FakeAssetDb;
        error: DOMException | null;
        onupgradeneeded: (() => void) | null;
        onsuccess: (() => void) | null;
        onerror: (() => void) | null;
        onblocked: (() => void) | null;
      } = {
        error: null,
        onupgradeneeded: null,
        onsuccess: null,
        onerror: null,
        onblocked: null,
      };
      queueMicrotask(() => {
        const db: FakeAssetDb = {
          onversionchange: null,
          onclose: null,
          objectStoreNames: { contains: (n) => stores.has(n) },
          createObjectStore: (n) => {
            if (!stores.has(n)) stores.set(n, new Map());
            return {};
          },
          transaction: (storeName, mode) => {
            if (failNextTxInvalidState) {
              failNextTxInvalidState = false;
              throw new DOMException('Database connection is closing', 'InvalidStateError');
            }
            const table = new Map(stores.get(storeName));
            let aborted = false;
            let puts = 0;
            const tx: {
              error: DOMException | null;
              oncomplete: (() => void) | null;
              onerror: (() => void) | null;
              onabort: (() => void) | null;
              abort: () => void;
              objectStore: (name: string) => object;
            } = {
              error: null,
              oncomplete: null,
              onerror: null,
              onabort: null,
              abort: () => { aborted = true; },
              objectStore: () => {
                return {
                  getAll: () => {
                    const r: {
                      result?: unknown[];
                      error: DOMException | null;
                      onsuccess: (() => void) | null;
                      onerror: (() => void) | null;
                    } = { error: null, onsuccess: null, onerror: null };
                    queueMicrotask(() => {
                      r.result = Array.from(table.values());
                      r.onsuccess?.();
                    });
                    return r;
                  },
                  put: (row: Record<string, unknown> & { key: string }) => {
                    if (++puts === failPut?.number) {
                      const fault = failPut.mode;
                      failPut = null;
                      if (fault === 'throw') throw new DOMException('Cannot copy bytes', 'DataCloneError');
                      tx.error = new DOMException('Storage full', 'QuotaExceededError');
                    }
                    table.set(row.key, row);
                    return {};
                  },
                  delete: (key: string) => {
                    table.delete(key);
                    return {};
                  },
                };
              },
            };
            if (mode === 'readwrite') {
              writeTransactions += 1;
              queueMicrotask(() => {
                if (aborted || tx.error) {
                  tx.onabort?.();
                } else {
                  stores.set(storeName, table);
                  tx.oncomplete?.();
                }
              });
            }
            return tx;
          },
          close: () => {
            closeCalls += 1;
          },
        };
        lastDb = db;
        req.result = db;
        if (requestedVersion > version) {
          version = requestedVersion;
          req.onupgradeneeded?.();
        }
        req.onsuccess?.();
      });
      return req;
    },
  } as unknown as IDBFactory;

  return {
    factory,
    get openCalls() {
      return openCalls;
    },
    get closeCalls() {
      return closeCalls;
    },
    get lastDb() {
      return lastDb;
    },
    get writeTransactions() {
      return writeTransactions;
    },
    failOnPut(number: number, mode: 'throw' | 'abort') {
      failPut = { number, mode };
    },
    failNextTxWithInvalidState() {
      failNextTxInvalidState = true;
    },
  };
}

describe('browserAssetStore persistent IndexedDB connection cache', () => {
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it.each(['throw', 'abort'] as const)('rolls back every face and its old name on a failed upload (%s)', async (fault) => {
    const fake = createFakeAssetIndexedDb();
    vi.stubGlobal('indexedDB', fake.factory);
    const font = (id: string, value: number) => ({ id, mime: 'font/ttf', bytes: new Uint8Array([value]) });
    const before = [font('Book.ttf', 1), font('Bold.ttf', 2)];
    const next = [font('Bold.ttf', 3), font('book.ttf', 4)];
    expect(await replaceBrowserAssets('fonts', before)).toBe(true);
    const saved = await loadBrowserAssets();
    fake.failOnPut(2, fault);
    expect(await replaceBrowserAssets('fonts', next, ['Book.ttf'])).toBe(false);
    expect(fake.writeTransactions).toBe(2);
    expect(await loadBrowserAssets()).toEqual(saved);

    expect(await replaceBrowserAssets('fonts', next, ['Book.ttf'])).toBe(true);
    expect(fake.writeTransactions).toBe(3);
    expect((await loadBrowserAssets()).map(({ id, bytes }) => [id, ...bytes])).toEqual([
      ['Bold.ttf', 3], ['book.ttf', 4],
    ]);
  });

  it.each(['replace', 'remove', 'rename', 'create', 'alias'])(
    'checks all affected files in one transaction and preserves a newer peer write (%s)',
    async (operation) => {
      const fake = new VirtualIndexedDb();
      vi.stubGlobal('indexedDB', fake.factory);
      const font = (id: string, value: number) => ({ id, bytes: new Uint8Array([value]), mime: 'font/ttf' });
      const first = [font('Book.bin', 1), font('Bold.ttf', 2)];
      const next = [font('Book.ttf', 3), font('Bold.ttf', 4)];
      await replaceBrowserAssets('fonts', first);
      const peerKey = {
        replace: 'Bold.ttf', remove: 'Book.bin', rename: 'Book.bin', create: 'Book.ttf', alias: 'BOOK.TTF',
      }[operation]!;
      await replaceBrowserAssets('fonts', [font(peerKey, 5)]);
      const peer = await loadBrowserAssets();
      const write = (snapshot: Array<{ id: string; bytes: Uint8Array }>) =>
        replaceBrowserAssets('fonts', operation === 'remove' ? [] : next, ['Book.bin'], {
          matches: (id, bytes) => snapshot.find((entry) => entry.id === id)?.bytes[0] === bytes?.[0],
          conflictsWithName: (id) => id === 'BOOK.TTF',
        });
      await expect(write(first)).rejects.toBeInstanceOf(BrowserAssetConflict);
      expect(await loadBrowserAssets()).toEqual(peer);
      if (operation === 'alias') return;
      expect(await write(peer)).toBe(true);
      expect((await loadBrowserAssets()).map(({ id }) => id).sort()).toEqual(
        operation === 'remove' ? ['Bold.ttf'] : ['Bold.ttf', 'Book.ttf'],
      );
    },
  );

  it('keeps the old ornament when replacing its normalized name fails', async () => {
    const fake = createFakeAssetIndexedDb();
    vi.stubGlobal('indexedDB', fake.factory);
    const old = { id: 'Rose', mime: 'image/png', bytes: new Uint8Array([1]) };
    await replaceBrowserAssets('ornaments', [old]);
    fake.failOnPut(1, 'abort');
    const next = { ...old, id: 'rose', bytes: new Uint8Array([2]) };
    expect(await replaceBrowserAssets('ornaments', [next], [old.id])).toBe(false);
    expect(await loadBrowserAssets()).toMatchObject([old]);
  });

  it('reports unavailable storage without throwing', async () => {
    vi.stubGlobal('indexedDB', undefined);
    const entry = { id: 'cover', mime: 'image/png', bytes: new Uint8Array([1]) };
    expect(await replaceBrowserAssets('pages', [entry])).toBe(false);
  });

  it('reuses a single open connection across saves, loads, and deletes, and reopens after close or eviction', async () => {
    const fake = createFakeAssetIndexedDb();
    vi.stubGlobal('indexedDB', fake.factory);

    await replaceBrowserAssets('ornaments', [{ id: 'star', mime: 'image/svg+xml', bytes: new Uint8Array([1, 2, 3]) }]);
    const loaded = await loadBrowserAssets();
    expect(loaded).toHaveLength(1);
    expect(loaded[0]).toMatchObject({
      key: 'ornaments:star',
      category: 'ornaments',
      id: 'star',
      mime: 'image/svg+xml',
      bytes: new Uint8Array([1, 2, 3]),
    });
    expect(fake.openCalls).toBe(1);
    expect(fake.closeCalls).toBe(0);

    // Explicit close releases the cached handle so subsequent operations reopen cleanly.
    await closeBrowserAssetDb(fake.factory);
    expect(fake.closeCalls).toBe(1);
    expect(await loadBrowserAssets()).toHaveLength(1);
    expect(fake.openCalls).toBe(2);

    // onversionchange closes and clears the cached handle.
    fake.lastDb?.onversionchange?.();
    expect(fake.closeCalls).toBe(2);
    expect(await loadBrowserAssets()).toHaveLength(1);
    expect(fake.openCalls).toBe(3);

    // onclose clears the cached handle.
    fake.lastDb?.onclose?.();
    expect(await loadBrowserAssets()).toHaveLength(1);
    expect(fake.openCalls).toBe(4);

    // InvalidStateError during a transaction evicts the stale handle and retries once cleanly.
    fake.failNextTxWithInvalidState();
    await deleteBrowserAsset('ornaments', 'star');
    expect(fake.openCalls).toBe(5);
    expect(await loadBrowserAssets()).toEqual([]);

    await closeBrowserAssetDb(fake.factory);
  });
});
