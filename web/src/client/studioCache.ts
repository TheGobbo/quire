/** An open book keeps its controller until close. Warm the waiting build when available. */
export async function registerStudioCache(
  workers: ServiceWorkerContainer,
  studioOpened?: Promise<void>,
) {
  let registration: ServiceWorkerRegistration;
  try {
    registration = await workers.register('/sw.js');
  } catch {
    // With no registration there is no controllerchange to resume a failed first visit.
    window.addEventListener('online', () => void registerStudioCache(workers, studioOpened), { once: true });
    return;
  }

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
      if (worker.state === 'installed') schedule();
    }, { once: true });
  };
  registration.addEventListener('updatefound', watchInstall);
  watchInstall();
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
