/**
 * Seeded multi-tab model test for Browser Storage.
 *
 * Three to five simulated tabs share one virtual IndexedDB and one Web Lock coordinator, each
 * running the real `createBrowserDraftStore` + `createBrowserShelf`. A seeded trace imports,
 * edits, opens, copies, downloads, deletes, races, and reloads; after every step the model checks
 * lock exclusivity, byte integrity, and non-destructive capacity.
 */

import { afterEach, describe, expect, it, vi } from 'vitest';
import { createMockClient, makeEpubReport } from '@/state/store/testHarness';
import {
  type BrowserDraftStore,
  createBrowserDraftStore,
  createBrowserShelf,
  MAX_BROWSER_DRAFTS,
} from './draftStore';
import type { Shelf } from './shelf';
import { createVirtualBrowser, docLockName, settle, type VirtualBrowser } from './testBrowserStorage';

const SEEDS = 15;
const STEPS = 80;

function mulberry32(seed: number) {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4_294_967_296;
  };
}

interface Tab {
  owner: string;
  store: BrowserDraftStore;
  shelf: Shelf;
  dispatch: (type: 'pagehide', init: { persisted: boolean }) => void;
  /** Bytes of the book open in this tab, as `exportProjectArchive` would return them. */
  current: Uint8Array | null;
  /** Bytes this tab last committed (or loaded) for each document it worked on. */
  committed: Map<string, Uint8Array>;
  /** Active fresh documents this tab created and has never explicitly saved, closed cleanly, or opened from storage. */
  unsavedNew: Set<string>;
}

interface Stats {
  full: number;
  unblockedAfterDelete: number;
  refusedPeerDelete: number;
  copies: number;
  raceFull: number;
  autosaves: number;
  discardRestored: number;
  discardDeletedEphemeral: number;
  cleanCloses: number;
  reopenedWithSnapshot: number;
}

const sameBytes = (a: Uint8Array | undefined, b: Uint8Array | undefined) =>
  a !== undefined && b !== undefined && a.length === b.length && a.every((x, i) => x === b[i]);

