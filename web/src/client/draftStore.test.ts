import { afterEach, describe, expect, it, vi } from 'vitest';
import { createMockClient, makeEpubReport } from '@/state/store/testHarness';
import {
  type BrowserDraftStore,
  closeBrowserDraftDb,
  createBrowserDraftStore,
  createBrowserShelf,
  MAX_BROWSER_DRAFTS,
} from './draftStore';
import { createNativeShelf } from './shelf';
import {
  createVirtualBrowser,
  docLockName,
  settle,
  type VirtualBrowser,
} from './testBrowserStorage';
import { type BookshelfEntry, QuireError, type StructureReport } from './types';

const bytes = (...xs: number[]) => new Uint8Array(xs);

const opened: BrowserDraftStore[] = [];
function openTab(
  browser: VirtualBrowser,
  owner: string,
  opts?: Parameters<VirtualBrowser['tabEnv']>[1],
) {
  const env = browser.tabEnv(owner, opts);
  const store = createBrowserDraftStore(env);
  opened.push(store);
  return { env, store };
}

afterEach(() => {
  for (const store of opened.splice(0)) store.dispose();
  vi.restoreAllMocks();
});

describe('createBrowserDraftStore: read and list outcomes', () => {
  it('distinguishes ok, missing, and corrupt rows on read', async () => {
    const browser = createVirtualBrowser();
    const { store } = openTab(browser, 'a');
    await store.list(); // creates the object stores
    browser.idb.seedEntry('doc-ok', 'Good Book', bytes(0x50, 0x4b, 0x03, 0x04));
    browser.idb.seedRaw('drafts', { id: 'doc-bad-header', title: 'Bad', savedAtUnix: 'x', bytes: bytes(1) });
    browser.idb.seedRaw('drafts', { id: 'doc-empty', title: 'Empty', savedAtUnix: 1, bytes: bytes() });

    const ok = await store.read('doc-ok');
    expect(ok).toEqual({ kind: 'ok', revision: 1_700_000_000, id: 'doc-ok', title: 'Good Book', bytes: bytes(0x50, 0x4b, 0x03, 0x04) });
    expect((await store.read('doc-bad-header')).kind).toBe('corrupt');
    expect((await store.read('doc-empty')).kind).toBe('corrupt');
    expect((await store.read('doc-none')).kind).toBe('missing');
  });

  it('reports a transient error, never missing or empty, when IndexedDB is unavailable', async () => {
    const browser = createVirtualBrowser();
    const env = { ...browser.tabEnv('a'), indexedDB: undefined };
    const store = createBrowserDraftStore(env);
    opened.push(store);

    expect((await store.read('doc-1')).kind).toBe('transient_error');
    expect((await store.list()).kind).toBe('transient_error');
    expect((await store.save('doc-1', 'Book', bytes(1))).kind).toBe('error');
    expect((await store.delete('doc-1')).kind).toBe('error');
  });

  it('reports a transient error when an IndexedDB operation throws or fails', async () => {
    const browser = createVirtualBrowser();
    const { store } = openTab(browser, 'a');
    expect((await store.save('doc-1', 'Book', bytes(1, 2))).kind).toBe('saved');

    await closeBrowserDraftDb(browser.idb.asFactory);
    browser.idb.failNext('open', 'throw');
    expect((await store.read('doc-1')).kind).toBe('transient_error');
    browser.idb.failNext('open', 'error');
    expect((await store.list()).kind).toBe('transient_error');
    browser.idb.failNext('getAll', 'throw');
    expect((await store.list()).kind).toBe('transient_error');
    browser.idb.failNext('get', 'error');
    expect((await store.read('doc-1')).kind).toBe('transient_error');
    browser.idb.failNext('put', 'error');
    expect((await store.save('doc-1', 'Book v2', bytes(3))).kind).toBe('error');

    // The failed write rolled back; the stored entry is the last committed one.
    expect(await store.read('doc-1')).toMatchObject({ kind: 'ok', title: 'Book', bytes: bytes(1, 2) });
  });

  it('lists newest first with lock state and storage usage', async () => {
    const browser = createVirtualBrowser();
    const a = openTab(browser, 'a');
    const b = openTab(browser, 'b');
    await a.store.save('doc-idle', 'Idle', bytes(1));
    await a.store.tryLockDoc('doc-mine');
    a.store.activateDoc('doc-mine');
    await a.store.save('doc-mine', 'Mine', bytes(1, 2));
    await b.store.tryLockDoc('doc-peer');
    b.store.activateDoc('doc-peer');
    await b.store.save('doc-peer', 'Peer', bytes(1, 2, 3));

    const listed = await a.store.list();
    expect(listed.kind).toBe('ok');
    if (listed.kind !== 'ok') return;
    expect(listed.entries.map((e) => [e.id, e.lockState])).toEqual([
      ['doc-peer', 'other_tab'],
      ['doc-mine', 'this_tab'],
      ['doc-idle', 'idle'],
    ]);
    expect(listed.usage).toEqual({ count: 3, maxEntries: MAX_BROWSER_DRAFTS, totalBytes: 6 });
  });

  it('removes unreadable metadata and orphaned legacy bytes rows on list unless another live tab holds their lock', async () => {
    const browser = createVirtualBrowser();
    const a = openTab(browser, 'a');
    const b = openTab(browser, 'b');
    await a.store.list();
    browser.idb.seedRaw('draft_meta', { id: 'doc-broken', title: 'Broken', savedAtUnix: 1, sizeBytes: 0 });
    browser.idb.seedRaw('draft_meta', { id: 'doc-broken-live', title: 'Live', savedAtUnix: 1, sizeBytes: -1 });
    browser.idb.seedRaw('drafts', { id: 'active-project', title: 'Legacy v1', savedAtUnix: 1, bytes: bytes(5, 6) });
    browser.idb.seedRaw('drafts', { id: 'doc-orphan-live', title: 'Live Orphan', savedAtUnix: 1, bytes: bytes(7) });
    await b.store.tryLockDoc('doc-broken-live');
    await b.store.tryLockDoc('doc-orphan-live');

    const listed = await a.store.list();
    expect(listed.kind === 'ok' && listed.entries).toEqual([]);
    expect(browser.idb.ids()).toEqual(['doc-broken-live']);
    expect(browser.idb.ids('drafts')).toEqual(['doc-orphan-live']);
  });

  it('orders books by their latest edit even when saves share a whole second', async () => {
    const browser = createVirtualBrowser();
    const { store, env } = openTab(browser, 'a');
    delete env.nowUnix;
    const now = vi.spyOn(Date, 'now').mockReturnValue(1_700_000_000_110);
    await store.save('doc-z', 'Original', bytes(1));
    now.mockReturnValue(1_700_000_000_220);
    await store.save('doc-a', 'Second', bytes(2));
    now.mockReturnValue(1_700_000_000_330);
    await store.save('doc-z', 'Edited', bytes(3));

    const listed = await store.list();
    expect(listed.kind === 'ok' && listed.entries.map((e) => [e.title, e.savedAtUnix])).toEqual([
      ['Edited', 1_700_000_000.33],
      ['Second', 1_700_000_000.22],
    ]);
  });

  it('keeps an orphan repaired by a concurrent save while the shelf is querying locks', async () => {
    const browser = createVirtualBrowser();
    const { env, store } = openTab(browser, 'a');
    const peer = openTab(browser, 'b');
    browser.idb.seedRaw('drafts', { id: 'doc-book', title: 'Old', savedAtUnix: 1, bytes: bytes(1) });
    vi.spyOn(env.locks!, 'query').mockImplementationOnce(async () => {
      await peer.store.save('doc-book', 'Repaired', bytes(2));
      return { held: [] };
    });
    expect((await store.list()).kind).toBe('ok');
    expect(await store.read('doc-book')).toMatchObject({ kind: 'ok', title: 'Repaired', bytes: bytes(2) });
  });

  it('abandons a write invalidated while queued behind a deletion', async () => {
    const browser = createVirtualBrowser();
    const { store } = openTab(browser, 'a');
    await store.tryLockDoc('doc-book');
    store.activateDoc('doc-book');
    await store.save('doc-book', 'Original', bytes(1));

    const deleting = store.delete('doc-book');
    let current = true;
    const saving = store.save('doc-book', 'Stale', bytes(2), 'epub', () => current);
    queueMicrotask(() => { current = false; });
    expect(await deleting).toEqual({ kind: 'deleted' });
    expect((await saving).kind).toBe('error');
    expect(await store.read('doc-book')).toEqual({ kind: 'missing' });
    expect(browser.idb.ids()).toEqual([]);
  });

  it.each(['save', 'delete'] as const)('opens the latest v3 archive and retires the backup only on successful %s', async (action) => {
    const browser = createVirtualBrowser();
    const { store } = openTab(browser, 'a');
    browser.idb.seedEntry('doc-pdf', 'Edited', bytes(2, 3), 2, 'pdf');
    browser.idb.seedRaw('draft_snapshots', { id: 'doc-pdf', title: 'Old', savedAtUnix: 1, bytes: bytes(1) });
    const report = makeEpubReport({ title: 'Edited', source_kind: 'pdf' });
    const client = createMockClient({ loadProjectArchive: vi.fn(async () => report) });
    const shelf = createBrowserShelf(client, store);

    expect(await shelf.load('doc-pdf')).toEqual({ kind: 'ok', id: 'doc-pdf', report });
    expect(client.loadProjectArchive).toHaveBeenCalledWith('draft.quire', bytes(2, 3));
    const change = () => action === 'delete'
      ? store.delete('doc-pdf')
      : store.save('doc-pdf', 'New revision', bytes(4), 'pdf');

    browser.idb.failNext('delete', 'error');
    expect((await change()).kind).toBe('error');
    expect(await store.read('doc-pdf')).toEqual({ kind: 'ok', revision: 2, id: 'doc-pdf', title: 'Edited', bytes: bytes(2, 3) });
    expect(browser.idb.rows('draft_snapshots').get('doc-pdf')?.bytes).toEqual(bytes(1));
    expect(browser.idb.rows('draft_meta').get('doc-pdf')).toMatchObject({ title: 'Edited', sourceKind: 'pdf', sizeBytes: 2 });

    expect((await change()).kind).toBe(action === 'delete' ? 'deleted' : 'saved');
    expect(browser.idb.ids('draft_snapshots')).toEqual([]);
    store.releaseActiveDoc();
    const next = openTab(browser, 'b');
    if (action === 'delete') {
      expect(await next.store.read('doc-pdf')).toEqual({ kind: 'missing' });
      expect(browser.idb.ids()).toEqual([]);
    } else {
      expect(await next.store.read('doc-pdf')).toMatchObject({ kind: 'ok', title: 'New revision', bytes: bytes(4) });
      const listed = await next.store.list();
      expect(listed.kind === 'ok' && listed.entries[0]).toMatchObject({ id: 'doc-pdf', sourceKind: 'pdf', sizeBytes: 1 });
    }
  });

  it('reuses one cached IndexedDB connection per factory and reopens cleanly on close, versionchange, or InvalidStateError', async () => {
    const browser = createVirtualBrowser();
    const openedDbs: Array<{
      onversionchange: (() => void) | null;
      onclose?: (() => void) | null;
      transaction: (...args: unknown[]) => unknown;
      close: () => void;
    }> = [];
    const origOpen = browser.idb.factory.open;
    let openCalls = 0;
    let closeCalls = 0;
    const openSpy = vi.spyOn(browser.idb.factory, 'open').mockImplementation((name, version) => {
      openCalls += 1;
      const req = origOpen.call(browser.idb.factory, name, version);
      queueMicrotask(() => {
        const db = req.result as (typeof openedDbs)[number] | undefined;
        if (db && !openedDbs.includes(db)) {
          const origClose = db.close;
          db.close = () => {
            closeCalls += 1;
            origClose();
          };
          openedDbs.push(db);
        }
      });
      return req;
    });

    const { store } = openTab(browser, 'a');
    expect((await store.save('doc-1', 'First', bytes(1, 2))).kind).toBe('saved');
    expect((await store.read('doc-1')).kind).toBe('ok');
    expect((await store.list()).kind).toBe('ok');
    expect(openCalls).toBe(1);
    expect(closeCalls).toBe(0);

    // Explicit close closes and evicts the cached handle; next op reopens cleanly.
    await closeBrowserDraftDb(browser.idb.asFactory);
    expect(closeCalls).toBe(1);
    expect((await store.read('doc-1')).kind).toBe('ok');
    expect(openCalls).toBe(2);

    // onversionchange closes and evicts the cached handle.
    const secondDb = openedDbs[openedDbs.length - 1]!;
    secondDb.onversionchange?.();
    expect(closeCalls).toBe(2);
    expect((await store.read('doc-1')).kind).toBe('ok');
    expect(openCalls).toBe(3);

    // onclose evicts the cached handle without needing another close call.
    const thirdDb = openedDbs[openedDbs.length - 1]!;
    thirdDb.onclose?.();
    expect((await store.read('doc-1')).kind).toBe('ok');
    expect(openCalls).toBe(4);

    // An externally closed handle throwing InvalidStateError on transaction retries once on a fresh handle.
    const fourthDb = openedDbs[openedDbs.length - 1]!;
    fourthDb.transaction = () => {
      throw new DOMException('Database connection is closing', 'InvalidStateError');
    };
    expect(await store.read('doc-1')).toMatchObject({ kind: 'ok', title: 'First', bytes: bytes(1, 2) });
    expect(openCalls).toBe(5);

    openSpy.mockRestore();
  });
});

