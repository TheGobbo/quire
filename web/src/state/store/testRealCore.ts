import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { vi } from 'vitest';
import { VirtualIndexedDb } from '@/client/testBrowserStorage';

const WEB_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../..');

/**
 * Runs the browser worker in this process, so `WasmClient` drives the real engine with the
 * default fonts the Studio loads. Call once per test file, before creating a client.
 */
export function useInProcessWorker() {
  vi.stubGlobal('indexedDB', new VirtualIndexedDb().factory);
  vi.stubGlobal('fetch', async (url: string | URL) => {
    const href = String(url);
    if (href.endsWith('.wasm')) {
      return new Response(readFileSync(path.join(WEB_ROOT, 'src/wasm-pkg/quire_wasm_bg.wasm')), {
        headers: { 'Content-Type': 'application/wasm' },
      });
    }
    try {
      return new Response(readFileSync(path.join(WEB_ROOT, 'public', new URL(href, 'http://local').pathname)));
    } catch {
      return new Response(null, { status: 404 });
    }
  });
  class InProcessWorker {
    onmessage: ((event: { data: unknown }) => void) | null = null;
    private ready: Promise<(event: { data: unknown }) => Promise<void>>;
    constructor() {
      const scope = {
        location: { origin: '' },
        postMessage: (data: unknown) => {
          queueMicrotask(() => this.onmessage?.({ data }));
        },
        onmessage: null as null | ((event: { data: unknown }) => Promise<void>),
      };
      vi.stubGlobal('self', scope);
      this.ready = (async () => {
        vi.resetModules();
        await import('@/client/quire.worker');
        return scope.onmessage!;
      })();
    }
    postMessage(data: unknown) {
      void this.ready.then((handle) => handle({ data }));
    }
    terminate() {}
  }
  vi.stubGlobal('Worker', InProcessWorker);
}
