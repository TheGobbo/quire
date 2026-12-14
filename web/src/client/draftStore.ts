/**
 * Document-identity Browser Storage backed by IndexedDB with per-document Web Locks.
 *
 * Each open project owns a stable `docId` and holds an exclusive non-blocking Web Lock
 * (`quire-doc:<docId>`) while live. Sibling tabs can inspect entries, download `.quire`
 * archives directly, or clone a locked document onto a fresh `docId` ("Open a copy")
 * without overwriting or deleting another tab's work.
 *
 * Committed shelf books keep a pre-edit snapshot in `draft_snapshots` while background
 * autosaves update `drafts` for reload/crash recovery, so explicit Discard restores the
 * last committed snapshot byte-for-byte while explicit Save commits the new state.
 */

import { toNonEmptyUint8Array } from './browserAssetStore';
import {
  type Shelf,
  type ShelfDeleteResult,
  type ShelfEntry,
  type ShelfListResult,
  type ShelfOpenResult,
  type ShelfReadResult,
  type ShelfSaveResult,
  sumShelfBytes,
} from './shelf';
import { type QuireClient, type SourceKind, type StructureReport } from './types';

export const DRAFT_DB_NAME = 'quire-browser-drafts';
export const MAX_BROWSER_DRAFTS = 12;
const DB_VERSION = 3;
const STORE_NAME = 'drafts';
const META_STORE_NAME = 'draft_meta';
const SNAPSHOT_STORE_NAME = 'draft_snapshots';
const ALL_STORES = [STORE_NAME, META_STORE_NAME, SNAPSHOT_STORE_NAME] as const;
const DOC_LOCK_PREFIX = 'quire-doc:';

interface StoredDocMeta {
  id: string;
  title: string;
  savedAtUnix: number;
  sizeBytes: number;
  sourceKind?: SourceKind;
}

export interface LockManagerLike {
  request?: (
    name: string,
    options: { ifAvailable?: boolean },
    callback: (lock: { name: string } | null) => Promise<void> | void,
  ) => Promise<unknown>;
  query?: () => Promise<{ held?: ReadonlyArray<{ name?: string }> }>;
}

export interface BrowserShelfEnv {
  indexedDB?: IDBFactory;
  locks?: LockManagerLike;
  window?: Pick<Window, 'addEventListener' | 'removeEventListener'>;
  nowUnix?: () => number;
  createId?: () => string;
  onActiveDocRotated?: (newDocId: string) => void;
}

export type DocLockAttempt = 'acquired' | 'held' | 'unavailable';
export type DraftDiscardResult =
  | { kind: 'restored' }
  | { kind: 'deleted' }
  | { kind: 'unchanged' }
  | { kind: 'locked_by_other_tab' }
  | { kind: 'error'; error?: unknown };

export interface BrowserDraftStore {
  list(): Promise<ShelfListResult>;
  save(
    docId: string,
    title: string,
    bytes: Uint8Array,
    sourceKind?: SourceKind,
    opts?: { autosave?: boolean },
  ): Promise<ShelfSaveResult>;
  read(docId: string): Promise<ShelfReadResult>;
  delete(docId: string): Promise<ShelfDeleteResult>;
  discardUnsaved(docId: string): Promise<DraftDiscardResult>;
  reserveNewDoc(): Promise<string>;
  startNewDoc(isStillCurrent?: () => boolean): Promise<string | null>;
  tryLockDoc(docId: string): Promise<DocLockAttempt>;
  activateDoc(docId: string, opts?: { fromStorage?: boolean }): void;
  releaseLock(docId: string): void;
  releaseActiveDoc(): void;
  getActiveDocId(): string | null;
  onActiveDocRotated(listener: (newDocId: string) => void): () => void;
  dispose(): void;
}

const activeStores = new Set<BrowserDraftStore>();