describe('createBrowserDraftStore: per-document Web Locks', () => {
  it('holds an exclusive quire-doc lock that a second tab cannot acquire', async () => {
    const browser = createVirtualBrowser();
    const a = openTab(browser, 'a');
    const b = openTab(browser, 'b');

    expect(await a.store.tryLockDoc('doc-1')).toBe('acquired');
    expect(browser.locks.holder(docLockName('doc-1'))).toBe('a');
    expect(await a.store.tryLockDoc('doc-1')).toBe('acquired');
    expect(await b.store.tryLockDoc('doc-1')).toBe('held');

    const noLocks = createBrowserDraftStore({ ...browser.tabEnv('c'), locks: undefined });
    opened.push(noLocks);
    expect(await noLocks.tryLockDoc('doc-2')).toBe('unavailable');
  });

  it('keeps the lock across beforeunload and persisted pagehide and releases it on non-persisted pagehide', async () => {
    const browser = createVirtualBrowser();
    const a = openTab(browser, 'a');
    await a.store.tryLockDoc('doc-1');
    a.store.activateDoc('doc-1');

    // The user may cancel the unsaved-changes prompt, so beforeunload never releases.
    expect(a.env.window.listenerCount('beforeunload')).toBe(0);
    a.env.window.dispatch('beforeunload');
    a.env.window.dispatch('pagehide', { persisted: true });
    await settle();
    expect(browser.locks.holder(docLockName('doc-1'))).toBe('a');

    a.env.window.dispatch('pagehide', { persisted: false });
    await settle();
    expect(browser.locks.holder(docLockName('doc-1'))).toBeUndefined();
  });

  it('rotates to a fresh document on persisted pageshow when a peer holds the active document lock', async () => {
    const browser = createVirtualBrowser();
    const rotated = vi.fn();
    const ids = ['doc-shared', 'doc-fresh'];
    const a = openTab(browser, 'a', { ids: () => ids.shift()!, onActiveDocRotated: rotated });
    const b = openTab(browser, 'b');

    // Tab A's active document is unlocked while a peer holds it.
    await b.store.tryLockDoc('doc-shared');
    expect(await a.store.startNewDoc()).toBe('doc-shared');
    expect(browser.locks.holder(docLockName('doc-shared'))).toBe('b');

    a.env.window.dispatch('pageshow', { persisted: true });
    await settle();
    expect(rotated).toHaveBeenCalledWith('doc-fresh');
    expect(a.store.getActiveDocId()).toBe('doc-fresh');
    expect(browser.locks.holder(docLockName('doc-fresh'))).toBe('a');
    expect(browser.locks.holder(docLockName('doc-shared'))).toBe('b');
  });

  it('reclaims its active document on persisted pageshow when no peer took it', async () => {
    const browser = createVirtualBrowser();
    const rotated = vi.fn();
    const a = openTab(browser, 'a', { ids: () => 'doc-1', onActiveDocRotated: rotated });
    const b = openTab(browser, 'b');
    await b.store.tryLockDoc('doc-1');
    await a.store.startNewDoc();
    b.store.dispose();
    await settle();

    a.env.window.dispatch('pageshow', { persisted: true });
    await settle();
    expect(rotated).not.toHaveBeenCalled();
    expect(a.store.getActiveDocId()).toBe('doc-1');
    expect(browser.locks.holder(docLockName('doc-1'))).toBe('a');
  });

  it('clears local lock ownership when the browser drops a held lock during freeze and rotates cleanly on pageshow', async () => {
    const browser = createVirtualBrowser();
    const rotated = vi.fn();
    const ids = ['doc-1', 'doc-rotated'];
    const a = openTab(browser, 'a', { ids: () => ids.shift()!, onActiveDocRotated: rotated });
    const b = openTab(browser, 'b');

    expect(await a.store.startNewDoc()).toBe('doc-1');
    expect((await a.store.save('doc-1', 'Tab A Book', bytes(1, 2))).kind).toBe('saved');
    expect(browser.locks.holder(docLockName('doc-1'))).toBe('a');

    // Simulate the browser breaking Tab A's held lock while frozen, then Tab B claiming doc-1.
    browser.locks.dropOwner('a');
    await settle();
    const peerShelf = createBrowserShelf(createMockClient(), b.store);
    expect((await peerShelf.load('doc-1')).kind).toBe('ok');
    expect((await b.store.save('doc-1', 'Tab B Book', bytes(9, 9))).kind).toBe('saved');

    // Before pageshow fires, Tab A must not overwrite Tab B and must report doc-1 as other_tab.
    expect(await a.store.save('doc-1', 'Stale Tab A', bytes(3))).toEqual({ kind: 'locked_by_other_tab' });
    const listed = await a.store.list();
    expect(listed.kind === 'ok' && listed.entries[0]?.lockState).toBe('other_tab');
    expect(await b.store.read('doc-1')).toMatchObject({ title: 'Tab B Book', bytes: bytes(9, 9) });

    // On persisted pageshow, Tab A detects the lost lock and rotates to a fresh docId.
    a.env.window.dispatch('pageshow', { persisted: true });
    await settle();
    expect(rotated).toHaveBeenCalledWith('doc-rotated');
    expect(a.store.getActiveDocId()).toBe('doc-rotated');
    expect(browser.locks.holder(docLockName('doc-rotated'))).toBe('a');
    expect(browser.locks.holder(docLockName('doc-1'))).toBe('b');
  });

  it.each(['lost', 'absent', 'denied'] as const)(
    'never changes a newer revision after a peer saves and closes with %s Web Locks',
    async (mode) => {
      const browser = createVirtualBrowser();
      const a = openTab(browser, 'a');
      const b = openTab(browser, 'b');
      for (const tab of [a, b]) {
        // Timestamps, sizes and titles alone cannot distinguish the two edits.
        tab.env.nowUnix = () => 1234;
        if (mode === 'absent') tab.env.locks = undefined;
        if (mode === 'denied') tab.env.locks = { request: async () => { throw new Error('Denied'); } };
      }
      const client = createMockClient();
      const first = createBrowserShelf(client, a.store);
      const second = createBrowserShelf(client, b.store);
      browser.idb.seedEntry('shared', 'Book', bytes(1), 1234);
      expect((await first.load('shared')).kind).toBe('ok');
      expect((await a.store.save('shared', 'Book', bytes(2))).kind).toBe('saved');
      if (mode === 'lost') {
        browser.locks.dropOwner('a');
        await settle();
      }
      expect((await second.load('shared')).kind).toBe('ok');
      expect((await b.store.save('shared', 'Book', bytes(3))).kind).toBe('saved');
      b.store.releaseActiveDoc();
      await settle();
      if (mode === 'lost') {
        a.env.window.dispatch('pageshow', { persisted: true });
        await settle();
      }
      // Refreshing the shelf or downloading an archive does not reload the stale editor.
      await first.list();
      expect(await first.download('shared')).toMatchObject({ bytes: bytes(3) });
      expect((await a.store.save('shared', 'Book', bytes(4))).kind).toBe('conflict');
      expect((await a.store.delete('shared')).kind).toBe('conflict');
      expect(await second.download('shared')).toMatchObject({ bytes: bytes(3) });

      // Explicitly reopening the current version allows subsequent saves and deletes.
      expect((await first.load('shared')).kind).toBe('ok');
      expect((await a.store.save('shared', 'Book', bytes(5))).kind).toBe('saved');
      expect((await a.store.delete('shared')).kind).toBe('deleted');
      expect((await a.store.save('shared', 'Book', bytes(6))).kind).toBe('saved');
    },
  );

  it('activating one document releases every other lock the tab held, and releaseLock never drops the active one', async () => {
    const browser = createVirtualBrowser();
    const a = openTab(browser, 'a');
    await a.store.tryLockDoc('doc-1');
    await a.store.tryLockDoc('doc-2');
    a.store.activateDoc('doc-2');
    await settle();
    expect(browser.locks.heldNames()).toEqual([docLockName('doc-2')]);

    a.store.releaseLock('doc-2');
    await settle();
    expect(browser.locks.holder(docLockName('doc-2'))).toBe('a');

    a.store.releaseActiveDoc();
    await settle();
    expect(a.store.getActiveDocId()).toBeNull();
    expect(browser.locks.heldNames()).toEqual([]);
  });

  for (const withQuery of [true, false]) {
    const probe = withQuery ? 'locks.query()' : 'ifAvailable probes';
    it(`refuses to delete or overwrite a document another live tab holds, detected via ${probe}`, async () => {
      const browser = createVirtualBrowser();
      const a = openTab(browser, 'a', { withQuery });
      const b = openTab(browser, 'b', { withQuery });
      await b.store.tryLockDoc('doc-peer');
      b.store.activateDoc('doc-peer');
      expect((await b.store.save('doc-peer', 'Peer Book', bytes(7, 7))).kind).toBe('saved');

      expect(await a.store.delete('doc-peer')).toEqual({ kind: 'locked_by_other_tab' });
      expect(await a.store.save('doc-peer', 'Hijack', bytes(9))).toEqual({ kind: 'locked_by_other_tab' });
      expect(await a.store.read('doc-peer')).toMatchObject({ title: 'Peer Book', bytes: bytes(7, 7) });
      // Probing never takes the peer's lock.
      expect(browser.locks.holder(docLockName('doc-peer'))).toBe('b');

      // The owner can still overwrite and delete its own document.
      expect((await b.store.save('doc-peer', 'Peer Book v2', bytes(8))).kind).toBe('saved');
      expect(await b.store.delete('doc-peer')).toEqual({ kind: 'deleted' });
      expect(await b.store.delete('doc-peer')).toEqual({ kind: 'not_found' });
    });
  }
});

