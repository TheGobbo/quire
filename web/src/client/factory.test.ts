import { beforeEach, describe, expect, it, vi } from 'vitest';

import type { BootProgress } from './types';

const wasmClientMocks = vi.hoisted(() => ({
  init: vi.fn(async () => undefined),
  constructed: vi.fn(),
  lastProgressCb: null as ((progress: BootProgress) => void) | null,
}));

vi.mock('./wasmClient', () => ({
  WasmWorkerQuireClient: class MockWasmWorkerQuireClient {
    readonly info = {
      mode: 'browser_wasm' as const,
      version: '2026.11.25',
      capabilities: {
        bookshelf: false,
        localAssets: false,
        localMcp: false,
        customThemeCss: false,
        canShutdown: false,
        draftRecovery: true,
      },
    };
    constructor(onBootProgress?: (progress: BootProgress) => void) {
      wasmClientMocks.lastProgressCb = onBootProgress ?? null;
      wasmClientMocks.constructed();
    }
    init = wasmClientMocks.init;
  },
}));

import { createQuireClient, prefetchStudioClient } from './factory';

function jsonResponse(
  body: unknown,
  status = 200,
  extraHeaders?: Record<string, string>,
): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { 'Content-Type': 'application/json', ...extraHeaders },
  });
}

function stubBrowserWindow(location: Partial<Location> = {}) {
  vi.stubGlobal('window', {
    location: { search: '', ...location },
    setTimeout: globalThis.setTimeout.bind(globalThis),
    clearTimeout: globalThis.clearTimeout.bind(globalThis),
  });
}

