/**
 * Best-effort Browser Mode draft recovery backed by IndexedDB storing portable `.quire` archive bytes.
 * Never promised as permanent storage (browsers can evict IndexedDB under disk pressure).
 *
 * Drafts are keyed per tab (via a tab ID persisted in `sessionStorage`) up to a non-destructive
 * ceiling of `MAX_BROWSER_DRAFTS` slots so sibling tabs or newly opened books never clobber an
 * un-discarded recoverable draft or a live tab's draft (`R3-06`, `R4-04`, `R4-05`). Every IndexedDB
 * row is strictly validated on read so corrupt or wrong-shape entries are ignored cleanly instead of
 * crashing startup (`R3-08`).
 */

import { toNonEmptyUint8Array } from './browserAssetStore';

export const DRAFT_DB_NAME = 'quire-browser-drafts';
const DB_VERSION = 2;
const STORE_NAME = 'drafts';
const META_STORE_NAME = 'draft_meta';
const LEGACY_ACTIVE_KEY = 'active-project';
const TAB_ID_STORAGE_KEY = 'quire.draftTabId';
const SLOT_ID_STORAGE_KEY = 'quire.draftSlotId';
const SLOT_SEQ_STORAGE_KEY = 'quire.draftSlotSeq';
export const MAX_BROWSER_DRAFTS = 12;

export interface StoredDraft {
  id: string;
  title: string;
  savedAtUnix: number;
  bytes: Uint8Array;
  tabId?: string;
}

export interface StoredDraftMeta {
  id: string;
  title: string;
  savedAtUnix: number;
  sizeBytes: number;
  tabId?: string;
  afterOom?: boolean;
}

export type LoadBrowserDraftResult =
  | { kind: 'ok'; record: StoredDraft }
  | { kind: 'missing' }
  | { kind: 'corrupt' }
  | { kind: 'transient_error'; error?: unknown };

export type LoadBrowserDraftsMetaResult =
  | { kind: 'ok'; drafts: StoredDraftMeta[] }
  | { kind: 'transient_error'; error?: unknown };

export type SaveBrowserDraftResult =
  | { kind: 'saved'; slotId: string }
  | { kind: 'full'; maxDrafts: number; liveSlotCount: number }
  | { kind: 'error'; error?: unknown };

let fallbackTabId: string | null = null;
let fallbackSlotId: string | null = null;
let fallbackSlotSeq = 0;

/**
 * Slots written or explicitly adopted by this JS session. Any pre-existing IDB row whose slot ID is
 * not in this set (for example, a draft surviving a transient boot error) is treated as un-adopted
 * so `saveBrowserDraftWithStatus` rotates to a fresh slot instead of overwriting it (`R4-04`).
 */
const ownedSlotsThisSession = new Set<string>();

let heldLockTabId: string | null = null;
let releaseHeldLock: (() => void) | null = null;
let pendingLockPromise: Promise<void> | null = null;
let unloadHooksWindow: Window | null = null;

function generateRandomId(): string {
  try {
    if (typeof crypto !== 'undefined' && typeof crypto.randomUUID === 'function') {
      return crypto.randomUUID();
    }
  } catch {
    // Fall back below.
  }
  return `${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 10)}`;
}

function safeSessionStorage(): Storage | null {
  try {
    return typeof window !== 'undefined' ? window.sessionStorage : null;
  } catch {
    return null;
  }
}

export function getBrowserDraftTabId(): string {
  const ss = safeSessionStorage();
  if (ss) {
    try {
      const existing = ss.getItem(TAB_ID_STORAGE_KEY);
      if (existing && existing.length > 0) return existing;
      const created = `tab-${generateRandomId()}`;
      ss.setItem(TAB_ID_STORAGE_KEY, created);
      return created;
    } catch {
      // Fall through to in-memory tab id.
    }
  }
  if (!fallbackTabId) {
    fallbackTabId = `tab-${generateRandomId()}`;
  }
  return fallbackTabId;
}

