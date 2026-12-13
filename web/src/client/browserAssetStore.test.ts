import { afterEach, describe, expect, it, vi } from 'vitest';
import {
  closeBrowserAssetDb,
  deleteBrowserAsset,
  loadBrowserAssets,
  saveBrowserAsset,
} from './browserAssetStore';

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
          transaction: (storeName) => {
            if (failNextTxInvalidState) {
              failNextTxInvalidState = false;
              throw new DOMException('Database connection is closing', 'InvalidStateError');
            }
            const tx: {
              error: DOMException | null;
              oncomplete: (() => void) | null;
              onerror: (() => void) | null;
              onabort: (() => void) | null;
              objectStore: (name: string) => object;
            } = {
              error: null,
              oncomplete: null,
              onerror: null,
              onabort: null,
              objectStore: (name: string) => {
                const table = stores.get(name ?? storeName) ?? new Map<string, Record<string, unknown>>();
                stores.set(name ?? storeName, table);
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
                    table.set(row.key, row);
                    queueMicrotask(() => tx.oncomplete?.());
                    return {};
                  },
                  delete: (key: string) => {
                    table.delete(key);
                    queueMicrotask(() => tx.oncomplete?.());
                    return {};
                  },
                };
              },
            };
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
    failNextTxWithInvalidState() {
      failNextTxInvalidState = true;
    },
  };
}

describe('browserAssetStore persistent IndexedDB connection cache', () => {
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it('reuses a single open connection across saves, loads, and deletes, and reopens after close or eviction', async () => {
    const fake = createFakeAssetIndexedDb();
    vi.stubGlobal('indexedDB', fake.factory);

    await saveBrowserAsset('ornaments', 'star', 'image/svg+xml', new Uint8Array([1, 2, 3]));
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