/** Releases held per-document Web Locks across all active stores (before browser storage reset). */
export function releaseAllBrowserDocLocks(): void {
  for (const store of activeStores) store.releaseActiveDoc();
}

function createBrowserDocId(): string {
  try {
    if (typeof crypto !== 'undefined' && typeof crypto.randomUUID === 'function') {
      return `doc-${crypto.randomUUID()}`;
    }
  } catch { /* fallback below */ }
  return `doc-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 10)}`;
}

const idbReq = <T>(req: IDBRequest<T>, label: string): Promise<T> =>
  new Promise((resolve, reject) => {
    req.onsuccess = () => resolve(req.result);
    req.onerror = () => reject(req.error ?? new Error(`${label} failed`));
  });

const txDone = (tx: IDBTransaction, label: string): Promise<void> =>
  new Promise((resolve, reject) => {
    tx.oncomplete = () => resolve();
    tx.onerror = () => reject(tx.error ?? new Error(`${label} failed`));
    tx.onabort = () => reject(tx.error ?? new Error(`${label} aborted`));
  });

const draftDbCache = new WeakMap<IDBFactory, Promise<IDBDatabase>>();

function isInvalidStateError(err: unknown): boolean {
  return (
    typeof err === 'object' &&
    err !== null &&
    'name' in err &&
    (err as { name?: unknown }).name === 'InvalidStateError'
  );
}

function openDraftDb(idb: IDBFactory): Promise<IDBDatabase> {
  const cached = draftDbCache.get(idb);
  if (cached) return cached;

  let req: IDBOpenDBRequest;
  try {
    req = idb.open(DRAFT_DB_NAME, DB_VERSION);
  } catch (err) {
    return Promise.reject(err);
  }

  const promise = new Promise<IDBDatabase>((resolve, reject) => {
    req.onupgradeneeded = () => {
      const target = req.result;
      for (const name of ALL_STORES) {
        if (!target.objectStoreNames.contains(name)) {
          target.createObjectStore(name, { keyPath: 'id' });
        }
      }
    };
    req.onsuccess = () => {
      const db = req.result;
      db.onversionchange = () => {
        if (draftDbCache.get(idb) === promise) draftDbCache.delete(idb);
        db.close();
      };
      db.onclose = () => {
        if (draftDbCache.get(idb) === promise) draftDbCache.delete(idb);
      };
      if (draftDbCache.get(idb) !== promise) {
        db.close();
        reject(new Error('IndexedDB connection closed while opening'));
        return;
      }
      resolve(db);
    };
    req.onblocked = () => {
      if (draftDbCache.get(idb) === promise) draftDbCache.delete(idb);
      reject(new Error('IndexedDB upgrade blocked by another tab'));
    };
    req.onerror = () => {
      if (draftDbCache.get(idb) === promise) draftDbCache.delete(idb);
      reject(req.error ?? new Error('Failed to open IndexedDB'));
    };
  });

  draftDbCache.set(idb, promise);
  return promise;
}

/** Closes and evicts any cached browser draft IndexedDB handle (for storage reset or cleanup). */
export async function closeBrowserDraftDb(idb?: IDBFactory): Promise<void> {
  const target = idb ?? (typeof indexedDB !== 'undefined' ? indexedDB : undefined);
  if (!target) return;
  const cached = draftDbCache.get(target);
  if (!cached) return;
  draftDbCache.delete(target);
  try {
    const db = await cached;
    db.close();
  } catch {
    // Failed or already closed during open.
  }
}

async function withDb<T>(
  idb: IDBFactory | undefined,
  fn: (db: IDBDatabase) => Promise<T>,
): Promise<T> {
  if (!idb) throw new Error('IndexedDB unavailable');
  const dbPromise = openDraftDb(idb);
  const db = await dbPromise;
  try {
    return await fn(db);
  } catch (err) {
    if (isInvalidStateError(err)) {
      if (draftDbCache.get(idb) === dbPromise) draftDbCache.delete(idb);
      try {
        db.close();
      } catch {
        // Already closed.
      }
      const freshDb = await openDraftDb(idb);
      return await fn(freshDb);
    }
    throw err;
  }
}

