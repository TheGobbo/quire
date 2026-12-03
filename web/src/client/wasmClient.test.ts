import { beforeEach, describe, expect, it, vi } from 'vitest';

const browserAssetMocks = vi.hoisted(() => ({
  loadBrowserAssets: vi.fn(async () => []),
  saveBrowserAsset: vi.fn(async () => undefined),
  deleteBrowserAsset: vi.fn(async () => undefined),
}));

vi.mock('./browserAssetStore', () => browserAssetMocks);

import { WasmWorkerQuireClient } from './wasmClient';

interface PostedMessage {
  id: number;
  method: string;
  args: unknown[];
}

describe('WasmWorkerQuireClient', () => {
  beforeEach(() => {
    browserAssetMocks.loadBrowserAssets.mockReset().mockResolvedValue([]);
    browserAssetMocks.saveBrowserAsset.mockReset().mockResolvedValue(undefined);
    browserAssetMocks.deleteBrowserAsset.mockReset().mockResolvedValue(undefined);
  });

  it('awaits in-flight initPromise before sending concurrent calls to the worker', async () => {
    let initCallId: number | null = null;
    const workers: FakeWorker[] = [];

    class FakeWorker {
      onmessage: ((event: MessageEvent) => void) | null = null;
      onerror: ((event: ErrorEvent) => void) | null = null;
      readonly sent: PostedMessage[] = [];
      constructor(_url: string | URL, _opts?: WorkerOptions) {
        workers.push(this);
      }
      postMessage(data: PostedMessage) {
        this.sent.push(data);
        if (data.method === 'init') {
          initCallId = data.id;
        } else if (data.method === 'listLocalAssets') {
          this.reply(data.id, {
            fonts: [],
            initials: [],
            ornaments: [],
            pages: [],
            loaded_font_families: ['Liberation Serif'],
            font_families: { 'times.ttf': ['Times New Roman'] },
          });
        }
      }
      reply(id: number, result: unknown) {
        this.onmessage?.({ data: { id, ok: true, result } } as MessageEvent);
      }
      terminate() {}
    }

    vi.stubGlobal('Worker', FakeWorker);
    try {
      const client = new WasmWorkerQuireClient();
      const initP = client.init();
      const listP = client.listLocalAssets();

      // While init is still pending, listLocalAssets must NOT bypass init and post directly.
      await Promise.resolve();
      await Promise.resolve();
      expect(workers).toHaveLength(1);
      expect(workers[0].sent.map((m) => m.method)).toEqual(['init']);
      expect(initCallId).not.toBeNull();

      workers[0].reply(initCallId!, { version: '2026.11.25' });
      const [, assets] = await Promise.all([initP, listP]);
      expect(workers[0].sent.map((m) => m.method)).toEqual(['init', 'listLocalAssets']);
      expect(assets.loaded_font_families).toEqual(['Liberation Serif']);
      expect(assets.font_families).toEqual({ 'times.ttf': ['Times New Roman'] });

      await client.dispose();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('preserves other loaded user fonts in memory when deleting a font while IndexedDB fails', async () => {
    const rebuildCalls: Array<Array<{ id: string; bytes: number[] }>> = [];

    class FakeWorker {
      onmessage: ((event: MessageEvent) => void) | null = null;
      onerror: ((event: ErrorEvent) => void) | null = null;
      constructor(_url: string | URL, _opts?: WorkerOptions) {}
      postMessage(data: PostedMessage) {
        if (data.method === 'init') {
          this.reply(data.id, { version: '2026.11.25' });
        } else if (data.method === 'registerUserFont') {
          const [filename] = data.args as [string, Uint8Array, boolean];
          this.reply(data.id, {
            families: ['Custom Serif'],
            filenames: [filename],
            skippedVariableCount: 0,
            replacedNames: [],
          });
        } else if (data.method === 'rebuildUserFonts') {
          const [remaining] = data.args as [Array<{ id: string; bytes: Uint8Array }>];
          rebuildCalls.push(remaining.map((f) => ({ id: f.id, bytes: Array.from(f.bytes) })));
          this.reply(data.id, true);
        }
      }
      reply(id: number, result: unknown) {
        this.onmessage?.({ data: { id, ok: true, result } } as MessageEvent);
      }
      terminate() {}
    }

    vi.stubGlobal('Worker', FakeWorker);
    try {
      const client = new WasmWorkerQuireClient();
      await client.init();

      await client.registerUserFont('FontA.ttf', new Uint8Array([1, 2, 3]), true);
      await client.registerUserFont('FontB.ttf', new Uint8Array([4, 5, 6]), true);

      // Simulate IndexedDB eviction / failure during deletion.
      browserAssetMocks.deleteBrowserAsset.mockRejectedValue(new Error('IDB blocked'));
      browserAssetMocks.loadBrowserAssets.mockRejectedValue(new Error('IDB evicted'));

      await client.removeLocalAsset('fonts', 'FontA.ttf');
      expect(rebuildCalls).toEqual([[{ id: 'FontB.ttf', bytes: [4, 5, 6] }]]);

      // Removing the second font afterwards clears the worker cleanly without detached-buffer errors.
      await client.removeLocalAsset('fonts', 'FontB.ttf');
      expect(rebuildCalls[1]).toEqual([]);

      await client.dispose();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('rebuilds worker fonts and returns refreshed families when overwriting an existing font of identical casing', async () => {
    const rebuildCalls: Array<Array<{ id: string; bytes: number[] }>> = [];
    let regCount = 0;

    class FakeWorker {
      onmessage: ((event: MessageEvent) => void) | null = null;
      onerror: ((event: ErrorEvent) => void) | null = null;
      constructor(_url: string | URL, _opts?: WorkerOptions) {}
      postMessage(data: PostedMessage) {
        if (data.method === 'init') {
          this.reply(data.id, { version: '2026.11.25' });
        } else if (data.method === 'registerUserFont') {
          regCount += 1;
          const [filename] = data.args as [string, Uint8Array, boolean];
          this.reply(data.id, {
            families: regCount === 1 ? ['Family A'] : ['Family A', 'Family B'],
            filenames: [filename],
            skippedVariableCount: 0,
            replacedNames: [],
            overwroteExisting: regCount > 1,
          });
        } else if (data.method === 'rebuildUserFonts') {
          const [remaining] = data.args as [Array<{ id: string; bytes: Uint8Array }>];
          rebuildCalls.push(remaining.map((f) => ({ id: f.id, bytes: Array.from(f.bytes) })));
          this.reply(data.id, ['Family B', 'Liberation Serif']);
        }
      }
      reply(id: number, result: unknown) {
        this.onmessage?.({ data: { id, ok: true, result } } as MessageEvent);
      }
      terminate() {}
    }

    vi.stubGlobal('Worker', FakeWorker);
    try {
      const client = new WasmWorkerQuireClient();
      await client.init();

      const first = await client.registerUserFont('mystery.ttf', new Uint8Array([1, 2]), true);
      expect(first.families).toEqual(['Family A']);
      expect(rebuildCalls).toHaveLength(0);

      const second = await client.registerUserFont('mystery.ttf', new Uint8Array([9, 8]), true);
      expect(rebuildCalls).toEqual([[{ id: 'mystery.ttf', bytes: [9, 8] }]]);
      expect(second.families).toEqual(['Family B', 'Liberation Serif']);

      await client.dispose();
    } finally {
      vi.unstubAllGlobals();
    }
  });
});
