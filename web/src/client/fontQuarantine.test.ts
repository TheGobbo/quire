import { afterEach, describe, expect, it, vi } from 'vitest';
import {
  abandonedFontOwners,
  abandonOwnerSentinelsInStorage,
  clearAbandonedFontOwners,
  fontQuarantinePolicy,
  readFontQuarantineSnapshot,
  acquireCompileOwnerLock,
  createCompileOwnerId,
  FONT_QUARANTINE_STORAGE_KEY,
  OWNER_LOCK_PREFIX,
  QUARANTINE_STATE_LOCK_NAME,
  queryLiveFontOwners,
  readQuarantinedFontsFromStorage,
  readRawFontQuarantineJson,
  withQuarantineStateLock,
  writeRawFontQuarantineJson,
} from './fontQuarantine';

function memoryStorage(initial?: Record<string, string>): Storage {
  const map = new Map<string, string>(Object.entries(initial ?? {}));
  return {
    get length() {
      return map.size;
    },
    clear: () => map.clear(),
    getItem: (key) => map.get(key) ?? null,
    key: (i) => Array.from(map.keys())[i] ?? null,
    removeItem: (key) => {
      map.delete(key);
    },
    setItem: (key, value) => {
      map.set(key, String(value));
    },
  };
}

/** Web Lock manager shared by every "tab" in a test: held names stay until their callback settles. */
function fakeLockManager() {
  const held = new Set<string>();
  return {
    held,
    request(name: string, callback: () => Promise<void>) {
      held.add(name);
      return callback().finally(() => held.delete(name));
    },
    async query() {
      return { held: Array.from(held, (name) => ({ name })), pending: [] };
    },
  };
}

const D1 = 'a'.repeat(64);
const D2 = 'b'.repeat(64);

afterEach(() => {
  vi.unstubAllGlobals();
});