export function getActiveBrowserDraftSlotId(): string {
  const tabId = getBrowserDraftTabId();
  const ss = safeSessionStorage();
  if (ss) {
    try {
      const existing = ss.getItem(SLOT_ID_STORAGE_KEY);
      if (existing && existing.length > 0) return existing;
      const initial = `${tabId}:0`;
      ss.setItem(SLOT_ID_STORAGE_KEY, initial);
      return initial;
    } catch {
      // Fall through to in-memory slot id.
    }
  }
  if (!fallbackSlotId) {
    fallbackSlotId = `${tabId}:0`;
  }
  return fallbackSlotId;
}

function setActiveBrowserDraftSlot(slotId: string): void {
  if (typeof slotId !== 'string' || slotId.length === 0) return;
  fallbackSlotId = slotId;
  const ss = safeSessionStorage();
  if (ss) {
    try {
      ss.setItem(SLOT_ID_STORAGE_KEY, slotId);
    } catch {
      // Best-effort only.
    }
  }
}

function resetBrowserDraftTabIdentity(): { tabId: string; slotId: string } {
  const tabId = `tab-${generateRandomId()}`;
  const slotId = `${tabId}:0`;
  fallbackTabId = tabId;
  fallbackSlotId = slotId;
  fallbackSlotSeq = 0;
  ownedSlotsThisSession.clear();
  const ss = safeSessionStorage();
  if (ss) {
    try {
      ss.setItem(TAB_ID_STORAGE_KEY, tabId);
      ss.setItem(SLOT_ID_STORAGE_KEY, slotId);
      ss.setItem(SLOT_SEQ_STORAGE_KEY, '0');
    } catch {
      // Best-effort only.
    }
  }
  return { tabId, slotId };
}

/**
 * Marks `slotId` (or this tab's active slot) as adopted by the current session after restoring this
 * tab's own draft, so subsequent edits update that slot in place without rotating to duplicates.
 */
export function adoptBrowserDraftSlot(slotId?: string): void {
  const target = slotId && slotId.length > 0 ? slotId : getActiveBrowserDraftSlotId();
  ownedSlotsThisSession.add(target);
}

/** Releases any Web Lock currently held for this tab's draft identity (on unload or test cleanup). */
export function releaseBrowserDraftTabLock(): void {
  const release = releaseHeldLock;
  releaseHeldLock = null;
  heldLockTabId = null;
  ownedSlotsThisSession.clear();
  release?.();
}

function installDraftTabUnloadHooks(): void {
  if (typeof window === 'undefined' || unloadHooksWindow === window) return;
  unloadHooksWindow = window;
  // Never release on `beforeunload` because the user can cancel the unsaved-changes prompt (`R3B-14`).
  // Release only on non-persisted `pagehide`; browsers also auto-release Web Locks on document termination.
  window.addEventListener('pagehide', (e) => {
    if (!e.persisted) {
      releaseBrowserDraftTabLock();
    }
  });
  window.addEventListener('pageshow', (e) => {
    if (e.persisted) {
      void ensureBrowserDraftTabLock();
    }
  });
}

const TAB_LOCK_PREFIX = 'quire-draft-tab:';

function slotOwnerTabId(slotKey: string, metaTabId?: string): string | null {
  if (metaTabId && metaTabId.length > 0) return metaTabId;
  if (slotKey === LEGACY_ACTIVE_KEY) return null;
  const colon = slotKey.lastIndexOf(':');
  return colon > 0 ? slotKey.slice(0, colon) : null;
}

function isOwnedByAnotherLiveTab(
  slotKey: string,
  metaTabId: string | undefined,
  selfTabId: string,
  liveLockedTabIds: ReadonlySet<string>,
): boolean {
  const owner = slotOwnerTabId(slotKey, metaTabId);
  if (!owner) return false;
  if (owner === selfTabId || owner === heldLockTabId) return false;
  return liveLockedTabIds.has(owner);
}

/**
 * Collects tab IDs currently holding a draft Web Lock BEFORE opening a `readwrite` IndexedDB
 * transaction (`R4-05`). Uses `navigator.locks.query()` in one call when available, falling back
 * to non-blocking `ifAvailable` probes over a separate readonly scan when `query()` is absent.
 */
