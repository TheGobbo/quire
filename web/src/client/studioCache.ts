/** An open tab keeps its controller until close, even if a newer Studio is already installed. */
export function warmStudioCache(
  workers: ServiceWorkerContainer,
  registration: ServiceWorkerRegistration,
  studioOpened?: Promise<void>,
) {
  let downloadOnly = Boolean(studioOpened);
  const target = () => registration.waiting ?? workers.controller;
  const schedule = () => {
    const worker = target();
    if (!worker) return;
    const warm = () => {
      if (target() === worker) {
        worker.postMessage({
          type: downloadOnly ? 'QUIRE_WARM_DOWNLOAD' : 'QUIRE_WARM_STUDIO',
          locale: document.documentElement.lang,
        });
      }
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
    worker?.addEventListener('statechange', () => {
      if (worker.state === 'installed') schedule();
    });
  };
  registration.addEventListener('updatefound', watchInstall);
  watchInstall();
  workers.addEventListener('controllerchange', schedule);
  schedule();
}