describe('createBrowserDraftStore: capacity', () => {
  it('blocks only brand-new documents at capacity, evicts nothing, and unblocks as soon as an idle entry is deleted', async () => {
    const browser = createVirtualBrowser();
    const a = openTab(browser, 'a');
    for (let i = 0; i < MAX_BROWSER_DRAFTS; i += 1) {
      expect((await a.store.save(`doc-${i}`, `Book ${i}`, bytes(i + 1))).kind).toBe('saved');
    }
    const before = browser.idb.ids();

    expect((await a.store.save('doc-3', 'Book 3 edited', bytes(42))).kind).toBe('saved');
    expect(await a.store.save('doc-new', 'New Book', bytes(5))).toEqual({
      kind: 'full',
      maxEntries: MAX_BROWSER_DRAFTS,
      count: MAX_BROWSER_DRAFTS,
    });
    expect(browser.idb.ids()).toEqual(before);
    expect(browser.idb.ids('drafts')).toEqual(before);

    expect(await a.store.delete('doc-0')).toEqual({ kind: 'deleted' });
    expect((await a.store.save('doc-new', 'New Book', bytes(5))).kind).toBe('saved');
    expect(browser.idb.ids()).toHaveLength(MAX_BROWSER_DRAFTS);
    expect(await a.store.read('doc-3')).toMatchObject({ title: 'Book 3 edited', bytes: bytes(42) });
  });

  it('rejects an empty payload or document id without touching storage', async () => {
    const browser = createVirtualBrowser();
    const a = openTab(browser, 'a');
    expect((await a.store.save('doc-1', 'Book', bytes())).kind).toBe('error');
    expect((await a.store.save('', 'Book', bytes(1))).kind).toBe('error');
    expect(await a.store.read('')).toEqual({ kind: 'missing' });
    expect(await a.store.delete('')).toEqual({ kind: 'not_found' });
    expect(browser.idb.ids()).toEqual([]);
  });
});

