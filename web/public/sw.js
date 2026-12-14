const CACHE_NAME = /* __QUIRE_CACHE_NAME__ */ 'quire-pwa-dev';
const PRECACHE_URLS = [
  '/',
  '/studio',
  '/download',
  '/landing-locale.js',
  '/landing-wipe.js',
  '/theme-init.js',
  '/favicon.svg',
  '/icon-192.png',
  '/icon-512.png',
  '/icon-maskable-512.png',
  '/manifest.webmanifest',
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
  /* __QUIRE_PRECACHE_ASSETS__ */
];
const STUDIO_LOCALES = /* __QUIRE_STUDIO_LOCALES__ */ {};
const STUDIO_WARM_URLS = [
  '/samples/canterville-ghost-cover.jpg',
  '/samples/canterville-ghost.epub',
  /* __QUIRE_STUDIO_WARM_ASSETS__ */
];
const WARM_CONCURRENCY = 4;
let studioWarmPromise = null;

function isCacheableAssetResponse(pathname, resp) {
  if (!resp.ok || resp.redirected) return false;
  const ct = (resp.headers.get('content-type') || '').toLowerCase();
  if (pathname.endsWith('.wasm')) {
    return ct.includes('application/wasm');
  }
  return !ct.includes('text/html');
}

function putInCache(key, resp) {
  return caches
    .open(CACHE_NAME)
    .then((c) => c.put(key, resp))
    .catch(() => {});
}

async function warmStudioAssets() {
  const cache = await caches.open(CACHE_NAME);
  let cursor = 0;
  const worker = async () => {
    while (cursor < STUDIO_WARM_URLS.length) {
      const url = STUDIO_WARM_URLS[cursor++];
      try {
        const existing = await cache.match(url);
        if (existing && isCacheableAssetResponse(url, existing)) continue;
        const resp = await fetch(url, { cache: 'default' });
        if (isCacheableAssetResponse(url, resp)) {
          await cache.put(url, resp);
        }
      } catch {
        // Best-effort offline warming; continue with remaining assets.
      }
    }
  };
  const workers = Array.from(
    { length: Math.min(WARM_CONCURRENCY, STUDIO_WARM_URLS.length) },
    () => worker(),
  );
  await Promise.all(workers);
}

self.addEventListener('install', (event) => {
  event.waitUntil(
    caches.open(CACHE_NAME).then((cache) =>
      Promise.allSettled(
        PRECACHE_URLS.map(async (url) => {
          // Content-hashed Vite entry assets are immutable, so reuse the browser HTTP cache
          // instead of downloading them a second time on first visit.
          const isStaticAsset = url.startsWith('/assets/') || url.startsWith('/fonts/');
          const resp = await fetch(url, {
            cache: url.startsWith('/assets/') ? 'default' : 'reload',
          });
          const cacheable = isStaticAsset
            ? isCacheableAssetResponse(url, resp)
            : resp.ok && !resp.redirected;
          if (cacheable) {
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

self.addEventListener('message', (event) => {
  if (event.data && event.data.type === 'QUIRE_WARM_STUDIO') {
    // The first catalog can load before the worker controls the page. Only cache
    // languages used by Studio, and only URLs from this build.
    const { locale } = event.data;
    if (typeof locale === 'string' && Object.hasOwn(STUDIO_LOCALES, locale)) {
      const url = STUDIO_LOCALES[locale];
      if (!STUDIO_WARM_URLS.includes(url)) STUDIO_WARM_URLS.push(url);
    }
    if (!studioWarmPromise) {
      studioWarmPromise = warmStudioAssets()
        .catch(() => {})
        .finally(() => {
          studioWarmPromise = null;
        });
    }
    event.waitUntil(studioWarmPromise);
  }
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

  // Static Vite assets, bundled fonts, and tutorial samples: cache-first, never poisoning with HTML
  // or non-WASM responses for `.wasm` URLs.
  if (
    url.pathname.startsWith('/assets/') ||
    url.pathname.startsWith('/fonts/') ||
    url.pathname.startsWith('/samples/')
  ) {
    let pendingWrite;
    // Use the same URL key as install and warm-up. Module and font requests can carry
    // Origin, which otherwise misses a precached response served with Vary: Origin.
    const responsePromise = caches.match(request.url).then((cached) => {
      if (cached && isCacheableAssetResponse(url.pathname, cached)) {
        return cached;
      }
      return fetch(request).then((resp) => {
        if (isCacheableAssetResponse(url.pathname, resp)) {
          pendingWrite = putInCache(request.url, resp.clone());
        }
        return resp;
      });
    });
    event.respondWith(responsePromise);
    event.waitUntil(responsePromise.then(() => pendingWrite).catch(() => {}));
    return;
  }

  // Document navigations: network-first, falling back to non-redirected cached `/` or `/studio`.
  if (request.mode === 'navigate') {
    let pendingWrite;
    const responsePromise = fetch(request)
      .then((resp) => {
        if (resp.ok && !resp.redirected) {
          pendingWrite = putInCache(url.pathname, resp.clone());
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
      });
    event.respondWith(responsePromise);
    event.waitUntil(responsePromise.then(() => pendingWrite).catch(() => {}));
    return;
  }

  // Other same-origin GETs (icons, manifest, screenshots): network-first, cache fallback without HTML.
  let pendingWrite;
  const responsePromise = fetch(request)
    .then((resp) => {
      if (isCacheableAssetResponse(url.pathname, resp)) {
        pendingWrite = putInCache(request, resp.clone());
      }
      return resp;
    })
    .catch(async () => (await caches.match(request)) ?? self.Response.error());
  event.respondWith(responsePromise);
  event.waitUntil(responsePromise.then(() => pendingWrite).catch(() => {}));
});
