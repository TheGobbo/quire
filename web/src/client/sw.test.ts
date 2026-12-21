import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import vm from 'node:vm';
import { describe, expect, it, vi } from 'vitest';
import { collectStudioWarmAssets, stampStudioBuild } from '../../vite.config';
import { registerStudioCache, resetStudioUpdateForTests, subscribeStudioUpdate } from './studioCache';

const WEB_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const SW_SOURCE = fs.readFileSync(path.join(WEB_ROOT, 'public/sw.js'), 'utf8');

const BUILD = stampStudioBuild('<html lang="en"><body>Studio</body></html>', SW_SOURCE, 'quire-pwa-test');

interface MockSwHarness {
  listeners: Map<string, Array<(event: unknown) => void>>;
  cacheMap: Map<string, Response>;
  putMock: ReturnType<typeof vi.fn>;
  fetchMock: ReturnType<typeof vi.fn<typeof fetch>>;
  openCache: ReturnType<typeof vi.fn>;
  deleteCache: ReturnType<typeof vi.fn>;
  skipWaiting: ReturnType<typeof vi.fn>;
}

function loadServiceWorker(opts: {
  warmUrls?: string[];
  previousUrls?: string[];
  extraCaches?: string[];
  waiting?: Map<string, Response>;
  waitingWorker?: Pick<ServiceWorker, 'postMessage'>;
  windowClients?: Array<{ id: string }>;
  locales?: Record<string, string>;
  fetchImpl?: (input: RequestInfo | URL, init?: RequestInit) => Promise<Response>;
  putRejects?: boolean;
}): MockSwHarness {
  const listeners = new Map<string, Array<(event: unknown) => void>>();
  const cacheMap = new Map<string, Response>();
  const keyOf = (req: RequestInfo | URL): string => {
    const url = new URL(typeof req === 'string' || req instanceof URL ? req : req.url, 'https://quire.example');
    return url.pathname + url.search;
  };
  const putMock = vi.fn(async (req: RequestInfo | URL, resp: Response) => {
    if (opts.putRejects) {
      throw new Error('QuotaExceededError');
    }
    cacheMap.set(keyOf(req), resp);
  });
  const cacheObj = {
    match: vi.fn(async (req: RequestInfo | URL) => cacheMap.get(keyOf(req))),
    put: putMock,
    delete: vi.fn(async (req: RequestInfo | URL) => cacheMap.delete(keyOf(req))),
  };
  const deletedCaches = new Set<string>();
  const previous = {
    keys: async () => opts.previousUrls?.map((url) => new Request('https://quire.example' + url)) ?? [],
    match: async (req: RequestInfo | URL) => {
      if (deletedCaches.has('quire-pwa-old')) return undefined;
      const url = keyOf(req);
      return opts.previousUrls?.includes(url)
        ? new Response('cached-old:' + url, {
            headers: { 'Content-Type': url.endsWith('.js') ? 'text/javascript' : 'application/wasm' },
          })
        : undefined;
    },
  };
  const cachesMock = {
    open: vi.fn(async (key: string) => key === 'quire-pwa-old' ? previous : cacheObj),
    match: vi.fn(async (req: RequestInfo | URL, scope?: MultiCacheQueryOptions) => {
      const hit = cacheMap.get(keyOf(req));
      if (hit) return hit;
      if (scope?.cacheName) return undefined;
      const waitHit = opts.waiting?.get(keyOf(req));
      if (waitHit) return waitHit;
      return previous.match(req);
    }),
    keys: vi.fn(async () => {
      const result: string[] = [];
      if (opts.previousUrls && !deletedCaches.has('quire-pwa-old')) {
        result.push('quire-pwa-old');
      }
      result.push('quire-pwa-test');
      for (const extra of opts.extraCaches ?? []) {
        if (!deletedCaches.has(extra)) result.push(extra);
      }
      return result;
    }),
    delete: vi.fn(async (key: string) => {
      deletedCaches.add(key);
      return true;
    }),
  };
  const fetchMock = vi.fn(
    opts.fetchImpl ??
      (async (input) => {
        const url = keyOf(input);
        const mime = url.endsWith('.css') ? 'text/css'
          : ['/studio', '/download', '/'].includes(url) ? 'text/html' : 'text/javascript';
        const body = ['/studio', '/download'].includes(url) ? BUILD.studio : 'ok';
        return new Response(body, { headers: { 'Content-Type': mime } });
      }),
  );
  const selfMock = {
    location: new URL('https://quire.example/sw.js'),
    Response,
    registration: { active: opts.previousUrls ? {} : null, waiting: opts.waitingWorker },
    skipWaiting: vi.fn(),
    clients: {
      claim: vi.fn(),
      matchAll: vi.fn(async () => opts.windowClients ?? []),
    },
    addEventListener: (type: string, fn: (event: unknown) => void) => {
      const list = listeners.get(type) ?? [];
      list.push(fn);
      listeners.set(type, list);
    },
  };
  let src = BUILD.sw;
  if (opts.warmUrls) {
    src = src.replace(
      '/* __QUIRE_STUDIO_WARM_ASSETS__ */',
      opts.warmUrls.map((u) => JSON.stringify(u)).join(',\n  '),
    );
  }
  src = src.replace('/* __QUIRE_STUDIO_LOCALES__ */ {}', JSON.stringify(opts.locales ?? {}));
  const context = vm.createContext({
    self: selfMock,
    caches: cachesMock,
    fetch: fetchMock,
    URL,
    Promise,
    Array,
    Math,
  });
  vm.runInContext(src, context);
  return {
    listeners,
    cacheMap,
    putMock,
    fetchMock,
    openCache: cachesMock.open,
    deleteCache: cachesMock.delete,
    skipWaiting: selfMock.skipWaiting,
  };
}

