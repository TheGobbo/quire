import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { vi } from 'vitest';
import type { CoreCommand } from '@/client/generated/core';
import { VirtualIndexedDb } from '@/client/testBrowserStorage';
import { parseErrorDetail, QuireError, type QuireErrorCode } from '@/client/types';
import type { WasmQuireSession } from '@/wasm-pkg/quire_wasm.js';

const WEB_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../..');

/** Runs one command on a session a test holds. A refusal arrives as the clients report it. */
export function runCore(engine: WasmQuireSession, command: CoreCommand) {
  try {
    return JSON.parse(engine.execute_command(JSON.stringify(command)));
  } catch (error) {
    const { message, code, structured } = error as Error & { code?: QuireErrorCode; structured?: unknown };
    throw new QuireError(message, code, parseErrorDetail(structured));
  }
}

/**
 * Runs the browser worker in this process, so `WasmClient` drives the real engine with the
 * default fonts the Studio loads. Call once per test file, before creating a client.
 */
export function useInProcessWorker() {
  const databases = new Map<string, VirtualIndexedDb>();
  vi.stubGlobal('indexedDB', {
    open(name: string, version?: number) {
      if (!databases.has(name)) databases.set(name, new VirtualIndexedDb());
      return databases.get(name)!.factory.open(name, version);
    },
  });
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
