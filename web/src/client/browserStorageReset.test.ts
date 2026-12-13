import { afterEach, describe, expect, it, vi } from 'vitest';
import {
  BROWSER_ASSETS_DB_NAME,
  closeBrowserAssetDb,
  loadBrowserAssets,
} from './browserAssetStore';
import { resetQuireBrowserStorage } from './browserStorageReset';
import { closeBrowserDraftDb, createBrowserDraftStore, DRAFT_DB_NAME } from './draftStore';

function createMemoryStorage(initial: Record<string, string>): Storage {
  const map = new Map<string, string>(Object.entries(initial));
  return {
    get length() {
      return map.size;
    },
    clear: () => map.clear(),
    getItem: (key) => map.get(key) ?? null,
    key: (idx) => Array.from(map.keys())[idx] ?? null,
    removeItem: (key) => {
      map.delete(key);
    },
    setItem: (key, value) => {
      map.set(key, String(value));
    },
  };
}

describe('resetQuireBrowserStorage', () => {
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it('closes cached draft and asset IndexedDB connections before deleting databases and clears only quire.* keys', async () => {
    const events: string[] = [];
    const storesByDb = new Map<string, Set<string>>();

    const fakeIndexedDb = {
      open: (name: string) => {
        events.push(`open:${name}`);
        const req: {
          result?: object;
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
          const storeNames = storesByDb.get(name) ?? new Set<string>();
          storesByDb.set(name, storeNames);
          const db = {
            onversionchange: null as (() => void) | null,
            onclose: null as (() => void) | null,
            objectStoreNames: { contains: (s: string) => storeNames.has(s) },
            createObjectStore: (s: string) => {
              storeNames.add(s);
              return {};
            },
            transaction: () => ({
              error: null,
              oncomplete: null,
              onerror: null,
              onabort: null,
              objectStore: () => ({
                getAll: () => {
                  const r: { result?: unknown[]; onsuccess: (() => void) | null; onerror: (() => void) | null } = {
                    onsuccess: null,
                    onerror: null,
                  };
                  queueMicrotask(() => {
                    r.result = [];
                    r.onsuccess?.();
                  });
                  return r;
                },
                getAllKeys: () => {
                  const r: { result?: unknown[]; onsuccess: (() => void) | null; onerror: (() => void) | null } = {
                    onsuccess: null,
                    onerror: null,
                  };
                  queueMicrotask(() => {
                    r.result = [];
                    r.onsuccess?.();
                  });
                  return r;
                },
              }),
            }),
            close: () => {
              events.push(`close:${name}`);
            },
          };
          req.result = db;
          req.onupgradeneeded?.();
          req.onsuccess?.();
        });
        return req;
      },
      deleteDatabase: (name: string) => {
        events.push(`delete:${name}`);
        const req: {
          onsuccess: (() => void) | null;
          onerror: (() => void) | null;
          onblocked: (() => void) | null;
        } = { onsuccess: null, onerror: null, onblocked: null };
        queueMicrotask(() => req.onsuccess?.());
        return req;
      },
    } as unknown as IDBFactory;

    const localStorage = createMemoryStorage({
      'quire.theme': 'dark',
      'quire.ribbonCollapsed': '1',
      'unrelated.key': 'keep',
    });
    const sessionStorage = createMemoryStorage({
      'quire.problemLog': '[]',
      'other.session': 'stay',
    });

    vi.stubGlobal('indexedDB', fakeIndexedDb);
    vi.stubGlobal('window', {
      localStorage,
      sessionStorage,
      addEventListener: () => {},
      removeEventListener: () => {},
    });

    const draftStore = createBrowserDraftStore({ indexedDB: fakeIndexedDb });
    try {
      // Warm both cached IndexedDB handles.
      await draftStore.list();
      await loadBrowserAssets();
      expect(events).toEqual([`open:${DRAFT_DB_NAME}`, `open:${BROWSER_ASSETS_DB_NAME}`]);

      await resetQuireBrowserStorage();

      // Both handles must close strictly before their respective deleteDatabase calls.
      expect(events.indexOf(`close:${DRAFT_DB_NAME}`)).toBeGreaterThan(-1);
      expect(events.indexOf(`close:${DRAFT_DB_NAME}`)).toBeLessThan(
        events.indexOf(`delete:${DRAFT_DB_NAME}`),
      );
      expect(events.indexOf(`close:${BROWSER_ASSETS_DB_NAME}`)).toBeGreaterThan(-1);
      expect(events.indexOf(`close:${BROWSER_ASSETS_DB_NAME}`)).toBeLessThan(
        events.indexOf(`delete:${BROWSER_ASSETS_DB_NAME}`),
      );

      // Only quire.* keys are cleared from localStorage and sessionStorage.
      expect(localStorage.getItem('quire.theme')).toBeNull();
      expect(localStorage.getItem('quire.ribbonCollapsed')).toBeNull();
      expect(localStorage.getItem('unrelated.key')).toBe('keep');
      expect(sessionStorage.getItem('quire.problemLog')).toBeNull();
      expect(sessionStorage.getItem('other.session')).toBe('stay');
    } finally {
      draftStore.dispose();
      await closeBrowserDraftDb(fakeIndexedDb);
      await closeBrowserAssetDb(fakeIndexedDb);
    }
  });
});