async function getLiveLockedTabIds(db: IDBDatabase, selfTabId: string): Promise<Set<string>> {
  const live = new Set<string>([selfTabId]);
  if (heldLockTabId) live.add(heldLockTabId);
  if (typeof navigator === 'undefined' || !navigator.locks) {
    return live;
  }
  if (typeof navigator.locks.query === 'function') {
    try {
      const state = await navigator.locks.query();
      for (const entry of state.held ?? []) {
        if (entry.name && entry.name.startsWith(TAB_LOCK_PREFIX)) {
          live.add(entry.name.slice(TAB_LOCK_PREFIX.length));
        }
      }
      return live;
    } catch {
      // Fall through to non-blocking per-owner probes below.
    }
  }
  if (typeof navigator.locks.request !== 'function') {
    return live;
  }
  try {
    const rawMetas = await new Promise<unknown[]>((resolve, reject) => {
      const tx = db.transaction(META_STORE_NAME, 'readonly');
      const req = tx.objectStore(META_STORE_NAME).getAll();
      req.onsuccess = () => resolve(Array.isArray(req.result) ? req.result : []);
      req.onerror = () => reject(req.error ?? new Error('Draft meta read failed'));
      tx.onabort = () => reject(tx.error ?? new Error('Draft meta read aborted'));
    });
    const candidateTabs = new Set<string>();
    for (const raw of rawMetas) {
      const parsed = parseValidDraftMeta(raw);
      const owner = parsed
        ? slotOwnerTabId(parsed.id, parsed.tabId)
        : typeof (raw as { id?: unknown } | null)?.id === 'string'
          ? slotOwnerTabId((raw as { id: string }).id)
          : null;
      if (owner && !live.has(owner)) {
        candidateTabs.add(owner);
      }
    }
    for (const owner of candidateTabs) {
      try {
        let locked = false;
        await navigator.locks.request(`${TAB_LOCK_PREFIX}${owner}`, { ifAvailable: true }, (lock) => {
          locked = lock === null;
        });
        if (locked) live.add(owner);
      } catch {
        // Best-effort probe only.
      }
    }
  } catch {
    // Best-effort probe only.
  }
  return live;
}

/**
 * Non-blocking probe checking whether another live browser tab currently holds the Web Lock
 * owning `slotKey` (`R3B-04`, `R3B-07`). Returns `false` for this tab's own slots, legacy v1
 * slots, or environments without Web Locks.
 */
export async function isDraftSlotLockedByAnotherTab(
  slotKey: string,
  metaTabId?: string,
): Promise<boolean> {
  const ownerTabId = slotOwnerTabId(slotKey, metaTabId);
  if (!ownerTabId) return false;
  if (ownerTabId === heldLockTabId || ownerTabId === getBrowserDraftTabId()) {
    return false;
  }
  if (typeof navigator === 'undefined' || !navigator.locks) {
    return false;
  }
  const lockName = `quire-draft-tab:${ownerTabId}`;
  if (typeof navigator.locks.query === 'function') {
    try {
      const state = await navigator.locks.query();
      return Boolean(state.held?.some((entry) => entry.name === lockName));
    } catch {
      // Fall through to non-blocking `request({ ifAvailable: true })`.
    }
  }
  if (typeof navigator.locks.request !== 'function') {
    return false;
  }
  try {
    let locked = false;
    await navigator.locks.request(lockName, { ifAvailable: true }, (lock) => {
      locked = lock === null;
    });
    return locked;
  } catch {
    return false;
  }
}

type TabLockAttempt = 'acquired' | 'held' | 'unavailable';

