export type StudioUpdateHandler = () => void;

type StudioUpdateListener = (applyUpdate: StudioUpdateHandler) => void;

let pendingUpdate: { worker: ServiceWorker; apply: StudioUpdateHandler } | null = null;
const updateListeners = new Set<StudioUpdateListener>();

/**
 * Subscribes to waiting service-worker updates for the Browser PWA. If an update is already
 * waiting when the listener mounts, it is notified immediately with an action that activates the
 * waiting worker and reloads the page on `controllerchange`.
 */
export function subscribeStudioUpdate(listener: StudioUpdateListener): () => void {
  updateListeners.add(listener);
  if (pendingUpdate) {
    listener(pendingUpdate.apply);
  }
  return () => {
    updateListeners.delete(listener);
  };
}

/** Resets module-level update subscribers between unit tests. */
export function resetStudioUpdateForTests(): void {
  pendingUpdate = null;
  updateListeners.clear();
}

/** An open book keeps its controller until close. Warm the waiting build when available. */
export async function registerStudioCache(
  workers: ServiceWorkerContainer,
  studioOpened?: Promise<void>,
  opts?: { reload?: () => void },
) {
  let registration: ServiceWorkerRegistration;
  try {
    registration = await workers.register('/sw.js');
  } catch {
    // With no registration there is no controllerchange to resume a failed first visit.
    window.addEventListener('online', () => void registerStudioCache(workers, studioOpened, opts), { once: true });
    return;
  }

  const reload = opts?.reload ?? (() => window.location.reload());
  const announceWaiting = () => {
    const waiting = registration.waiting;
    if (!waiting || !workers.controller) return;
    if (pendingUpdate?.worker === waiting) return;
    let applied = false;
    const apply: StudioUpdateHandler = () => {
      if (applied) return;
      applied = true;
      if (pendingUpdate?.worker === waiting) pendingUpdate = null;
      let reloaded = false;
      const finish = () => {
        if (reloaded) return;
        reloaded = true;
        reload();
      };
      workers.addEventListener('controllerchange', finish, { once: true });
      waiting.postMessage({ type: 'QUIRE_SKIP_WAITING' });
      if (waiting.state === 'activated' || waiting.state === 'redundant') {
        finish();
      }
    };
    pendingUpdate = { worker: waiting, apply };
    for (const listener of updateListeners) {
      listener(apply);
    }
  };

  let downloadOnly = Boolean(studioOpened);
  let scheduled = false;
  let interrupted = false;
  const schedule = () => {
    if (scheduled) return;
    scheduled = true;
    const warm = () => {
      scheduled = false;
      if (registration.installing?.state === 'installing') return;
      const worker = registration.waiting ?? workers.controller;
      worker?.postMessage({
        type: downloadOnly ? 'QUIRE_WARM_DOWNLOAD' : 'QUIRE_WARM_STUDIO',
        locale: document.documentElement.lang,
      });
    };
    if (typeof window.requestIdleCallback === 'function') {
      window.requestIdleCallback(warm, { timeout: 4000 });
    } else {
      window.setTimeout(warm, 2000);
    }
  };
  void studioOpened?.then(() => {
    downloadOnly = false;
    schedule();
  });
  const watchInstall = () => {
    const worker = registration.installing;
    if (!worker) return;
    worker.addEventListener('statechange', () => {
      interrupted = worker.state === 'redundant';
      if (worker.state === 'redundant' && pendingUpdate?.worker === worker) {
        pendingUpdate = null;
      }
      if (worker.state === 'installed') {
        schedule();
        announceWaiting();
      }
    }, { once: true });
  };
  registration.addEventListener('updatefound', watchInstall);
  watchInstall();
  announceWaiting();
  workers.addEventListener('controllerchange', schedule);
  window.addEventListener('online', () => {
    // A failed install leaves the retiring controller in place, without a waiting build to warm.
    if (interrupted) {
      interrupted = false;
      void registration.update().then(schedule, () => { interrupted = true; });
    } else schedule();
  });
  schedule();
}