function deleteEntryStores(tx: IDBTransaction, id: string): void {
  for (const name of ALL_STORES) tx.objectStore(name).delete(id);
}

function parseDocHeader(raw: unknown): (Omit<StoredDocMeta, 'sizeBytes'> & { obj: Record<string, unknown> }) | null {
  if (!raw || typeof raw !== 'object') return null;
  const obj = raw as Record<string, unknown>;
  if (
    typeof obj.id !== 'string' || !obj.id || typeof obj.title !== 'string' ||
    typeof obj.savedAtUnix !== 'number' || !Number.isFinite(obj.savedAtUnix) || obj.savedAtUnix < 0
  ) return null;
  const sourceKind = obj.sourceKind === 'epub' || obj.sourceKind === 'pdf' ? obj.sourceKind : undefined;
  return { id: obj.id, title: obj.title, savedAtUnix: obj.savedAtUnix, ...(sourceKind ? { sourceKind } : {}), obj };
}

function parseValidMeta(raw: unknown): StoredDocMeta | null {
  const h = parseDocHeader(raw);
  if (!h || typeof h.obj.sizeBytes !== 'number' || !Number.isFinite(h.obj.sizeBytes) || h.obj.sizeBytes <= 0) return null;
  return {
    id: h.id,
    title: h.title,
    savedAtUnix: h.savedAtUnix,
    sizeBytes: h.obj.sizeBytes,
    ...(h.sourceKind ? { sourceKind: h.sourceKind } : {}),
  };
}

