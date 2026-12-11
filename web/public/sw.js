const CACHE_NAME = /* __QUIRE_CACHE_NAME__ */ 'quire-pwa-dev';
const PRECACHE_URLS = [
  '/',
  '/pt-br/',
  '/es/',
  '/fr/',
  '/de/',
  '/studio',
  '/download',
  '/landing-locale.js',
  '/landing-wipe.js',
  '/theme-init.js',
  '/favicon.svg',
  '/icon-192.png',
  '/icon-512.png',
  '/manifest.webmanifest',
  '/screenshots/typeset-spread.webp?v=2',
  '/screenshots/octavo-sheet.webp',
  '/fonts/ibm-plex-sans-latin-wght-normal.woff2',
  '/fonts/ibm-plex-sans-latin-ext-wght-normal.woff2',
  '/fonts/tinos-latin-400-normal.woff2',
  '/fonts/tinos-latin-ext-400-normal.woff2',
  '/fonts/tinos-latin-700-normal.woff2',
  '/fonts/tinos-latin-ext-700-normal.woff2',
  '/fonts/LiberationSerif-Regular.ttf',
  '/fonts/LiberationSerif-Italic.ttf',
  '/fonts/LiberationSerif-Bold.ttf',
  '/fonts/LiberationSerif-BoldItalic.ttf',
  '/samples/canterville-ghost.epub',
  '/samples/canterville-ghost-cover.jpg',
  /* __QUIRE_PRECACHE_ASSETS__ */
];

self.addEventListener('install', (event) => {
  event.waitUntil(
    caches.open(CACHE_NAME).then((cache) =>
      Promise.allSettled(
        PRECACHE_URLS.map(async (url) => {
          // Content-hashed Vite assets (including the WASM engine) are immutable, so reuse the
          // browser HTTP cache instead of downloading them a second time on first visit.
          const resp = await fetch(url, {
            cache: url.startsWith('/assets/') ? 'default' : 'reload',
          });
          if (resp.ok && !resp.redirected) {
            await cache.put(url, resp);
          }
        }),
      ),
    ),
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

  // Static Vite assets, bundled fonts, and tutorial samples: cache-first, never poisoning with HTML.
  if (
    url.pathname.startsWith('/assets/') ||
    url.pathname.startsWith('/fonts/') ||
    url.pathname.startsWith('/samples/')
  ) {
    event.respondWith(
      caches.match(request).then(
        (cached) =>
          cached ||
          fetch(request).then((resp) => {
            const ct = (resp.headers.get('content-type') || '').toLowerCase();
            if (resp.ok && !resp.redirected && !ct.includes('text/html')) {
              const copy = resp.clone();
              caches.open(CACHE_NAME).then((c) => c.put(request, copy));
            }
            return resp;
          }),
      ),
    );
    return;
  }

  // Document navigations: network-first, falling back to non-redirected cached `/` or `/studio`.
  if (request.mode === 'navigate') {
    event.respondWith(
      fetch(request)
        .then((resp) => {
          if (resp.ok && !resp.redirected) {
            const copy = resp.clone();
            caches.open(CACHE_NAME).then((c) => c.put(url.pathname, copy));
          }
          return resp;
        })
        .catch(async () => {
          const isAppRoute =
            url.pathname === '/studio' ||
            url.pathname.startsWith('/studio/') ||
            url.pathname === '/download' ||
            url.pathname.startsWith('/download/');
          const fallback = isAppRoute ? '/studio' : '/';
          const exact = await caches.match(url.pathname);
          if (exact && !exact.redirected) return exact;
          const fb = await caches.match(fallback);
          if (fb && !fb.redirected) return fb;
          return self.Response.error();
        }),
    );
    return;
  }

  // Other same-origin GETs (icons, manifest, screenshots): network-first, cache fallback without HTML.
  event.respondWith(
    fetch(request)
      .then((resp) => {
        if (resp.ok && !resp.redirected) {
          const copy = resp.clone();
          caches.open(CACHE_NAME).then((c) => c.put(request, copy));
        }
        return resp;
      })
      .catch(async () => (await caches.match(request)) ?? self.Response.error()),
  );
});
