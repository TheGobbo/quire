function isInvalidStateError(err: unknown): boolean {
  return (
    typeof err === 'object' &&
    err !== null &&
    'name' in err &&
    (err as { name?: unknown }).name === 'InvalidStateError'
  );
}

function defaultIdb(): IDBFactory | undefined {
  return typeof indexedDB !== 'undefined' ? indexedDB : undefined;
}

/** A single-store library can be closed by a site reset or a version change in another tab. */
export function browserLibraryDb(name: string, store: string, keyPath: string) {
  const cache = new WeakMap<IDBFactory, Promise<IDBDatabase>>();

  function open(idb: IDBFactory): Promise<IDBDatabase> {
    const cached = cache.get(idb);
    if (cached) return cached;

    let req: IDBOpenDBRequest;
    try {
      req = idb.open(name, 1);
    } catch (err) {
      return Promise.reject(err);
    }

    const promise = new Promise<IDBDatabase>((resolve, reject) => {
      req.onupgradeneeded = () => {
        const db = req.result;
        if (!db.objectStoreNames.contains(store)) {
          db.createObjectStore(store, { keyPath });
        }
      };
      req.onsuccess = () => {
        const db = req.result;
        db.onversionchange = () => {
          if (cache.get(idb) === promise) cache.delete(idb);
          db.close();
        };
        db.onclose = () => {
          if (cache.get(idb) === promise) cache.delete(idb);
        };
        if (cache.get(idb) !== promise) {
          db.close();
          reject(new Error('IndexedDB connection closed while opening'));
          return;
        }
        resolve(db);
      };
      req.onblocked = () => {
        if (cache.get(idb) === promise) cache.delete(idb);
        reject(new Error('IndexedDB upgrade blocked by an open connection'));
      };
      req.onerror = () => {
        if (cache.get(idb) === promise) cache.delete(idb);
        reject(req.error ?? new Error('Failed to open IndexedDB'));
      };
    });

    cache.set(idb, promise);
    return promise;
  }

  async function close(idb?: IDBFactory): Promise<void> {
    const target = idb ?? defaultIdb();
    if (!target) return;
    const cached = cache.get(target);
    if (!cached) return;
    cache.delete(target);
    try {
      const db = await cached;
      db.close();
    } catch {
      // Failed or already closed during open.
    }
  }

  async function run<T>(fn: (db: IDBDatabase) => Promise<T>): Promise<T> {
    const idb = defaultIdb();
    if (!idb) throw new Error('IndexedDB unavailable');
    const dbPromise = open(idb);
    const db = await dbPromise;
    try {
      return await fn(db);
    } catch (err) {
      if (isInvalidStateError(err)) {
        if (cache.get(idb) === dbPromise) cache.delete(idb);
        try {
          db.close();
        } catch {
          // Already closed.
        }
        const freshDb = await open(idb);
        return await fn(freshDb);
      }
      throw err;
    }
  }

  return { run, close };
}