export function createBrowserDraftStore(env?: BrowserShelfEnv): BrowserDraftStore {
  const heldLocks = new Map<string, () => void>();
  const pendingAcquires = new Map<string, Promise<DocLockAttempt>>();
  const rotationListeners = new Set<(newDocId: string) => void>();
  // Active fresh documents created in this session and never saved, closed cleanly, or opened from storage.
  const unsavedNewDocIds = new Set<string>();
  if (env?.onActiveDocRotated) rotationListeners.add(env.onActiveDocRotated);
  let activeDocId: string | null = null;
  let hooksInstalled = false;

  const getIdb = () => (env && 'indexedDB' in env ? env.indexedDB : typeof indexedDB !== 'undefined' ? indexedDB : undefined);
  const getLocks = (): LockManagerLike | undefined =>
    env && 'locks' in env ? env.locks : typeof navigator !== 'undefined' ? (navigator.locks as LockManagerLike | undefined) : undefined;
  const getWin = () => (env && 'window' in env ? env.window : typeof window !== 'undefined' ? window : undefined);
  const nowUnix = () => (env?.nowUnix ? env.nowUnix() : Math.floor(Date.now() / 1000));
  const createId = () => (env?.createId ? env.createId() : createBrowserDocId());

  const releaseAllHeldLocks = () => {
    for (const rel of Array.from(heldLocks.values())) rel();
    heldLocks.clear();
  };

  const onPageHide = (e: Event) => { if (!(e as PageTransitionEvent).persisted) releaseAllHeldLocks(); };
  const onPageShow = (e: Event) => {
    if (!(e as PageTransitionEvent).persisted || !activeDocId || heldLocks.has(activeDocId)) return;
    const expected = activeDocId;
    void tryLockDoc(expected).then(async (outcome) => {
      if (outcome === 'held' && activeDocId === expected) {
        const nextId = await startNewDoc(() => activeDocId === expected);
        if (nextId) {
          for (const listener of rotationListeners) listener(nextId);
        }
      }
    });
  };

  const ensureUnloadHooks = () => {
    activeStores.add(instance);
    if (hooksInstalled) return;
    const win = getWin();
    if (!win) return;
    hooksInstalled = true;
    // Never release on `beforeunload`: the user may cancel the unsaved-changes prompt.
    win.addEventListener('pagehide', onPageHide);
    win.addEventListener('pageshow', onPageShow);
  };

  const tryLockDoc = (docId: string): Promise<DocLockAttempt> => {
    ensureUnloadHooks();
    if (heldLocks.has(docId)) return Promise.resolve('acquired');
    const existing = pendingAcquires.get(docId);
    if (existing) return existing;
    const locks = getLocks();
    if (!locks || typeof locks.request !== 'function') return Promise.resolve('unavailable');
    const promise = new Promise<DocLockAttempt>((resolve) => {
      let settled = false;
      const finish = (outcome: DocLockAttempt) => { if (!settled) { settled = true; resolve(outcome); } };
      let acquiredRel: (() => void) | null = null;
      try {
        locks.request!(`${DOC_LOCK_PREFIX}${docId}`, { ifAvailable: true }, (lock) => {
          if (!lock) { finish('held'); return; }
          return new Promise<void>((release) => {
            let released = false;
            const rel = () => {
              if (released) return;
              released = true;
              if (heldLocks.get(docId) === rel) heldLocks.delete(docId);
              release();
            };
            acquiredRel = rel;
            heldLocks.set(docId, rel);
            finish('acquired');
          });
        })
          .catch(() => finish('unavailable'))
          .finally(() => {
            if (acquiredRel && heldLocks.get(docId) === acquiredRel) heldLocks.delete(docId);
          });
      } catch { finish('unavailable'); }
    }).finally(() => { if (pendingAcquires.get(docId) === promise) pendingAcquires.delete(docId); });
    pendingAcquires.set(docId, promise);
    return promise;
  };

  /** Runs `fn` under an exclusive lock for `docId` (reusing our held lock if we already own it). */
  const withExclusiveDocLock = async <T>(
    docId: string,
    fn: () => Promise<T>,
  ): Promise<T | { kind: 'locked_by_other_tab' }> => {
    if (heldLocks.has(docId)) return fn();
    const locks = getLocks();
    if (!locks || typeof locks.request !== 'function') return fn();
    let invoked = false;
    let outcome: T | { kind: 'locked_by_other_tab' } = { kind: 'locked_by_other_tab' };
    try {
      await locks.request(`${DOC_LOCK_PREFIX}${docId}`, { ifAvailable: true }, async (lock) => {
        invoked = true;
        if (!lock) return;
        outcome = await fn();
      });
    } catch (err) {
      if (invoked) throw err;
      return fn();
    }
    return outcome;
  };

  /** Collects doc IDs locked by OTHER live tabs for non-mutating listing and orphan cleanup. */
  const queryOtherLockedDocIds = async (candidateIds?: Iterable<string>): Promise<Set<string>> => {
    const locked = new Set<string>();
    const locks = getLocks();
    if (!locks) return locked;
    if (typeof locks.query === 'function') {
      try {
        const state = await locks.query();
        for (const entry of state.held ?? []) {
          if (entry.name?.startsWith(DOC_LOCK_PREFIX)) {
            const id = entry.name.slice(DOC_LOCK_PREFIX.length);
            if (!heldLocks.has(id)) locked.add(id);
          }
        }
        return locked;
      } catch { /* fall back to non-blocking probes */ }
    }
    if (typeof locks.request !== 'function' || !candidateIds) return locked;
    for (const id of new Set(candidateIds)) {
      if (heldLocks.has(id)) continue;
      try {
        let isHeld = false;
        await locks.request(`${DOC_LOCK_PREFIX}${id}`, { ifAvailable: true }, (lock) => { isHeld = lock === null; });
        if (isHeld) locked.add(id);
      } catch { /* best-effort probe */ }
    }
    return locked;
  };

  const toEntry = (m: StoredDocMeta, otherLocked: ReadonlySet<string>): ShelfEntry => ({
    id: m.id,
    title: m.title,
    savedAtUnix: m.savedAtUnix,
    sizeBytes: m.sizeBytes,
    ...(m.sourceKind ? { sourceKind: m.sourceKind } : {}),
    lockState: heldLocks.has(m.id)
      ? 'this_tab'
      : otherLocked.has(m.id)
        ? 'other_tab'
        : m.id === activeDocId
          ? 'this_tab'
          : 'idle',
    checkpoints: [],
  });

  const activateDoc = (docId: string, opts?: { fromStorage?: boolean }) => {
    if (opts?.fromStorage) unsavedNewDocIds.delete(docId);
    activeDocId = docId;
    for (const [heldId, rel] of Array.from(heldLocks.entries())) {
      if (heldId !== docId) { heldLocks.delete(heldId); rel(); }
    }
  };

  const releaseLock = (docId: string) => {
    if (docId !== activeDocId) {
      const rel = heldLocks.get(docId);
      heldLocks.delete(docId);
      rel?.();
    }
  };

  const reserveNewDoc = async (): Promise<string> => {
    const nextId = createId();
    unsavedNewDocIds.add(nextId);
    await tryLockDoc(nextId);
    return nextId;
  };

  const startNewDoc = async (isStillCurrent?: () => boolean): Promise<string | null> => {
    const nextId = await reserveNewDoc();
    if (isStillCurrent && !isStillCurrent()) {
      releaseLock(nextId);
      return null;
    }
    activateDoc(nextId);
    return nextId;
  };

  const list = async (): Promise<ShelfListResult> => {
    try {
      return await withDb(getIdb(), async (db) => {
        const readTx = db.transaction([...ALL_STORES], 'readonly');
        const [rawMetas, draftKeys, snapKeys] = await Promise.all([
          idbReq(readTx.objectStore(META_STORE_NAME).getAll(), 'Draft meta read'),
          idbReq(readTx.objectStore(STORE_NAME).getAllKeys(), 'Draft key read'),
          idbReq(readTx.objectStore(SNAPSHOT_STORE_NAME).getAllKeys(), 'Snapshot key read'),
        ]);
        const validMetas: StoredDocMeta[] = [];
        const validIds = new Set<string>();
        const cleanupIds = new Set<string>();
        for (const raw of Array.isArray(rawMetas) ? rawMetas : []) {
          const parsed = parseValidMeta(raw);
          if (parsed) {
            validMetas.push(parsed);
            validIds.add(parsed.id);
          } else {
            const badId = (raw as { id?: unknown } | null)?.id;
            if (typeof badId === 'string' && badId.length > 0) cleanupIds.add(badId);
          }
        }
        // Clean orphaned bytes/snapshot rows with no metadata (including legacy pre-v2 entries).
        for (const key of [...(Array.isArray(draftKeys) ? draftKeys : []), ...(Array.isArray(snapKeys) ? snapKeys : [])]) {
          if (typeof key === 'string' && key.length > 0 && !validIds.has(key)) cleanupIds.add(key);
        }
        const otherLocked = await queryOtherLockedDocIds([...validIds, ...cleanupIds]);
        const removable = Array.from(cleanupIds).filter((id) => !otherLocked.has(id));
        if (removable.length > 0) {
          try {
            const tx = db.transaction([...ALL_STORES], 'readwrite');
            for (const id of removable) deleteEntryStores(tx, id);
            await txDone(tx, 'Orphan draft cleanup');
          } catch { /* best-effort cleanup */ }
        }
        validMetas.sort((a, b) => b.savedAtUnix - a.savedAtUnix || a.id.localeCompare(b.id));
        const entries = validMetas.map((m) => toEntry(m, otherLocked));
        return { kind: 'ok' as const, entries, usage: { count: entries.length, maxEntries: MAX_BROWSER_DRAFTS, totalBytes: sumShelfBytes(entries) } };
      });
    } catch (error) { return { kind: 'transient_error', error }; }
  };

  const save = async (
    docId: string,
    title: string,
    bytes: Uint8Array,
    sourceKind?: SourceKind,
    opts?: { autosave?: boolean },
  ): Promise<ShelfSaveResult> => {
    if (!docId || bytes.byteLength === 0) return { kind: 'error', error: new Error('Invalid draft payload') };
    try {
      ensureUnloadHooks();
      return await withExclusiveDocLock(docId, () =>
        withDb(getIdb(), async (db) => {
          const savedAtUnix = nowUnix();
          const tx = db.transaction([...ALL_STORES], 'readwrite');
          const draftStore = tx.objectStore(STORE_NAME);
          const metaStore = tx.objectStore(META_STORE_NAME);
          const snapStore = tx.objectStore(SNAPSHOT_STORE_NAME);
          const isAutosave = Boolean(opts?.autosave);
          let createdByThisAutosave = false;
          let didSave = false;
          let outcome: ShelfSaveResult = { kind: 'error' };
          const allReq = metaStore.getAll();
          allReq.onsuccess = () => {
            const validById = new Map<string, StoredDocMeta>();
            for (const raw of Array.isArray(allReq.result) ? allReq.result : []) {
              const parsed = parseValidMeta(raw);
              if (parsed) validById.set(parsed.id, parsed);
            }
            const existingMeta = validById.get(docId);
            const otherCount = validById.size - (existingMeta ? 1 : 0);
            if (!existingMeta && otherCount >= MAX_BROWSER_DRAFTS) {
              outcome = { kind: 'full', maxEntries: MAX_BROWSER_DRAFTS, count: otherCount };
              return;
            }
            createdByThisAutosave = isAutosave && !existingMeta;
            const extra = sourceKind ? { sourceKind } : {};
            const metaRow: StoredDocMeta = {
              id: docId,
              title,
              savedAtUnix,
              sizeBytes: bytes.byteLength,
              ...extra,
            };
            const writeNew = () => {
              draftStore.put({ id: docId, title, savedAtUnix, bytes, ...extra });
              metaStore.put(metaRow);
              if (!isAutosave) snapStore.delete(docId);
              didSave = true;
              outcome = { kind: 'saved', entry: toEntry(metaRow, new Set()) };
            };
            // Back up an existing committed/prior-session book once before overwriting with autosave edits.
            if (isAutosave && existingMeta && !unsavedNewDocIds.has(docId)) {
              const snapReq = snapStore.get(docId);
              snapReq.onsuccess = () => {
                if (snapReq.result !== undefined) { writeNew(); return; }
                const curDraftReq = draftStore.get(docId);
                curDraftReq.onsuccess = () => {
                  if (curDraftReq.result !== undefined) snapStore.put(curDraftReq.result);
                  writeNew();
                };
              };
            } else {
              writeNew();
            }
          };
          await txDone(tx, 'Draft save');
          if (didSave) {
            if (!isAutosave) unsavedNewDocIds.delete(docId);
            else if (createdByThisAutosave) unsavedNewDocIds.add(docId);
          }
          return outcome;
        }),
      );
    } catch (error) { return { kind: 'error', error }; }
  };

  const read = async (docId: string): Promise<ShelfReadResult> => {
    if (!docId) return { kind: 'missing' };
    try {
      return await withDb(getIdb(), async (db) => {
        const tx = db.transaction([STORE_NAME, SNAPSHOT_STORE_NAME], 'readonly');
        const [raw, snapKey] = await Promise.all([
          idbReq(tx.objectStore(STORE_NAME).get(docId), 'Draft read'),
          idbReq(tx.objectStore(SNAPSHOT_STORE_NAME).getKey(docId), 'Snapshot key read'),
        ]);
        if (raw === undefined) return { kind: 'missing' as const };
        const header = parseDocHeader(raw);
        const bytes = header ? toNonEmptyUint8Array(header.obj.bytes) : null;
        if (!header || !bytes) return { kind: 'corrupt' as const };
        return {
          kind: 'ok' as const,
          id: header.id,
          title: header.title,
          bytes,
          ...(snapKey !== undefined ? { hasUnsavedSnapshot: true } : {}),
        };
      });
    } catch (error) { return { kind: 'transient_error', error }; }
  };

  const del = async (docId: string): Promise<ShelfDeleteResult> => {
    if (!docId) return { kind: 'not_found' };
    try {
      return await withExclusiveDocLock(docId, () =>
        withDb(getIdb(), async (db) => {
          const tx = db.transaction([...ALL_STORES], 'readwrite');
          const metaStore = tx.objectStore(META_STORE_NAME);
          let existed = false;
          const getReq = metaStore.get(docId);
          getReq.onsuccess = () => {
            existed = getReq.result !== undefined;
            deleteEntryStores(tx, docId);
          };
          await txDone(tx, 'Draft delete');
          if (docId === activeDocId) unsavedNewDocIds.add(docId);
          else unsavedNewDocIds.delete(docId);
          return existed ? { kind: 'deleted' as const } : { kind: 'not_found' as const };
        }),
      );
    } catch (error) { return { kind: 'error', error }; }
  };

  const discardUnsaved = async (docId: string): Promise<DraftDiscardResult> => {
    if (!docId) return { kind: 'unchanged' };
    try {
      return await withExclusiveDocLock(docId, () =>
        withDb(getIdb(), async (db) => {
          const tx = db.transaction([...ALL_STORES], 'readwrite');
          const draftStore = tx.objectStore(STORE_NAME);
          const metaStore = tx.objectStore(META_STORE_NAME);
          const snapStore = tx.objectStore(SNAPSHOT_STORE_NAME);
          let outcome: DraftDiscardResult = { kind: 'unchanged' };
          if (unsavedNewDocIds.has(docId)) {
            const metaReq = metaStore.get(docId);
            metaReq.onsuccess = () => {
              const existed = metaReq.result !== undefined;
              deleteEntryStores(tx, docId);
              outcome = existed ? { kind: 'deleted' } : { kind: 'unchanged' };
            };
          } else {
            const snapReq = snapStore.get(docId);
            snapReq.onsuccess = () => {
              const header = parseDocHeader(snapReq.result);
              const snapBytes = header ? toNonEmptyUint8Array(header.obj.bytes) : null;
              if (header && snapBytes) {
                draftStore.put(snapReq.result);
                metaStore.put({
                  id: header.id,
                  title: header.title,
                  savedAtUnix: header.savedAtUnix,
                  sizeBytes: snapBytes.byteLength,
                  ...(header.sourceKind ? { sourceKind: header.sourceKind } : {}),
                });
                snapStore.delete(docId);
                outcome = { kind: 'restored' };
              }
            };
          }
          await txDone(tx, 'Draft discard');
          unsavedNewDocIds.delete(docId);
          return outcome;
        }),
      );
    } catch (error) { return { kind: 'error', error }; }
  };

  const instance: BrowserDraftStore = {
    list,
    save,
    read,
    delete: del,
    discardUnsaved,
    reserveNewDoc,
    startNewDoc,
    tryLockDoc,
    activateDoc,
    releaseLock,
    releaseActiveDoc: () => {
      activeDocId = null;
      unsavedNewDocIds.clear();
      releaseAllHeldLocks();
    },
    getActiveDocId: () => activeDocId,
    onActiveDocRotated: (listener) => {
      activeStores.add(instance);
      rotationListeners.add(listener);
      return () => { rotationListeners.delete(listener); };
    },
    dispose: () => {
      activeStores.delete(instance);
      rotationListeners.clear();
      unsavedNewDocIds.clear();
      activeDocId = null;
      releaseAllHeldLocks();
      if (hooksInstalled) {
        const win = getWin();
        win?.removeEventListener('pagehide', onPageHide);
        win?.removeEventListener('pageshow', onPageShow);
        hooksInstalled = false;
      }
    },
  };
  activeStores.add(instance);
  return instance;
}

