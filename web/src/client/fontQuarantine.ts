/**
 * Browser Mode storage for the crash-attribution font quarantine (`DA-11`).
 *
 * Local Native keeps the same state in `font-quarantine.json`. Every state transition (sentinel,
 * promotion, OOM suspicion, re-enable, remove) runs in `quire-core` through the WASM worker; this
 * module only reads and writes the raw JSON, and tracks which compile owners are still alive.
 *
 * Each compile writes its non-bundled fonts under its own owner id. The owner holds a Web Lock
 * for as long as the compile runs, so another tab can tell a live sibling from a tab that died
 * mid-compile: only owners whose lock is gone are promoted to `quarantined`.
 */
import type { FontQuarantineState } from './generated/core';
import type { QuarantinedFontEntry } from './types';

export const FONT_QUARANTINE_STORAGE_KEY = 'quire.fontQuarantine.v1';

export const OWNER_LOCK_PREFIX = 'quire-font-owner:';

export const QUARANTINE_STATE_LOCK_NAME = 'quire-font-quarantine-state';

const QUARANTINED_KEY = 'quarantined' satisfies keyof FontQuarantineState;
const IN_FLIGHT_BY_OWNER_KEY = 'in_flight_by_owner' satisfies keyof FontQuarantineState;

const EMPTY_STATE_JSON = '{}';

function defaultStorage(): Storage | null {
  try {
    const storage = (globalThis as { localStorage?: Storage }).localStorage;
    return storage ?? null;
  } catch {
    return null;
  }
}

function resolveStorage(storage: Storage | null | undefined): Storage | null {
  return storage === undefined ? defaultStorage() : storage;
}

function parseStateObject(raw: string): Record<string, unknown> | null {
  let parsed: unknown;
  try {
    parsed = JSON.parse(raw);
  } catch {
    return null;
  }
  return parsed && typeof parsed === 'object' && !Array.isArray(parsed)
    ? (parsed as Record<string, unknown>)
    : null;
}

/** The stored state JSON, or `'{}'` when it is missing, blocked, or not a JSON object. */
export function readRawFontQuarantineJson(storage?: Storage | null): string {
  const store = resolveStorage(storage);
  if (!store) return EMPTY_STATE_JSON;
  let raw: string | null;
  try {
    raw = store.getItem(FONT_QUARANTINE_STORAGE_KEY);
  } catch {
    return EMPTY_STATE_JSON;
  }
  if (!raw || !parseStateObject(raw)) return EMPTY_STATE_JSON;
  return raw;
}

/** Stores `stateJson`, removing the key for an empty state. Returns `false` when storage refused. */
export function writeRawFontQuarantineJson(stateJson: string, storage?: Storage | null): boolean {
  const store = resolveStorage(storage);
  if (!store) return false;
  const trimmed = stateJson.trim();
  try {
    if (trimmed === '' || trimmed === EMPTY_STATE_JSON) {
      store.removeItem(FONT_QUARANTINE_STORAGE_KEY);
    } else {
      store.setItem(FONT_QUARANTINE_STORAGE_KEY, stateJson);
    }
    return true;
  } catch {
    return false;
  }
}

/** The stored `quarantined` list for display, with malformed records dropped. */
export function readQuarantinedFontsFromStorage(storage?: Storage | null): QuarantinedFontEntry[] {
  const state = parseStateObject(readRawFontQuarantineJson(storage));
  const list = state?.[QUARANTINED_KEY];
  if (!Array.isArray(list)) return [];
  const out: QuarantinedFontEntry[] = [];
  for (const item of list) {
    if (!item || typeof item !== 'object') continue;
    const { digest, name, is_system_font } = item as Partial<Record<keyof QuarantinedFontEntry, unknown>>;
    if (typeof digest !== 'string' || typeof name !== 'string') continue;
    out.push({ digest, name, is_system_font: is_system_font === true });
  }
  return out;
}

/**
 * Drops the sentinels of `ownerIds` without quarantining, for a deliberate unload during a
 * compile. Runs synchronously inside `pagehide`, so it cannot reach the worker; it touches only
 * the listed owners and leaves every other tab's sentinel in place.
 */