function tryAcquireDraftTabLock(candidateTabId: string): Promise<TabLockAttempt> {
  if (
    typeof navigator === 'undefined' ||
    !navigator.locks ||
    typeof navigator.locks.request !== 'function'
  ) {
    return Promise.resolve('unavailable');
  }
  return new Promise<TabLockAttempt>((resolve) => {
    let settled = false;
    const finish = (outcome: TabLockAttempt) => {
      if (!settled) {
        settled = true;
        resolve(outcome);
      }
    };
    try {
      const req = navigator.locks.request(
        `quire-draft-tab:${candidateTabId}`,
        { ifAvailable: true },
        (lock) => {
          if (!lock) {
            finish('held');
            return;
          }
          return new Promise<void>((release) => {
            releaseHeldLock = () => {
              releaseHeldLock = null;
              heldLockTabId = null;
              release();
            };
            heldLockTabId = candidateTabId;
            finish('acquired');
          });
        },
      );
      req.catch(() => finish('unavailable'));
    } catch {
      finish('unavailable');
    }
  });
}

/**
 * Claims exclusive ownership of this tab's `tabId` using a non-blocking Web Lock (`R3A-08`).
 * When a browser tab is duplicated, `sessionStorage` is copied verbatim so both tabs start with
 * the same `tabId` and `slotId`; detecting an already-held lock immediately mints a fresh unique
 * `tabId` and `slotId` for the duplicate tab so the two tabs never overwrite each other's drafts.
 */
export function ensureBrowserDraftTabLock(): Promise<void> {
  if (
    typeof navigator === 'undefined' ||
    !navigator.locks ||
    typeof navigator.locks.request !== 'function'
  ) {
    return Promise.resolve();
  }
  installDraftTabUnloadHooks();
  const currentTabId = getBrowserDraftTabId();
  if (heldLockTabId === currentTabId && releaseHeldLock !== null) {
    return Promise.resolve();
  }
  if (pendingLockPromise) {
    return pendingLockPromise;
  }
  const run = (async () => {
    if (releaseHeldLock !== null && heldLockTabId !== currentTabId) {
      releaseBrowserDraftTabLock();
    }
    const outcome = await tryAcquireDraftTabLock(currentTabId);
    if (outcome === 'held') {
      const { tabId: freshTabId } = resetBrowserDraftTabIdentity();
      await tryAcquireDraftTabLock(freshTabId);
    }
  })().finally(() => {
    pendingLockPromise = null;
  });
  pendingLockPromise = run;
  return run;
}

export function allocateFreshBrowserDraftSlot(): string {
  const tabId = getBrowserDraftTabId();
  const ss = safeSessionStorage();
  let nextSeq = ++fallbackSlotSeq;
  if (ss) {
    try {
      const raw = Number(ss.getItem(SLOT_SEQ_STORAGE_KEY) ?? '0');
      const base = Number.isFinite(raw) && raw >= 0 ? Math.floor(raw) : 0;
      nextSeq = Math.max(base + 1, nextSeq);
      ss.setItem(SLOT_SEQ_STORAGE_KEY, String(nextSeq));
    } catch {
      // Use in-memory sequence.
    }
  }
  const slotId = `${tabId}:${nextSeq}`;
  setActiveBrowserDraftSlot(slotId);
  return slotId;
}

function parseValidDraftMeta(raw: unknown): StoredDraftMeta | null {
  if (!raw || typeof raw !== 'object') return null;
  const obj = raw as Record<string, unknown>;
  if (typeof obj.id !== 'string' || obj.id.length === 0) return null;
  if (typeof obj.title !== 'string') return null;
  if (
    typeof obj.savedAtUnix !== 'number' ||
    !Number.isFinite(obj.savedAtUnix) ||
    obj.savedAtUnix < 0
  ) {
    return null;
  }
  if (typeof obj.sizeBytes !== 'number' || !Number.isFinite(obj.sizeBytes) || obj.sizeBytes <= 0) {
    return null;
  }
  const tabId = typeof obj.tabId === 'string' && obj.tabId.length > 0 ? obj.tabId : undefined;
  return {
    id: obj.id,
    title: obj.title,
    savedAtUnix: obj.savedAtUnix,
    sizeBytes: obj.sizeBytes,
    ...(tabId ? { tabId } : {}),
  };
}