function runTrace(seed: number, stats: Stats) {
  const rand = mulberry32(seed);
  const pick = <T>(xs: readonly T[]): T | undefined => (xs.length ? xs[Math.floor(rand() * xs.length)] : undefined);
  const withQuery = seed % 3 !== 0;
  const browser: VirtualBrowser = createVirtualBrowser();
  /** Bytes that must be in storage (`drafts`) for each document, per the model. */
  const expected = new Map<string, Uint8Array>();
  /** Committed pre-edit snapshots that must be in `draft_snapshots`, per the model. */
  const expectedSnapshots = new Map<string, Uint8Array>();
  let generation = 0;
  let byteSeq = 0;
  const freshBytes = () => {
    byteSeq += 1;
    const len = 1 + Math.floor(rand() * 6);
    return Uint8Array.from({ length: len + 2 }, (_, i) =>
      i === 0 ? byteSeq & 0xff : i === 1 ? (byteSeq >> 8) & 0xff : Math.floor(rand() * 256),
    );
  };

  const openTab = (slot: number): Tab => {
    generation += 1;
    const owner = `t${slot}g${generation}`;
    const env = browser.tabEnv(owner, { withQuery });
    const store = createBrowserDraftStore(env);
    const tab: Tab = {
      owner,
      store,
      shelf: null as unknown as Shelf,
      dispatch: (type, init) => env.window.dispatch(type, init),
      current: null,
      committed: new Map(),
      unsavedNew: new Set(),
    };
    const client = createMockClient({
      exportProjectArchive: vi.fn(async () => tab.current ?? new Uint8Array([0])),
      loadProjectArchive: vi.fn(async (_name: string, bytes: Uint8Array) => {
        tab.current = bytes;
        return makeEpubReport({ title: owner });
      }),
    });
    tab.shelf = createBrowserShelf(client, store);
    return tab;
  };

  const tabCount = 3 + Math.floor(rand() * 3);
  const tabs: Tab[] = Array.from({ length: tabCount }, (_, i) => openTab(i));

  const ownerOfActive = (docId: string) => tabs.find((t) => t.store.getActiveDocId() === docId);
  const lockedByPeer = (tab: Tab, docId: string) => {
    const holder = ownerOfActive(docId);
    return holder !== undefined && holder !== tab;
  };
  const idleIds = () => [...expected.keys()].filter((id) => !ownerOfActive(id));

  /** Saves the tab's book explicitly; on `full`, deletes one idle entry and proves the save then succeeds. */
  const saveWithRecovery = async (tab: Tab, label: string, autosave = false) => {
    const docId = tab.store.getActiveDocId();
    const bytes = tab.current!;
    const runSave = () =>
      autosave && docId
        ? tab.store.save(docId, label, bytes, 'epub', { autosave: true })
        : tab.shelf.save({ title: label });
    const recordSaved = (savedId: string) => {
      if (autosave) {
        stats.autosaves += 1;
        if (expected.has(savedId) && !tab.unsavedNew.has(savedId) && !expectedSnapshots.has(savedId)) {
          expectedSnapshots.set(savedId, expected.get(savedId)!);
        }
        if (!expected.has(savedId)) tab.unsavedNew.add(savedId);
      } else {
        expectedSnapshots.delete(savedId);
        tab.unsavedNew.delete(savedId);
      }
      expected.set(savedId, bytes);
      tab.committed.set(savedId, bytes);
    };
    const res = await runSave();
    if (res.kind === 'full') {
      stats.full += 1;
      expect(docId && expected.has(docId)).toBeFalsy();
      expect(res).toEqual({ kind: 'full', maxEntries: MAX_BROWSER_DRAFTS, count: MAX_BROWSER_DRAFTS });
      expect(expected.size).toBe(MAX_BROWSER_DRAFTS);
      const victim = pick(idleIds());
      // Fewer live tabs than entries means an idle entry always exists: no dead end.
      expect(victim).toBeDefined();
      expect(await tab.shelf.delete(victim!)).toEqual({ kind: 'deleted' });
      expected.delete(victim!);
      expectedSnapshots.delete(victim!);
      const retry = await runSave();
      expect(retry.kind).toBe('saved');
      if (retry.kind === 'saved') {
        stats.unblockedAfterDelete += 1;
        recordSaved(retry.entry.id);
      }
      return;
    }
    expect(res.kind).toBe('saved');
    if (res.kind === 'saved') {
      expect(res.entry.id).toBe(tab.store.getActiveDocId());
      recordSaved(res.entry.id);
    }
  };

  const importFresh = async (tab: Tab) => {
    tab.current = freshBytes();
    const id = await tab.store.startNewDoc();
    expect(id).not.toBeNull();
    tab.unsavedNew.add(id!);
    await saveWithRecovery(tab, `import-${byteSeq}`, rand() < 0.5);
  };

  const actions: Array<[weight: number, run: () => Promise<void>]> = [
    [5, () => importFresh(pick(tabs)!)],
    [
      4,
      async () => {
        const tab = pick(tabs.filter((t) => t.store.getActiveDocId() && t.current))!;
        if (!tab) return;
        tab.current = freshBytes();
        await saveWithRecovery(tab, `edit-${byteSeq}`, false);
      },
    ],
    [
      4,
      async () => {
        const tab = pick(tabs.filter((t) => t.store.getActiveDocId() && t.current))!;
        if (!tab) return;
        tab.current = freshBytes();
        await saveWithRecovery(tab, `autosave-${byteSeq}`, true);
      },
    ],
    [
      4,
      async () => {
        const tab = pick(tabs)!;
        const id = pick(idleIds());
        if (!id) return;
        const res = await tab.shelf.load(id);
        expect(res).toMatchObject({ kind: 'ok', id });
        if (res.kind !== 'ok') return;
        expect(Boolean(res.hasUnsavedSnapshot)).toBe(expectedSnapshots.has(id));
        if (res.hasUnsavedSnapshot) stats.reopenedWithSnapshot += 1;
        expect(sameBytes(tab.current!, expected.get(id))).toBe(true);
        expect(tab.store.getActiveDocId()).toBe(id);
        tab.unsavedNew.delete(id);
        tab.committed.set(id, expected.get(id)!);
      },
    ],
    [
      3,
      async () => {
        // Discard & Close: restores snapshot for opened/saved books; deletes only active unsaved fresh imports.
        const tab = pick(tabs.filter((t) => t.store.getActiveDocId() !== null))!;
        if (!tab) return;
        const active = tab.store.getActiveDocId()!;
        const wasEphemeral = tab.unsavedNew.has(active);
        const existed = expected.has(active);
        const snap = expectedSnapshots.get(active);
        const res = await tab.store.discardUnsaved(active);
        if (wasEphemeral) {
          expect(res).toEqual({ kind: existed ? 'deleted' : 'unchanged' });
          if (existed) stats.discardDeletedEphemeral += 1;
          expected.delete(active);
          expectedSnapshots.delete(active);
        } else if (snap) {
          expect(res).toEqual({ kind: 'restored' });
          stats.discardRestored += 1;
          expected.set(active, snap);
          expectedSnapshots.delete(active);
        } else {
          expect(res).toEqual({ kind: 'unchanged' });
        }
        tab.store.releaseActiveDoc();
        tab.unsavedNew.clear();
        tab.current = null;
      },
    ],
    [
      2,
      async () => {
        // Clean close: releases active doc so reopening it later never deletes it on Discard.
        const tab = pick(tabs.filter((t) => t.store.getActiveDocId() !== null))!;
        if (!tab) return;
        tab.store.releaseActiveDoc();
        tab.unsavedNew.clear();
        tab.current = null;
        stats.cleanCloses += 1;
      },
    ],
    [
      3,
      async () => {
        const tab = pick(tabs)!;
        const id = pick([...expected.keys()].filter((d) => lockedByPeer(tab, d)));
        if (!id) return;
        const peer = ownerOfActive(id)!;
        expect(await tab.shelf.load(id)).toEqual({ kind: 'locked_by_other_tab' });
        const copy = await tab.shelf.load(id, { asCopy: true });
        expect(copy).toMatchObject({ kind: 'ok', copiedFrom: id });
        if (copy.kind !== 'ok') return;
        stats.copies += 1;
        expect(copy.id).not.toBe(id);
        expect(tab.store.getActiveDocId()).toBe(copy.id);
        expect(peer.store.getActiveDocId()).toBe(id);
        expect(sameBytes(tab.current!, expected.get(id))).toBe(true);
        tab.unsavedNew.add(copy.id);
        if (rand() < 0.5) await saveWithRecovery(tab, `copy-${id}`, rand() < 0.5);
      },
    ],
    [
      2,
      async () => {
        const tab = pick(tabs)!;
        const id = pick([...expected.keys()]);
        if (!id) return;
        const activeBefore = tab.store.getActiveDocId();
        const locksBefore = browser.locks.heldNames();
        const res = await tab.shelf.download(id);
        expect(res.kind).toBe('ok');
        if (res.kind === 'ok') expect(sameBytes(res.bytes, expected.get(id))).toBe(true);
        await settle();
        expect(tab.store.getActiveDocId()).toBe(activeBefore);
        expect(browser.locks.heldNames()).toEqual(locksBefore);
      },
    ],
    [
      3,
      async () => {
        const tab = pick(tabs)!;
        const id = pick([...expected.keys()].filter((d) => lockedByPeer(tab, d)));
        if (!id) return;
        expect(await tab.shelf.delete(id)).toEqual({ kind: 'locked_by_other_tab' });
        stats.refusedPeerDelete += 1;
      },
    ],
    [
      2,
      async () => {
        const tab = pick(tabs)!;
        const id = pick([...expected.keys()].filter((d) => !lockedByPeer(tab, d)));
        if (!id) return;
        expect(await tab.shelf.delete(id)).toEqual({ kind: 'deleted' });
        expected.delete(id);
        expectedSnapshots.delete(id);
        if (tab.store.getActiveDocId() === id) tab.unsavedNew.add(id);
        else tab.unsavedNew.delete(id);
      },
    ],
    [
      2,
      async () => {
        // Two tabs import at once; the serialized capacity check must not overfill storage.
        const [a, b] = [...tabs].sort(() => rand() - 0.5);
        const run = async (tab: Tab) => {
          tab.current = freshBytes();
          const newId = await tab.store.startNewDoc();
          if (newId) tab.unsavedNew.add(newId);
          return { tab, bytes: tab.current, res: await tab.shelf.save({ title: `race-${byteSeq}` }) };
        };
        const outcomes = await Promise.all([run(a!), run(b!)]);
        for (const { tab, bytes, res } of outcomes) {
          if (res.kind === 'saved') {
            expected.set(res.entry.id, bytes);
            expectedSnapshots.delete(res.entry.id);
            tab.unsavedNew.delete(res.entry.id);
            tab.committed.set(res.entry.id, bytes);
          } else {
            expect(res.kind).toBe('full');
            stats.raceFull += 1;
          }
        }
        for (const { tab, res } of outcomes) {
          if (res.kind === 'full') await saveWithRecovery(tab, 'race-retry', false);
        }
      },
    ],
    [
      1,
      async () => {
        // Reload: the old document is destroyed (non-persisted pagehide) and a fresh tab starts.
        const slot = Math.floor(rand() * tabs.length);
        const old = tabs[slot]!;
        old.dispatch('pagehide', { persisted: false });
        old.store.dispose();
        tabs[slot] = openTab(slot);
      },
    ],
  ];
  const totalWeight = actions.reduce((sum, [w]) => sum + w, 0);
  const nextAction = () => {
    let roll = rand() * totalWeight;
    for (const [w, run] of actions) {
      roll -= w;
      if (roll < 0) return run;
    }
    return actions[0]![1];
  };

  const checkInvariants = async (step: number) => {
    await settle();
    const where = `seed ${seed}, step ${step}`;
    // Non-destructive capacity: storage holds exactly the model's entries, never more than the cap.
    expect(browser.idb.ids(), where).toEqual([...expected.keys()].sort());
    expect(browser.idb.ids('drafts'), where).toEqual([...expected.keys()].sort());
    expect(browser.idb.ids('draft_snapshots'), where).toEqual([...expectedSnapshots.keys()].sort());
    expect(expected.size, where).toBeLessThanOrEqual(MAX_BROWSER_DRAFTS);
    // Zero cross-tab overwrite: stored bytes and snapshots match the model byte-for-byte.
    const stored = browser.idb.rows('drafts');
    const snaps = browser.idb.rows('draft_snapshots');
    for (const [id, bytes] of expected) {
      expect(sameBytes(stored.get(id)?.bytes as Uint8Array, bytes), `${where}: bytes of ${id}`).toBe(true);
    }
    for (const [id, bytes] of expectedSnapshots) {
      expect(sameBytes(snaps.get(id)?.bytes as Uint8Array, bytes), `${where}: snapshot of ${id}`).toBe(true);
    }
    for (const tab of tabs) {
      const active = tab.store.getActiveDocId();
      if (active && expected.has(active)) {
        expect(sameBytes(expected.get(active), tab.committed.get(active)), `${where}: ${tab.owner} owns ${active}`).toBe(true);
      }
    }
    // Exclusive locks: each live tab holds exactly its active document, and nothing else is held.
    const actives = tabs.map((t) => t.store.getActiveDocId()).filter((id): id is string => id !== null);
    expect(new Set(actives).size, where).toBe(actives.length);
    expect(browser.locks.heldNames(), where).toEqual(actives.map(docLockName).sort());
    for (const tab of tabs) {
      const active = tab.store.getActiveDocId();
      if (active) expect(browser.locks.holder(docLockName(active)), where).toBe(tab.owner);
    }
    const thisTabClaims = new Map<string, number>();
    for (const tab of tabs) {
      const listed = await tab.shelf.list();
      expect(listed.kind, where).toBe('ok');
      if (listed.kind !== 'ok') continue;
      expect(listed.usage.count, where).toBe(expected.size);
      for (const e of listed.entries) {
        if (e.lockState === 'this_tab') thisTabClaims.set(e.id, (thisTabClaims.get(e.id) ?? 0) + 1);
        const holder = ownerOfActive(e.id);
        const want = !holder ? 'idle' : holder === tab ? 'this_tab' : 'other_tab';
        expect(e.lockState, `${where}: ${tab.owner} sees ${e.id}`).toBe(want);
      }
    }
    for (const [id, n] of thisTabClaims) expect(n, `${where}: ${id} claimed by ${n} tabs`).toBe(1);
  };

  return {
    async run() {
      try {
        for (let step = 0; step < STEPS; step += 1) {
          await nextAction()();
          await checkInvariants(step);
        }
      } finally {
        for (const tab of tabs) tab.store.dispose();
      }
    },
  };
}