describe('createQuireClient runtime probe', () => {
  beforeEach(() => {
    wasmClientMocks.init.mockReset().mockResolvedValue(undefined);
    wasmClientMocks.constructed.mockReset();
    wasmClientMocks.lastProgressCb = null;
  });

  it('retries once on a transient network error or 5xx before connecting to Local Native', async () => {
    stubBrowserWindow();
    let infoCalls = 0;
    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      if (url === '/api/info') {
        infoCalls += 1;
        if (infoCalls === 1) {
          throw new DOMException('timed out', 'AbortError');
        }
        return jsonResponse({
          name: 'quire',
          mode: 'local_native',
          version: '2026.12.01',
          can_shutdown: true,
          local_mcp_url: 'http://127.0.0.1:7420/mcp',
        });
      }
      if (url === '/mcp' && init?.method === 'POST') {
        const req = JSON.parse(String(init.body ?? '{}')) as { id: number };
        return jsonResponse({ jsonrpc: '2.0', id: req.id, result: {} }, 200, {
          'Mcp-Session-Id': 'sid-1',
        });
      }
      throw new Error(`Unexpected request: ${url}`);
    });
    vi.stubGlobal('fetch', fetchMock);
    try {
      const onModeDetected = vi.fn();
      const client = await createQuireClient(undefined, onModeDetected);
      expect(infoCalls).toBe(2);
      expect(onModeDetected).toHaveBeenCalledWith('local_native');
      expect(client.info.mode).toBe('local_native');
      expect(client.info.capabilities.canShutdown).toBe(true);
      expect(client.info.localMcpUrl).toBe('http://127.0.0.1:7420/mcp');
      expect(wasmClientMocks.constructed).not.toHaveBeenCalled();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('retries once on HTTP 503 and falls back to Browser WASM if both probes fail', async () => {
    stubBrowserWindow();
    let infoCalls = 0;
    const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
      if (String(input) === '/api/info') {
        infoCalls += 1;
        return new Response('Service Unavailable', { status: 503 });
      }
      throw new Error(`Unexpected request: ${String(input)}`);
    });
    vi.stubGlobal('fetch', fetchMock);
    try {
      const client = await createQuireClient();
      expect(infoCalls).toBe(2);
      expect(client.info.mode).toBe('browser_wasm');
      expect(wasmClientMocks.constructed).toHaveBeenCalledTimes(1);
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('does not retry a clean HTTP 404 from static hosting before falling back to Browser WASM', async () => {
    stubBrowserWindow();
    let infoCalls = 0;
    const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
      if (String(input) === '/api/info') {
        infoCalls += 1;
        return new Response('Not Found', { status: 404 });
      }
      throw new Error(`Unexpected request: ${String(input)}`);
    });
    vi.stubGlobal('fetch', fetchMock);
    try {
      const client = await createQuireClient();
      expect(infoCalls).toBe(1);
      expect(client.info.mode).toBe('browser_wasm');
      expect(wasmClientMocks.constructed).toHaveBeenCalledTimes(1);
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('never silently falls back to Browser WASM once /api/info confirms Local Native', async () => {
    stubBrowserWindow();
    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      if (url === '/api/info') {
        return jsonResponse({
          name: 'quire',
          mode: 'local_native',
          version: '2026.12.01',
          can_shutdown: true,
          local_mcp_url: 'http://127.0.0.1:7420/mcp',
        });
      }
      if (url === '/mcp' && init?.method === 'POST') {
        return jsonResponse({ error: 'server busy', code: 'server_busy' }, 503);
      }
      throw new Error(`Unexpected request: ${url}`);
    });
    vi.stubGlobal('fetch', fetchMock);
    try {
      await expect(createQuireClient()).rejects.toThrow(/server busy|503/i);
      expect(wasmClientMocks.constructed).not.toHaveBeenCalled();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('skips /api/info on non-loopback HTTPS origins while still probing loopback HTTPS and forced local_native', async () => {
    const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
      if (String(input) === '/api/info') {
        return new Response('Not Found', { status: 404 });
      }
      throw new Error(`Unexpected request: ${String(input)}`);
    });
    vi.stubGlobal('fetch', fetchMock);
    try {
      stubBrowserWindow({ protocol: 'https:', hostname: 'quire.magician.party' });
      const onModeDetected = vi.fn();
      const client = await createQuireClient(undefined, onModeDetected);
      expect(client.info.mode).toBe('browser_wasm');
      expect(onModeDetected).toHaveBeenCalledWith('browser_wasm');
      expect(fetchMock).not.toHaveBeenCalled();
      expect(wasmClientMocks.constructed).toHaveBeenCalledTimes(1);

      for (const host of ['localhost', '127.0.0.1', '[::1]']) {
        fetchMock.mockClear();
        stubBrowserWindow({ protocol: 'https:', hostname: host });
        await createQuireClient();
        expect(fetchMock).toHaveBeenCalledWith('/api/info', expect.anything());
      }

      fetchMock.mockClear();
      stubBrowserWindow({
        protocol: 'https:',
        hostname: 'quire.magician.party',
        search: '?runtime=local_native',
      });
      await createQuireClient();
      expect(fetchMock).toHaveBeenCalledWith('/api/info', expect.anything());
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('reports the browser runtime on a download visit and boots once when Studio opens', async () => {
    stubBrowserWindow({ protocol: 'https:', hostname: 'quire.magician.party' });
    try {
      let openStudio!: () => void;
      const studioOpened = new Promise<void>((resolve) => { openStudio = resolve; });
      prefetchStudioClient(studioOpened);
      const onModeDetected = vi.fn();
      const boot = createQuireClient(undefined, onModeDetected);
      expect(onModeDetected).toHaveBeenCalledWith('browser_wasm');
      expect(wasmClientMocks.constructed).not.toHaveBeenCalled();
      openStudio();
      openStudio();
      expect((await boot).info.mode).toBe('browser_wasm');
      expect(wasmClientMocks.constructed).toHaveBeenCalledTimes(1);
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('prewarms client boot once, replays mode and in-flight progress to late listeners, and retries fresh', async () => {
    stubBrowserWindow({ protocol: 'https:', hostname: 'quire.magician.party' });
    const fetchMock = vi.fn();
    vi.stubGlobal('fetch', fetchMock);
    let resolveInit!: () => void;
    wasmClientMocks.init.mockImplementationOnce(
      () =>
        new Promise<undefined>((resolve) => {
          resolveInit = () => resolve(undefined);
        }),
    );
    try {
      prefetchStudioClient();
      // Calling twice while in flight stays idempotent.
      prefetchStudioClient();
      expect(wasmClientMocks.constructed).toHaveBeenCalledTimes(1);
      expect(fetchMock).not.toHaveBeenCalled();

      const firstProgress: BootProgress = { loaded: 4_000_000, total: 20_000_000, phase: 'downloading' };
      wasmClientMocks.lastProgressCb?.(firstProgress);

      const onBootProgress = vi.fn();
      const onModeDetected = vi.fn();
      const clientPromise = createQuireClient(onBootProgress, onModeDetected);

      expect(onModeDetected).toHaveBeenCalledWith('browser_wasm');
      expect(onBootProgress).toHaveBeenCalledWith(firstProgress);

      const compiling: BootProgress = { loaded: 20_000_000, total: 20_000_000, phase: 'compiling' };
      wasmClientMocks.lastProgressCb?.(compiling);
      expect(onBootProgress).toHaveBeenLastCalledWith(compiling);

      resolveInit();
      const client = await clientPromise;
      expect(client.info.mode).toBe('browser_wasm');
      expect(wasmClientMocks.constructed).toHaveBeenCalledTimes(1);

      // A subsequent call (e.g. retryConnect) consumes nothing stale and starts fresh.
      await createQuireClient();
      expect(wasmClientMocks.constructed).toHaveBeenCalledTimes(2);

      // A prefetched boot that fails before consumption surfaces its error once and resets cleanly.
      wasmClientMocks.init.mockRejectedValueOnce(new Error('worker boot failed'));
      prefetchStudioClient();
      await Promise.resolve();
      await expect(createQuireClient()).rejects.toThrow('worker boot failed');
      const recovered = await createQuireClient();
      expect(recovered.info.mode).toBe('browser_wasm');
    } finally {
      vi.unstubAllGlobals();
    }
  });
});
