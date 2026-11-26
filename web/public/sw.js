const CACHE_NAME = /* __QUIRE_CACHE_NAME__ */ 'quire-pwa-v2026.11.25';
const PRECACHE_URLS = [
  '/',
  '/index.html',
  '/studio',
  '/studio.html',
  '/favicon.svg',
  '/manifest.webmanifest',
  '/fonts/LiberationSerif-Regular.ttf',
  '/fonts/LiberationSerif-Italic.ttf',
  '/fonts/LiberationSerif-Bold.ttf',
  '/fonts/LiberationSerif-BoldItalic.ttf',
  /* __QUIRE_PRECACHE_ASSETS__ */
];

self.addEventListener('install', (event) => {
  event.waitUntil(
    caches.open(CACHE_NAME).then((cache) => cache.addAll(PRECACHE_URLS).catch(() => {})),
  );
  self.skipWaiting();
});

self.addEventListener('activate', (event) => {
  event.waitUntil(
    caches.keys().then((keys) =>
      Promise.all(keys.filter((k) => k !== CACHE_NAME).map((k) => caches.delete(k))),
    ),
  );
  self.clients.claim();
});

self.addEventListener('fetch', (event) => {
  const { request } = event;
  if (request.method !== 'GET') return;
  const url = new URL(request.url);
  if (url.origin !== self.location.origin) return;
  // Never cache Local Native API / MCP endpoints or live update manifests.
  if (
    url.pathname.startsWith('/api/') ||
    url.pathname === '/mcp' ||
    url.pathname === '/health' ||
    url.pathname === '/release.json'
  ) {
    return;
  }

  // Immutable Vite assets & bundled fonts: cache-first, never poisoning with HTML fallbacks.
  if (url.pathname.startsWith('/assets/') || url.pathname.startsWith('/fonts/')) {
    event.respondWith(
      caches.match(request).then(
        (cached) =>
          cached ||
          fetch(request).then((resp) => {
            const ct = (resp.headers.get('content-type') || '').toLowerCase();
            if (resp.ok && !ct.includes('text/html')) {
              const copy = resp.clone();
              caches.open(CACHE_NAME).then((c) => c.put(request, copy));
            }
            return resp;
          }),
      ),
    );
    return;
  }

  // Navigation / app shell: network-first with cached fallback for offline PWA use.
  event.respondWith(
    fetch(request)
      .then((resp) => {
        if (resp.ok) {
          const copy = resp.clone();
          caches.open(CACHE_NAME).then((c) => c.put(request, copy));
        }
        return resp;
      })
      .catch(() => {
        const fallback =
          url.pathname.startsWith('/studio') || url.pathname.startsWith('/download')
            ? '/studio.html'
            : '/index.html';
        return caches.match(request).then((m) => m || caches.match(fallback));
      }),
  );
});