function parseValidDraftRecord(raw: unknown): StoredDraft | null {
  if (!raw || typeof raw !== 'object') return null;
  const obj = raw as Record<string, unknown>;
  if (typeof obj.id !== 'string' || obj.id.length === 0) return null;
  if (typeof obj.title !== 'string') return null;
  if (
    typeof obj.savedAtUnix !== 'number' ||
    !Number.isFinite(obj.savedAtUnix) ||
    obj.savedAtUnix < 0
  ) {
    return null;
  }
  const bytes = toNonEmptyUint8Array(obj.bytes);
  if (!bytes) return null;
  const tabId = typeof obj.tabId === 'string' && obj.tabId.length > 0 ? obj.tabId : undefined;
  return {
    id: obj.id,
    title: obj.title,
    savedAtUnix: obj.savedAtUnix,
    bytes,
    ...(tabId ? { tabId } : {}),
  };
}

function draftPriority(meta: StoredDraftMeta, tabId: string, activeSlotId: string): number {
  if (meta.id === activeSlotId) return 0;
  if (meta.tabId === tabId || meta.id.startsWith(`${tabId}:`)) return 1;
  if (meta.id === LEGACY_ACTIVE_KEY) return 2;
  return 3;
}

function openDb(): Promise<IDBDatabase> {
  return new Promise((resolve, reject) => {
    if (typeof indexedDB === 'undefined') {
      reject(new Error('IndexedDB unavailable'));
      return;
    }
    const req = indexedDB.open(DRAFT_DB_NAME, DB_VERSION);
    req.onupgradeneeded = () => {
      const db = req.result;
      if (!db.objectStoreNames.contains(STORE_NAME)) {
        db.createObjectStore(STORE_NAME, { keyPath: 'id' });
      }
      if (!db.objectStoreNames.contains(META_STORE_NAME)) {
        db.createObjectStore(META_STORE_NAME, { keyPath: 'id' });
      }
    };
    req.onsuccess = () => {
      const db = req.result;
      db.onversionchange = () => db.close();
      resolve(db);
    };
    req.onblocked = () => reject(new Error('IndexedDB upgrade blocked by another tab'));
    req.onerror = () => reject(req.error ?? new Error('Failed to open IndexedDB'));
  });
}