describe('Browser Storage multi-tab model', () => {
  const stats: Stats = {
    full: 0,
    unblockedAfterDelete: 0,
    refusedPeerDelete: 0,
    copies: 0,
    raceFull: 0,
    autosaves: 0,
    discardRestored: 0,
    discardDeletedEphemeral: 0,
    cleanCloses: 0,
    reopenedWithSnapshot: 0,
  };

  afterEach(() => {
    vi.restoreAllMocks();
  });

  for (let seed = 1; seed <= SEEDS; seed += 1) {
    it(`keeps locks exclusive, bytes and snapshots intact, and capacity non-destructive across a seeded trace (seed ${seed})`, async () => {
      await runTrace(seed, stats).run();
    });
  }

  it('exercised capacity limits, refused peer deletes, copies, racing saves, autosaves, clean closes, and discards across the seeds', () => {
    expect(stats.full).toBeGreaterThan(0);
    expect(stats.unblockedAfterDelete).toBe(stats.full);
    expect(stats.refusedPeerDelete).toBeGreaterThan(0);
    expect(stats.copies).toBeGreaterThan(0);
    expect(stats.raceFull).toBeGreaterThan(0);
    expect(stats.autosaves).toBeGreaterThan(0);
    expect(stats.discardRestored).toBeGreaterThan(0);
    expect(stats.discardDeletedEphemeral).toBeGreaterThan(0);
    expect(stats.cleanCloses).toBeGreaterThan(0);
    expect(stats.reopenedWithSnapshot).toBeGreaterThan(0);
  });
});