export function abandonOwnerSentinelsInStorage(
  ownerIds: readonly string[],
  storage?: Storage | null,
): void {
  if (ownerIds.length === 0) return;
  const state = parseStateObject(readRawFontQuarantineJson(storage));
  const byOwner = state?.[IN_FLIGHT_BY_OWNER_KEY];
  if (!state || !byOwner || typeof byOwner !== 'object' || Array.isArray(byOwner)) return;
  const owners = byOwner as Record<string, unknown>;
  let changed = false;
  for (const id of ownerIds) {
    if (Object.prototype.hasOwnProperty.call(owners, id)) {
      delete owners[id];
      changed = true;
    }
  }
  if (!changed) return;
  if (Object.keys(owners).length === 0) delete state[IN_FLIGHT_BY_OWNER_KEY];
  writeRawFontQuarantineJson(JSON.stringify(state), storage);
}

interface OwnerLockManager {
  request<T>(name: string, callback: () => Promise<T>): Promise<T>;
  query?(): Promise<{ held?: Array<{ name?: string }> }>;
}

/**
 * Serializes cross-tab read-modify-write transitions on `FONT_QUARANTINE_STORAGE_KEY` through an
 * exclusive Web Lock (matching Local Native's `.font-quarantine.lock`). Falls back to direct
 * execution when Web Locks are absent or the browser denies the request.
 */
export async function withQuarantineStateLock<T>(fn: () => Promise<T>): Promise<T> {
  const locks = ownerLockManager();
  if (!locks) return fn();
  let started = false;
  try {
    return await locks.request(QUARANTINE_STATE_LOCK_NAME, () => {
      started = true;
      return fn();
    });
  } catch (error) {
    // A rejected transition may already have changed storage. Never replay it.
    if (started) throw error;
    return fn();
  }
}

function ownerLockManager(): OwnerLockManager | null {
  try {
    const locks = (globalThis as { navigator?: { locks?: OwnerLockManager } }).navigator?.locks;
    return locks && typeof locks.request === 'function' ? locks : null;
  } catch {
    return null;
  }
}

/** Owners of this tab whose compile is still running, for runtimes without Web Locks. */
const localLiveOwners = new Set<string>();
let ownerCounter = 0;

export function createCompileOwnerId(): string {
  ownerCounter += 1;
  const random =
    typeof crypto !== 'undefined' && typeof crypto.randomUUID === 'function'
      ? crypto.randomUUID()
      : `${Date.now().toString(36)}-${Math.random().toString(36).slice(2)}`;
  return `tab-${random}-${ownerCounter}`;
}

/**
 * Marks `ownerId` live until the returned release runs. Other tabs see it through a Web Lock
 * named `${OWNER_LOCK_PREFIX}${ownerId}`, which the browser also drops when the tab dies.
 */
export async function acquireCompileOwnerLock(ownerId: string): Promise<() => void> {
  localLiveOwners.add(ownerId);
  let releaseHeld: () => void = () => {};
  const locks = ownerLockManager();
  if (locks) {
    await new Promise<void>((granted) => {
      const held = new Promise<void>((resolve) => {
        releaseHeld = resolve;
      });
      try {
        locks
          .request(`${OWNER_LOCK_PREFIX}${ownerId}`, () => {
            granted();
            return held;
          })
          .catch(() => granted());
      } catch {
        granted();
      }
    });
  }
  let released = false;
  return () => {
    if (released) return;
    released = true;
    localLiveOwners.delete(ownerId);
    releaseHeld();
  };
}

/** Owner ids still alive in any tab, minus `excludeOwnerIds`. */
export async function queryLiveFontOwners(
  excludeOwnerIds?: ReadonlySet<string>,
): Promise<string[]> {
  const live = new Set(localLiveOwners);
  const locks = ownerLockManager();
  if (locks?.query) {
    try {
      const snapshot = await locks.query();
      for (const lock of snapshot.held ?? []) {
        if (typeof lock.name === 'string' && lock.name.startsWith(OWNER_LOCK_PREFIX)) {
          live.add(lock.name.slice(OWNER_LOCK_PREFIX.length));
        }
      }
    } catch {
      // Without a lock snapshot, only this tab's owners count as live.
    }
  }
  for (const id of excludeOwnerIds ?? []) live.delete(id);
  return Array.from(live).sort();
}
