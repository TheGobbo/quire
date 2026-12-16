/**
 * Test-only in-memory IndexedDB and Web Lock coordinator for Browser Storage suites.
 *
 * Several `createBrowserDraftStore` instances (one per simulated tab) share one
 * `VirtualIndexedDb` and one `VirtualLockCoordinator`, so multi-tab behavior runs against the
 * real store code instead of method mocks. Every async step uses microtasks only, so suites that
 * install fake timers still settle with `settle()`.
 *
 * Transactions run one at a time in creation order. Real IndexedDB may run read-only
 * transactions in parallel, but a serial schedule is one of the schedules it allows, and it keeps
 * read-modify-write transactions atomic the way real readwrite scopes are.
 */

import type { BrowserShelfEnv, LockManagerLike } from './draftStore';

type Row = Record<string, unknown> & { id: string };
type Handler = ((this: unknown, ev: unknown) => void) | null;
export type IdbFaultOp = 'open' | 'getAll' | 'get' | 'put' | 'delete';
export type IdbFaultMode = 'throw' | 'error';

const realSetImmediate = globalThis.setImmediate;

/** Drains every pending microtask, including chains longer than a fixed `await` count. */
export function settle(): Promise<void> {
  return new Promise((resolve) => realSetImmediate(resolve));
}

class VirtualRequest<T> {
  result: T | undefined;
  error: DOMException | null = null;
  onsuccess: Handler = null;
  onerror: Handler = null;
  onupgradeneeded: Handler = null;
  onblocked: Handler = null;
}

class VirtualTransaction {
  oncomplete: Handler = null;
  onerror: Handler = null;
  onabort: Handler = null;
  error: DOMException | null = null;
  private readonly queued: Array<() => void> = [];
  private started = false;
  private finished = false;
  private pending = 0;
  private working = new Map<string, Map<string, Row>>();

  constructor(
    private readonly idb: VirtualIndexedDb,
    private readonly scope: readonly string[],
    readonly mode: IDBTransactionMode,
  ) {}

  start(): void {
    this.started = true;
    for (const name of this.scope) this.working.set(name, new Map(this.idb.committed(name)));
    const work = this.queued.splice(0);
    for (const run of work) run();
    this.maybeComplete();
  }

  objectStore(name: string) {
    if (!this.scope.includes(name)) throw new DOMException(`Store ${name} not in scope`, 'NotFoundError');
    const issue = <T>(op: IdbFaultOp, compute: () => T): VirtualRequest<T> => {
      const fault = this.idb.takeFault(op);
      if (fault === 'throw') throw new DOMException(`Simulated ${op} failure`, 'UnknownError');
      const req = new VirtualRequest<T>();
      this.pending += 1;
      const run = () =>
        queueMicrotask(() => {
          if (this.finished) return;
          if (fault === 'error') {
            req.error = new DOMException(`Simulated ${op} failure`, 'UnknownError');
            req.onerror?.call(req, {});
            this.abort(req.error);
            return;
          }
          try {
            req.result = compute();
          } catch (err) {
            req.error = err instanceof DOMException ? err : new DOMException(String(err), 'DataError');
            req.onerror?.call(req, {});
            this.abort(req.error);
            return;
          }
          req.onsuccess?.call(req, {});
          this.pending -= 1;
          this.maybeComplete();
        });
      if (this.started) run();
      else this.queued.push(run);
      return req;
    };
    const rows = () => this.working.get(name)!;
    const writable = () => {
      if (this.mode !== 'readwrite') throw new DOMException('Read-only transaction', 'ReadOnlyError');
    };
    return {
      getAll: () => issue('getAll', () => Array.from(rows().values(), (r) => structuredClone(r))),
      getAllKeys: () => issue('getAll', () => Array.from(rows().keys())),
      get: (key: string) =>
        issue('get', () => {
          const row = rows().get(key);
          return row === undefined ? undefined : structuredClone(row);
        }),
      getKey: (key: string) => issue('get', () => (rows().has(key) ? key : undefined)),
      put: (value: Row) => {
        writable();
        return issue('put', () => {
          const key = value[this.idb.keyPaths.get(name) ?? 'id'];
          if (typeof key !== 'string') throw new DOMException('Invalid key', 'DataError');
          rows().set(key, structuredClone(value));
          return key;
        });
      },
      delete: (key: string) => {
        writable();
        return issue('delete', () => {
          rows().delete(key);
          return undefined;
        });
      },
    };
  }