describe('font quarantine storage', () => {
  it('round-trips the core state JSON and removes the key for an empty state', () => {
    const storage = memoryStorage();
    expect(readRawFontQuarantineJson(storage)).toBe('{}');

    const state = JSON.stringify({
      quarantined: [{ digest: D1, name: 'Crashy.ttf', is_system_font: true }],
      last_oom_key: 'k',
    });
    expect(writeRawFontQuarantineJson(state, storage)).toBe(true);
    expect(readRawFontQuarantineJson(storage)).toBe(state);
    expect(readQuarantinedFontsFromStorage(storage)).toEqual([
      { digest: D1, name: 'Crashy.ttf', is_system_font: true },
    ]);

    for (const empty of ['{}', ' {} ', '']) {
      writeRawFontQuarantineJson(state, storage);
      expect(writeRawFontQuarantineJson(empty, storage)).toBe(true);
      expect(storage.getItem(FONT_QUARANTINE_STORAGE_KEY)).toBeNull();
    }
  });

  it.each([
    ['corrupt JSON', '{not json'],
    ['a number', '42'],
    ['an array', '[]'],
    ['null', 'null'],
  ])('reads %s as the empty state', (_label, raw) => {
    const storage = memoryStorage({ [FONT_QUARANTINE_STORAGE_KEY]: raw });
    expect(readRawFontQuarantineJson(storage)).toBe('{}');
    expect(readQuarantinedFontsFromStorage(storage)).toEqual([]);
  });

  it('drops malformed quarantine records and defaults a missing system flag to false', () => {
    const storage = memoryStorage({
      [FONT_QUARANTINE_STORAGE_KEY]: JSON.stringify({
        quarantined: [null, { digest: 7, name: 'x' }, { digest: D2, name: 'Old.otf' }],
      }),
    });
    expect(readQuarantinedFontsFromStorage(storage)).toEqual([
      { digest: D2, name: 'Old.otf', is_system_font: false },
    ]);
  });

  it('reads blocked or missing storage as empty and reports refused writes', () => {
    expect(readRawFontQuarantineJson(null)).toBe('{}');
    expect(writeRawFontQuarantineJson('{"quarantined":[]}', null)).toBe(false);
    const blocked = memoryStorage();
    blocked.getItem = () => {
      throw new Error('SecurityError');
    };
    blocked.setItem = () => {
      throw new Error('QuotaExceededError');
    };
    expect(readRawFontQuarantineJson(blocked)).toBe('{}');
    expect(writeRawFontQuarantineJson('{"last_oom_key":"k"}', blocked)).toBe(false);
    expect(() => abandonOwnerSentinelsInStorage(['tab-1'], blocked)).not.toThrow();
  });

  it('marks only armed owners on pagehide without replacing a concurrent peer decision', () => {
    const other = [{ digest: D2, name: 'Other.ttf', is_system_font: false }];
    const owners = { mine: other, sibling: other };
    const raw = JSON.stringify({ in_flight_by_owner: owners });
    const storage = memoryStorage({ [FONT_QUARANTINE_STORAGE_KEY]: raw });
    const peer = JSON.stringify({ in_flight_by_owner: owners, quarantined: other });
    const save = storage.setItem;
    storage.setItem = (key, value) => {
      save(FONT_QUARANTINE_STORAGE_KEY, peer);
      save(key, value);
    };
    expect(abandonOwnerSentinelsInStorage(['mine', 'missing'], storage)).toBe(true);
    expect(readFontQuarantineSnapshot(storage)).toBe(peer);
    expect(abandonedFontOwners(peer, storage)).toEqual(['mine']);
    expect(storage.length).toBe(2);
    // A failed locked commit retains the marker for another attempt.
    expect(abandonedFontOwners(peer, storage)).toEqual(['mine']);
    storage.setItem = save;
    const next = JSON.stringify({ in_flight_by_owner: { sibling: other }, quarantined: other });
    writeRawFontQuarantineJson(next, storage);
    clearAbandonedFontOwners(['mine'], storage);
    expect(readFontQuarantineSnapshot(storage)).toBe(next);
    expect(storage.length).toBe(1);

    // Even if the tab disappeared between the two writes, boot reaps the orphan.
    abandonOwnerSentinelsInStorage(['sibling'], storage);
    writeRawFontQuarantineJson('{}', storage);
    expect(abandonedFontOwners('{}', storage)).toEqual([]);
    expect(storage.length).toBe(0);
  });

  it('distinguishes a denied read from a fresh library and ignores ordinary owner churn', () => {
    expect(readFontQuarantineSnapshot(null)).toBeNull();
    expect(readFontQuarantineSnapshot(memoryStorage())).toBe('{}');
    expect(fontQuarantinePolicy('{')).toBeNull();
    const raw = JSON.stringify({ quarantined: [{ name: 'One.ttf', digest: D1 }] });
    const armed = JSON.stringify({ ...JSON.parse(raw), in_flight_by_owner: { mine: [] }, last_oom_key: D2 });
    expect(fontQuarantinePolicy(armed)).toBe(fontQuarantinePolicy(raw));
    expect(fontQuarantinePolicy(raw)).not.toBe(fontQuarantinePolicy('{}'));
    const blocked = memoryStorage({ [FONT_QUARANTINE_STORAGE_KEY]: armed });
    blocked.setItem = () => { throw new Error('quota'); };
    expect(abandonOwnerSentinelsInStorage(['mine'], blocked)).toBe(false);
    expect(readFontQuarantineSnapshot(blocked)).toBe(armed);
  });
});