describe('createBrowserShelf', () => {
  const report = (title: string): StructureReport => makeEpubReport({ title });

  function setup(owner = 'a', opts?: Parameters<VirtualBrowser['tabEnv']>[1], browser = createVirtualBrowser()) {
    const tab = openTab(browser, owner, opts);
    const client = createMockClient({
      exportProjectArchive: vi.fn(async () => bytes(1, 2, 3)),
      loadProjectArchive: vi.fn(async () => report('Loaded Book')),
    });
    return { browser, client, ...tab, shelf: createBrowserShelf(client, tab.store) };
  }

  it('declares direct entry downloads as a browser storage capability', () => {
    const { shelf } = setup();
    expect(shelf.kind).toBe('browser_storage');
    expect(shelf.capabilities).toEqual({ downloadEntry: true });
  });

  it('saves the active document, starting one when the tab has none, and skips a save whose project changed', async () => {
    const { browser, shelf, store } = setup('a', { ids: () => 'doc-started' });
    const saved = await shelf.save({ title: 'Book', sourceKind: 'epub' });
    expect(saved).toMatchObject({ kind: 'saved', entry: { id: 'doc-started', lockState: 'this_tab', sourceKind: 'epub' } });
    expect(store.getActiveDocId()).toBe('doc-started');
    expect(browser.locks.holder(docLockName('doc-started'))).toBe('a');

    expect((await shelf.save({ title: 'Stale', isStillActive: () => false })).kind).toBe('error');
    expect(await store.read('doc-started')).toMatchObject({ title: 'Book' });
  });

  it('opens an idle entry by locking and activating it', async () => {
    const { browser, shelf, store, client } = setup();
    await store.list();
    browser.idb.seedEntry('doc-idle', 'Idle Book', bytes(4, 5));

    const res = await shelf.load('doc-idle');
    expect(res).toMatchObject({ kind: 'ok', id: 'doc-idle' });
    expect(client.loadProjectArchive).toHaveBeenCalledWith('draft.quire', bytes(4, 5));
    expect(store.getActiveDocId()).toBe('doc-idle');
    expect(browser.locks.holder(docLockName('doc-idle'))).toBe('a');
  });

  it('refuses to open a document a peer holds, and opens a copy on a fresh id without touching the peer', async () => {
    const browser = createVirtualBrowser();
    const peer = openTab(browser, 'peer');
    await peer.store.tryLockDoc('doc-peer');
    peer.store.activateDoc('doc-peer');
    await peer.store.save('doc-peer', 'Peer Book', bytes(7, 7));
    const { shelf, store, client } = setup('a', { ids: () => 'doc-copy' }, browser);

    expect(await shelf.load('doc-peer')).toEqual({ kind: 'locked_by_other_tab' });
    expect(client.loadProjectArchive).not.toHaveBeenCalled();

    const copy = await shelf.load('doc-peer', { asCopy: true });
    expect(copy).toMatchObject({ kind: 'ok', id: 'doc-copy', copiedFrom: 'doc-peer' });
    expect(store.getActiveDocId()).toBe('doc-copy');
    expect(browser.locks.holder(docLockName('doc-copy'))).toBe('a');
    expect(browser.locks.holder(docLockName('doc-peer'))).toBe('peer');

    // Saving the copy writes its own entry; the peer's bytes stay as the peer committed them.
    await shelf.save({ title: 'Peer Book (copy)' });
    expect(browser.idb.ids()).toEqual(['doc-copy', 'doc-peer']);
    expect(await store.read('doc-peer')).toMatchObject({ title: 'Peer Book', bytes: bytes(7, 7) });
  });

  it('disambiguates duplicate copy titles across existing browser shelf entries', async () => {
    const browser = createVirtualBrowser();
    const ids = ['doc-copy-2', 'doc-copy-3', 'doc-copy-4'];
    const tab = openTab(browser, 'a', { ids: () => ids.shift()! });
    let loadedTitle = 'Shelf Book 1';
    const client = createMockClient({
      exportProjectArchive: vi.fn(async () => bytes(1, 2, 3)),
      loadProjectArchive: vi.fn(async () => report(loadedTitle)),
    });
    const shelf = createBrowserShelf(client, tab.store);

    await tab.store.save('doc-1', 'Shelf Book 1', bytes(1, 2));

    const copy2 = await shelf.load('doc-1', { asCopy: true });
    expect(copy2).toMatchObject({
      kind: 'ok',
      id: 'doc-copy-2',
      copiedFrom: 'doc-1',
      report: { title: 'Shelf Book 1 (2)' },
    });
    await shelf.save({ title: copy2.kind === 'ok' ? copy2.report.title : '' });

    // Copying again increments cleanly to (3), even when copying the (2) entry itself.
    loadedTitle = 'Shelf Book 1 (2)';
    const copy3 = await shelf.load('doc-copy-2', { asCopy: true });
    expect(copy3).toMatchObject({
      kind: 'ok',
      id: 'doc-copy-3',
      copiedFrom: 'doc-copy-2',
      report: { title: 'Shelf Book 1 (3)' },
    });
  });

  it('cleans up orphaned metadata with missing bytes on normal open, but never deletes corrupt or unparseable stored archives', async () => {
    const { browser, shelf, store, client } = setup();
    await store.list();
    browser.idb.seedRaw('draft_meta', { id: 'doc-orphan', title: 'Orphan', savedAtUnix: 1, sizeBytes: 12 });
    browser.idb.seedRaw('drafts', { id: 'doc-bad', title: 'Bad', savedAtUnix: 'x', bytes: bytes(1) });
    browser.idb.seedRaw('draft_meta', { id: 'doc-bad', title: 'Bad', savedAtUnix: 1, sizeBytes: 1 });
    browser.idb.seedEntry('doc-zip', 'Broken Zip', bytes(9));

    // Orphaned metadata with missing bytes stays untouched on asCopy, and is cleaned up on normal open.
    expect(await shelf.load('doc-orphan', { asCopy: true })).toEqual({ kind: 'unavailable' });
    expect(browser.idb.ids()).toContain('doc-orphan');
    expect(await shelf.load('doc-orphan')).toEqual({ kind: 'unavailable' });
    expect(browser.idb.ids()).not.toContain('doc-orphan');
    expect(await shelf.load('doc-gone')).toEqual({ kind: 'unavailable' });

    // Corrupt rows report corrupt without deleting stored bytes.
    expect(await shelf.load('doc-bad', { asCopy: true })).toEqual({ kind: 'corrupt' });
    expect(await shelf.load('doc-bad')).toEqual({ kind: 'corrupt' });
    expect(browser.idb.ids()).toContain('doc-bad');

    // Archive parse failures return an error outcome and keep stored bytes intact for explicit download or deletion.
    const zipErr = new QuireError('corrupt zip', 'archive_failed');
    vi.mocked(client.loadProjectArchive).mockRejectedValue(zipErr);
    expect(await shelf.load('doc-zip', { asCopy: true })).toEqual({ kind: 'error', error: zipErr });
    expect(await shelf.load('doc-zip')).toEqual({ kind: 'error', error: zipErr });
    expect(browser.idb.ids()).toContain('doc-zip');
    expect(await store.read('doc-zip')).toMatchObject({ kind: 'ok', bytes: bytes(9) });
    await settle();
    expect(browser.locks.heldNames()).toEqual([]);
  });

  for (const code of ['wasm_oom', 'invalid_input'] as const) {
    it(`keeps the entry and releases the speculative lock when loading fails with ${code}`, async () => {
      const browser = createVirtualBrowser();
      const { shelf, store, client } = setup('a', undefined, browser);
      const other = openTab(browser, 'b');
      await store.list();
      browser.idb.seedEntry('doc-1', 'Book', bytes(1, 2));
      const err = new QuireError(`failed: ${code}`, code);
      vi.mocked(client.loadProjectArchive).mockRejectedValue(err);

      expect(await shelf.load('doc-1')).toEqual({ kind: 'error', error: err });
      expect(browser.idb.ids()).toEqual(['doc-1']);
      expect(store.getActiveDocId()).toBeNull();
      await settle();
      expect(await other.store.tryLockDoc('doc-1')).toBe('acquired');
    });
  }

  it('keeps the entry and releases the speculative lock on a transient read error', async () => {
    const { browser, shelf, store } = setup();
    await store.list();
    browser.idb.seedEntry('doc-1', 'Book', bytes(1, 2));
    browser.idb.failNext('get', 'error');

    expect((await shelf.load('doc-1')).kind).toBe('error');
    expect(browser.idb.ids()).toEqual(['doc-1']);
    await settle();
    expect(browser.locks.heldNames()).toEqual([]);
  });

  it('cancels a superseded open without activating it or keeping its lock', async () => {
    const { browser, shelf, store } = setup();
    await store.tryLockDoc('doc-current');
    store.activateDoc('doc-current');
    browser.idb.seedEntry('doc-1', 'Book', bytes(1, 2));

    expect(await shelf.load('doc-1', { isLatest: () => false })).toEqual({ kind: 'cancelled' });
    await settle();
    expect(store.getActiveDocId()).toBe('doc-current');
    expect(browser.locks.heldNames()).toEqual([docLockName('doc-current')]);
  });

  it('downloads any entry, including a locked peer one, without changing the active document or locks', async () => {
    const browser = createVirtualBrowser();
    const peer = openTab(browser, 'peer');
    await peer.store.tryLockDoc('doc-peer');
    peer.store.activateDoc('doc-peer');
    await peer.store.save('doc-peer', 'Peer Book', bytes(7, 7));
    const { shelf, store } = setup('a', undefined, browser);
    await store.tryLockDoc('doc-mine');
    store.activateDoc('doc-mine');

    expect(await shelf.download('doc-peer')).toEqual({ kind: 'ok', id: 'doc-peer', title: 'Peer Book', bytes: bytes(7, 7) });
    expect(store.getActiveDocId()).toBe('doc-mine');
    expect(browser.locks.heldNames()).toEqual([docLockName('doc-mine'), docLockName('doc-peer')]);
    expect(await shelf.download('doc-none')).toEqual({ kind: 'missing' });
  });
});