  private maybeComplete(): void {
    queueMicrotask(() => {
      if (this.finished || this.pending > 0) return;
      this.finished = true;
      if (this.mode === 'readwrite') {
        for (const [name, rows] of this.working) this.idb.commit(name, rows);
      }
      this.oncomplete?.call(this, {});
      this.idb.transactionDone(this);
    });
  }

  abort(error = new DOMException('Transaction aborted', 'AbortError')): void {
    if (this.finished) return;
    this.finished = true;
    this.error = error;
    this.onerror?.call(this, {});
    this.onabort?.call(this, {});
    this.idb.transactionDone(this);
  }
}

/** Shared in-memory IndexedDB with the subset of `IDBFactory` the draft store uses. */
export class VirtualIndexedDb {
  readonly keyPaths = new Map<string, string>();
  private readonly stores = new Map<string, Map<string, Row>>();
  private version = 0;
  private readonly faults: Array<{ op: IdbFaultOp; mode: IdbFaultMode }> = [];
  private readonly txQueue: VirtualTransaction[] = [];
  /** True while every operation fails, as when the browser blocks storage for a while. */
  outage: IdbFaultMode | null = null;

  /** Makes the next `op` fail once. */
  failNext(op: IdbFaultOp, mode: IdbFaultMode = 'throw'): void {
    this.faults.push({ op, mode });
  }

  takeFault(op: IdbFaultOp): IdbFaultMode | null {
    if (this.outage) return this.outage;
    const idx = this.faults.findIndex((f) => f.op === op);
    if (idx < 0) return null;
    return this.faults.splice(idx, 1)[0]!.mode;
  }

  committed(name: string): Map<string, Row> {
    return this.stores.get(name) ?? new Map();
  }

  commit(name: string, rows: Map<string, Row>): void {
    this.stores.set(name, rows);
  }

  /** Reads committed rows (for assertions). */
  rows(name: 'drafts' | 'draft_meta' | 'draft_snapshots'): Map<string, Row> {
    return new Map(this.committed(name));
  }

  ids(name: 'drafts' | 'draft_meta' | 'draft_snapshots' = 'draft_meta'): string[] {
    return Array.from(this.committed(name).keys()).sort();
  }

  /** Writes a raw row outside any transaction (for seeding legacy or corrupt rows). */
  seedRaw(name: 'drafts' | 'draft_meta' | 'draft_snapshots', row: Row): void {
    if (!this.stores.has(name)) this.stores.set(name, new Map());
    this.stores.get(name)!.set(row.id, structuredClone(row));
  }

  /** Seeds a valid entry in both stores. */
  seedEntry(
    id: string,
    title: string,
    bytes: Uint8Array,
    savedAtUnix = 1_700_000_000,
    sourceKind?: 'epub' | 'pdf',
  ): void {
    const extra = sourceKind ? { sourceKind } : {};
    this.seedRaw('drafts', { id, title, savedAtUnix, bytes, ...extra });
    this.seedRaw('draft_meta', { id, title, savedAtUnix, sizeBytes: bytes.byteLength, ...extra });
  }

  transactionDone(tx: VirtualTransaction): void {
    const idx = this.txQueue.indexOf(tx);
    if (idx >= 0) this.txQueue.splice(idx, 1);
    if (idx === 0) this.txQueue[0]?.start();
  }

  readonly factory = {
    open: (_name: string, version?: number) => {
      const fault = this.takeFault('open');
      if (fault === 'throw') throw new DOMException('Connection to Indexed Database server lost', 'UnknownError');
      const req = new VirtualRequest<unknown>();
      queueMicrotask(() => {
        if (fault === 'error') {
          req.error = new DOMException('Simulated open failure', 'UnknownError');
          req.onerror?.call(req, {});
          return;
        }
        const db = {
          onversionchange: null as Handler,
          objectStoreNames: { contains: (n: string) => this.stores.has(n) },
          createObjectStore: (n: string, options: { keyPath: string }) => {
            this.keyPaths.set(n, options.keyPath);
            if (!this.stores.has(n)) this.stores.set(n, new Map());
            return {};
          },
          transaction: (names: string | string[], mode: IDBTransactionMode = 'readonly') => {
            const scope = Array.isArray(names) ? names : [names];
            for (const n of scope) {
              if (!this.stores.has(n)) throw new DOMException(`No store ${n}`, 'NotFoundError');
            }
            const tx = new VirtualTransaction(this, scope, mode);
            this.txQueue.push(tx);
            if (this.txQueue.length === 1) queueMicrotask(() => tx.start());
            return tx;
          },
          close: () => {},
        };
        req.result = db;
        const target = version ?? Math.max(1, this.version);
        if (target > this.version) {
          this.version = target;
          req.onupgradeneeded?.call(req, {});
        }
        req.onsuccess?.call(req, {});
      });
      return req;
    },
  };