describe('compile owner liveness', () => {
  it('creates distinct owner ids', () => {
    const ids = new Set(Array.from({ length: 50 }, () => createCompileOwnerId()));
    expect(ids.size).toBe(50);
    for (const id of ids) expect(id.startsWith('tab-')).toBe(true);
  });

  it('reports an owner live through its Web Lock until released, minus excluded owners', async () => {
    const locks = fakeLockManager();
    vi.stubGlobal('navigator', { locks });
    // A sibling tab's lock is visible only through the shared lock manager.
    locks.held.add(`${OWNER_LOCK_PREFIX}tab-sibling`);
    locks.held.add('unrelated-lock');

    const releaseA = await acquireCompileOwnerLock('tab-a');
    const releaseB = await acquireCompileOwnerLock('tab-b');
    expect(locks.held.has(`${OWNER_LOCK_PREFIX}tab-a`)).toBe(true);
    expect(await queryLiveFontOwners()).toEqual(['tab-a', 'tab-b', 'tab-sibling']);
    expect(await queryLiveFontOwners(new Set(['tab-b']))).toEqual(['tab-a', 'tab-sibling']);

    releaseA();
    releaseA();
    await vi.waitFor(() => expect(locks.held.has(`${OWNER_LOCK_PREFIX}tab-a`)).toBe(false));
    expect(await queryLiveFontOwners()).toEqual(['tab-b', 'tab-sibling']);
    releaseB();
    await vi.waitFor(async () => expect(await queryLiveFontOwners()).toEqual(['tab-sibling']));
  });

  it('falls back to this tab alone without Web Locks or when the lock request fails', async () => {
    vi.stubGlobal('navigator', {});
    const release = await acquireCompileOwnerLock('tab-local');
    expect(await queryLiveFontOwners()).toEqual(['tab-local']);
    release();
    expect(await queryLiveFontOwners()).toEqual([]);

    vi.stubGlobal('navigator', {
      locks: {
        request: () => Promise.reject(new Error('SecurityError')),
        query: () => Promise.reject(new Error('SecurityError')),
      },
    });
    const releaseRefused = await acquireCompileOwnerLock('tab-refused');
    expect(await queryLiveFontOwners()).toEqual(['tab-refused']);
    releaseRefused();
    expect(await queryLiveFontOwners()).toEqual([]);
  });

  it.each(['throws', 'rejects'])('runs the transition once when the lock request %s', async (mode) => {
    const denied = new DOMException('Storage access denied', 'SecurityError');
    const request = () => {
      if (mode === 'throws') throw denied;
      return Promise.reject(denied);
    };
    vi.stubGlobal('navigator', { locks: { request } });
    const transition = vi.fn(async () => 'done');
    await expect(withQuarantineStateLock(transition)).resolves.toBe('done');
    expect(transition).toHaveBeenCalledTimes(1);
  });

  it('propagates a failed transition without retrying it outside the lock', async () => {
    vi.stubGlobal('navigator', { locks: fakeLockManager() });
    const error = new DOMException('Storage access denied', 'SecurityError');
    const transition = vi.fn(async () => { throw error; });
    await expect(withQuarantineStateLock(transition)).rejects.toBe(error);
    expect(transition).toHaveBeenCalledTimes(1);
  });

  it('serializes cross-tab quarantine state read-modify-write through an exclusive Web Lock', async () => {
    const order: string[] = [];
    let chain: Promise<unknown> = Promise.resolve();
    const seenLockNames: string[] = [];
    vi.stubGlobal('navigator', {
      locks: {
        request<T>(name: string, callback: () => Promise<T>): Promise<T> {
          seenLockNames.push(name);
          const next = chain.then(callback, callback);
          chain = next.catch(() => undefined);
          return next;
        },
      },
    });
    let releaseFirst: () => void = () => {};
    const firstGate = new Promise<void>((r) => {
      releaseFirst = r;
    });
    const first = withQuarantineStateLock(async () => {
      order.push('first-start');
      await firstGate;
      order.push('first-end');
      return 'a';
    });
    const second = withQuarantineStateLock(async () => {
      order.push('second-start');
      return 'b';
    });
    await Promise.resolve();
    expect(order).toEqual(['first-start']);
    releaseFirst();
    expect(await Promise.all([first, second])).toEqual(['a', 'b']);
    expect(order).toEqual(['first-start', 'first-end', 'second-start']);
    expect(seenLockNames).toEqual([QUARANTINE_STATE_LOCK_NAME, QUARANTINE_STATE_LOCK_NAME]);
  });
});