export async function saveBrowserDraftWithStatus(
  title: string,
  archiveBytes: Uint8Array,
  retireSlotId?: string,
): Promise<SaveBrowserDraftResult> {
  try {
    await ensureBrowserDraftTabLock();
    const db = await openDb();
    try {
      const tabId = getBrowserDraftTabId();
      const liveLockedTabIds = await getLiveLockedTabIds(db, tabId);
      const savedAtUnix = Math.floor(Date.now() / 1000);
      const outcome = await new Promise<SaveBrowserDraftResult>((resolve, reject) => {
        const tx = db.transaction([STORE_NAME, META_STORE_NAME], 'readwrite');
        const draftStore = tx.objectStore(STORE_NAME);
        const metaStore = tx.objectStore(META_STORE_NAME);
        let pendingOutcome: SaveBrowserDraftResult = { kind: 'error' };
        let writtenSlotId: string | null = null;
        const allReq = metaStore.getAll();
        allReq.onsuccess = () => {
          const existing = (Array.isArray(allReq.result) ? allReq.result : []) as unknown[];
          const validById = new Map<string, StoredDraftMeta>();
          const corruptKeys: string[] = [];
          for (const raw of existing) {
            const parsed = parseValidDraftMeta(raw);
            if (!parsed) {
              const maybeId = (raw as { id?: unknown } | null)?.id;
              if (typeof maybeId === 'string' && maybeId.length > 0) {
                corruptKeys.push(maybeId);
              }
              continue;
            }
            validById.set(parsed.id, parsed);
          }

          for (const badKey of corruptKeys) {
            if (!isOwnedByAnotherLiveTab(badKey, undefined, tabId, liveLockedTabIds)) {
              metaStore.delete(badKey);
              draftStore.delete(badKey);
            }
          }

          // Guard against overwriting an un-adopted prior-session draft or a foreign tab's slot
          // if a caller skipped slot rotation (e.g. after a transient boot discovery failure, R4-04).
          let slotId = getActiveBrowserDraftSlotId();
          const existingAtTarget = validById.get(slotId);
          const occupiedByUnadoptedOrForeign =
            existingAtTarget !== undefined &&
            slotId !== retireSlotId &&
            (!ownedSlotsThisSession.has(slotId) ||
              (existingAtTarget.tabId !== undefined && existingAtTarget.tabId !== tabId));
          if (occupiedByUnadoptedOrForeign) {
            do {
              slotId = allocateFreshBrowserDraftSlot();
            } while (validById.has(slotId));
          }

          // Never retire a slot currently held by another live tab (R3B-04, R4-05).
          const retireMeta = retireSlotId ? validById.get(retireSlotId) : undefined;
          const effectiveRetireSlotId =
            retireSlotId &&
            retireSlotId !== slotId &&
            !isOwnedByAnotherLiveTab(retireSlotId, retireMeta?.tabId, tabId, liveLockedTabIds)
              ? retireSlotId
              : undefined;

          const otherValid: StoredDraftMeta[] = [];
          for (const meta of validById.values()) {
            if (meta.id !== slotId && meta.id !== effectiveRetireSlotId) {
              otherValid.push(meta);
            }
          }

          // Never silently delete live tabs' drafts or un-discarded recoverable drafts (R4-05).
          // Updating an already-owned slot or handing off an unlocked source slot stays within
          // MAX_BROWSER_DRAFTS; only adding a brand-new slot past capacity reports `full`.
          if (otherValid.length >= MAX_BROWSER_DRAFTS) {
            let liveSlotCount = 0;
            for (const meta of otherValid) {
              if (isOwnedByAnotherLiveTab(meta.id, meta.tabId, tabId, liveLockedTabIds)) {
                liveSlotCount += 1;
              }
            }
            pendingOutcome = { kind: 'full', maxDrafts: MAX_BROWSER_DRAFTS, liveSlotCount };
            return;
          }

          // Atomically retire a handed-off source slot in the same transaction so restoring a draft
          // at capacity never exceeds MAX_BROWSER_DRAFTS or drops an unrelated slot (`R3C-03`).
          if (effectiveRetireSlotId) {
            metaStore.delete(effectiveRetireSlotId);
            draftStore.delete(effectiveRetireSlotId);
          }

          draftStore.put({
            id: slotId,
            title,
            savedAtUnix,
            bytes: archiveBytes,
            tabId,
          } satisfies StoredDraft);
          metaStore.put({
            id: slotId,
            title,
            savedAtUnix,
            sizeBytes: archiveBytes.byteLength,
            tabId,
          } satisfies StoredDraftMeta);
          writtenSlotId = slotId;
          pendingOutcome = { kind: 'saved', slotId };
        };
        tx.oncomplete = () => {
          if (writtenSlotId) {
            ownedSlotsThisSession.add(writtenSlotId);
          }
          resolve(pendingOutcome);
        };
        tx.onerror = () => reject(tx.error ?? new Error('Draft save failed'));
        tx.onabort = () => reject(tx.error ?? new Error('Draft save aborted'));
      });
      return outcome;
    } finally {
      db.close();
    }
  } catch (error) {
    // Best-effort only; never crash user workflows on quota/private-mode errors.
    return { kind: 'error', error };
  }
}

export async function saveBrowserDraft(
  title: string,
  archiveBytes: Uint8Array,
  retireSlotId?: string,
): Promise<boolean> {
  const res = await saveBrowserDraftWithStatus(title, archiveBytes, retireSlotId);
  return res.kind === 'saved';
}