  get asFactory(): IDBFactory {
    return this.factory as unknown as IDBFactory;
  }
}

/** Shared Web Lock coordinator: exclusive, non-blocking `ifAvailable` requests only. */
export class VirtualLockCoordinator {
  private readonly held = new Map<string, string>();
  private readonly releasers = new Map<string, Set<() => void>>();

  holder(name: string): string | undefined {
    return this.held.get(name);
  }

  heldNames(): string[] {
    return Array.from(this.held.keys()).sort();
  }

  /** Releases every lock an owner holds, as the browser does when a tab's document is destroyed. */
  dropOwner(owner: string): void {
    for (const release of Array.from(this.releasers.get(owner) ?? [])) release();
  }

  /** Lock manager for one tab. `withQuery: false` models browsers without `locks.query()`. */
  manager(owner: string, opts: { withQuery?: boolean } = {}): LockManagerLike {
    const request: NonNullable<LockManagerLike['request']> = async (name, _options, callback) => {
      await Promise.resolve();
      if (this.held.has(name)) return callback(null);
      this.held.set(name, owner);
      let release!: () => void;
      const forced = new Promise<void>((resolve) => {
        release = resolve;
      });
      const set = this.releasers.get(owner) ?? new Set();
      set.add(release);
      this.releasers.set(owner, set);
      try {
        return await Promise.race([callback({ name }), forced]);
      } finally {
        set.delete(release);
        if (this.held.get(name) === owner) this.held.delete(name);
      }
    };
    const manager: LockManagerLike = { request };
    if (opts.withQuery !== false) {
      manager.query = async () => ({
        held: Array.from(this.held.keys(), (name) => ({ name })),
      });
    }
    return manager;
  }
}

/** Page lifecycle target for one simulated tab. */
export class VirtualWindow {
  private readonly listeners = new Map<string, Set<(ev: Event) => void>>();

  addEventListener(type: string, cb: EventListenerOrEventListenerObject): void {
    const fn = typeof cb === 'function' ? cb : (ev: Event) => cb.handleEvent(ev);
    const set = this.listeners.get(type) ?? new Set();
    set.add(fn as (ev: Event) => void);
    this.listeners.set(type, set);
  }

  removeEventListener(type: string, cb: EventListenerOrEventListenerObject): void {
    this.listeners.get(type)?.delete(cb as (ev: Event) => void);
  }

  listenerCount(type: string): number {
    return this.listeners.get(type)?.size ?? 0;
  }

  dispatch(type: 'pagehide' | 'pageshow' | 'beforeunload', init: { persisted?: boolean } = {}): void {
    const ev = { type, persisted: Boolean(init.persisted) } as unknown as Event;
    for (const cb of Array.from(this.listeners.get(type) ?? [])) cb(ev);
  }
}

export interface VirtualBrowser {
  idb: VirtualIndexedDb;
  locks: VirtualLockCoordinator;
  /** Builds the env for one tab sharing this browser's storage and locks. */
  tabEnv(
    owner: string,
    opts?: { withQuery?: boolean; ids?: () => string; onActiveDocRotated?: (id: string) => void },
  ): BrowserShelfEnv & { window: VirtualWindow };
}

export function createVirtualBrowser(): VirtualBrowser {
  const idb = new VirtualIndexedDb();
  const locks = new VirtualLockCoordinator();
  let clock = 1_700_000_000;
  return {
    idb,
    locks,
    tabEnv: (owner, opts = {}) => {
      let seq = 0;
      return {
        indexedDB: idb.asFactory,
        locks: locks.manager(owner, { withQuery: opts.withQuery }),
        window: new VirtualWindow(),
        nowUnix: () => (clock += 1),
        createId: opts.ids ?? (() => `${owner}-doc-${(seq += 1)}`),
        onActiveDocRotated: opts.onActiveDocRotated,
      };
    },
  };
}

/** `DOC_LOCK_PREFIX` + id, spelled out so tests pin the lock name contract. */
export const docLockName = (docId: string) => `quire-doc:${docId}`;