function dispatchFetch(
  harness: MockSwHarness,
  url: string,
  opts?: { mode?: RequestMode; method?: string },
): { response: Promise<Response> | null; waitUntils: Array<Promise<unknown>> } {
  let response: Promise<Response> | null = null;
  const waitUntils: Array<Promise<unknown>> = [];
  const request = {
    url,
    method: opts?.method ?? 'GET',
    mode: opts?.mode ?? 'cors',
  };
  const event = {
    request,
    respondWith: (p: Promise<Response>) => {
      response = p;
    },
    waitUntil: (p: Promise<unknown>) => {
      waitUntils.push(p);
    },
  };
  for (const fn of harness.listeners.get('fetch') ?? []) {
    fn(event);
  }
  return { response, waitUntils };
}

async function dispatchCacheEvent(
  harness: MockSwHarness,
  name: string,
  data?: unknown,
  extra?: { source?: { id: string }; ports?: Array<{ postMessage: (msg: unknown) => void }> },
) {
  const pending: Promise<unknown>[] = [];
  for (const fn of harness.listeners.get(name) ?? []) {
    fn({
      data,
      source: extra?.source,
      ports: extra?.ports ?? [],
      waitUntil: (p: Promise<unknown>) => pending.push(p),
    });
  }
  await Promise.all(pending);
}

