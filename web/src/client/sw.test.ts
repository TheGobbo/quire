import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import vm from 'node:vm';
import { describe, expect, it, vi } from 'vitest';
import { collectStudioWarmAssets } from '../../vite.config';

const WEB_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const SW_SOURCE = fs.readFileSync(path.join(WEB_ROOT, 'public/sw.js'), 'utf8');

interface MockSwHarness {
  listeners: Map<string, Array<(event: unknown) => void>>;
  cacheMap: Map<string, Response>;
  putMock: ReturnType<typeof vi.fn>;
  fetchMock: ReturnType<typeof vi.fn>;
}

function loadServiceWorker(opts: {
  warmUrls?: string[];
  locales?: Record<string, string>;
  fetchImpl?: (input: RequestInfo | URL, init?: RequestInit) => Promise<Response>;
  putRejects?: boolean;
}): MockSwHarness {
  const listeners = new Map<string, Array<(event: unknown) => void>>();
  const cacheMap = new Map<string, Response>();
  const keyOf = (req: RequestInfo | URL): string => {
    if (typeof req === 'string') return new URL(req, 'https://quire.example').pathname;
    if (req instanceof URL) return req.pathname;
    return new URL(req.url, 'https://quire.example').pathname;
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
  const cachesMock = {
    open: vi.fn(async () => cacheObj),
    match: vi.fn(async (req: RequestInfo | URL) => cacheMap.get(keyOf(req))),
    keys: vi.fn(async () => ['quire-pwa-test']),
    delete: vi.fn(async () => true),
  };
  const fetchMock = vi.fn(
    opts.fetchImpl ??
      (async () => new Response('ok', { status: 200, headers: { 'Content-Type': 'text/javascript' } })),
  );
  const selfMock = {
    location: new URL('https://quire.example/sw.js'),
    Response,
    skipWaiting: vi.fn(),
    clients: { claim: vi.fn() },
    addEventListener: (type: string, fn: (event: unknown) => void) => {
      const list = listeners.get(type) ?? [];
      list.push(fn);
      listeners.set(type, list);
    },
  };
  let src = SW_SOURCE.replace(/\/\* __QUIRE_CACHE_NAME__ \*\/ '[^']*'/, "'quire-pwa-test'");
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
  return { listeners, cacheMap, putMock, fetchMock };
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

describe('Service Worker offline PWA & Studio warming', () => {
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
      fetchImpl: async (input, init) => {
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
      },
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
});