function disambiguateCopyTitle(baseTitle: string, existingTitles: readonly string[]): string {
  const trimmed = baseTitle.trim() || 'Untitled';
  const taken = new Set(existingTitles.map((t) => t.trim().toLowerCase()).filter(Boolean));
  if (!taken.has(trimmed.toLowerCase())) return trimmed;
  const root = trimmed.replace(/\s+\(\d+\)$/, '').trim() || trimmed;
  let n = 2;
  while (taken.has(`${root} (${n})`.toLowerCase())) {
    n += 1;
  }
  return `${root} (${n})`;
}

export function createBrowserShelf(client: QuireClient, store: BrowserDraftStore): Shelf {
  return {
    kind: 'browser_storage',
    capabilities: { downloadEntry: true },
    list: () => store.list(),
    async save(opts) {
      const docId = opts.id ?? store.getActiveDocId() ?? (await store.startNewDoc(opts.isStillActive));
      if (!docId) return { kind: 'error', error: new Error('Project changed during save') };
      let bytes: Uint8Array;
      try {
        bytes = await client.exportProjectArchive();
      } catch (error) {
        return { kind: 'error', error };
      }
      if (opts.isStillActive && !opts.isStillActive()) return { kind: 'error', error: new Error('Project changed during save') };
      return store.save(docId, opts.title, bytes, opts.sourceKind, { autosave: false });
    },
    async load(id, opts): Promise<ShelfOpenResult> {
      const asCopy = Boolean(opts?.asCopy);
      const isLatest = opts?.isLatest;
      const targetId = asCopy ? await store.reserveNewDoc() : id;
      if (!asCopy && (await store.tryLockDoc(id)) === 'held') return { kind: 'locked_by_other_tab' };
      let committed = false;
      try {
        const loaded = await store.read(id);
        if (isLatest && !isLatest()) return { kind: 'cancelled' };
        if (loaded.kind === 'transient_error') return { kind: 'error', error: loaded.error };
        if (loaded.kind === 'corrupt') return { kind: 'corrupt' };
        if (loaded.kind !== 'ok') {
          // Remove orphaned metadata when no archive bytes exist; never delete readable/unparseable bytes.
          if (!asCopy) await store.delete(id);
          return { kind: 'unavailable' };
        }
        // Never delete stored archives on open/parse errors so the user can still download or delete explicitly.
        let report: StructureReport;
        try {
          report = await client.loadProjectArchive('draft.quire', loaded.bytes);
        } catch (error) {
          return { kind: 'error', error };
        }
        if (isLatest && !isLatest()) return { kind: 'cancelled' };
        let finalReport = report;
        if (asCopy) {
          const listed = await store.list();
          if (isLatest && !isLatest()) return { kind: 'cancelled' };
          const existingTitles =
            listed.kind === 'ok'
              ? [...listed.entries.map((e) => e.title), loaded.title]
              : [loaded.title];
          const baseTitle = (report.title || loaded.title || '').trim() || loaded.title;
          const copyTitle = disambiguateCopyTitle(baseTitle, existingTitles);
          if (copyTitle !== report.title) {
            finalReport = { ...report, title: copyTitle };
          }
        }
        store.activateDoc(targetId, { fromStorage: !asCopy });
        committed = true;
        return asCopy
          ? { kind: 'ok', id: targetId, report: finalReport, copiedFrom: id }
          : {
              kind: 'ok',
              id: targetId,
              report: finalReport,
              ...(loaded.hasUnsavedSnapshot ? { hasUnsavedSnapshot: true } : {}),
            };
      } finally {
        if (!committed) store.releaseLock(targetId);
      }
    },
    download: (id) => store.read(id),
    delete: (id) => store.delete(id),
  };
}