export async function loadBrowserDraft(id?: string): Promise<LoadBrowserDraftResult> {
  try {
    const db = await openDb();
    try {
      const targetId = id && id.length > 0 ? id : getActiveBrowserDraftSlotId();
      const readRawByKey = (key: string) =>
        new Promise<unknown>((resolve, reject) => {
          const tx = db.transaction(STORE_NAME, 'readonly');
          const req = tx.objectStore(STORE_NAME).get(key);
          req.onsuccess = () => resolve(req.result);
          req.onerror = () => reject(req.error ?? new Error('Draft read failed'));
          tx.onabort = () => reject(tx.error ?? new Error('Draft read aborted'));
        });
      const primaryRaw = await readRawByKey(targetId);
      if (primaryRaw !== undefined) {
        const parsed = parseValidDraftRecord(primaryRaw);
        return parsed ? { kind: 'ok', record: parsed } : { kind: 'corrupt' };
      }
      if (!id && targetId !== LEGACY_ACTIVE_KEY) {
        const legacyRaw = await readRawByKey(LEGACY_ACTIVE_KEY);
        if (legacyRaw !== undefined) {
          const parsed = parseValidDraftRecord(legacyRaw);
          return parsed ? { kind: 'ok', record: parsed } : { kind: 'corrupt' };
        }
      }
      return { kind: 'missing' };
    } finally {
      db.close();
    }
  } catch (error) {
    return { kind: 'transient_error', error };
  }
}

/**
 * Reads lightweight metadata for all valid recoverable drafts, distinguishing a genuinely empty
 * draft store from a transient IndexedDB failure so callers do not overwrite undiscovered drafts
 * when storage recovers (`R4-04`). Drafts owned by the active tab are ordered first.
 */
export async function loadBrowserDraftsMetaResult(
  afterOom = false,
): Promise<LoadBrowserDraftsMetaResult> {
  try {
    await ensureBrowserDraftTabLock();
    const db = await openDb();
    try {
      const rawMetas = await new Promise<unknown[]>((resolve, reject) => {
        const tx = db.transaction(META_STORE_NAME, 'readonly');
        const req = tx.objectStore(META_STORE_NAME).getAll();
        req.onsuccess = () => resolve(Array.isArray(req.result) ? req.result : []);
        req.onerror = () => reject(req.error ?? new Error('Draft meta read failed'));
        tx.onabort = () => reject(tx.error ?? new Error('Draft meta read aborted'));
      });

      const validMetas: StoredDraftMeta[] = [];
      const seenIds = new Set<string>();
      const corruptMetaKeys: string[] = [];
      for (const raw of rawMetas) {
        const parsed = parseValidDraftMeta(raw);
        if (parsed) {
          seenIds.add(parsed.id);
          validMetas.push(parsed);
        } else {
          const maybeId = (raw as { id?: unknown } | null)?.id;
          if (typeof maybeId === 'string' && maybeId.length > 0) {
            corruptMetaKeys.push(maybeId);
          }
        }
      }

      if (corruptMetaKeys.length > 0) {
        try {
          const selfTabId = getBrowserDraftTabId();
          const liveLockedTabIds = await getLiveLockedTabIds(db, selfTabId);
          const removable = corruptMetaKeys.filter(
            (key) => !isOwnedByAnotherLiveTab(key, undefined, selfTabId, liveLockedTabIds),
          );
          if (removable.length > 0) {
            await new Promise<void>((resolve, reject) => {
              const tx = db.transaction([STORE_NAME, META_STORE_NAME], 'readwrite');
              const draftStore = tx.objectStore(STORE_NAME);
              const metaStore = tx.objectStore(META_STORE_NAME);
              for (const key of removable) {
                metaStore.delete(key);
                draftStore.delete(key);
              }
              tx.oncomplete = () => resolve();
              tx.onerror = () => reject(tx.error ?? new Error('Corrupt draft cleanup failed'));
              tx.onabort = () => reject(tx.error ?? new Error('Corrupt draft cleanup aborted'));
            });
          }
        } catch {
          // Best-effort cleanup only.
        }
      }

      // Check for a legacy v1 `'active-project'` draft written before `draft_meta` existed
      // without reading bytes unless the key actually exists and has no meta row yet.
      if (!seenIds.has(LEGACY_ACTIVE_KEY) && !corruptMetaKeys.includes(LEGACY_ACTIVE_KEY)) {
        const hasLegacy = await new Promise<boolean>((resolve, reject) => {
          const tx = db.transaction(STORE_NAME, 'readonly');
          const req = tx.objectStore(STORE_NAME).count(LEGACY_ACTIVE_KEY);
          req.onsuccess = () => resolve(req.result > 0);
          req.onerror = () => reject(req.error ?? new Error('Draft count failed'));
          tx.onabort = () => reject(tx.error ?? new Error('Draft count aborted'));
        });
        if (hasLegacy) {
          const migrated = await new Promise<StoredDraftMeta | null>((resolve, reject) => {
            const tx = db.transaction([STORE_NAME, META_STORE_NAME], 'readwrite');
            const metaStore = tx.objectStore(META_STORE_NAME);
            const draftStore = tx.objectStore(STORE_NAME);
            let result: StoredDraftMeta | null = null;
            const metaReq = metaStore.get(LEGACY_ACTIVE_KEY);
            metaReq.onsuccess = () => {
              const existingMeta = parseValidDraftMeta(metaReq.result);
              if (existingMeta) {
                result = existingMeta;
                return;
              }
              const recReq = draftStore.get(LEGACY_ACTIVE_KEY);
              recReq.onsuccess = () => {
                const record = parseValidDraftRecord(recReq.result);
                if (!record) {
                  draftStore.delete(LEGACY_ACTIVE_KEY);
                  metaStore.delete(LEGACY_ACTIVE_KEY);
                  result = null;
                  return;
                }
                const nextMeta: StoredDraftMeta = {
                  id: record.id,
                  title: record.title,
                  savedAtUnix: record.savedAtUnix,
                  sizeBytes: record.bytes.byteLength,
                };
                metaStore.put(nextMeta);
                result = nextMeta;
              };
            };
            tx.oncomplete = () => resolve(result);
            tx.onerror = () => reject(tx.error ?? new Error('Draft meta backfill failed'));
            tx.onabort = () => reject(tx.error ?? new Error('Draft meta backfill aborted'));
          });
          if (migrated) {
            validMetas.push(migrated);
          }
        }
      }

      const tabId = getBrowserDraftTabId();
      const activeSlotId = getActiveBrowserDraftSlotId();
      validMetas.sort((a, b) => {
        const pa = draftPriority(a, tabId, activeSlotId);
        const pb = draftPriority(b, tabId, activeSlotId);
        if (pa !== pb) return pa - pb;
        return b.savedAtUnix - a.savedAtUnix;
      });

      return {
        kind: 'ok',
        drafts: validMetas.map((meta, idx) => ({
          ...meta,
          afterOom: afterOom && idx === 0,
        })),
      };
    } finally {
      db.close();
    }
  } catch (error) {
    return { kind: 'transient_error', error };
  }
}

