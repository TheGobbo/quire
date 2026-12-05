import { beforeEach, describe, expect, it, vi } from 'vitest';

const wasmClientMocks = vi.hoisted(() => ({
  init: vi.fn(async () => undefined),
  constructed: vi.fn(),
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
    constructor() {
      wasmClientMocks.constructed();
    }
    init = wasmClientMocks.init;
  },
}));

import { createQuireClient } from './factory';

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

function stubBrowserWindow() {
  vi.stubGlobal('window', {
    location: { search: '' },
    setTimeout: globalThis.setTimeout.bind(globalThis),
    clearTimeout: globalThis.clearTimeout.bind(globalThis),
  });
}

describe('createQuireClient runtime probe', () => {
  beforeEach(() => {
    wasmClientMocks.init.mockReset().mockResolvedValue(undefined);
    wasmClientMocks.constructed.mockReset();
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
});
