import { afterEach, describe, expect, it, vi } from 'vitest';
import {
  ensureBrowserDraftTabLock,
  getActiveBrowserDraftSlotId,
  getBrowserDraftTabId,
  isDraftSlotLockedByAnotherTab,
  loadBrowserDraft,
  releaseBrowserDraftTabLock,
  saveBrowserDraft,
} from './draftStore';

describe('draftStore (R3A-01 & R3A-08)', () => {
  afterEach(() => {
    releaseBrowserDraftTabLock();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });

  it('returns transient_error when IndexedDB is unavailable instead of collapsing to missing (R3A-01)', async () => {
    vi.stubGlobal('indexedDB', undefined);
    const res = await loadBrowserDraft('tab-x:0');
    expect(res.kind).toBe('transient_error');
  });

  it('distinguishes ok, missing, and corrupt draft rows in loadBrowserDraft (R3A-01)', async () => {
    const rows = new Map<string, unknown>([
      [
        'tab-ok:0',
        {
          id: 'tab-ok:0',
          title: 'Good Book',
          savedAtUnix: 1_700_000_000,
          bytes: new Uint8Array([0x50, 0x4b, 0x03, 0x04]),
        },
      ],
      [
        'tab-bad:0',
        {
          id: 'tab-bad:0',
          title: 'Corrupt Book',
          savedAtUnix: 'not-a-number',
          bytes: new Uint8Array([0x50, 0x4b]),
        },
      ],
    ]);
    const mockIndexedDb = {
      open: () => {
        const req: {
          result?: unknown;
          onsuccess?: () => void;
          onerror?: () => void;
          onupgradeneeded?: () => void;
        } = {};
        const db = {
          objectStoreNames: { contains: () => true },
          close: () => {},
          transaction: () => ({
            objectStore: () => ({
              get: (key: string) => {
                const getReq: { result?: unknown; onsuccess?: () => void; onerror?: () => void } = {};
                queueMicrotask(() => {
                  getReq.result = rows.get(key);
                  getReq.onsuccess?.();
                });
                return getReq;
              },
            }),
          }),
        };
        queueMicrotask(() => {
          req.result = db;
          req.onsuccess?.();
        });
        return req;
      },
    };
    vi.stubGlobal('indexedDB', mockIndexedDb);

    const okRes = await loadBrowserDraft('tab-ok:0');
    expect(okRes.kind).toBe('ok');
    if (okRes.kind === 'ok') {
      expect(okRes.record.title).toBe('Good Book');
    }

    const corruptRes = await loadBrowserDraft('tab-bad:0');
    expect(corruptRes.kind).toBe('corrupt');

    const missingRes = await loadBrowserDraft('tab-none:0');
    expect(missingRes.kind).toBe('missing');
  });

  it('detects a held Web Lock in a duplicated tab and mints a fresh tabId and slotId (R3A-08)', async () => {
    const store = new Map<string, string>();
    const mockSessionStorage = {
      getItem: (k: string) => store.get(k) ?? null,
      setItem: (k: string, v: string) => {
        store.set(k, v);
      },
      removeItem: (k: string) => {
        store.delete(k);
      },
      clear: () => store.clear(),
      key: (i: number) => Array.from(store.keys())[i] ?? null,
      get length() {
        return store.size;
      },
    };
    const listeners = new Map<string, Array<(ev: unknown) => void>>();
    vi.stubGlobal('window', {
      sessionStorage: mockSessionStorage,
      addEventListener: (type: string, cb: (ev: unknown) => void) => {
        const list = listeners.get(type) ?? [];
        list.push(cb);
        listeners.set(type, list);
      },
    });

    // Simulate a duplicated tab whose sessionStorage starts with the original tab's identity.
    store.set('quire.draftTabId', 'tab-original');
    store.set('quire.draftSlotId', 'tab-original:2');
    store.set('quire.draftSlotSeq', '2');

    const heldNames = new Set<string>(['quire-draft-tab:tab-original']);
    const request = vi.fn(
      async (
        name: string,
        _opts: { ifAvailable?: boolean },
        cb: (lock: { name: string } | null) => Promise<void> | void,
      ) => {
        if (heldNames.has(name)) {
          await cb(null);
          return;
        }
        heldNames.add(name);
        try {
          await cb({ name });
        } finally {
          heldNames.delete(name);
        }
      },
    );
    vi.stubGlobal('navigator', { locks: { request } });

    await ensureBrowserDraftTabLock();

    const nextTabId = getBrowserDraftTabId();
    const nextSlotId = getActiveBrowserDraftSlotId();
    expect(nextTabId).not.toBe('tab-original');
    expect(nextSlotId).toBe(`${nextTabId}:0`);
    expect(heldNames.has(`quire-draft-tab:${nextTabId}`)).toBe(true);
    expect(request).toHaveBeenCalledTimes(2);

    // Releasing on unload clears the newly acquired tab lock cleanly.
    releaseBrowserDraftTabLock();
    await Promise.resolve();
    expect(heldNames.has(`quire-draft-tab:${nextTabId}`)).toBe(false);
  });

  it('keeps the tab Web Lock across beforeunload and persisted pagehide, releasing only on non-persisted pagehide (R3B-14)', async () => {
    const store = new Map<string, string>();
    const mockSessionStorage = {
      getItem: (k: string) => store.get(k) ?? null,
      setItem: (k: string, v: string) => {
        store.set(k, v);
      },
      removeItem: (k: string) => {
        store.delete(k);
      },
      clear: () => store.clear(),
      key: (i: number) => Array.from(store.keys())[i] ?? null,
      get length() {
        return store.size;
      },
    };
    const listeners = new Map<string, Array<(ev: { persisted?: boolean }) => void>>();
    vi.stubGlobal('window', {
      sessionStorage: mockSessionStorage,
      addEventListener: (type: string, cb: (ev: { persisted?: boolean }) => void) => {
        const list = listeners.get(type) ?? [];
        list.push(cb);
        listeners.set(type, list);
      },
    });

    store.set('quire.draftTabId', 'tab-live');
    store.set('quire.draftSlotId', 'tab-live:0');

    const heldNames = new Set<string>();
    const request = vi.fn(
      async (
        name: string,
        _opts: { ifAvailable?: boolean },
        cb: (lock: { name: string } | null) => Promise<void> | void,
      ) => {
        if (heldNames.has(name)) {
          await cb(null);
          return;
        }
        heldNames.add(name);
        try {
          await cb({ name });
        } finally {
          heldNames.delete(name);
        }
      },
    );
    const query = vi.fn(async () => ({
      held: Array.from(heldNames, (name) => ({ name })),
      pending: [],
    }));
    vi.stubGlobal('navigator', { locks: { request, query } });

    await ensureBrowserDraftTabLock();
    expect(heldNames.has('quire-draft-tab:tab-live')).toBe(true);

    // No beforeunload listener should be registered (user may cancel the unsaved-changes prompt).
    expect(listeners.get('beforeunload') ?? []).toHaveLength(0);

    // Persisted pagehide (bfcache) must NOT release the lock.
    for (const cb of listeners.get('pagehide') ?? []) {
      cb({ persisted: true });
    }
    await Promise.resolve();
    expect(heldNames.has('quire-draft-tab:tab-live')).toBe(true);

    // Non-persisted pagehide DOES release the lock.
    for (const cb of listeners.get('pagehide') ?? []) {
      cb({ persisted: false });
    }
    await Promise.resolve();
    expect(heldNames.has('quire-draft-tab:tab-live')).toBe(false);
  });

  it('probes whether another live tab holds a foreign slot lock without misclassifying own or legacy slots (R3B-04, R3B-07)', async () => {
    const store = new Map<string, string>([
      ['quire.draftTabId', 'tab-self'],
      ['quire.draftSlotId', 'tab-self:0'],
    ]);
    vi.stubGlobal('window', {
      sessionStorage: {
        getItem: (k: string) => store.get(k) ?? null,
        setItem: (k: string, v: string) => store.set(k, v),
        removeItem: (k: string) => store.delete(k),
        clear: () => store.clear(),
        key: (i: number) => Array.from(store.keys())[i] ?? null,
        get length() {
          return store.size;
        },
      },
      addEventListener: () => {},
    });

    const heldNames = new Set<string>(['quire-draft-tab:tab-self', 'quire-draft-tab:tab-peer']);
    vi.stubGlobal('navigator', {
      locks: {
        query: vi.fn(async () => ({
          held: Array.from(heldNames, (name) => ({ name })),
          pending: [],
        })),
      },
    });

    // Own slot and legacy v1 slot are never "locked by another tab".
    expect(await isDraftSlotLockedByAnotherTab('tab-self:0')).toBe(false);
    expect(await isDraftSlotLockedByAnotherTab('active-project')).toBe(false);
    // Live peer tab's slot reports true; dead tab's slot reports false.
    expect(await isDraftSlotLockedByAnotherTab('tab-peer:2')).toBe(true);
    expect(await isDraftSlotLockedByAnotherTab('tab-dead:0')).toBe(false);
  });

  it('retires handed-off source slot in the same save transaction without evicting unrelated drafts at 4-slot capacity (R3C-03)', async () => {
    const store = new Map<string, string>([
      ['quire.draftTabId', 'tab-cur'],
      ['quire.draftSlotId', 'tab-cur:1'],
    ]);
    vi.stubGlobal('window', {
      sessionStorage: {
        getItem: (k: string) => store.get(k) ?? null,
        setItem: (k: string, v: string) => store.set(k, v),
        removeItem: (k: string) => store.delete(k),
        clear: () => store.clear(),
        key: (i: number) => Array.from(store.keys())[i] ?? null,
        get length() {
          return store.size;
        },
      },
      addEventListener: () => {},
    });
    vi.stubGlobal('navigator', {});

    const draftRows = new Map<string, unknown>();
    const metaRows = new Map<string, unknown>();
    const seed = (id: string, title: string, savedAtUnix: number) => {
      draftRows.set(id, { id, title, savedAtUnix, bytes: new Uint8Array([1, 2, 3, 4]) });
      metaRows.set(id, { id, title, savedAtUnix, sizeBytes: 4 });
    };
    seed('tab-oldest:0', 'Oldest Unrelated', 100);
    seed('tab-mid-a:0', 'Mid A', 200);
    seed('tab-restoring:0', 'Restored Source', 300);
    seed('tab-newest:0', 'Newest Unrelated', 400);

    const mockIndexedDb = {
      open: () => {
        const req: { result?: unknown; onsuccess?: () => void } = {};
        const db = {
          objectStoreNames: { contains: () => true },
          close: () => {},
          transaction: () => {
            const tx: {
              oncomplete?: () => void;
              objectStore: (name: string) => {
                getAll: () => { result?: unknown; onsuccess?: () => void };
                put: (val: { id: string }) => void;
                delete: (key: string) => void;
              };
            } = {
              objectStore: (name: string) => {
                const map = name === 'drafts' ? draftRows : metaRows;
                return {
                  getAll: () => {
                    const getAllReq: { result?: unknown; onsuccess?: () => void } = {};
                    queueMicrotask(() => {
                      getAllReq.result = Array.from(map.values());
                      getAllReq.onsuccess?.();
                      queueMicrotask(() => tx.oncomplete?.());
                    });
                    return getAllReq;
                  },
                  put: (val: { id: string }) => {
                    map.set(val.id, val);
                  },
                  delete: (key: string) => {
                    map.delete(key);
                  },
                };
              },
            };
            return tx;
          },
        };
        queueMicrotask(() => {
          req.result = db;
          req.onsuccess?.();
        });
        return req;
      },
    };
    vi.stubGlobal('indexedDB', mockIndexedDb);

    const ok = await saveBrowserDraft(
      'Restored Source',
      new Uint8Array([9, 8, 7, 6]),
      'tab-restoring:0',
    );
    expect(ok).toBe(true);
    expect(metaRows.has('tab-restoring:0')).toBe(false);
    expect(draftRows.has('tab-restoring:0')).toBe(false);
    // All 3 unrelated slots (including the oldest!) plus the fresh `tab-cur:1` slot survive.
    expect(Array.from(metaRows.keys()).sort()).toEqual([
      'tab-cur:1',
      'tab-mid-a:0',
      'tab-newest:0',
      'tab-oldest:0',
    ]);
  });
});
