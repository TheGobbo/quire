export type StudioUpdateApplyResult =
  | 'reloading'
  | 'deferred_other_tabs'
  | 'aborted'
  | 'timeout'
  | 'unavailable';

export type StudioUpdateHandler = (opts?: {
  canReload?: () => boolean;
}) => Promise<StudioUpdateApplyResult>;

type StudioUpdateListener = (applyUpdate: StudioUpdateHandler) => void;

/** Bounded wait for `QUIRE_SKIP_WAITING` handshake and activation so Reload never wedges. */
export const STUDIO_UPDATE_HANDSHAKE_TIMEOUT_MS = 5_000;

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
  opts?: { reload?: () => void; handshakeTimeoutMs?: number },
) {
  let registration: ServiceWorkerRegistration;
  try {
    registration = await workers.register('/sw.js');
  } catch {
    // With no registration there is no controllerchange to resume a failed first visit.
    window.addEventListener('online', () => void registerStudioCache(workers, studioOpened, opts), { once: true });
    return;
  }

  // Inform the controlling service worker which stamped build this tab booted on so it can
  // safely retire retained caches from an earlier build once no old-build clients remain.
  const currentBuild = document.documentElement?.dataset?.quireBuild;
  if (currentBuild && workers.controller) {
    workers.controller.postMessage({ type: 'QUIRE_CLIENT_READY', cacheName: currentBuild });
  }

  const reload = opts?.reload ?? (() => window.location.reload());
  const handshakeTimeoutMs = opts?.handshakeTimeoutMs ?? STUDIO_UPDATE_HANDSHAKE_TIMEOUT_MS;
  const announceWaiting = () => {
    const waiting = registration.waiting;
    if (!waiting || !workers.controller) return;
    if (pendingUpdate?.worker === waiting) return;
    let applying = false;
    let activated = false;
    const apply: StudioUpdateHandler = (applyOpts) => {
      if (applying) return Promise.resolve('aborted');
      const canReload = applyOpts?.canReload ?? (() => true);
      if (waiting.state === 'redundant' && !activated) {
        if (pendingUpdate?.worker === waiting) pendingUpdate = null;
        return Promise.resolve('unavailable');
      }
      if (!canReload()) {
        return Promise.resolve('aborted');
      }
      if (activated || (waiting.state === 'activated' && workers.controller === waiting)) {
        activated = true;
        if (pendingUpdate?.worker === waiting) pendingUpdate = null;
        reload();
        return Promise.resolve('reloading');
      }
      applying = true;
      return new Promise<StudioUpdateApplyResult>((resolve) => {
        let settled = false;
        let channel: MessageChannel | null = null;
        let timer: ReturnType<typeof setTimeout> | null = null;
        const cleanup = () => {
          applying = false;
          if (timer !== null) {
            globalThis.clearTimeout(timer);
            timer = null;
          }
          workers.removeEventListener('controllerchange', onControllerChange);
          waiting.removeEventListener('statechange', onStateChange);
          if (channel) {
            channel.port1.onmessage = null;
            channel.port1.onmessageerror = null;
            channel.port1.close();
            channel = null;
          }
        };
        const finish = (result: StudioUpdateApplyResult) => {
          if (settled) return;
          settled = true;
          cleanup();
          resolve(result);
        };
        const tryReload = () => {
          if (workers.controller !== waiting) return;
          activated = true;
          if (!canReload()) {
            finish('aborted');
            return;
          }
          if (pendingUpdate?.worker === waiting) pendingUpdate = null;
          finish('reloading');
          reload();
        };
        const onControllerChange = () => {
          // Ignore controller changes caused by an unrelated service worker.
          if (workers.controller !== waiting) return;
          tryReload();
        };
        const onStateChange = () => {
          if (waiting.state === 'activated' && workers.controller === waiting) {
            tryReload();
          } else if (waiting.state === 'redundant' && !activated) {
            if (pendingUpdate?.worker === waiting) pendingUpdate = null;
            finish('unavailable');
          }
        };
        timer = globalThis.setTimeout(() => {
          finish('timeout');
        }, handshakeTimeoutMs);
        workers.addEventListener('controllerchange', onControllerChange);
        waiting.addEventListener('statechange', onStateChange);
        try {
          if (typeof MessageChannel !== 'undefined') {
            channel = new MessageChannel();
            channel.port1.onmessage = (event: MessageEvent) => {
              const payload = event.data as { status?: string; reason?: string } | null;
              if (payload?.status === 'deferred' && payload.reason === 'other_tabs') {
                finish('deferred_other_tabs');
              }
            };
            channel.port1.onmessageerror = () => {
              finish('timeout');
            };
            waiting.postMessage({ type: 'QUIRE_SKIP_WAITING' }, [channel.port2]);
          } else {
            // Without MessageChannel, sw.js still defers skipWaiting when peer tabs are open;
            // the bounded timeout resets `applying` cleanly if activation does not occur.
            waiting.postMessage({ type: 'QUIRE_SKIP_WAITING' });
          }
        } catch {
          finish('timeout');
          return;
        }
        if (waiting.state === 'activated' && workers.controller === waiting) {
          tryReload();
        } else if (waiting.state === 'redundant') {
          if (pendingUpdate?.worker === waiting) pendingUpdate = null;
          finish('unavailable');
        }
      });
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
