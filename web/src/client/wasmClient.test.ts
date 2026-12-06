import { beforeEach, describe, expect, it, vi } from 'vitest';

const browserAssetMocks = vi.hoisted(() => ({
  loadBrowserAssets: vi.fn(async () => []),
  saveBrowserAsset: vi.fn(async () => undefined),
  deleteBrowserAsset: vi.fn(async () => undefined),
}));

vi.mock('./browserAssetStore', () => browserAssetMocks);

import { QuireError } from './types';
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
        } else if (data.method === 'removeLocalAsset') {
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

      expect(await client.removeLocalAsset('fonts', 'FontA.ttf')).toBe(true);
      expect(rebuildCalls).toEqual([[{ id: 'FontB.ttf', bytes: [4, 5, 6] }]]);

      // Removing the second font afterwards clears the worker cleanly without detached-buffer errors.
      expect(await client.removeLocalAsset('fonts', 'FontB.ttf')).toBe(true);
      expect(rebuildCalls[1]).toEqual([]);

      // A font that is no longer loaded reports that nothing was removed.
      expect(await client.removeLocalAsset('fonts', 'FontA.ttf')).toBe(false);

      // Craft-asset removal also treats IndexedDB cleanup as best-effort once worker state updates.
      expect(await client.removeLocalAsset('ornaments', 'fleuron')).toBe(true);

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

  it('reconstructs QuireError with code and oversize details, routes closeProject, and forwards volumeId on replaceBookAsset', async () => {
    const sentMessages: PostedMessage[] = [];

    class FakeWorker {
      onmessage: ((event: MessageEvent) => void) | null = null;
      onerror: ((event: ErrorEvent) => void) | null = null;
      constructor(_url: string | URL, _opts?: WorkerOptions) {}
      postMessage(data: PostedMessage) {
        sentMessages.push(data);
        if (data.method === 'init') {
          this.onmessage?.({
            data: { id: data.id, ok: true, result: { version: '2026.11.25' } },
          } as MessageEvent);
        } else if (data.method === 'compileBook') {
          this.onmessage?.({
            data: {
              id: data.id,
              ok: false,
              error: 'reworded wasm oversize message',
              errorCode: 'volume_too_large',
              errorOversize: {
                volume_id: 3,
                words: 510_000,
                estimated_pages: 1_750,
                max_words: 450_000,
                max_pages: 1_500,
              },
            },
          } as MessageEvent);
        } else if (data.method === 'replaceBookAsset') {
          this.onmessage?.({
            data: { id: data.id, ok: true, result: { asset_id: 'fig-1' } },
          } as MessageEvent);
        } else if (data.method === 'closeProject') {
          this.onmessage?.({
            data: { id: data.id, ok: true, result: null },
          } as MessageEvent);
        }
      }
      terminate() {}
    }

    vi.stubGlobal('Worker', FakeWorker);
    try {
      const client = new WasmWorkerQuireClient();
      // Calling closeProject before worker initialization is a safe no-op.
      await client.closeProject();
      expect(sentMessages).toHaveLength(0);

      await client.init();

      let caught: unknown;
      try {
        await client.compileBook(3);
      } catch (err) {
        caught = err;
      }
      expect(caught).toBeInstanceOf(QuireError);
      expect((caught as QuireError).code).toBe('volume_too_large');
      expect((caught as QuireError).oversize).toEqual({
        volume_id: 3,
        words: 510_000,
        estimated_pages: 1_750,
        max_words: 450_000,
        max_pages: 1_500,
      });

      await client.replaceBookAsset('fig-1', 'fig.png', new Uint8Array([1, 2, 3]), 'image/png', 2);
      const replaceCall = sentMessages.find((m) => m.method === 'replaceBookAsset');
      expect(replaceCall?.args[0]).toBe('fig-1');
      expect(replaceCall?.args[1]).toBe('image/png');
      expect(replaceCall?.args[3]).toBe(2);

      await client.closeProject();
      expect(sentMessages.some((m) => m.method === 'closeProject')).toBe(true);

      await client.dispose();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('propagates typed wasm_oom and wasm_panic codes on fatal traps and worker.onerror', async () => {
    const workers: FakeWorker[] = [];
    let mode: 'oom' | 'panic' = 'oom';
    let terminated = 0;

    class FakeWorker {
      onmessage: ((event: MessageEvent) => void) | null = null;
      onerror: ((event: ErrorEvent) => void) | null = null;
      constructor(_url: string | URL, _opts?: WorkerOptions) {
        workers.push(this);
      }
      postMessage(data: PostedMessage) {
        if (data.method === 'init') {
          this.onmessage?.({
            data: { id: data.id, ok: true, result: { version: '2026.11.29' } },
          } as MessageEvent);
        } else if (data.method === 'compileBook') {
          this.onmessage?.({
            data: {
              id: data.id,
              ok: false,
              error: 'opaque fatal text without keywords',
              errorCode: mode === 'oom' ? 'wasm_oom' : 'wasm_panic',
            },
          } as MessageEvent);
        }
      }
      terminate() {
        terminated += 1;
      }
    }

    vi.stubGlobal('Worker', FakeWorker);
    try {
      const fatalEvents: Array<{ msg: string; code?: string }> = [];
      const client = new WasmWorkerQuireClient();
      client.onFatalReset((msg, code) => fatalEvents.push({ msg, code }));
      await client.init();

      // Typed wasm_oom triggers worker reset even when the message text lacks OOM keywords.
      mode = 'oom';
      await expect(client.compileBook(1)).rejects.toMatchObject({
        name: 'QuireError',
        code: 'wasm_oom',
      });
      expect(terminated).toBe(1);
      expect(fatalEvents[0]).toEqual({ msg: 'opaque fatal text without keywords', code: 'wasm_oom' });

      // Re-init after reset and verify typed wasm_panic also resets cleanly.
      await client.init();
      mode = 'panic';
      await expect(client.compileBook(1)).rejects.toMatchObject({
        name: 'QuireError',
        code: 'wasm_panic',
      });
      expect(terminated).toBe(2);
      expect(fatalEvents[1]).toEqual({
        msg: 'opaque fatal text without keywords',
        code: 'wasm_panic',
      });

      // worker.onerror preserves OOM classification instead of hardcoding wasm_panic.
      await client.init();
      const workerRef = workers.at(-1) ?? null;
      workerRef?.onerror?.({ message: 'WebAssembly.Memory allocation failed' } as ErrorEvent);
      expect(fatalEvents[2]).toEqual({
        msg: 'WebAssembly.Memory allocation failed',
        code: 'wasm_oom',
      });

      await client.dispose();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('forwards Wave 1A split previews, page_kind, and expected_state_version to the worker', async () => {
    const sent: PostedMessage[] = [];
    class FakeWorker {
      onmessage: ((event: MessageEvent) => void) | null = null;
      onerror: ((event: ErrorEvent) => void) | null = null;
      constructor(_url: string | URL, _opts?: WorkerOptions) {}
      postMessage(data: PostedMessage) {
        sent.push(data);
        const result = data.method === 'init' ? { version: '2026.12.01' } : {};
        this.onmessage?.({ data: { id: data.id, ok: true, result } } as MessageEvent);
      }
      terminate() {}
    }

    vi.stubGlobal('Worker', FakeWorker);
    try {
      const client = new WasmWorkerQuireClient();
      await client.init();
      await client.previewPhysicalSplits([{ title: 'Book I', node_ids: [1] }], {
        subtitlePattern: 'Vol {n}',
      });
      await client.previewAutoSplits({
        targetPages: 280,
        respectContainers: true,
        subtitlePattern: 'Vol {n}',
      });
      await client.setPhysicalSplits([{ title: 'Book I', node_ids: [1] }], {
        expectedStateVersion: 7,
      });
      await client.previewChapterSvg(1, undefined, 2, 0, false, 'end_page');
      await client.nudgeTrailingPages({
        volumeId: 1,
        maxLeadingDeltaPt: 0.5,
        maxTrackingEm: 0.015,
        dryRun: false,
        expectedStateVersion: 10,
      });

      const forwarded = sent.slice(1).map((m) => ({ method: m.method, args: m.args }));
      expect(forwarded).toEqual([
        {
          method: 'previewPhysicalSplits',
          args: [[{ title: 'Book I', node_ids: [1] }], { subtitlePattern: 'Vol {n}' }],
        },
        {
          method: 'previewAutoSplits',
          args: [{ targetPages: 280, respectContainers: true, subtitlePattern: 'Vol {n}' }],
        },
        {
          method: 'setPhysicalSplits',
          args: [[{ title: 'Book I', node_ids: [1] }], { expectedStateVersion: 7 }],
        },
        {
          method: 'previewChapterSvg',
          args: [1, undefined, 2, 0, false, 'end_page'],
        },
        {
          method: 'nudgeTrailingPages',
          args: [
            {
              volumeId: 1,
              maxLeadingDeltaPt: 0.5,
              maxTrackingEm: 0.015,
              dryRun: false,
              expectedStateVersion: 10,
            },
          ],
        },
      ]);

      await client.dispose();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('forwards Wave 2A batch replace, book-pages dry-run/added_page preview, and edit skip/only calls to the worker', async () => {
    const sent: PostedMessage[] = [];
    class FakeWorker {
      onmessage: ((event: MessageEvent) => void) | null = null;
      onerror: ((event: ErrorEvent) => void) | null = null;
      constructor(_url: string | URL, _opts?: WorkerOptions) {}
      postMessage(data: PostedMessage) {
        sent.push(data);
        if (data.method === 'init') {
          this.onmessage?.({ data: { id: data.id, ok: true, result: { version: '2026.11.29' } } } as MessageEvent);
        } else if (data.method === 'discardBookAssetBatch') {
          this.onmessage?.({ data: { id: data.id, ok: true, result: true } } as MessageEvent);
        } else {
          this.onmessage?.({ data: { id: data.id, ok: true, result: {} } } as MessageEvent);
        }
      }
      terminate() {}
    }

    vi.stubGlobal('Worker', FakeWorker);
    try {
      const client = new WasmWorkerQuireClient();
      await client.init();

      await client.stageBookAssetBatchZip('plates.zip', new Uint8Array([0x50, 0x4b, 0x03, 0x04]), 2);
      await client.stageBookAssetBatchFiles(
        [
          { filename: 'plate-01.png', bytes: new Uint8Array([1, 2, 3]) },
          { filename: 'huge.png', declaredSizeBytes: 70 * 1024 * 1024 },
        ],
        1,
      );
      await client.applyBookAssetBatch('batch-1', {
        selectedAssetIds: ['img-1'],
        expectedStateVersion: 12,
      });
      expect(await client.discardBookAssetBatch('batch-1')).toBe(true);
      await client.previewTypographyImpact(
        1,
        { include_end_page: true },
        { expectedStateVersion: 13 },
      );
      await client.setTypography(1, { font_size_pt: 11 }, { expectedStateVersion: 13 });
      await client.previewChapterSvg(1, undefined, 1, 0, false, 'added_page', 'dedication-1');
      await client.replaceText({
        find: 'foo',
        replace: 'bar',
        caseSensitive: true,
        dryRun: false,
        includeTitles: false,
        only: [{ node_id: 2, block_index: 0, ordinal: 1 }],
      });
      await client.applySmartTypography({
        dryRun: false,
        skip: [{ node_id: 2, block_index: 3, ordinal: 0 }],
      });

      const calls = sent.slice(1);
      expect(calls.map((c) => c.method)).toEqual([
        'stageBookAssetBatchZip',
        'stageBookAssetBatchFiles',
        'applyBookAssetBatch',
        'discardBookAssetBatch',
        'previewTypographyImpact',
        'setTypography',
        'previewChapterSvg',
        'replaceText',
        'applySmartTypography',
      ]);
      expect(calls[0].args[0]).toBe('plates.zip');
      expect(Array.from(calls[0].args[1] as Uint8Array)).toEqual([0x50, 0x4b, 0x03, 0x04]);
      expect(calls[0].args[2]).toBe(2);
      expect(calls[1].args[0]).toEqual([
        { filename: 'plate-01.png', mime: 'image/png', byte_offset: 0, byte_len: 3 },
        {
          filename: 'huge.png',
          mime: 'image/png',
          byte_offset: 3,
          byte_len: 0,
          declared_size_bytes: 70 * 1024 * 1024,
        },
      ]);
      expect(Array.from(calls[1].args[1] as Uint8Array)).toEqual([1, 2, 3]);
      expect(calls[1].args[2]).toBe(1);
      expect(calls[2].args).toEqual([
        'batch-1',
        { selectedAssetIds: ['img-1'], expectedStateVersion: 12 },
      ]);
      expect(calls[3].args).toEqual(['batch-1']);
      expect(calls[4].args).toEqual([1, { include_end_page: true }, { expectedStateVersion: 13 }]);
      expect(calls[5].args).toEqual([1, { font_size_pt: 11 }, { expectedStateVersion: 13 }]);
      expect(calls[6].args).toEqual([1, undefined, 1, 0, false, 'added_page', 'dedication-1']);
      expect(calls[7].args).toEqual([
        {
          find: 'foo',
          replace: 'bar',
          caseSensitive: true,
          dryRun: false,
          includeTitles: false,
          only: [{ node_id: 2, block_index: 0, ordinal: 1 }],
        },
      ]);
      expect(calls[8].args).toEqual([
        {
          dryRun: false,
          skip: [{ node_id: 2, block_index: 3, ordinal: 0 }],
        },
      ]);

      await client.dispose();
    } finally {
      vi.unstubAllGlobals();
    }
  });
});