/**
 * Reads only lightweight metadata for all valid recoverable drafts so startup/recovery never loads
 * multi-MB `.quire` buffers into RAM. Drafts owned by the active tab are ordered first.
 */
export async function loadBrowserDraftsMeta(afterOom = false): Promise<StoredDraftMeta[]> {
  const res = await loadBrowserDraftsMetaResult(afterOom);
  return res.kind === 'ok' ? res.drafts : [];
}

/** Reads lightweight metadata for the highest-priority recoverable draft for this tab. */
export async function loadBrowserDraftMeta(afterOom = false): Promise<StoredDraftMeta | null> {
  const drafts = await loadBrowserDraftsMeta(afterOom);
  return drafts[0] ?? null;
}

export async function clearBrowserDraft(id?: string): Promise<void> {
  try {
    const db = await openDb();
    try {
      const targetId = id && id.length > 0 ? id : getActiveBrowserDraftSlotId();
      await new Promise<void>((resolve, reject) => {
        const tx = db.transaction([STORE_NAME, META_STORE_NAME], 'readwrite');
        tx.objectStore(STORE_NAME).delete(targetId);
        tx.objectStore(META_STORE_NAME).delete(targetId);
        tx.oncomplete = () => resolve();
        tx.onerror = () => reject(tx.error ?? new Error('Draft clear failed'));
        tx.onabort = () => reject(tx.error ?? new Error('Draft clear aborted'));
      });
      ownedSlotsThisSession.delete(targetId);
    } finally {
      db.close();
    }
  } catch {
    // Best-effort only.
  }
}
