const CACHE_PREFIX = 'quire-pwa-';
const CACHE_NAME = /* __QUIRE_CACHE_NAME__ */ 'quire-pwa-dev';
const PREDECESSORS_KEY = '/__quire_predecessors__';
const PRECACHE_URLS = [
  '/',
  '/studio',
  '/download',
  '/landing-locale.js',
  '/theme-init.js',
  '/favicon.ico',
  '/favicon.svg',
  '/icon-48.png',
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
const OFFLINE_STUDIO = '/studio?offline-ready';
const WARM_CONCURRENCY = 4;
let warmQueue = Promise.resolve();

function isCacheableAssetResponse(pathname, resp) {
  if (!resp.ok || resp.redirected) return false;
  const ct = (resp.headers.get('content-type') || '').toLowerCase();
  if (pathname.endsWith('.wasm')) {
    return ct.includes('application/wasm');
  }
  if (/\.m?js$/.test(pathname)) return /(?:java|ecma)script/.test(ct);
  if (pathname.endsWith('.css')) return ct.includes('text/css');
  return !ct.includes('text/html');
}

function putInCache(key, resp) {
  return caches
    .open(CACHE_NAME)
    .then((c) => c.put(key, resp))
    .catch(() => {});
}

function isStudioRoute(pathname) {
  return /^\/(?:studio|download)(?:\/|$)/.test(pathname);
}

async function isUsableEntry(url, resp) {
  if (!resp.ok || resp.redirected) return false;
  if (!isStudioRoute(url)) return url === '/' || isCacheableAssetResponse(url, resp);
  if (!resp.headers.get('content-type')?.toLowerCase().includes('text/html')) return false;
  const html = await resp.clone().text();
  return /<html\b[^>]*\sdata-quire-build\s*=\s*["']?([^\s"'>]+)/i.exec(html)?.[1] === CACHE_NAME;
}

async function cacheEntry(cache, url, { repair = false, previous } = {}) {
  if (repair) {
    const existing = await cache.match(url);
    if (existing && await isUsableEntry(url, existing)) return;
    if (existing) await cache.delete(url);
  }
  // Only the content-hashed assets are immutable across releases.
  const hashed = url.startsWith('/assets/');
  const prior = hashed && await previous?.match(url);
  const reusable = hashed || !PRECACHE_URLS.includes(url) ||
    (url.startsWith('/fonts/') && !self.registration.active);
  const resp = prior && isCacheableAssetResponse(url, prior)
    ? prior
    : await fetch(url, { cache: reusable ? 'default' : 'reload' });
  if (!await isUsableEntry(url, resp)) {
    // Unread error bodies can stall other install requests. This response belongs only to the cache.
    await resp.body?.cancel();
    throw new Error('Missing offline entry');
  }
  await cache.put(url, resp);
}

async function cachedStudioShell(cache) {
  return await cache.match('/studio') ?? cache.match('/download');
}

async function warmStudioAssets({ full, locales, previous }) {
  // A first install can activate partway through a transfer. Revisit missing entry files
  // on the same bounded queue as the requested chunks, which include some entry assets.
  const assets = full ? STUDIO_WARM_URLS : downloadAssets();
  const urls = [...new Set([...PRECACHE_URLS, ...assets, ...locales])];
  const cache = await caches.open(CACHE_NAME);
  let cursor = 0;
  let complete = true;
  const worker = async () => {
    while (cursor < urls.length) {
      const url = urls[cursor++];
      try {
        await cacheEntry(cache, url, { repair: true, previous });
      } catch {
        // Both app routes serve the same shell. Either can cover a failed transfer.
        if (!isStudioRoute(url)) complete = false;
      }
    }
  };
  const workers = Array.from(
    { length: Math.min(WARM_CONCURRENCY, urls.length) },
    () => worker(),
  );
  await Promise.all(workers);
  // Publish the shell only after its worker, WASM and lazy modules are all available.
  // A download-only installation can still control other tabs while this build waits.
  if (full && complete && !await cache.match(OFFLINE_STUDIO)) {
    const shell = await cachedStudioShell(cache);
    if (!shell) return false;
    await cache.put(OFFLINE_STUDIO, shell);
  }
  return complete;
}

function isPreviousBuild(key) {
  return key.startsWith(CACHE_PREFIX) && key !== CACHE_NAME;
}

// The first visit after a deploy can be a landing or download page. Neither requests a full
// warm-up. Carry an existing offline Studio and its used languages forward before activation.
async function upgradeOfflineStudio(previous) {
  const files = (await previous.keys()).map((request) => new URL(request.url).pathname);
  const full = files.some((file) => file.startsWith('/assets/quire_wasm_bg-'));
  const locales = [];
  for (const [locale, url] of Object.entries(STUDIO_LOCALES)) {
    if (files.some((file) => file.startsWith('/assets/' + locale + '-'))) locales.push(url);
  }
  if (!await warmStudioAssets({ full, locales, previous })) throw new Error('Incomplete offline update');
}

function downloadAssets() {
  return STUDIO_WARM_URLS.filter((url) => url.startsWith('/assets/DownloadView-'));
}

async function installBuild() {
  const previousKeys = (await caches.keys()).filter(isPreviousBuild);
  const old = previousKeys[previousKeys.length - 1];
  const cache = await caches.open(CACHE_NAME);
  // Let all writes settle before deleting an incomplete replacement. The active worker
  // keeps serving its own cache until the replacement is ready, even on quota failure.
  const entries = await Promise.allSettled(PRECACHE_URLS.map((url) => cacheEntry(cache, url)));
  if (old) {
    try {
      const failure = entries.find((item) => item.status === 'rejected');
      if (failure) throw failure.reason;
      await upgradeOfflineStudio(await caches.open(old));
      await cache.put(
        PREDECESSORS_KEY,
        new self.Response(JSON.stringify(previousKeys), {
          headers: { 'Content-Type': 'application/json' },
        }),
      );
    } catch (error) {
      await caches.delete(CACHE_NAME);
      throw error;
    }
  }
  // Let the browser activate updates after the last controlled tab closes. An open book
  // can request an older, content-hashed preview module at any point in its lifetime.
}

self.addEventListener('install', (event) => {
  event.waitUntil(installBuild());
});

// A tab running this build can load another language while the previous worker still
// controls its requests. Keep only this build's exact catalog hashes before retiring it.
async function carryForwardLocales(key) {
  const previous = await caches.open(key);
  for (const url of Object.values(STUDIO_LOCALES)) {
    const catalog = await previous.match(url);
    if (catalog && isCacheableAssetResponse(url, catalog) && !await caches.match(url, { cacheName: CACHE_NAME })) {
      await putInCache(url, catalog);
    }
  }
}

async function readPredecessors() {
  try {
    const cache = await caches.open(CACHE_NAME);
    const entry = await cache.match(PREDECESSORS_KEY);
    if (!entry) return [];
    const list = await entry.clone().json();
    if (!Array.isArray(list)) return [];
    const existing = new Set(await caches.keys());
    return list.filter(
      (key) => typeof key === 'string' && isPreviousBuild(key) && existing.has(key),
    );
  } catch {
    // Distinguish transient storage/read failure from an empty list so metadata stays retryable.
    return null;
  }
}

async function prunePredecessors() {
  const predecessors = await readPredecessors();
  if (predecessors === null) return;
  const results = await Promise.allSettled(
    predecessors.map(async (key) => {
      await carryForwardLocales(key);
      const deleted = await caches.delete(key);
      if (!deleted) throw new Error('Predecessor cache delete returned false');
    }),
  );
  if (results.some((item) => item.status === 'rejected')) return;
  const cache = await caches.open(CACHE_NAME);
  await cache.delete(PREDECESSORS_KEY).catch(() => {});
}

function eventSenderId(event) {
  return event.source && 'id' in event.source && typeof event.source.id === 'string'
    ? event.source.id
    : null;
}

async function hasOtherWindowClients(event) {
  const windows = await self.clients.matchAll({ type: 'window', includeUncontrolled: true });
  const sourceId = eventSenderId(event);
  return sourceId
    ? windows.some((client) => client.id !== sourceId)
    : windows.length > 1;
}

self.addEventListener('activate', (event) => {
  event.waitUntil(
    (async () => {
      const windows = await self.clients.matchAll({ type: 'window', includeUncontrolled: true });
      // When activation happened while a window client is still open (e.g. QUIRE_SKIP_WAITING
      // whose reload may still be in flight or vetoed), keep snapshotted predecessor caches alive
      // so the open tab can still lazy-load its content-hashed chunks offline until a sole
      // new-build tab confirms QUIRE_CLIENT_READY.
      if (windows.length === 0) {
        await prunePredecessors();
      } else {
        const predecessors = await readPredecessors();
        if (predecessors) {
          await Promise.allSettled(predecessors.map(carryForwardLocales));
        }
      }
      await self.clients.claim();
    })(),
  );
});

async function handleSkipWaiting(event) {
  const port = event.ports && event.ports[0];
  // Never retire the previous build's cache while another Quire tab is still open on it:
  // an offline tab can lazy-load an older content-hashed chunk at any point in its lifetime.
  if (await hasOtherWindowClients(event)) {
    port?.postMessage({ status: 'deferred', reason: 'other_tabs' });
    return;
  }
  port?.postMessage({ status: 'activating' });
  await self.skipWaiting();
}

async function handleClientReady(event) {
  if (event.data?.cacheName !== CACHE_NAME) return;
  const senderId = eventSenderId(event);
  const windows = await self.clients.matchAll({ type: 'window', includeUncontrolled: true });
  // Prune only when no other window exists: either all windows closed, or the sole remaining
  // window is the confirming sender itself (a departing sender cannot prune an older tab's cache).
  const safeToPrune =
    windows.length === 0 || (windows.length === 1 && senderId !== null && windows[0].id === senderId);
  if (!safeToPrune) return;
  await prunePredecessors();
}

self.addEventListener('message', (event) => {
  if (event.data?.type === 'QUIRE_SKIP_WAITING') {
    event.waitUntil(handleSkipWaiting(event));
    return;
  }
  if (event.data?.type === 'QUIRE_CLIENT_READY') {
    event.waitUntil(handleClientReady(event));
    return;
  }
  const downloadOnly = event.data?.type === 'QUIRE_WARM_DOWNLOAD';
  if (downloadOnly || event.data?.type === 'QUIRE_WARM_STUDIO') {
    // The first catalog can load before the worker controls the page. Only cache
    // languages used by Studio, and only URLs from this build.
    const { locale } = event.data;
    const locales = typeof locale === 'string' && Object.hasOwn(STUDIO_LOCALES, locale)
      ? [STUDIO_LOCALES[locale]]
      : [];
    // A reconnect or a second tab's locale can arrive during a failed transfer.
    // Queue the next pass so both use the same concurrency bound and cache hits.
    warmQueue = warmQueue
      .then(() => warmStudioAssets({ full: !downloadOnly, locales }))
      .catch(() => {});
    event.waitUntil(warmQueue);
  }
});

self.addEventListener('fetch', (event) => {
  const { request } = event;
  if (request.method !== 'GET') return;
  const url = new URL(request.url);
  if (url.origin !== self.location.origin) return;
  // Never cache Local Native API / MCP endpoints, live update manifests, or internal metadata keys.
  if (
    url.pathname.startsWith('/api/') ||
    url.pathname === '/mcp' ||
    url.pathname === '/health' ||
    url.pathname === '/release.json' ||
    url.pathname === PREDECESSORS_KEY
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
    // A new HTML page may already reference modules staged by the waiting worker. Only
    // content-addressed files can be shared between the installed and waiting releases.
    const scope = url.pathname.startsWith('/assets/') ? undefined : { cacheName: CACHE_NAME };
    const responsePromise = caches.match(request.url, scope).then((cached) => {
      if (cached && isCacheableAssetResponse(url.pathname, cached)) {
        return cached;
      }
      return fetch(request).then((resp) => {
        if (isCacheableAssetResponse(url.pathname, resp)) {
          pendingWrite = putInCache(request.url, resp.clone());
          // An older tab can select a catalog whose hash changed in the waiting build.
          const waiting = self.registration.waiting;
          if (waiting) {
            const locale = Object.keys(STUDIO_LOCALES).find((code) => STUDIO_LOCALES[code] === url.pathname);
            if (locale) waiting.postMessage({ type: 'QUIRE_WARM_DOWNLOAD', locale });
          }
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
          // The network can already be serving the next release. Never replace the installed
          // HTML with one referencing modules that may not be available offline yet.
          const copy = resp.clone();
          pendingWrite = caches.match(url.pathname, { cacheName: CACHE_NAME })
            .then(async (installed) => {
              if (installed || (isStudioRoute(url.pathname) && !await isUsableEntry(url.pathname, copy))) return;
              await putInCache(url.pathname, copy);
            });
        }
        return resp;
      })
      .catch(async () => {
        const isAppRoute = isStudioRoute(url.pathname);
        if (isAppRoute) {
          // Prefer this active build's ready shell first (in case an older build cache is still
          // retained for a reloading tab), falling back to a fully warmed waiting build.
          const ready =
            (await caches.match(OFFLINE_STUDIO, { cacheName: CACHE_NAME })) ??
            (await caches.match(OFFLINE_STUDIO));
          if (ready) return ready;
        }
        const cache = await caches.open(CACHE_NAME);
        const exact = await cache.match(url.pathname);
        if (exact && !exact.redirected) return exact;
        const fallback = isAppRoute ? await cachedStudioShell(cache) : await cache.match('/');
        if (fallback && !fallback.redirected) return fallback;
        return self.Response.error();
      });
    event.respondWith(responsePromise);
    event.waitUntil(responsePromise.then(() => pendingWrite).catch(() => {}));
    return;
  }

  // A non-navigation GET must never populate an app shell or its readiness key.
  if (isStudioRoute(url.pathname)) return;

  // Other same-origin GETs (icons, manifest, screenshots): network-first, cache fallback without HTML.
  let pendingWrite;
  const responsePromise = fetch(request)
    .then((resp) => {
      if (isCacheableAssetResponse(url.pathname, resp)) {
        pendingWrite = putInCache(request, resp.clone());
      }
      return resp;
    })
    .catch(async () => (await caches.match(request, { cacheName: CACHE_NAME })) ?? self.Response.error());
  event.respondWith(responsePromise);
  event.waitUntil(responsePromise.then(() => pendingWrite).catch(() => {}));
});