describe('createNativeShelf', () => {
  const nativeEntry = (project_id: string, archive_bytes: number): BookshelfEntry => ({
    project_id,
    title: `Title ${project_id}`,
    authors: ['A. Writer'],
    volume_count: 2,
    total_words: 900,
    archive_bytes,
    saved_at_unix: 1_700_000_000,
    checkpoints: ['20261202-091502.quire'],
    source_kind: 'epub',
    page_count: null,
  });

  it('maps native entries into shelf entries with unbounded usage', async () => {
    const client = createMockClient({ listBookshelf: vi.fn(async () => [nativeEntry('p1', 100), nativeEntry('p2', 50)]) });
    const shelf = createNativeShelf(client);
    expect(shelf.kind).toBe('local_bookshelf');
    expect(shelf.capabilities).toEqual({ downloadEntry: true });

    const listed = await shelf.list();
    expect(listed).toEqual({
      kind: 'ok',
      entries: [
        {
          id: 'p1',
          title: 'Title p1',
          savedAtUnix: 1_700_000_000,
          sizeBytes: 100,
          lockState: 'idle',
          sourceKind: 'epub',
          authors: ['A. Writer'],
          volumeCount: 2,
          totalWords: 900,
          pageCount: null,
          checkpoints: ['20261202-091502.quire'],
        },
        expect.objectContaining({ id: 'p2', sizeBytes: 50 }),
      ],
      usage: { count: 2, maxEntries: null, totalBytes: 150 },
    });
  });

  it('reports a transient list error when the native server fails', async () => {
    const client = createMockClient({ listBookshelf: vi.fn(async () => { throw new Error('server down'); }) });
    const shelf = createNativeShelf(client);
    expect((await shelf.list()).kind).toBe('transient_error');
  });

  it('saves, loads, downloads, and deletes through the native client', async () => {
    const archiveBytes = bytes(0x50, 0x4b, 0x03, 0x04);
    const listBookshelf = vi.fn(async () => [{ ...nativeEntry('p1', 10), book_key: 'original' }]);
    const saveToBookshelf = vi.fn(async () => nativeEntry('p1', 10));
    const openFromBookshelf = vi.fn(async () => makeEpubReport({ title: 'Native Book' }));
    const downloadBookshelfArchive = vi.fn(async (id: string) => {
      if (id === 'p1') return archiveBytes;
      if (id === 'p-missing') throw new QuireError('Bookshelf project not found', 'asset_not_found');
      throw new QuireError('Disk read failed', 'io_error');
    });
    const deleteFromBookshelf = vi.fn(async (id: string) => id === 'p1');
    const client = createMockClient({
      listBookshelf,
      saveToBookshelf,
      openFromBookshelf,
      downloadBookshelfArchive,
      deleteFromBookshelf,
    });
    const shelf = createNativeShelf(client);
    const listed = await shelf.list();
    if (listed.kind !== 'ok') throw new Error('Native list failed');
    const bookKey = listed.entries[0]!.bookKey;
    expect(bookKey).toBe('original');

    expect(await shelf.save({ id: 'p1', title: 'Native Book', label: 'proof' })).toMatchObject({
      kind: 'saved',
      entry: { id: 'p1', sizeBytes: 10 },
    });
    expect(saveToBookshelf).toHaveBeenCalledWith('p1', 'proof');

    expect(await shelf.load('p1', { checkpoint: 'cp.quire', bookKey })).toMatchObject({ kind: 'ok', id: 'p1' });
    expect(openFromBookshelf).toHaveBeenCalledWith('p1', 'cp.quire', 'original');
    expect(await shelf.load('p1', { isLatest: () => false })).toEqual({ kind: 'cancelled' });

    expect(await shelf.download('p1', bookKey)).toEqual({
      kind: 'ok',
      id: 'p1',
      title: 'Title p1',
      bytes: archiveBytes,
    });
    expect(downloadBookshelfArchive).toHaveBeenCalledWith('p1', undefined, 'original');
    expect(await shelf.download('p-missing')).toEqual({ kind: 'missing' });
    expect((await shelf.download('p-err')).kind).toBe('transient_error');

    expect(await shelf.delete('p1', bookKey)).toEqual({ kind: 'deleted' });
    expect(deleteFromBookshelf).toHaveBeenCalledWith('p1', 'original');
    expect(await shelf.delete('p9')).toEqual({ kind: 'not_found' });

    const shelfWithoutDownload = createNativeShelf(createMockClient());
    expect(await shelfWithoutDownload.download('p1')).toEqual({ kind: 'unsupported' });
  });

  it('returns uniform error outcomes when native save, load, or delete throws', async () => {
    const saveErr = new Error('disk full');
    const loadErr = new Error('missing checkpoint');
    const delErr = new Error('permission denied');
    const client = createMockClient({
      saveToBookshelf: vi.fn(async () => { throw saveErr; }),
      openFromBookshelf: vi.fn(async () => { throw loadErr; }),
      deleteFromBookshelf: vi.fn(async () => { throw delErr; }),
    });
    const shelf = createNativeShelf(client);

    expect(await shelf.save({ id: 'p1', title: 'Native Book' })).toEqual({ kind: 'error', error: saveErr });
    expect(await shelf.load('p1')).toEqual({ kind: 'error', error: loadErr });
    expect(await shelf.delete('p1')).toEqual({ kind: 'error', error: delErr });
  });
});