describe('Service Worker offline PWA & Studio warming', () => {
  it('requires both build identifiers before publishing a worker and shell', () => {
    expect(() => stampStudioBuild('<body/>', SW_SOURCE, 'quire-pwa-next')).toThrow();
    expect(() => stampStudioBuild('<html>', BUILD.sw, 'quire-pwa-next')).toThrow();
  });

  it.each(['offline', 'quota', 'html', 'unavailable'] as const)(
    'keeps the last working Studio if a replacement cannot be cached (%s)',
    async (failure) => {
      const chunk = '/assets/BookOptionsDialog-updated.js';
      const previousUrls = ['/assets/quire_wasm_bg-old.wasm', '/studio'];
      const harness = loadServiceWorker({ previousUrls, warmUrls: [chunk], putRejects: failure === 'quota' });
      const source = harness.fetchMock.getMockImplementation()!;
      harness.fetchMock.mockImplementation(async (input, init) => {
        if (input !== chunk) return source(input, init);
        if (failure === 'offline') throw new TypeError('Network offline');
        if (failure === 'html') return new Response('<html>', { headers: { 'Content-Type': 'text/html' } });
        return new Response('', { status: 503 });
      });
      await expect(dispatchCacheEvent(harness, 'install')).rejects.toThrow();
      expect(harness.deleteCache).toHaveBeenCalledWith('quire-pwa-test');
      expect(harness.deleteCache).not.toHaveBeenCalledWith('quire-pwa-old');
    },
  );

  it('serves live navigation without overwriting the installed shell before its modules are ready', async () => {
    const harness = loadServiceWorker({});
    harness.cacheMap.set('/studio', new Response('installed'));
    const navigation = dispatchFetch(harness, 'https://quire.example/studio', { mode: 'navigate' });
    expect(await navigation.response!.then((r) => r.text())).toBe(BUILD.studio);
    await Promise.all(navigation.waitUntils);
    expect(await harness.cacheMap.get('/studio')!.text()).toBe('installed');
  });

  it.each(['/studio', '/studio/', '/studio/book', '/download', '/download/', '/download/archive/'])(
    'opens %s offline from a complete build while a download tab holds activation',
    async (route) => {
      const worker = '/assets/quire.worker-next.js';
      const next = loadServiceWorker({ warmUrls: [worker] });
      const active = loadServiceWorker({ waiting: next.cacheMap });
      active.cacheMap.set(route, new Response('download only'));
      active.fetchMock.mockRejectedValue(new TypeError('offline'));
      const navigate = async () => {
        const { response } = dispatchFetch(active, 'https://quire.example' + route, { mode: 'navigate' });
        return (await response)!.clone().text();
      };

      await dispatchCacheEvent(next, 'install');
      await dispatchCacheEvent(next, 'message', { type: 'QUIRE_WARM_DOWNLOAD' });
      expect(await navigate()).toBe('download only');

      const source = next.fetchMock.getMockImplementation()!;
      next.fetchMock.mockImplementation(async (input, init) =>
        input === worker ? new Response('', { status: 503 }) : source(input, init),
      );
      await dispatchCacheEvent(next, 'message', { type: 'QUIRE_WARM_STUDIO' });
      expect(await navigate()).toBe('download only');

      next.fetchMock.mockImplementation(source);
      await dispatchCacheEvent(next, 'message', { type: 'QUIRE_WARM_STUDIO' });
      expect(await navigate()).toBe(BUILD.studio);
      expect(active.skipWaiting).not.toHaveBeenCalled();
      expect(next.skipWaiting).not.toHaveBeenCalled();
    },
  );

  it.each(['QUIRE_WARM_DOWNLOAD', 'QUIRE_WARM_STUDIO'])(
    'recovers missing install files on %s without refetching healthy entries',
    async (type) => {
      const transfer = '/assets/DownloadView-now.js';
      const heavy = '/assets/quire.worker-next.js';
      const harness = loadServiceWorker({ warmUrls: [transfer, heavy] });
      const source = harness.fetchMock.getMockImplementation()!;
      const blocked = new Set(['/studio', '/download', '/theme-init.js', '/fonts/LiberationSerif-Italic.ttf']);
      const discarded: Response[] = [];
      harness.fetchMock.mockImplementation(async (url, init) => {
        if (!blocked.has(String(url))) return source(url, init);
        const failure = new Response('Unavailable', { status: 503 });
        discarded.push(failure);
        return failure;
      });
      await dispatchCacheEvent(harness, 'install');
      await dispatchCacheEvent(harness, 'message', { type });
      expect(discarded.length).toBeGreaterThan(0);
      expect(discarded.every((resp) => resp.bodyUsed)).toBe(true);
      expect(harness.cacheMap.has('/studio?offline-ready')).toBe(false);

      harness.fetchMock.mockClear().mockImplementation(source);
      await dispatchCacheEvent(harness, 'message', { type });
      expect(harness.fetchMock.mock.calls.map(([url]) => url).sort()).toEqual([...blocked].sort());
      expect(harness.cacheMap.has(transfer)).toBe(true);
      expect(harness.cacheMap.has(heavy)).toBe(type === 'QUIRE_WARM_STUDIO');
      expect(harness.cacheMap.has('/studio?offline-ready')).toBe(type === 'QUIRE_WARM_STUDIO');
      harness.fetchMock.mockClear();
      await dispatchCacheEvent(harness, 'message', { type });
      expect(harness.fetchMock).not.toHaveBeenCalled();
    },
  );

  it.each([
    '<html>Landing</html>',
    '<html data-quire-build="quire-pwa-next">Future Studio</html>',
  ])('never saves a successful response from a different app shell (%s)', async (html) => {
    const harness = loadServiceWorker({});
    const source = harness.fetchMock.getMockImplementation()!;
    harness.fetchMock.mockImplementation(async (url, init) =>
      String(url) === '/studio' || String(url) === '/download' || typeof url !== 'string'
        ? new Response(html, { headers: { 'Content-Type': 'text/html' } })
        : source(url, init),
    );
    await dispatchCacheEvent(harness, 'install');
    for (const path of ['/studio', '/download', '/studio/book', '/download/archive']) {
      const live = dispatchFetch(harness, 'https://quire.example' + path, { mode: 'navigate' });
      expect(await live.response!.then((r) => r.text())).toBe(html);
      await Promise.all(live.waitUntils);
      expect(harness.cacheMap.has(path)).toBe(false);
    }
    await dispatchCacheEvent(harness, 'message', { type: 'QUIRE_WARM_STUDIO' });
    expect(harness.cacheMap.has('/studio?offline-ready')).toBe(false);
    harness.fetchMock.mockImplementation(source);
    await dispatchCacheEvent(harness, 'message', { type: 'QUIRE_WARM_STUDIO' });
    expect(harness.cacheMap.has('/studio?offline-ready')).toBe(true);
  });

  it('keeps a deep link available if only one of the equivalent shells installed', async () => {
    const harness = loadServiceWorker({});
    const fetchEntry = harness.fetchMock.getMockImplementation()!;
    harness.fetchMock.mockImplementation(async (url, init) =>
      url === '/studio' ? new Response('', { status: 503 }) : fetchEntry(url, init),
    );
    await dispatchCacheEvent(harness, 'install');
    await dispatchCacheEvent(harness, 'message', { type: 'QUIRE_WARM_STUDIO' });
    harness.fetchMock.mockRejectedValue(new TypeError('offline'));
    const { response } = dispatchFetch(harness, 'https://quire.example/studio/book', { mode: 'navigate' });
    expect(await (await response)!.text()).toBe(BUILD.studio);
  });

  it.each(['/studio', '/download'])(
    'uses the other matching app shell if %s and a separate entry failed',
    async (route) => {
      const harness = loadServiceWorker({});
      const fetchEntry = harness.fetchMock.getMockImplementation()!;
      harness.fetchMock.mockImplementation(async (url, init) =>
        url === route || url === '/icon-192.png' ? new Response('', { status: 503 }) : fetchEntry(url, init),
      );
      await dispatchCacheEvent(harness, 'install');
      await dispatchCacheEvent(harness, 'message', { type: 'QUIRE_WARM_STUDIO' });
      expect(harness.cacheMap.has('/studio?offline-ready')).toBe(false);
      harness.fetchMock.mockRejectedValue(new TypeError('offline'));
      for (const path of [route, route + '/deep']) {
        const { response } = dispatchFetch(harness, 'https://quire.example' + path, { mode: 'navigate' });
        expect(await (await response)!.clone().text()).toBe(BUILD.studio);
      }
    },
  );

  it('reuses fresh fonts on initial install and refreshes unversioned fonts on update', async () => {
    for (const updating of [false, true]) {
      const harness = loadServiceWorker({ previousUrls: updating ? [] : undefined });
      await dispatchCacheEvent(harness, 'install');
      const fonts = harness.fetchMock.mock.calls.filter(([url]) => String(url).startsWith('/fonts/'));
      expect(fonts.length).toBeGreaterThan(0);
      for (const [, init] of fonts) expect(init?.cache).toBe(updating ? 'reload' : 'default');
      expect(harness.fetchMock).toHaveBeenCalledWith('/studio', { cache: 'reload' });
    }
  });

  it('preserves an offline Studio on deployment even when no client requests warming', async () => {
    const wasm = '/assets/quire_wasm_bg-unchanged.wasm';
    const dialog = '/assets/BookOptionsDialog-updated.js';
    const locales = { de: '/assets/de-current.js', es: '/assets/es-current.js' };
    const harness = loadServiceWorker({
      warmUrls: [wasm, dialog], locales,
      previousUrls: [wasm, '/assets/de-previous.js', '/assets/BookOptionsDialog-previous.js'],
    });
    await dispatchCacheEvent(harness, 'install');
    expect(harness.skipWaiting).not.toHaveBeenCalled();
    expect(harness.cacheMap.has(wasm)).toBe(true);
    expect(harness.fetchMock).not.toHaveBeenCalledWith(wasm, expect.anything());
    expect(harness.cacheMap.has(dialog)).toBe(true);
    expect(harness.cacheMap.has(locales.de)).toBe(true);
    expect(harness.cacheMap.has(locales.es)).toBe(false);
    expect(harness.cacheMap.has('/assets/de-previous.js')).toBe(false);
  });

  it('keeps only matching catalog hashes selected between installation and activation', async () => {
    const locales = { de: '/assets/de-current.js', es: '/assets/es-current.js', fr: '/assets/fr-current.js' };
    const previousUrls: string[] = [];
    const harness = loadServiceWorker({ previousUrls, locales });
    await dispatchCacheEvent(harness, 'install');
    harness.fetchMock.mockClear();
    previousUrls.push(locales.de, locales.fr, '/assets/es-previous.js');

    await dispatchCacheEvent(harness, 'activate');

    expect(harness.fetchMock).not.toHaveBeenCalled();
    expect(harness.cacheMap.has(locales.de)).toBe(true);
    expect(harness.cacheMap.has(locales.fr)).toBe(true);
    expect(harness.cacheMap.has(locales.es)).toBe(false);
    expect(harness.cacheMap.has('/assets/es-previous.js')).toBe(false);
    expect(harness.deleteCache).toHaveBeenCalledWith('quire-pwa-old');
  });

  it('asks the waiting worker for its own catalog when an older tab loads another language', async () => {
    const postMessage = vi.fn();
    const locales = { fr: '/assets/fr-old.js' };
    const harness = loadServiceWorker({ locales, waitingWorker: { postMessage } });
    for (const path of [locales.fr, '/assets/fr-other.js', '/assets/BookPages.js']) {
      const { waitUntils } = dispatchFetch(harness, 'https://quire.example' + path);
      await Promise.all(waitUntils);
    }
    expect(postMessage).toHaveBeenCalledExactlyOnceWith({ type: 'QUIRE_WARM_DOWNLOAD', locale: 'fr' });
  });

  it('keeps concurrent language selections and retries only failed downloads', async () => {
    const locales = { de: '/assets/de-current.js', fr: '/assets/fr-current.js' };
    const missing = '/assets/pdf-cmap-UniJIS-current.js';
    const existing = '/assets/ImposedSheetView-current.js';
    const harness = loadServiceWorker({ locales, warmUrls: [missing, existing] });
    const fetchAsset = harness.fetchMock.getMockImplementation()!;
    let first = true;
    harness.fetchMock.mockImplementation(async (url, init) => {
      if (url === missing && first) {
        first = false;
        return new Response('', { status: 503 });
      }
      return fetchAsset(url, init);
    });
    await Promise.all(Object.keys(locales).map((locale) =>
      dispatchCacheEvent(harness, 'message', { type: 'QUIRE_WARM_STUDIO', locale }),
    ));
    expect([...harness.cacheMap.keys()]).toEqual(expect.arrayContaining([missing, existing, ...Object.values(locales)]));
    expect(harness.fetchMock.mock.calls.filter(([url]) => url === existing)).toHaveLength(1);
  });

  it('warms the download page and its language until Studio is requested', async () => {
    const files = ['/assets/DownloadView-first.js', '/assets/DownloadView-first.css'];
    const dialog = '/assets/BookOptionsDialog-first.js';
    const locales = { de: '/assets/de-current.js', es: '/assets/es-current.js' };
    const harness = loadServiceWorker({ warmUrls: [...files, dialog], locales });
    await dispatchCacheEvent(harness, 'install');
    const installed = [...harness.cacheMap.keys()];
    await dispatchCacheEvent(harness, 'message', { type: 'QUIRE_WARM_DOWNLOAD', locale: 'de' });
    expect([...harness.cacheMap.keys()].sort()).toEqual([...installed, ...files, locales.de].sort());
    await dispatchCacheEvent(harness, 'message', { type: 'QUIRE_WARM_STUDIO', locale: 'de' });
    expect(harness.cacheMap.has(dialog)).toBe(true);
    expect(harness.cacheMap.has(locales.es)).toBe(false);
  });

  it('retries failed registration once per reconnect and coalesces online events', async () => {
    const idle: Array<() => void> = [];
    const browser = Object.assign(new EventTarget(), { requestIdleCallback: (fn: () => void) => idle.push(fn) });
    const postMessage = vi.fn();
    const register = vi.fn()
      .mockRejectedValueOnce(new Error('offline'))
      .mockRejectedValueOnce(new Error('unavailable'))
      .mockResolvedValue(new EventTarget());
    const workers = Object.assign(new EventTarget(), { register, controller: { postMessage } });
    vi.stubGlobal('window', browser);
    vi.stubGlobal('document', { documentElement: { lang: 'fr' } });
    try {
      let openStudio!: () => void;
      const opened = new Promise<void>((resolve) => { openStudio = resolve; });
      await registerStudioCache(workers as unknown as ServiceWorkerContainer, opened);
      for (let i = 0; i < 3; i++) {
        browser.dispatchEvent(new Event('online'));
        browser.dispatchEvent(new Event('online'));
        await Promise.resolve();
      }
      expect(register).toHaveBeenCalledTimes(3);
      expect(idle).toHaveLength(1);
      idle.shift()!();
      expect(postMessage).toHaveBeenCalledExactlyOnceWith({ type: 'QUIRE_WARM_DOWNLOAD', locale: 'fr' });
      openStudio();
      await opened;
      idle.shift()!();
      expect(postMessage).toHaveBeenLastCalledWith({ type: 'QUIRE_WARM_STUDIO', locale: 'fr' });
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('warms the latest worker on install and reconnect, skipping stale idle callbacks', async () => {
    const idle: Array<() => void> = [];
    const workers = Object.assign(new EventTarget(), { controller: null as ServiceWorker | null });
    const activate = () => {
      const postMessage = vi.fn();
      workers.controller = { postMessage } as unknown as ServiceWorker;
      workers.dispatchEvent(new Event('controllerchange'));
      return postMessage;
    };
    const browser = Object.assign(new EventTarget(), { requestIdleCallback: (fn: () => void) => idle.push(fn) });
    vi.stubGlobal('window', browser);
    vi.stubGlobal('document', { documentElement: { lang: 'de' } });
    try {
      const first = activate();
      const update = vi.fn().mockResolvedValue(undefined);
      const registration = Object.assign(new EventTarget(), { waiting: null as ServiceWorker | null, update });
      Object.assign(workers, { register: async () => registration });
      await registerStudioCache(workers as ServiceWorkerContainer);
      idle.shift()!();
      expect(first).toHaveBeenCalledWith({ type: 'QUIRE_WARM_STUDIO', locale: 'de' });

      const replaced = activate();
      document.documentElement.lang = 'fr';
      const current = activate();
      idle.forEach((run) => run());
      expect(replaced).not.toHaveBeenCalled();
      expect(current).toHaveBeenCalledWith({ type: 'QUIRE_WARM_STUDIO', locale: 'fr' });

      const pending = Object.assign(new EventTarget(), { state: 'installing', postMessage: vi.fn() });
      Object.assign(registration, { installing: pending });
      registration.dispatchEvent(new Event('updatefound'));
      registration.waiting = pending as unknown as ServiceWorker;
      pending.state = 'installed';
      pending.dispatchEvent(new Event('statechange'));
      idle.at(-1)!();
      expect(pending.postMessage).toHaveBeenCalledWith({ type: 'QUIRE_WARM_STUDIO', locale: 'fr' });

      idle.length = 0;
      browser.dispatchEvent(new Event('online'));
      idle.at(-1)!();
      expect(pending.postMessage).toHaveBeenCalledTimes(2);
      expect(current).toHaveBeenCalledTimes(1);
      expect(update).not.toHaveBeenCalled();

      // A completed worker retiring later is distinct from an interrupted install.
      pending.state = 'redundant';
      pending.dispatchEvent(new Event('statechange'));
      registration.waiting = null;
      const failed = Object.assign(new EventTarget(), { state: 'installing' });
      Object.assign(registration, { installing: failed });
      registration.dispatchEvent(new Event('updatefound'));
      browser.dispatchEvent(new Event('online'));
      expect(update).not.toHaveBeenCalled();
      failed.state = 'redundant';
      failed.dispatchEvent(new Event('statechange'));
      expect(update).not.toHaveBeenCalled();
      browser.dispatchEvent(new Event('online'));
      browser.dispatchEvent(new Event('online'));
      expect(update).toHaveBeenCalledTimes(1);
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('wraps background cache writes in event.waitUntil and swallows cache.put failures', async () => {
    const harness = loadServiceWorker({
      putRejects: true,
      fetchImpl: async () =>
        new Response('console.log(1)', {
          status: 200,
          headers: { 'Content-Type': 'application/javascript' },
        }),
    });

    const { response, waitUntils } = dispatchFetch(
      harness,
      'https://quire.example/assets/studio-abc12345.js',
    );
    expect(response).not.toBeNull();
    expect(waitUntils).toHaveLength(1);
    const resp = await response!;
    expect(resp.status).toBe(200);
    await expect(Promise.all(waitUntils)).resolves.toBeDefined();
    expect(harness.putMock).toHaveBeenCalledTimes(1);
  });

  it('requires application/wasm MIME for .wasm assets and bypasses poisoned cache entries', async () => {
    const responses = [
      new Response('<!doctype html><html></html>', {
        status: 200,
        headers: { 'Content-Type': 'text/html' },
      }),
      new Response(new Uint8Array([0, 97, 115, 109]), {
        status: 200,
        headers: { 'Content-Type': 'application/octet-stream' },
      }),
      new Response(new Uint8Array([0, 97, 115, 109]), {
        status: 200,
        headers: { 'Content-Type': 'application/wasm' },
      }),
    ];
    let idx = 0;
    const harness = loadServiceWorker({
      fetchImpl: async () => responses[idx++]!,
    });

    const wasmUrl = 'https://quire.example/assets/quire_wasm_bg-abc12345.wasm';
    // Pre-seed a poisoned cache entry with wrong MIME; cache-first must reject it and hit network.
    harness.cacheMap.set(
      '/assets/quire_wasm_bg-abc12345.wasm',
      new Response('bad', { status: 200, headers: { 'Content-Type': 'text/html' } }),
    );

    const first = dispatchFetch(harness, wasmUrl);
    await first.response!;
    await Promise.all(first.waitUntils);
    expect(harness.putMock).not.toHaveBeenCalled();

    const second = dispatchFetch(harness, wasmUrl);
    await second.response!;
    await Promise.all(second.waitUntils);
    expect(harness.putMock).not.toHaveBeenCalled();

    const third = dispatchFetch(harness, wasmUrl);
    await third.response!;
    await Promise.all(third.waitUntils);
    expect(harness.putMock).toHaveBeenCalledTimes(1);
    expect(harness.cacheMap.get('/assets/quire_wasm_bg-abc12345.wasm')?.headers.get('content-type')).toBe(
      'application/wasm',
    );
  });

  it('warms missing Studio assets on QUIRE_WARM_STUDIO with bounded concurrency, cache: default, and strict MIME checks', async () => {
    const warmUrls = [
      '/assets/studio-11111111.js',
      '/assets/quire_wasm_bg-22222222.wasm',
      '/assets/bad-wasm-33333333.wasm',
      '/assets/pdf.worker.min-44444444.mjs',
      '/assets/BookOptionsDialog-55555555.js',
      '/assets/failing-chunk-66666666.js',
      '/assets/SplitBooksDialog-77777777.js',
    ];
    let activeFetches = 0;
    let peakConcurrency = 0;
    const seenFetches: Array<{ url: string; cache: RequestCache | undefined }> = [];

    const harness = loadServiceWorker({
      warmUrls,
      locales: { de: '/assets/de-12345678.js', es: '/assets/es-12345678.js' },
    });
    await dispatchCacheEvent(harness, 'install');
    harness.fetchMock.mockImplementation(async (input, init) => {
      const url = String(input);
      seenFetches.push({ url, cache: init?.cache });
      activeFetches += 1;
      peakConcurrency = Math.max(peakConcurrency, activeFetches);
      await Promise.resolve();
      await Promise.resolve();
      activeFetches -= 1;
      if (url.includes('failing-chunk')) {
        throw new Error('offline');
      }
      if (url.includes('bad-wasm')) {
        return new Response('<html>404</html>', {
          status: 200,
          headers: { 'Content-Type': 'text/html' },
        });
      }
      if (url.endsWith('.wasm')) {
        return new Response(new Uint8Array([0, 97, 115, 109]), {
          status: 200,
          headers: { 'Content-Type': 'application/wasm' },
        });
      }
      return new Response('export default {}', {
        status: 200,
        headers: { 'Content-Type': 'application/javascript' },
      });
    });

    // Already-cached valid asset should be skipped without refetching.
    harness.cacheMap.set(
      '/assets/studio-11111111.js',
      new Response('cached', { status: 200, headers: { 'Content-Type': 'application/javascript' } }),
    );

    const waitUntils: Array<Promise<unknown>> = [];
    for (const fn of harness.listeners.get('message') ?? []) {
      fn({
        data: { type: 'QUIRE_WARM_STUDIO', locale: 'de' },
        waitUntil: (p: Promise<unknown>) => waitUntils.push(p),
      });
    }
    expect(waitUntils).toHaveLength(1);
    await Promise.all(waitUntils);

    expect(harness.cacheMap.has('/assets/de-12345678.js')).toBe(true);
    expect(harness.cacheMap.has('/assets/es-12345678.js')).toBe(false);
    expect(peakConcurrency).toBeLessThanOrEqual(4);
    expect(seenFetches.every((f) => f.cache === 'default')).toBe(true);
    expect(seenFetches.map((f) => f.url)).not.toContain('/assets/studio-11111111.js');
    expect(harness.cacheMap.has('/assets/quire_wasm_bg-22222222.wasm')).toBe(true);
    expect(harness.cacheMap.has('/assets/bad-wasm-33333333.wasm')).toBe(false);
    expect(harness.cacheMap.has('/assets/pdf.worker.min-44444444.mjs')).toBe(true);
    expect(harness.cacheMap.has('/assets/BookOptionsDialog-55555555.js')).toBe(true);
    expect(harness.cacheMap.has('/assets/SplitBooksDialog-77777777.js')).toBe(true);
  });

  it('separates locale chunks from shared offline assets and excludes source maps', () => {
    const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), 'quire-sw-warm-'));
    try {
      const files = [
        'studio-BgutpX4E.js',
        'studio-BQNQIPO9.css',
        'studio-BgutpX4E.js.map',
        'quire.worker-Czz-rwEB.js',
        'quire_wasm_bg-DaJHUYDA.wasm',
        'pdf.worker.min-CIqJB0yW.mjs',
        'BookOptionsDialog-CZvdBWjB.js',
        'BookOptionsDialog-C0LuKHhQ.css',
        'de-6TKYo0eZ.js',
        'es-v6AarPyO.js',
        'fr-Du1aAjB7.js',
        'pt-BR-Cbm_liDu.js',
      ];
      for (const name of files) {
        fs.writeFileSync(path.join(tmpDir, name), '');
      }
      const { assets, locales } = collectStudioWarmAssets(tmpDir);
      expect(locales).toEqual({
        de: '/assets/de-6TKYo0eZ.js',
        es: '/assets/es-v6AarPyO.js',
        fr: '/assets/fr-Du1aAjB7.js',
        'pt-BR': '/assets/pt-BR-Cbm_liDu.js',
      });
      expect(assets).toEqual([
        '/assets/BookOptionsDialog-C0LuKHhQ.css',
        '/assets/BookOptionsDialog-CZvdBWjB.js',
        '/assets/pdf.worker.min-CIqJB0yW.mjs',
        '/assets/quire.worker-Czz-rwEB.js',
        '/assets/quire_wasm_bg-DaJHUYDA.wasm',
        '/assets/studio-BQNQIPO9.css',
        '/assets/studio-BgutpX4E.js',
      ]);
    } finally {
      fs.rmSync(tmpDir, { recursive: true, force: true });
    }
  });

  it('calls self.skipWaiting() only when explicitly asked via QUIRE_SKIP_WAITING and no other Quire tab is open', async () => {
    const windowClients = [{ id: 'tab-1' }, { id: 'tab-2' }];
    const harness = loadServiceWorker({
      previousUrls: ['/assets/quire_wasm_bg-old.wasm'],
      windowClients,
    });
    await dispatchCacheEvent(harness, 'install');
    expect(harness.skipWaiting).not.toHaveBeenCalled();

    // While another Quire tab is open, defer skipWaiting so the old build's cache stays intact offline.
    const replyDeferred = vi.fn();
    await dispatchCacheEvent(
      harness,
      'message',
      { type: 'QUIRE_SKIP_WAITING' },
      { source: { id: 'tab-1' }, ports: [{ postMessage: replyDeferred }] },
    );
    expect(replyDeferred).toHaveBeenCalledWith({ status: 'deferred', reason: 'other_tabs' });
    expect(harness.skipWaiting).not.toHaveBeenCalled();
    expect(harness.deleteCache).not.toHaveBeenCalledWith('quire-pwa-old');

    // Once the peer tab closes, retrying QUIRE_SKIP_WAITING activates cleanly.
    windowClients.pop();
    const replyActivating = vi.fn();
    await dispatchCacheEvent(
      harness,
      'message',
      { type: 'QUIRE_SKIP_WAITING' },
      { source: { id: 'tab-1' }, ports: [{ postMessage: replyActivating }] },
    );
    expect(replyActivating).toHaveBeenCalledWith({ status: 'activating' });
    expect(harness.skipWaiting).toHaveBeenCalledTimes(1);
  });

  it('retains snapshotted predecessor caches offline across QUIRE_SKIP_WAITING activation and prunes only predecessors on QUIRE_CLIENT_READY without deleting a concurrently installed successor cache', async () => {
    const oldChunk = '/assets/ProofingDialog-old.js';
    const windowClients = [{ id: 'tab-1' }];
    const extraCaches: string[] = [];
    const harness = loadServiceWorker({
      previousUrls: ['/assets/quire_wasm_bg-old.wasm', oldChunk],
      extraCaches,
      windowClients,
    });
    await dispatchCacheEvent(harness, 'install');

    // Internal predecessor metadata key must never be served via fetch.
    expect(dispatchFetch(harness, 'https://quire.example/__quire_predecessors__').response).toBeNull();

    // Single tab requests QUIRE_SKIP_WAITING and the new SW activates while tab-1 is still open.
    await dispatchCacheEvent(
      harness,
      'message',
      { type: 'QUIRE_SKIP_WAITING' },
      { source: { id: 'tab-1' } },
    );
    expect(harness.skipWaiting).toHaveBeenCalledTimes(1);
    await dispatchCacheEvent(harness, 'activate');

    // Because tab-1 is still open (and may veto window.location.reload()), quire-pwa-old stays intact.
    expect(harness.deleteCache).not.toHaveBeenCalledWith('quire-pwa-old');

    // A successor worker installs concurrently and creates its own cache after this worker's install.
    extraCaches.push('quire-pwa-successor');

    // Offline tab-1 lazy-loads an old hashed chunk from the retained previous cache cleanly.
    harness.fetchMock.mockRejectedValue(new TypeError('offline'));
    const lazy = dispatchFetch(harness, 'https://quire.example' + oldChunk);
    expect(await (await lazy.response)!.text()).toBe('cached-old:' + oldChunk);

    // A QUIRE_CLIENT_READY carrying the old build stamp must NOT prune quire-pwa-old or successor.
    await dispatchCacheEvent(
      harness,
      'message',
      { type: 'QUIRE_CLIENT_READY', cacheName: 'quire-pwa-old' },
      { source: { id: 'tab-1' } },
    );
    expect(harness.deleteCache).not.toHaveBeenCalledWith('quire-pwa-old');
    expect(harness.deleteCache).not.toHaveBeenCalledWith('quire-pwa-successor');

    // Once the sole tab boots on the new build and announces QUIRE_CLIENT_READY, only its
    // snapshotted predecessor prunes while the concurrently installed successor cache stays intact.
    await dispatchCacheEvent(
      harness,
      'message',
      { type: 'QUIRE_CLIENT_READY', cacheName: 'quire-pwa-test' },
      { source: { id: 'tab-1' } },
    );
    expect(harness.deleteCache).toHaveBeenCalledWith('quire-pwa-old');
    expect(harness.deleteCache).not.toHaveBeenCalledWith('quire-pwa-successor');
    expect(harness.cacheMap.has('/__quire_predecessors__')).toBe(false);
  });

  it('refuses to prune another open tab cache when a departing QUIRE_CLIENT_READY sender closes before matchAll resolves', async () => {
    const windowClients = [{ id: 'tab-a' }];
    const harness = loadServiceWorker({
      previousUrls: ['/assets/quire_wasm_bg-old.wasm', '/assets/OldChunk-1.js'],
      windowClients,
    });
    await dispatchCacheEvent(harness, 'install');
    await dispatchCacheEvent(harness, 'activate');
    expect(harness.deleteCache).not.toHaveBeenCalledWith('quire-pwa-old');

    // New-build tab-b sends QUIRE_CLIENT_READY and closes before matchAll resolves, leaving only old tab-a.
    await dispatchCacheEvent(
      harness,
      'message',
      { type: 'QUIRE_CLIENT_READY', cacheName: 'quire-pwa-test' },
      { source: { id: 'tab-b' } },
    );
    expect(harness.deleteCache).not.toHaveBeenCalledWith('quire-pwa-old');
    expect(harness.cacheMap.has('/__quire_predecessors__')).toBe(true);

    // Once the sole remaining open window is literally the confirming sender tab-b, pruning proceeds.
    windowClients.splice(0, windowClients.length, { id: 'tab-b' });
    await dispatchCacheEvent(
      harness,
      'message',
      { type: 'QUIRE_CLIENT_READY', cacheName: 'quire-pwa-test' },
      { source: { id: 'tab-b' } },
    );
    expect(harness.deleteCache).toHaveBeenCalledWith('quire-pwa-old');
    expect(harness.cacheMap.has('/__quire_predecessors__')).toBe(false);
  });

  it('preserves predecessor metadata for retry across transient storage read and delete failures', async () => {
    const windowClients = [{ id: 'tab-1' }];
    const harness = loadServiceWorker({
      previousUrls: ['/assets/quire_wasm_bg-old.wasm'],
      windowClients,
    });
    await dispatchCacheEvent(harness, 'install');
    await dispatchCacheEvent(harness, 'activate');
    expect(harness.cacheMap.has('/__quire_predecessors__')).toBe(true);

    // 1) Transient storage read error during QUIRE_CLIENT_READY keeps metadata intact.
    harness.openCache.mockRejectedValueOnce(new Error('transient IDB read failure'));
    await dispatchCacheEvent(
      harness,
      'message',
      { type: 'QUIRE_CLIENT_READY', cacheName: 'quire-pwa-test' },
      { source: { id: 'tab-1' } },
    );
    expect(harness.deleteCache).not.toHaveBeenCalledWith('quire-pwa-old');
    expect(harness.cacheMap.has('/__quire_predecessors__')).toBe(true);

    // 2) Transient caches.delete rejection also preserves metadata intact.
    harness.deleteCache.mockRejectedValueOnce(new Error('transient cache delete failure'));
    await dispatchCacheEvent(
      harness,
      'message',
      { type: 'QUIRE_CLIENT_READY', cacheName: 'quire-pwa-test' },
      { source: { id: 'tab-1' } },
    );
    expect(harness.cacheMap.has('/__quire_predecessors__')).toBe(true);

    // 3) Next QUIRE_CLIENT_READY retry succeeds and cleans up both predecessor cache and metadata.
    await dispatchCacheEvent(
      harness,
      'message',
      { type: 'QUIRE_CLIENT_READY', cacheName: 'quire-pwa-test' },
      { source: { id: 'tab-1' } },
    );
    expect(harness.deleteCache).toHaveBeenCalledWith('quire-pwa-old');
    expect(harness.cacheMap.has('/__quire_predecessors__')).toBe(false);
  });

  it('notifies update listeners once when a waiting worker installs over an active controller, handles multi-tab deferral, timeouts, and unrelated controllers, and revalidates before reload', async () => {
    resetStudioUpdateForTests();
    const idle: Array<() => void> = [];
    const browser = Object.assign(new EventTarget(), { requestIdleCallback: (fn: () => void) => idle.push(fn) });
    const workers = Object.assign(new EventTarget(), {
      controller: null as ServiceWorker | null,
      register: vi.fn(),
    });
    const installing = Object.assign(new EventTarget(), { state: 'installing', postMessage: vi.fn() });
    const registration = Object.assign(new EventTarget(), {
      waiting: null as ServiceWorker | null,
      installing: null as ServiceWorker | null,
      update: vi.fn(),
    });
    workers.register.mockResolvedValue(registration);
    vi.stubGlobal('window', browser);
    vi.stubGlobal('document', { documentElement: { lang: 'en', dataset: { quireBuild: 'quire-pwa-v1' } } });
    const reload = vi.fn();
    const onReady = vi.fn();
    const unsub = subscribeStudioUpdate(onReady);
    try {
      // First install (no active controller) must never prompt to reload.
      await registerStudioCache(workers as unknown as ServiceWorkerContainer, undefined, {
        reload,
        handshakeTimeoutMs: 30,
      });
      registration.installing = installing as unknown as ServiceWorker;
      registration.dispatchEvent(new Event('updatefound'));
      registration.waiting = installing as unknown as ServiceWorker;
      installing.state = 'installed';
      installing.dispatchEvent(new Event('statechange'));
      expect(onReady).not.toHaveBeenCalled();

      // Booting with an active controller notifies QUIRE_CLIENT_READY with the stamped build.
      registration.waiting = null;
      const bootController = { postMessage: vi.fn() };
      workers.controller = bootController as unknown as ServiceWorker;
      await registerStudioCache(workers as unknown as ServiceWorkerContainer, undefined, {
        reload,
        handshakeTimeoutMs: 30,
      });
      expect(bootController.postMessage).toHaveBeenCalledWith({
        type: 'QUIRE_CLIENT_READY',
        cacheName: 'quire-pwa-v1',
      });

      // Subsequent update over an active controller notifies exactly once.
      let replyMode: 'defer' | 'silent' | 'activate' = 'defer';
      const next = Object.assign(new EventTarget(), {
        state: 'installing',
        postMessage: vi.fn((_msg: unknown, transfer?: Transferable[]) => {
          const port = transfer?.[0] as MessagePort | undefined;
          if (replyMode === 'defer') {
            port?.postMessage({ status: 'deferred', reason: 'other_tabs' });
          } else if (replyMode === 'activate') {
            port?.postMessage({ status: 'activating' });
          }
        }),
      });
      registration.installing = next as unknown as ServiceWorker;
      registration.dispatchEvent(new Event('updatefound'));
      registration.waiting = next as unknown as ServiceWorker;
      next.state = 'installed';
      next.dispatchEvent(new Event('statechange'));
      expect(onReady).toHaveBeenCalledTimes(1);

      // Re-firing statechange for the same waiting worker never duplicates the toast.
      next.dispatchEvent(new Event('statechange'));
      expect(onReady).toHaveBeenCalledTimes(1);

      const applyUpdate = onReady.mock.calls[0]![0] as (opts?: {
        canReload?: () => boolean;
      }) => Promise<string>;

      // Peer tab open -> deferred without reloading, and handler stays retryable.
      await expect(applyUpdate()).resolves.toBe('deferred_other_tabs');
      expect(next.postMessage).toHaveBeenCalledTimes(1);
      expect(next.postMessage.mock.calls[0]?.[0]).toEqual({ type: 'QUIRE_SKIP_WAITING' });
      expect(reload).not.toHaveBeenCalled();

      // Bounded timeout resets applying cleanly when a worker never answers (with or without MessageChannel).
      replyMode = 'silent';
      await expect(applyUpdate()).resolves.toBe('timeout');
      expect(reload).not.toHaveBeenCalled();

      const SavedMessageChannel = globalThis.MessageChannel;
      vi.stubGlobal('MessageChannel', undefined);
      try {
        await expect(applyUpdate()).resolves.toBe('timeout');
        expect(reload).not.toHaveBeenCalled();
      } finally {
        vi.stubGlobal('MessageChannel', SavedMessageChannel);
      }

      // Unrelated controllerchange is ignored; mid-activation veto aborts reload when `next` takes control.
      replyMode = 'activate';
      let allowed = true;
      const pending = applyUpdate({ canReload: () => allowed });
      const unrelated = { postMessage: vi.fn() } as unknown as ServiceWorker;
      workers.controller = unrelated;
      workers.dispatchEvent(new Event('controllerchange'));
      expect(reload).not.toHaveBeenCalled();

      allowed = false;
      workers.controller = next as unknown as ServiceWorker;
      next.state = 'activated';
      workers.dispatchEvent(new Event('controllerchange'));
      await expect(pending).resolves.toBe('aborted');
      expect(reload).not.toHaveBeenCalled();

      // Once clean again, retrying reload proceeds immediately on the already-activated worker.
      allowed = true;
      await expect(applyUpdate({ canReload: () => allowed })).resolves.toBe('reloading');
      expect(reload).toHaveBeenCalledTimes(1);
    } finally {
      unsub();
      resetStudioUpdateForTests();
      vi.unstubAllGlobals();
    }
  });

  it('precaches every icon the Studio page declares, and every precached static file ships in public/', () => {
    const list = /const PRECACHE_URLS = \[([\s\S]*?)\];/.exec(SW_SOURCE)?.[1] ?? '';
    const precached = [...list.matchAll(/'([^']+)'/g)].map((m) => m[1]!);
    const studioHtml = fs.readFileSync(path.join(WEB_ROOT, 'studio.html'), 'utf8');
    const icons = [...studioHtml.matchAll(/<link rel="(?:icon|manifest)"[^>]*href="([^"]+)"/g)].map((m) => m[1]!);
    expect(icons).toContain('/favicon.ico');
    expect(precached).toEqual(expect.arrayContaining(icons));
    for (const url of precached.filter((u) => path.extname(u))) {
      expect(fs.existsSync(path.join(WEB_ROOT, 'public', url)), `sw.js precaches ${url}, which public/ lacks`).toBe(true);
    }
  });
});
