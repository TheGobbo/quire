import { readFileSync } from 'node:fs';
import { beforeAll, beforeEach, describe, expect, it, vi } from 'vitest';
import {
  font_quarantine_finish_owner,
  font_quarantine_promote_dead_owners,
  font_quarantine_record_oom,
  font_quarantine_reenable,
  font_quarantine_remove,
  font_quarantine_set_owner_in_flight,
  initSync,
} from '../wasm-pkg/quire_wasm.js';

const browserAssetMocks = vi.hoisted(() => ({
  loadBrowserAssets: vi.fn(async () => []),
  replaceBrowserAssets: vi.fn(async () => true),
}));

vi.mock('./browserAssetStore', () => browserAssetMocks);

import { FONT_QUARANTINE_STORAGE_KEY, OWNER_LOCK_PREFIX } from './fontQuarantine';
import { isPatternFault, QuireError } from './types';
import { WasmWorkerQuireClient } from './wasmClient';

interface PostedMessage {
  id: number;
  method: string;
  args: unknown[];
}

describe('WasmWorkerQuireClient', () => {
  beforeEach(() => {
    browserAssetMocks.loadBrowserAssets.mockReset().mockResolvedValue([]);
    browserAssetMocks.replaceBrowserAssets.mockReset().mockResolvedValue(true);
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

  it('rebuilds the tab snapshot after font removal even when another tab added a font', async () => {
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
            extracted: [{ filename, bytes: data.args[1] }],
            stored: true,
            skippedVariableCount: 0,
            replacedNames: [],
          });
        } else if (data.method === 'rebuildUserFonts') {
          const [remaining] = data.args as [Array<{ id: string; bytes: Uint8Array }>];
          rebuildCalls.push(remaining.map((f) => ({ id: f.id, bytes: Array.from(f.bytes) })));
          this.reply(data.id, true);
        } else if (data.method === 'removeLocalAsset') {
          const [category, assetId, , names] = data.args as [string, string, unknown, string[]];
          this.reply(data.id, category === 'fonts' ? {
            removedNames: names.filter((name) => name === assetId),
            removedDigests: [],
            removedArchive: false,
          } : assetId);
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

      browserAssetMocks.loadBrowserAssets.mockResolvedValue([
        { category: 'fonts', id: 'Peer.ttf', mime: 'font/ttf', bytes: new Uint8Array([7]) },
      ] as never);

      expect(await client.removeLocalAsset('fonts', 'FontA.ttf')).toMatchObject({ changed: true });
      expect(rebuildCalls).toEqual([[{ id: 'FontB.ttf', bytes: [4, 5, 6] }]]);

      // Removing the second font afterwards clears the worker cleanly without detached-buffer errors.
      expect(await client.removeLocalAsset('fonts', 'FontB.ttf')).toMatchObject({ changed: true });
      expect(rebuildCalls[1]).toEqual([]);

      // A font that is no longer loaded reports that nothing was removed.
      expect(await client.removeLocalAsset('fonts', 'FontA.ttf')).toMatchObject({ changed: false });

      expect(browserAssetMocks.loadBrowserAssets).toHaveBeenCalledTimes(1);

      // The worker has already checked and committed this removal.
      expect(await client.removeLocalAsset('ornaments', 'fleuron')).toMatchObject({ changed: true });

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
            extracted: [{ filename, bytes: data.args[1] }],
            stored: true,
            skippedVariableCount: 0,
            replacedNames: [],
            overwroteExisting: regCount > 1,
            previousFontKey: 'regular',
          });
        } else if (data.method === 'rebuildUserFonts') {
          const [remaining] = data.args as [Array<{ id: string; bytes: Uint8Array }>];
          rebuildCalls.push(remaining.map((f) => ({ id: f.id, bytes: Array.from(f.bytes) })));
          this.reply(data.id, ['Family B', 'Liberation Serif']);
        } else if (data.method === 'archiveFontKey') {
          this.reply(data.id, rebuildCalls.length ? 'replacement' : 'regular');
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
      expect(first.project_changed).toBe(false);
      expect(rebuildCalls).toHaveLength(0);

      const second = await client.registerUserFont('mystery.ttf', new Uint8Array([9, 8]), true);
      expect(rebuildCalls).toEqual([[{ id: 'mystery.ttf', bytes: [9, 8] }]]);
      expect(second.families).toEqual(['Family B', 'Liberation Serif']);
      expect(second.project_changed).toBe(true);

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
              errorDetail: {
                oversize: {
                  volume_id: 3,
                  words: 510_000,
                  estimated_pages: 1_750,
                  max_words: 450_000,
                  max_pages: 1_500,
                },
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
      expect((caught as QuireError).detail.oversize).toEqual({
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

  it('sends each JSON client method to the worker as one typed CoreCommand', async () => {
    const sent: PostedMessage[] = [];
    const replies: Record<string, unknown> = {
      organize_literary: { created_node_id: 9, excluded: true },
      discard_book_asset_batch: { discarded: true },
      edit_text: { deleted: 2 },
    };
    class FakeWorker {
      onmessage: ((event: MessageEvent) => void) | null = null;
      onerror: ((event: ErrorEvent) => void) | null = null;
      constructor(_url: string | URL, _opts?: WorkerOptions) {}
      postMessage(data: PostedMessage) {
        sent.push(data);
        const cmd = data.args[0];
        const key = typeof cmd === 'object' && cmd ? Object.keys(cmd)[0] : String(cmd);
        const result = data.method === 'init' ? { version: '2026.12.08' } : (replies[key] ?? {});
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
      await client.previewChapterSvg(1, undefined, 1, 0, false, 'added_page', 'dedication-1');
      await client.nudgeTrailingPages({
        volumeId: 1,
        maxLeadingDeltaPt: 0.5,
        maxTrackingEm: 0.015,
        dryRun: false,
        expectedStateVersion: 10,
      });
      await client.previewBookAssetBatch('batch-1', {
        selectedAssetIds: ['img-1'],
        expectedStateVersion: 12,
      });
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
      await client.setTypography(1, { font_size_pt: 11 });
      await client.replaceText({
        scopeNodeIds: [2],
        ownOnly: true,
        find: '(foo)',
        replace: '$1bar',
        caseSensitive: true,
        regex: true,
        dryRun: false,
        includeTitles: false,
        captionPlacements: true,
        only: [{ node_id: 2, block_index: 0, ordinal: 1 }],
      });
      await client.applySmartTypography({
        scopeNodeIds: [],
        dryRun: false,
        captionPlacements: true,
        skip: [{ node_id: 2, block_index: 3, ordinal: 0 }],
      });
      expect(await client.organizeLiteraryGroup('part', 'Part I', [1, 2])).toBe(9);
      expect(await client.setNodeExcluded(4, true)).toBe(true);
      await client.updateNode(4, 'Renamed', 'part', false);
      await client.setMemoryProfile('low_memory');
      await client.setMaxCompilePagesOverride(null);
      expect(await client.deleteBlocks(4, [0, 1])).toBe(2);
      await client.deleteBlock(4, 3);
      await client.undo();
      await client.redo();
      await client.undo(14);
      await client.redo(15);

      expect(sent.slice(1).every((m) => m.method === 'command')).toBe(true);
      // JSON drops undefined fields, as the worker's `JSON.stringify` does.
      const commands = sent.slice(1).map((m) => JSON.parse(JSON.stringify(m.args[0])));
      expect(commands).toEqual([
        {
          set_physical_splits: {
            explicit: {
              splits: [{ title: 'Book I', node_ids: [1] }],
              subtitle_pattern: 'Vol {n}',
              dry_run: true,
            },
          },
        },
        {
          set_physical_splits: {
            auto: {
              target_pages: 280,
              subtitle_pattern: 'Vol {n}',
              respect_containers: true,
              dry_run: true,
            },
          },
        },
        {
          set_physical_splits: {
            explicit: {
              splits: [{ title: 'Book I', node_ids: [1] }],
              dry_run: false,
              expected_state_version: 7,
            },
          },
        },
        {
          preview_chapter: {
            volume_id: 1,
            max_pages: 1,
            page_offset: 0,
            allow_unassigned: false,
            format: 'svg',
            page_kind: 'added_page',
            added_page_id: 'dedication-1',
          },
        },
        {
          nudge_trailing_pages: {
            volume_id: 1,
            max_leading_delta_pt: 0.5,
            max_tracking_em: 0.015,
            dry_run: false,
            expected_state_version: 10,
          },
        },
        {
          apply_book_asset_batch: {
            batch_id: 'batch-1',
            selected_asset_ids: ['img-1'],
            expected_state_version: 12,
            dry_run: true,
          },
        },
        {
          apply_book_asset_batch: {
            batch_id: 'batch-1',
            selected_asset_ids: ['img-1'],
            expected_state_version: 12,
          },
        },
        { discard_book_asset_batch: { batch_id: 'batch-1' } },
        {
          set_typography: {
            volume_id: 1,
            patch: { include_end_page: true },
            dry_run: true,
            expected_state_version: 13,
          },
        },
        { set_typography: { volume_id: 1, patch: { font_size_pt: 11 }, dry_run: false } },
        {
          edit_text: {
            replace: {
              scope_node_ids: [2],
              find: '(foo)',
              replace: '$1bar',
              options: {
                case_sensitive: true,
                regex: true,
                include_titles: false,
                caption_placements: true,
                own_only: true,
                only: [{ node_id: 2, block_index: 0, ordinal: 1 }],
              },
              dry_run: false,
            },
          },
        },
        {
          edit_text: {
            smart_typography: {
              options: { caption_placements: true, skip: [{ node_id: 2, block_index: 3, ordinal: 0 }] },
              dry_run: false,
            },
          },
        },
        { organize_literary: { group: { kind: 'part', title: 'Part I', member_ids: [1, 2] } } },
        { organize_literary: { update: { node_id: 4, excluded: true } } },
        {
          organize_literary: {
            update: { node_id: 4, title: 'Renamed', kind: 'part', excluded: false },
          },
        },
        { set_session_limits: { memory_profile: 'low_memory' } },
        { set_session_limits: { max_compile_pages: null } },
        { edit_text: { delete_blocks: { node_id: 4, block_indices: [0, 1] } } },
        { edit_text: { delete_blocks: { node_id: 4, block_indices: [3] } } },
        'undo',
        'redo',
        { undo_at: 14 },
        { redo_at: 15 },
      ]);

      await client.dispose();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('reports a refused pattern and a PDF refusal of a replace by code and reason', async () => {
    const refusals = [
      { errorCode: 'invalid_input', errorDetail: { reason: 'invalid_pattern', causes: ['unclosed group'] } },
      { errorCode: 'invalid_input', errorDetail: { reason: 'pattern_too_complex', limit: 1_048_576 } },
      { errorCode: 'unsupported_for_pdf' },
    ];
    class FakeWorker {
      onmessage: ((event: MessageEvent) => void) | null = null;
      onerror: ((event: ErrorEvent) => void) | null = null;
      constructor(_url: string | URL, _opts?: WorkerOptions) {}
      postMessage({ id, method }: PostedMessage) {
        this.onmessage?.({ data: method === 'init'
          ? { id, ok: true, result: { version: '2026.12.08' } }
          : { id, ok: false, error: 'Refused', ...refusals.shift() },
        } as MessageEvent);
      }
      terminate() {}
    }
    vi.stubGlobal('Worker', FakeWorker);
    const client = new WasmWorkerQuireClient();
    const search = () => client.replaceText({
      find: '(', replace: '', caseSensitive: false, regex: true, includeTitles: true, dryRun: true,
    }).catch((error: unknown) => error);
    try {
      await client.init();
      const invalid = await search();
      expect(invalid).toMatchObject({
        code: 'invalid_input', detail: { reason: 'invalid_pattern', causes: ['unclosed group'] },
      });
      const complex = await search();
      expect(complex).toMatchObject({
        code: 'invalid_input', detail: { reason: 'pattern_too_complex', limit: 1_048_576 },
      });
      const pdf = await search();
      expect(pdf).toMatchObject({ code: 'unsupported_for_pdf' });
      expect([invalid, complex, pdf].map(isPatternFault)).toEqual([true, true, false]);
    } finally {
      await client.dispose();
      vi.unstubAllGlobals();
    }
  });

  it('restores both accepted session limits on a new worker in one command', async () => {
    const sent: PostedMessage[] = [];
    let refuse = false;
    class FakeWorker {
      onmessage: ((event: MessageEvent) => void) | null = null;
      onerror: ((event: ErrorEvent) => void) | null = null;
      constructor(_url: string | URL, _opts?: WorkerOptions) {}
      postMessage(data: PostedMessage) {
        sent.push(data);
        if (refuse && data.method === 'command') {
          this.onmessage?.({ data: { id: data.id, ok: false, error: 'Refused', errorCode: 'invalid_input' } } as MessageEvent);
          return;
        }
        const result = data.method === 'init' ? { version: '2026.12.08' } : {};
        this.onmessage?.({ data: { id: data.id, ok: true, result } } as MessageEvent);
      }
      terminate() {}
    }
    vi.stubGlobal('Worker', FakeWorker);
    try {
      const client = new WasmWorkerQuireClient();
      await client.setMemoryProfile('fast');
      await client.setMaxCompilePagesOverride(0);
      expect(sent).toEqual([]);
      await client.init();
      const commands = () => sent.filter((m) => m.method === 'command').map((m) => m.args[0]);
      const accepted = [{ set_session_limits: { memory_profile: 'fast', max_compile_pages: 0 } }];
      expect(commands()).toEqual(accepted);

      refuse = true;
      await expect(client.setMemoryProfile('low_memory')).rejects.toMatchObject({ code: 'invalid_input' });
      await expect(client.setMaxCompilePagesOverride(200)).rejects.toMatchObject({ code: 'invalid_input' });
      await client.dispose();
      sent.length = 0;
      refuse = false;
      await client.init();
      expect(commands()).toEqual(accepted);
      await client.dispose();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('rejects a malformed command with a structured invalid_input error and keeps the worker', async () => {
    let terminated = 0;
    class FakeWorker {
      onmessage: ((event: MessageEvent) => void) | null = null;
      onerror: ((event: ErrorEvent) => void) | null = null;
      constructor(_url: string | URL, _opts?: WorkerOptions) {}
      postMessage(data: PostedMessage) {
        const payload =
          data.method === 'init'
            ? { id: data.id, ok: true, result: { version: '2026.12.08' } }
            : {
                id: data.id,
                ok: false,
                error: 'invalid type: string "x", expected u32 at line 1 column 40',
                errorCode: 'invalid_input',
              };
        this.onmessage?.({ data: payload } as MessageEvent);
      }
      terminate() {
        terminated += 1;
      }
    }

    vi.stubGlobal('Worker', FakeWorker);
    try {
      const client = new WasmWorkerQuireClient();
      await client.init();
      await expect(client.getVolumeSettings(1)).rejects.toMatchObject({
        name: 'QuireError',
        code: 'invalid_input',
      });
      expect(terminated).toBe(0);
      await client.dispose();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('forwards chapter boundary edits and an optional structure policy to the worker', async () => {
    const sent: PostedMessage[] = [];
    const replies: Record<string, unknown> = {
      merge_with_previous: { merged_node_id: 5, target_node_id: 4 },
      split_at: { nodes_created: 1, created_node_ids: [12] },
    };
    class FakeWorker {
      onmessage: ((event: MessageEvent) => void) | null = null;
      onerror: ((event: ErrorEvent) => void) | null = null;
      constructor(_url: string | URL, _opts?: WorkerOptions) {}
      postMessage(data: PostedMessage) {
        sent.push(data);
        const organize = (data.args[0] as { organize_literary?: object } | undefined)
          ?.organize_literary;
        const result =
          data.method === 'init'
            ? { version: '2026.12.08' }
            : organize
              ? replies[Object.keys(organize)[0]]
              : {};
        this.onmessage?.({ data: { id: data.id, ok: true, result } } as MessageEvent);
      }
      terminate() {}
    }

    vi.stubGlobal('Worker', FakeWorker);
    try {
      const client = new WasmWorkerQuireClient();
      await client.init();
      await expect(client.mergeLiteraryWithPrevious(5)).resolves.toEqual({
        merged_node_id: 5,
        target_node_id: 4,
      });
      await expect(
        client.splitAt(
          [
            { node_id: 5, block_index: 3, keep_block: false },
            { node_id: 5, block_index: 9, keep_block: true },
          ],
          7,
        ),
      ).resolves.toEqual({ nodes_created: 1, created_node_ids: [12] });
      await client.splitAt([{ node_id: 5, block_index: 3 }], 7, true);
      await client.findChapterBreaks({ rule: 'chapter_label', max_chars: 80 });
      await client.importManuscript('a.md', new Uint8Array([1]));
      await client.importManuscript('b.md', new Uint8Array([1]), 'h2_chapters');
      await client.appendManuscript('c.md', new Uint8Array([1]), {
        mode: 'auto',
        structure_policy: 'single_chapter',
      });

      const forwarded = sent.slice(1).map((m) => ({ method: m.method, args: m.args }));
      expect(forwarded).toEqual([
        {
          method: 'command',
          args: [{ organize_literary: { merge_with_previous: { node_id: 5 } } }],
        },
        {
          method: 'command',
          args: [
            {
              organize_literary: {
                split_at: {
                  points: [
                    { node_id: 5, block_index: 3, keep_block: false },
                    { node_id: 5, block_index: 9, keep_block: true },
                  ],
                  expected_state_version: 7,
                },
              },
            },
          ],
        },
        {
          method: 'command',
          args: [
            {
              organize_literary: {
                split_at: {
                  points: [{ node_id: 5, block_index: 3 }],
                  expected_state_version: 7,
                  dry_run: true,
                },
              },
            },
          ],
        },
        {
          method: 'command',
          args: [{ find_chapter_breaks: { rule: 'chapter_label', max_chars: 80 } }],
        },
        { method: 'importManuscript', args: ['a.md', new Uint8Array([1]), undefined] },
        { method: 'importManuscript', args: ['b.md', new Uint8Array([1]), 'h2_chapters'] },
        {
          method: 'appendManuscript',
          args: ['c.md', new Uint8Array([1]), { mode: 'auto', structure_policy: 'single_chapter' }],
        },
      ]);

      await client.dispose();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('packs batch asset files into one buffer with a byte-range manifest', async () => {
    const sent: PostedMessage[] = [];
    class FakeWorker {
      onmessage: ((event: MessageEvent) => void) | null = null;
      onerror: ((event: ErrorEvent) => void) | null = null;
      constructor(_url: string | URL, _opts?: WorkerOptions) {}
      postMessage(data: PostedMessage) {
        sent.push(data);
        const result = data.method === 'init' ? { version: '2026.11.29' } : {};
        this.onmessage?.({ data: { id: data.id, ok: true, result } } as MessageEvent);
      }
      terminate() {}
    }

    vi.stubGlobal('Worker', FakeWorker);
    try {
      const client = new WasmWorkerQuireClient();
      await client.init();

      await client.stageBookAssetBatchZip('plates.zip', new Uint8Array([0x50, 0x4b, 0x03, 0x04]), 2);
      await expect(client.stageBookAssetBatchFiles([{ filename: 'missing.png' }]))
        .rejects.toMatchObject({ code: 'invalid_input' });
      await client.stageBookAssetBatchFiles(
        [
          { filename: 'plate-01.png', mime: ' image/png ', bytes: new Uint8Array([1, 2, 3]) },
          { filename: 'huge.png', declaredSizeBytes: 70 * 1024 * 1024 },
        ],
        1,
      );

      const calls = sent.slice(1);
      expect(calls.map((c) => c.method)).toEqual([
        'stageBookAssetBatchZip',
        'stageBookAssetBatchFiles',
      ]);
      expect(calls[0].args[0]).toBe('plates.zip');
      expect(Array.from(calls[0].args[1] as Uint8Array)).toEqual([0x50, 0x4b, 0x03, 0x04]);
      expect(calls[0].args[2]).toBe(2);
      expect(calls[1].args[0]).toEqual([
        { filename: 'plate-01.png', mime: 'image/png', byte_offset: 0, byte_len: 3 },
        {
          filename: 'huge.png',
          byte_offset: 3,
          byte_len: 0,
          declared_size_bytes: 70 * 1024 * 1024,
        },
      ]);
      expect(Array.from(calls[1].args[1] as Uint8Array)).toEqual([1, 2, 3]);
      expect(calls[1].args[2]).toBe(1);

      await client.dispose();
    } finally {
      vi.unstubAllGlobals();
    }
  });
});

describe('WasmWorkerQuireClient font quarantine', () => {
  const D1 = '1'.repeat(64);
  const D2 = '2'.repeat(64);
  const CRASHY = { digest: D1, name: 'Crashy.ttf', is_system_font: false };
  const OTHER = { digest: D2, name: 'Other.ttf', is_system_font: false };

  interface FontRef {
    digest: string;
    name: string;
    is_system_font: boolean;
  }
  beforeAll(() => {
    initSync({ module: readFileSync('src/wasm-pkg/quire_wasm_bg.wasm') });
  });

  interface StoredState {
    in_flight_by_owner?: Record<string, FontRef[]>;
    quarantined?: FontRef[];
    last_oom_key?: string;
  }

  function memoryStorage(initial?: Record<string, string>): Storage {
    const map = new Map<string, string>(Object.entries(initial ?? {}));
    return {
      get length() {
        return map.size;
      },
      clear: () => map.clear(),
      getItem: (key) => map.get(key) ?? null,
      key: (i) => Array.from(map.keys())[i] ?? null,
      removeItem: (key) => {
        map.delete(key);
      },
      setItem: (key, value) => {
        map.set(key, String(value));
      },
    };
  }

  function storageWith(state: StoredState): Storage {
    return memoryStorage({ [FONT_QUARANTINE_STORAGE_KEY]: JSON.stringify(state) });
  }

  function storedState(storage: Storage): StoredState {
    return JSON.parse(storage.getItem(FONT_QUARANTINE_STORAGE_KEY) ?? '{}');
  }

  /** Web Lock manager standing in for the browser's, shared by this tab and its siblings. */
  function installLocks(siblingOwners: string[] = [], beforeGrant?: () => Promise<void>): Set<string> {
    const held = new Set(siblingOwners.map((o) => `${OWNER_LOCK_PREFIX}${o}`));
    vi.stubGlobal('navigator', {
      locks: {
        async request<T>(name: string, callback: () => Promise<T>): Promise<T> {
          if (beforeGrant && name.startsWith(OWNER_LOCK_PREFIX)) await beforeGrant();
          held.add(name);
          return callback().finally(() => held.delete(name));
        },
        async query() {
          return { held: Array.from(held, (name) => ({ name })) };
        },
      },
    });
    return held;
  }

  /** Keep real Rust transitions while controlling worker timing and storage failures. */
  function coreTransition(method: string, args: unknown[]): unknown {
    const [raw, arg, extra] = args as [string, string, unknown];
    switch (method) {
      case 'setCompileFontOwnerInFlight':
        return { state_json: font_quarantine_set_owner_in_flight(raw, arg, JSON.stringify(extra)) };
      case 'finishCompileFontOwner':
        return { state_json: font_quarantine_finish_owner(raw, arg, Boolean(extra)) };
      case 'promoteDeadFontOwners':
        return JSON.parse(font_quarantine_promote_dead_owners(raw, JSON.stringify(arg), JSON.stringify(extra)));
      case 'recordOomFontOwners':
        return JSON.parse(font_quarantine_record_oom(raw, JSON.stringify(arg)));
      case 'reenableQuarantinedFont':
        return JSON.parse(font_quarantine_reenable(raw, arg));
      case 'removeQuarantinedFontRecord':
        return JSON.parse(font_quarantine_remove(raw, arg));
      default:
        throw new Error(method);
    }
  }

  function listedFonts(args: unknown[]) {
    return JSON.parse(args[0] as string).quarantined ?? [];
  }

  const CORE_TRANSITIONS = new Set([
    'setCompileFontOwnerInFlight',
    'finishCompileFontOwner',
    'promoteDeadFontOwners',
    'recordOomFontOwners',
    'reenableQuarantinedFont',
    'removeQuarantinedFontRecord',
  ]);

  type Handler = (msg: PostedMessage) => { result?: unknown; error?: string; errorCode?: string } | null;

  /**
   * Fake worker answering core transitions with `coreTransition` and other methods from
   * `handlers`. A handler returning `null` leaves the call pending; unknown methods resolve null.
   */
  function installFakeWorker(
    handlers: Record<string, Handler>,
    activeRefs: () => FontRef[] = () => [],
    beforeReply?: (data: PostedMessage) => void,
  ): PostedMessage[] {
    const sent: PostedMessage[] = [];
    class FakeWorker {
      onmessage: ((event: MessageEvent) => void) | null = null;
      onerror: ((event: ErrorEvent) => void) | null = null;
      postMessage(data: PostedMessage) {
        sent.push(data);
        const out =
          data.method === 'init'
            ? { result: { version: '2026.12.08' } }
            : data.method === 'activeUserFontRefs' || data.method === 'previewUserFontRefs'
              ? { result: activeRefs() }
              : CORE_TRANSITIONS.has(data.method)
                ? { result: coreTransition(data.method, data.args) }
                : handlers[data.method]
                  ? handlers[data.method](data)
                  : { result: null };
        if (!out) return;
        if (data.method === 'listLocalAssets' && !out.error) {
          out.result = { ...out.result as object, quarantined_fonts: listedFonts(data.args) };
        }
        if (data.method === 'reconcileFontQuarantine' && !handlers[data.method]) {
          out.result = { removed: [], blocked: [], families: [], bookChanged: false };
        }
        const payload =
          out.error !== undefined
            ? { id: data.id, ok: false, error: out.error, errorCode: out.errorCode }
            : { id: data.id, ok: true, result: out.result };
        beforeReply?.(data);
        this.onmessage?.({ data: payload } as MessageEvent);
      }
      terminate() {}
    }
    vi.stubGlobal('Worker', FakeWorker);
    return sent;
  }

  const registerHandler: Handler = (m) => ({
    result: {
      families: ['Crashy'], filenames: [m.args[0]], skippedVariableCount: 0,
      extracted: [{ filename: m.args[0], bytes: m.args[1] }], stored: true,
    },
  });

  beforeEach(() => {
    browserAssetMocks.loadBrowserAssets.mockReset().mockResolvedValue([]);
    browserAssetMocks.replaceBrowserAssets.mockReset().mockResolvedValue(true);
  });

  it.each(['getCompiledPdf', 'exportProjectArchive', 'exportManuscript', 'compileBook'] as const)(
    'discards a held %s reply when an unannounced peer decision arrives',
    async (method) => {
      const storage = memoryStorage();
      vi.stubGlobal('localStorage', storage);
      installLocks();
      const sent = installFakeWorker({
        registerUserFont: registerHandler,
        [method]: () => {
          storage.setItem(FONT_QUARANTINE_STORAGE_KEY, JSON.stringify({ quarantined: [CRASHY] }));
          return { result: new Uint8Array([9]) };
        },
      });
      const client = new WasmWorkerQuireClient();
      const changed = vi.fn();
      client.onLibraryChange(changed);
      try {
        await client.registerUserFont(CRASHY.name, new Uint8Array([7]));
        const request = method === 'getCompiledPdf' ? client.getCompiledPdf(1)
          : method === 'exportProjectArchive' ? client.exportProjectArchive()
            : method === 'exportManuscript' ? client.exportManuscript({ format: 'typst_bundle' })
              : client.compileBook(1);
        await expect(request).rejects.toMatchObject({ code: 'font_library_changed' });
        expect(changed).toHaveBeenCalledTimes(1);
        expect(sent.filter((m) => m.method === method)).toHaveLength(1);
        expect(sent.filter((m) => m.method === 'reconcileFontQuarantine')).toHaveLength(1);
        expect((await client.listLocalAssets()).quarantined_fonts).toEqual([CRASHY]);
      } finally {
        await client.dispose();
        vi.unstubAllGlobals();
      }
    },
  );

  it.each([false, true])('keeps a committed nudge, discarding only a held preview (dry run %s)', async (dryRun) => {
    const storage = memoryStorage();
    vi.stubGlobal('localStorage', storage);
    installLocks();
    const report = { dry_run: dryRun, applied: !dryRun };
    const sent = installFakeWorker({
      registerUserFont: registerHandler,
      command: () => {
        const next = { ...storedState(storage), quarantined: [CRASHY] };
        storage.setItem(FONT_QUARANTINE_STORAGE_KEY, JSON.stringify(next));
        return { result: report };
      },
    }, () => [CRASHY]);
    const client = new WasmWorkerQuireClient();
    const changed = vi.fn();
    client.onLibraryChange(changed);
    try {
      await client.registerUserFont(CRASHY.name, new Uint8Array([7]));
      const request = client.nudgeTrailingPages({ volumeId: 1, maxLeadingDeltaPt: 1, maxTrackingEm: 0.1, dryRun });
      if (dryRun) await expect(request).rejects.toMatchObject({ code: 'font_library_changed' });
      else await expect(request).resolves.toEqual(report);
      expect(changed).toHaveBeenCalledTimes(1);
      expect(sent.filter((m) => m.method === 'command')).toHaveLength(1);
      expect(storedState(storage).in_flight_by_owner).toBeUndefined();
    } finally {
      await client.dispose();
      vi.unstubAllGlobals();
    }
  });

  it.each(['pagehide', 'dispose', 'worker reset', 'visibilitychange'])(
    'checks a delayed owner lock after %s before arming or dispatching',
    async (event) => {
      const storage = memoryStorage();
      const tab = new EventTarget();
      vi.stubGlobal('localStorage', storage);
      vi.stubGlobal('window', tab);
      const sent = installFakeWorker({
        registerUserFont: registerHandler,
        compileBook: () => ({ result: { diagnostics: {}, pdfBytes: null } }),
        listLocalAssets: () => ({ error: 'WASM panic: test', errorCode: 'wasm_panic' }),
      }, () => [CRASHY]);
      const client = new WasmWorkerQuireClient();
      const locks = installLocks([], async () => {
        if (event === 'dispose') await client.dispose();
        else if (event === 'worker reset') {
          await expect(client.listLocalAssets()).rejects.toMatchObject({ code: 'wasm_panic' });
        } else tab.dispatchEvent(new Event(event));
      });
      try {
        await client.registerUserFont(CRASHY.name, new Uint8Array([7]));
        const request = client.compileBook(1);
        const active = event === 'visibilitychange';
        if (active) await request;
        else await expect(request).rejects.toMatchObject({ code: 'font_library_changed' });
        expect(sent.filter((m) => m.method === 'init')).toHaveLength(1);
        expect(sent.some((m) => m.method === 'setCompileFontOwnerInFlight')).toBe(active);
        expect(sent.some((m) => m.method === 'compileBook')).toBe(active);
        expect(storage.length).toBe(0);
        expect(locks.size).toBe(0);
      } finally {
        await client.dispose();
        vi.unstubAllGlobals();
      }
    },
  );

  it.each(['activeUserFontRefs', 'setCompileFontOwnerInFlight', 'finishCompileFontOwner'])(
    'prevents a late %s reply from restoring an abandoned owner',
    async (method) => {
      const storage = memoryStorage();
      const tab = new EventTarget();
      vi.stubGlobal('localStorage', storage);
      vi.stubGlobal('window', tab);
      const locks = installLocks();
      const sent = installFakeWorker({
        registerUserFont: registerHandler,
        compileBook: () => ({ result: { diagnostics: {}, pdfBytes: null } }),
      }, () => [CRASHY], (m) => {
        if (m.method === method) tab.dispatchEvent(new Event('pagehide'));
      });
      const client = new WasmWorkerQuireClient();
      try {
        await client.registerUserFont(CRASHY.name, new Uint8Array([7]));
        const request = client.compileBook(1);
        await expect(request).rejects.toMatchObject({ code: 'font_library_changed' });
        expect(sent.some((m) => m.method === 'compileBook')).toBe(method === 'finishCompileFontOwner');
        expect(sent.some((m) => m.method === 'setCompileFontOwnerInFlight')).toBe(method !== 'activeUserFontRefs');
        expect(storage.length).toBe(0);
        expect(locks.size).toBe(0);
      } finally {
        await client.dispose();
        vi.unstubAllGlobals();
      }
    },
  );

  it('holds OOM ownership across a refused write, preserving a concurrent live owner', async () => {
    const sibling = { sibling: [OTHER] };
    const storage = storageWith({ in_flight_by_owner: sibling });
    vi.stubGlobal('localStorage', storage);
    const locks = installLocks(['sibling']);
    const save = storage.setItem;
    storage.setItem = (key, value) => {
      if (value.includes('last_oom_key')) throw new Error('quota');
      save(key, value);
    };
    installFakeWorker({
      registerUserFont: registerHandler,
      compileBook: () => ({ error: 'out of memory', errorCode: 'wasm_oom' }),
    }, () => [CRASHY]);
    const client = new WasmWorkerQuireClient();
    const failed = vi.fn();
    client.onAssetStorageFailure(failed);
    try {
      await client.registerUserFont(CRASHY.name, new Uint8Array([7]));
      await expect(client.compileBook(1)).rejects.toMatchObject({ code: 'wasm_oom' });
      await client.init();
      const settle = () => (client as unknown as {
        settleFontSentinelsOnBoot: () => Promise<string[]>;
      }).settleFontSentinelsOnBoot();
      await settle();
      expect(locks.size).toBe(2);
      expect(failed).toHaveBeenCalledTimes(1);
      expect(failed).toHaveBeenCalledWith('quarantine');
      expect(storedState(storage).last_oom_key).toBeUndefined();
      storage.setItem = save;
      await settle();
      expect(locks.size).toBe(1);
      expect(storedState(storage)).toEqual({ in_flight_by_owner: sibling, last_oom_key: D1 });
    } finally {
      await client.dispose();
      vi.unstubAllGlobals();
    }
  });

  it.each([
    ['reenable', 'read'], ['reenable', 'write'], ['purge', 'read'], ['purge', 'write'],
  ])('reports a refused %s decision exactly once on denied %s', async (action, denied) => {
    const storage = storageWith({ quarantined: [CRASHY] });
    vi.stubGlobal('localStorage', storage);
    installLocks();
    const sent = installFakeWorker({
      removeLocalAsset: () => ({ result: { removedNames: [], removedDigests: [D1], removedArchive: true } }),
    });
    const client = new WasmWorkerQuireClient();
    const failed = vi.fn();
    client.onAssetStorageFailure(failed);
    try {
      await client.init();
      const read = storage.getItem;
      if (denied === 'read') storage.getItem = () => { throw new Error('denied'); };
      else storage.setItem = () => { throw new Error('quota'); };
      const request = action === 'reenable'
        ? client.reenableQuarantinedFont(D1) : client.removeLocalAsset('fonts', D1);
      await expect(request).rejects.toMatchObject({
        code: action === 'reenable' || denied === 'read' ? 'font_quarantine_storage' : 'write_unconfirmed',
      });
      storage.getItem = read;
      expect(failed).not.toHaveBeenCalled();
      expect(sent.some((m) => m.method === 'reconcileFontQuarantine')).toBe(false);
      expect(storedState(storage)).toEqual({ quarantined: [CRASHY] });
    } finally {
      await client.dispose();
      vi.unstubAllGlobals();
    }
  });

  it('keeps a warm block on blank or denied reads and requires a fresh approval after another crash', async () => {
    const storage = storageWith({ quarantined: [CRASHY] });
    vi.stubGlobal('localStorage', storage);
    installLocks();
    const sent = installFakeWorker({});
    const client = new WasmWorkerQuireClient();
    const failed = vi.fn();
    client.onAssetStorageFailure(failed);
    try {
      const before = await client.listLocalAssets();
      const read = storage.getItem;
      storage.getItem = () => { throw new Error('denied'); };
      expect((await client.listLocalAssets()).quarantined_fonts).toEqual([CRASHY]);
      storage.getItem = read;
      storage.removeItem(FONT_QUARANTINE_STORAGE_KEY);
      expect((await client.listLocalAssets()).quarantined_fonts).toEqual([CRASHY]);
      expect(failed).toHaveBeenCalledTimes(1);
      storage.setItem(FONT_QUARANTINE_STORAGE_KEY, JSON.stringify({ quarantined: [CRASHY], policy_revision: 3 }));
      await expect(client.reenableQuarantinedFont(D1, before.library_revision))
        .rejects.toMatchObject({ code: 'font_library_changed' });
      expect(sent.some((m) => m.method === 'reenableQuarantinedFont')).toBe(false);
    } finally {
      await client.dispose();
      vi.unstubAllGlobals();
    }
  });

  it.each([false, true])('lifts quarantine only when replacement bytes reach storage (stored %s)', async (stored) => {
    const storage = storageWith({ quarantined: [CRASHY] });
    vi.stubGlobal('localStorage', storage);
    installLocks();
    const fonts = [
      { filename: 'crashy.ttf', bytes: new Uint8Array([2]) },
      { filename: 'Bold.otf', bytes: new Uint8Array([3]) },
    ];
    // A failed replacement leaves the old filename in storage even during a worker rebuild.
    if (!stored) {
      browserAssetMocks.loadBrowserAssets.mockResolvedValue([
        { category: 'fonts', id: CRASHY.name, mime: 'font/ttf', bytes: new Uint8Array([1]) },
      ] as never);
    }
    const sent = installFakeWorker({
      registerUserFont: () => ({
        result: {
          stored,
          extracted: fonts,
          filenames: fonts.map((f) => f.filename),
          families: ['Replacement'],
          supersededDigests: [D1],
          replacedNames: [CRASHY.name],
        },
      }),
    });
    const client = new WasmWorkerQuireClient();
    const failed = vi.fn();
    client.onAssetStorageFailure(failed);
    try {
      await client.registerUserFont('bundle.zip', new Uint8Array([9]));
      // The worker has already committed or refused the IDB write before responding.
      expect(browserAssetMocks.replaceBrowserAssets).not.toHaveBeenCalled();
      expect(failed).toHaveBeenCalledTimes(stored ? 0 : 1);
      expect(storedState(storage).quarantined ?? []).toEqual(stored ? [] : [CRASHY]);
      expect(sent.find((m) => m.method === 'rebuildUserFonts')?.args[0]).toEqual(
        fonts.map(({ filename, bytes }) => ({ id: filename, bytes })),
      );
    } finally {
      await client.dispose();
      vi.unstubAllGlobals();
    }
  });

  it('retains the original storage identity of a session-only rename across worker restart', async () => {
    const prior = { id: 'Book.bin', digest: D1 };
    const font = { filename: 'Book.ttf', bytes: new Uint8Array([2]), prior };
    browserAssetMocks.loadBrowserAssets.mockResolvedValue([
      { category: 'fonts', id: prior.id, mime: 'font/ttf', bytes: new Uint8Array([1]) },
    ] as never);
    const sent = installFakeWorker({
      registerUserFont: () => ({
        result: {
          stored: false, extracted: [font], filenames: [font.filename],
          replacedNames: [prior.id], families: ['Book'],
        },
      }),
      listLocalAssets: () => ({ error: 'WASM panic: test', errorCode: 'wasm_panic' }),
    });
    const client = new WasmWorkerQuireClient();
    try {
      await client.registerUserFont(font.filename, font.bytes);
      await expect(client.listLocalAssets()).rejects.toMatchObject({ code: 'wasm_panic' });
      await client.init();
      const boot = sent.filter((m) => m.method === 'hydrateBrowserAssets').at(-1);
      expect(boot?.args[0]).toMatchObject([
        { id: font.filename, bytes: font.bytes, sessionOnly: true, prior },
      ]);
    } finally {
      await client.dispose();
      vi.unstubAllGlobals();
    }
  });

  it('serializes a pending font write with the next removal, including after a rejected write', async () => {
    const sent = installFakeWorker({
      registerUserFont: (m) => m.args[0] === 'Rejected.ttf'
        ? { error: 'stale library', errorCode: 'font_library_changed' }
        : registerHandler(m),
      removeLocalAsset: (m) => ({
        result: { removedNames: [m.args[1]], removedDigests: [], removedArchive: false },
      }),
    });
    const client = new WasmWorkerQuireClient();
    try {
      const upload = (id: string) => client.registerUserFont(id, new Uint8Array([1]));
      await Promise.all([
        expect(upload('Rejected.ttf')).rejects.toMatchObject({ code: 'font_library_changed' }),
        upload('Stored.ttf'),
        client.removeLocalAsset('fonts', 'Stored.ttf'),
      ]);
      expect(sent.find((m) => m.method === 'removeLocalAsset')?.args[3]).toEqual(['Stored.ttf']);
      expect(sent.find((m) => m.method === 'rebuildUserFonts')?.args[0]).toEqual([]);
    } finally {
      await client.dispose();
      vi.unstubAllGlobals();
    }
  });

  it.each(['font_library_changed', 'io_error'])(
    'removes a whole family once, keeping every loaded face after %s',
    async (errorCode) => {
      let refused = true;
      const sent = installFakeWorker({
        registerUserFont: registerHandler,
        removeLocalAsset: (m) => refused ? { error: 'refused', errorCode } : {
          result: { removedNames: m.args[1], previousFontKey: 'pinned', state_version: 9 },
        },
        archiveFontKey: () => ({ result: 'pinned' }),
      });
      const client = new WasmWorkerQuireClient();
      try {
        const family = ['A.ttf', 'B.ttf'];
        const loaded = [...family, 'Other.ttf'];
        for (const id of loaded) await client.registerUserFont(id, new Uint8Array([1]));
        const remove = () => client.removeFonts(family, undefined, 7);
        await expect(remove()).rejects.toMatchObject({ code: errorCode });
        refused = false;
        expect(await remove()).toEqual({ changed: true, project_changed: false, state_version: 9 });
        await client.removeFonts(['Other.ttf']);
        const requests = sent.filter((m) => m.method === 'removeLocalAsset').map((m) => m.args);
        const reviewed = ['fonts', family, [], loaded, 7, undefined];
        expect(requests).toEqual([reviewed, reviewed, ['fonts', ['Other.ttf'], [], ['Other.ttf'], undefined, undefined]]);
        expect(sent.some((m) => ['removeQuarantinedFontRecord', 'rebuildUserFonts'].includes(m.method))).toBe(false);
      } finally {
        await client.dispose();
        vi.unstubAllGlobals();
      }
    },
  );

  it('notifies subscribers when craft uploads only reached the worker', async () => {
    const prior = { id: 'Rose', digest: D1 };
    const unsaved = {
      category: 'ornaments', id: 'rose', mime: 'image/png', bytes: new Uint8Array([5]), prior,
    };
    let stored = false;
    const sent = installFakeWorker({
      registerCraftAsset: () => ({ result: {
        replacedId: 'Rose', unsaved: stored ? undefined : unsaved, project_changed: true,
      } }),
      listLocalAssets: () => ({ error: 'WASM panic: test', errorCode: 'wasm_panic' }),
    });
    const client = new WasmWorkerQuireClient();
    const failed = vi.fn();
    const unsubscribe = client.onAssetStorageFailure(failed);
    try {
      const upload = () => client.registerCraftAsset('ornaments', 'rose', 'rose.png', new Uint8Array([5]));
      expect(await upload()).toEqual({ project_changed: true });
      expect(failed).toHaveBeenCalledTimes(1);
      unsubscribe();
      await upload();
      expect(failed).toHaveBeenCalledTimes(1);
      await expect(client.listLocalAssets()).rejects.toMatchObject({ code: 'wasm_panic' });
      await client.init();
      const boots = () => sent.filter((m) => m.method === 'hydrateBrowserAssets');
      expect(boots().at(-1)?.args[0]).toEqual([{ ...unsaved, sessionOnly: true }]);
      stored = true;
      await upload();
      await expect(client.listLocalAssets()).rejects.toMatchObject({ code: 'wasm_panic' });
      await client.init();
      expect(boots()).toHaveLength(1);
    } finally {
      await client.dispose();
      vi.unstubAllGlobals();
    }
  });

  it('promotes the sentinel of a dead tab on init but leaves a live sibling tab in flight', async () => {
    const storage = storageWith({
      in_flight_by_owner: { 'tab-dead': [CRASHY], 'tab-live': [OTHER] },
    });
    vi.stubGlobal('localStorage', storage);
    installLocks(['tab-live']);
    browserAssetMocks.loadBrowserAssets.mockResolvedValue([
      { category: 'fonts', id: 'Crashy.ttf', mime: 'font/ttf', bytes: new Uint8Array([1]) },
    ] as never);
    const sent = installFakeWorker({
      listLocalAssets: () => ({
        result: { fonts: ['Crashy.ttf'], initials: [], ornaments: [], pages: [], loaded_font_families: [] },
      }),
    });
    try {
      const client = new WasmWorkerQuireClient();
      await client.init();

      const promote = sent.find((m) => m.method === 'promoteDeadFontOwners');
      expect(promote?.args[1]).toEqual(['tab-live']);
      expect(storedState(storage)).toEqual({
        in_flight_by_owner: { 'tab-live': [OTHER] },
        quarantined: [CRASHY],
        policy_revision: 1,
      });
      const hydrate = sent.find((m) => m.method === 'hydrateBrowserAssets');
      expect(hydrate?.args[1]).toEqual([D1]);
      expect((await client.listLocalAssets()).quarantined_fonts).toEqual([CRASHY]);
      await client.dispose();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('boots without a transition call when nothing is stored, and sends a stored quarantine with an empty library', async () => {
    installLocks();
    vi.stubGlobal('localStorage', memoryStorage());
    let sent = installFakeWorker({});
    try {
      const clean = new WasmWorkerQuireClient();
      await clean.init();
      expect(sent.map((m) => m.method)).toEqual(['init']);
      await clean.dispose();

      vi.stubGlobal('localStorage', storageWith({ quarantined: [OTHER] }));
      sent = installFakeWorker({});
      const client = new WasmWorkerQuireClient();
      await client.init();
      expect(sent.map((m) => m.method)).toEqual([
        'init',
        'promoteDeadFontOwners',
        'setQuarantinedFontDigests',
      ]);
      expect(sent[2].args).toEqual([[D2]]);
      await client.dispose();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('settles in-flight fonts by outcome: clean clears, one OOM suspects, a repeated OOM or a panic quarantines', async () => {
    const storage = memoryStorage();
    vi.stubGlobal('localStorage', storage);
    const locks = installLocks();
    let outcome: 'ok' | 'panic' | 'oom' = 'ok';
    const duringCompile: StoredState[] = [];
    const heldDuringCompile: number[] = [];
    installFakeWorker(
      {
        registerUserFont: registerHandler,
        listLocalAssets: () => ({
          result: { fonts: ['Crashy.ttf'], initials: [], ornaments: [], pages: [], loaded_font_families: [] },
        }),
        compileBook: () => {
          duringCompile.push(storedState(storage));
          heldDuringCompile.push(locks.size);
          if (outcome === 'ok') return { result: { diagnostics: {}, pdfBytes: new Uint8Array() } };
          return { error: 'opaque fatal', errorCode: outcome === 'panic' ? 'wasm_panic' : 'wasm_oom' };
        },
      },
      () => [CRASHY],
    );
    try {
      const client = new WasmWorkerQuireClient();
      await client.init();
      await client.registerUserFont('Crashy.ttf', new Uint8Array([7]));

      await client.compileBook(1);
      expect(Object.values(duringCompile[0].in_flight_by_owner ?? {})).toEqual([[CRASHY]]);
      expect(heldDuringCompile[0]).toBe(1);
      expect(storage.getItem(FONT_QUARANTINE_STORAGE_KEY)).toBeNull();
      expect(locks.size).toBe(0);

      // A first out-of-memory abort holds its owner lock until the fresh worker settles it,
      // preventing a sibling tab from promoting prematurely on strike one.
      outcome = 'oom';
      await expect(client.compileBook(1)).rejects.toMatchObject({ code: 'wasm_oom' });
      expect(locks.size).toBe(1);
      expect((await client.listLocalAssets()).quarantined_fonts).toEqual([]);
      expect(locks.size).toBe(0);
      expect(storedState(storage)).toEqual({ last_oom_key: D1 });

      // A second one on the same fonts quarantines them.
      await expect(client.compileBook(1)).rejects.toMatchObject({ code: 'wasm_oom' });
      expect((await client.listLocalAssets()).quarantined_fonts).toEqual([CRASHY]);
      expect(storedState(storage)).toEqual({ quarantined: [CRASHY], policy_revision: 1 });

      // A panic quarantines at once.
      expect(await client.reenableQuarantinedFont(D1)).toMatchObject({ changed: true });
      outcome = 'panic';
      await expect(client.compileBook(1)).rejects.toMatchObject({ code: 'wasm_panic' });
      expect((await client.listLocalAssets()).quarantined_fonts).toEqual([CRASHY]);
      expect(storedState(storage)).toEqual({ quarantined: [CRASHY], policy_revision: 3 });
      expect(locks.size).toBe(0);
      await client.dispose();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('clears a pending OOM suspicion after a clean compile', async () => {
    const storage = storageWith({ last_oom_key: D1 });
    vi.stubGlobal('localStorage', storage);
    installLocks();
    installFakeWorker({ registerUserFont: registerHandler }, () => [CRASHY]);
    try {
      const client = new WasmWorkerQuireClient();
      await client.registerUserFont('Crashy.ttf', new Uint8Array([7]));
      await client.previewChapterSvg(1);
      expect(storage.getItem(FONT_QUARANTINE_STORAGE_KEY)).toBeNull();
      await client.dispose();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('writes no sentinel when the compile uses no user font, and arms for the volume plus dry-run families', async () => {
    const storage = memoryStorage();
    vi.stubGlobal('localStorage', storage);
    const locks = installLocks();
    let refs: FontRef[] = [];
    const sent = installFakeWorker(
      {
        registerUserFont: registerHandler,
        previewTypographyImpact: () => {
          expect(storage.getItem(FONT_QUARANTINE_STORAGE_KEY)).toBeNull();
          expect(locks.size).toBe(0);
          return { result: {} };
        },
      },
      () => refs,
    );
    try {
      const client = new WasmWorkerQuireClient();
      await client.registerUserFont('Crashy.ttf', new Uint8Array([7]));
      await client.previewTypographyImpact(2, {
        font_family: 'Crashy',
        chapter_heading_font: '',
        monospace_font: 'Mono Listing',
        drop_cap: { mode: 'typographic', font_family: 'Initials Display' } as never,
      });
      const lookups = sent.filter((m) => m.method === 'activeUserFontRefs');
      expect(lookups).toHaveLength(1);
      expect(lookups[0].args).toEqual([2, ['Crashy', 'Mono Listing', 'Initials Display']]);

      refs = [CRASHY];
      await client.imposePdf(3);
      const last = sent.filter((m) => m.method === 'activeUserFontRefs').at(-1);
      expect(last?.args).toEqual([3, []]);

      const activeBeforeDefaultPreview = sent.filter((m) => m.method === 'activeUserFontRefs').length;
      await client.previewChapterSvg(3);
      expect(sent.filter((m) => m.method === 'activeUserFontRefs')).toHaveLength(activeBeforeDefaultPreview);
      expect(sent.filter((m) => m.method === 'previewUserFontRefs').map((m) => m.args)).toEqual([[3]]);

      await client.previewChapterSvg(3, 42);
      expect(sent.filter((m) => m.method === 'previewUserFontRefs').map((m) => m.args)).toEqual([
        [3],
        [3, 42],
      ]);

      await client.previewChapterSvg(3, 42, 1, 0, true, 'divider_page');
      expect(sent.filter((m) => m.method === 'previewUserFontRefs').map((m) => m.args)).toEqual([
        [3],
        [3, 42],
        [3, 42, 'divider_page'],
      ]);

      await client.previewChapterSvg(3, undefined, 1, 0, true, 'added_page', 'dedication');
      expect(sent.filter((m) => m.method === 'previewUserFontRefs').map((m) => m.args)).toEqual([
        [3],
        [3, 42],
        [3, 42, 'divider_page'],
        [3, undefined, 'added_page', 'dedication'],
      ]);

      await client.exportTestPrintPdf(3, { nodeId: 42, page: 1, imposedSheet: false });
      expect(sent.filter((m) => m.method === 'previewUserFontRefs').map((m) => m.args)).toEqual([
        [3],
        [3, 42],
        [3, 42, 'divider_page'],
        [3, undefined, 'added_page', 'dedication'],
        [3, 42],
      ]);

      const activeBeforeVolProof = sent.filter((m) => m.method === 'activeUserFontRefs').length;
      await client.exportTestPrintPdf(3, { page: 1, imposedSheet: false });
      expect(sent.filter((m) => m.method === 'activeUserFontRefs')).toHaveLength(activeBeforeVolProof + 1);
      expect(sent.at(-1)?.method).toBe('finishCompileFontOwner');
      expect(storage.getItem(FONT_QUARANTINE_STORAGE_KEY)).toBeNull();
      await client.dispose();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('re-queries preview font evidence when an intervening mutation arrives before preview dispatch', async () => {
    const storage = memoryStorage();
    vi.stubGlobal('localStorage', storage);
    const locks = installLocks();
    let ch1Excluded = false;
    let releaseFirstLookup!: () => void;
    const firstLookupGate = new Promise<void>((resolve) => { releaseFirstLookup = resolve; });
    const events: string[] = [];

    class InterleavedWorker {
      onmessage: ((e: MessageEvent) => void) | null = null;
      onerror: ((e: ErrorEvent) => void) | null = null;
      postMessage(data: { id: number; method: string; args: unknown[] }) {
        if (data.method === 'init' || data.method === 'ping') {
          this.reply(data.id, data.method === 'init' ? { ok: true } : 'pong');
          return;
        }
        if (data.method === 'registerUserFont') {
          this.reply(data.id, {
            families: ['Crashy'], filenames: [data.args[0]], skippedVariableCount: 0,
            extracted: [{ filename: data.args[0], bytes: data.args[1] }], stored: true,
          });
          return;
        }
        if (data.method === 'previewUserFontRefs') {
          if (!ch1Excluded && events.length === 0) {
            events.push('lookup:ch1:empty');
            void firstLookupGate.then(() => this.reply(data.id, []));
            return;
          }
          events.push(ch1Excluded ? 'lookup:ch2:crashy' : 'lookup:ch1:empty');
          this.reply(data.id, ch1Excluded ? [CRASHY] : []);
          return;
        }
        if (CORE_TRANSITIONS.has(data.method)) {
          if (data.method === 'setCompileFontOwnerInFlight') {
            events.push('arm:' + JSON.stringify((data.args[2] as { name: string }[]).map((r) => r.name)));
          }
          this.reply(data.id, coreTransition(data.method, data.args));
          return;
        }
        if (data.method === 'command') {
          const cmd = data.args[0] as Record<string, unknown>;
          if ('set_nodes_excluded' in cmd) {
            ch1Excluded = true;
            events.push('mutate:exclude-ch1');
            this.reply(data.id, { volumes: [], tree: [] });
            return;
          }
          if ('preview_chapter' in cmd) {
            events.push('dispatch:preview');
            this.reply(data.id, { rendered_pages: 1, total_pages: 1, page_offset: 0, svgs: [] });
            return;
          }
        }
        this.reply(data.id, null);
      }
      reply(id: number, result: unknown) {
        this.onmessage?.({ data: { id, ok: true, result } } as MessageEvent);
      }
      terminate() {}
    }

    vi.stubGlobal('Worker', InterleavedWorker);
    try {
      const client = new WasmWorkerQuireClient();
      await client.registerUserFont('Crashy.ttf', new Uint8Array([7]));
      const preview = client.previewChapterSvg(1);
      await vi.waitFor(() => expect(events).toEqual(['lookup:ch1:empty']));
      const exclude = client.setNodesExcluded([1], true);
      releaseFirstLookup();
      await Promise.all([exclude, preview]);
      expect(events).toEqual([
        'lookup:ch1:empty',
        'mutate:exclude-ch1',
        'lookup:ch2:crashy',
        'arm:["Crashy.ttf"]',
        'dispatch:preview',
      ]);
      expect(locks.size).toBe(0);
      await client.dispose();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('settles overlapping owners in one OOM event as a single strike and never blames an already-finished call', async () => {
    const storage = memoryStorage();
    vi.stubGlobal('localStorage', storage);
    installLocks();
    let previewCalls = 0;
    let triggerOom: (() => void) | null = null;
    const bothRunning = new Promise<void>((resolve) => {
      triggerOom = resolve;
    });
    const sent = installFakeWorker(
      {
        registerUserFont: registerHandler,
        listLocalAssets: () => ({
          result: { fonts: ['Crashy.ttf'], initials: [], ornaments: [], pages: [], loaded_font_families: [] },
        }),
        command: () => {
          previewCalls += 1;
          if (previewCalls === 1) return null; // stays in flight while second call starts
          triggerOom?.();
          return { error: 'out of memory', errorCode: 'wasm_oom' };
        },
      },
      () => [CRASHY],
    );
    try {
      const client = new WasmWorkerQuireClient();
      await client.registerUserFont('Crashy.ttf', new Uint8Array([7]));

      const first = client.previewChapterSvg(1);
      await vi.waitFor(() => expect(previewCalls).toBe(1));
      const second = client.previewChapterSvg(1);
      await bothRunning;

      await expect(first).rejects.toMatchObject({ code: 'wasm_oom' });
      await expect(second).rejects.toMatchObject({ code: 'wasm_oom' });

      // Both overlapping owners must be settled in ONE recordOomFontOwners transition (1 strike, not 2!).
      const listing = await client.listLocalAssets();
      expect(listing.quarantined_fonts).toEqual([]);
      expect(storedState(storage)).toEqual({ last_oom_key: D1 });
      const oomCalls = sent.filter((m) => m.method === 'recordOomFontOwners');
      expect(oomCalls).toHaveLength(1);
      expect(oomCalls[0].args[1]).toHaveLength(2);
      await client.dispose();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('drops only its own sentinel on dispose during a compile', async () => {
    const storage = storageWith({ in_flight_by_owner: { 'tab-sibling': [OTHER] } });
    vi.stubGlobal('localStorage', storage);
    const locks = installLocks(['tab-sibling']);
    let compileStarted: () => void = () => {};
    const started = new Promise<void>((resolve) => {
      compileStarted = resolve;
    });
    installFakeWorker(
      {
        registerUserFont: registerHandler,
        compileBook: () => {
          compileStarted();
          return null;
        },
      },
      () => [CRASHY],
    );
    try {
      const client = new WasmWorkerQuireClient();
      await client.registerUserFont('Crashy.ttf', new Uint8Array([7]));
      const compile = client.compileBook(1);
      await started;
      expect(Object.keys(storedState(storage).in_flight_by_owner ?? {})).toHaveLength(2);

      await client.dispose();
      await expect(compile).rejects.toThrow('WASM worker disposed');
      // Deliberate unload never overwrites the shared record synchronously.
      expect(storage.length).toBe(2);
      const sibling = new WasmWorkerQuireClient();
      await sibling.init();
      expect(storedState(storage)).toEqual({ in_flight_by_owner: { 'tab-sibling': [OTHER] } });
      expect(storage.length).toBe(1);
      await sibling.dispose();
      expect(Array.from(locks)).toEqual([`${OWNER_LOCK_PREFIX}tab-sibling`]);
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it.each(['invalid_input', 'font_library_changed'])(
    'keeps the tab snapshot and quarantine intact after a refused removal (%s)',
    async (code) => {
      const storage = storageWith({ quarantined: [CRASHY] });
      vi.stubGlobal('localStorage', storage);
      installLocks();
      const sent = installFakeWorker({
        removeLocalAsset: () => ({ error: 'removal refused', errorCode: code }),
      });
      try {
        const client = new WasmWorkerQuireClient();
        await client.init();
        await expect(client.removeLocalAsset('fonts', D1)).rejects.toMatchObject({ code });
        expect(storedState(storage)).toEqual({ quarantined: [CRASHY] });
        expect(sent.some((m) => m.method === 'rebuildUserFonts')).toBe(false);
        await client.dispose();
      } finally {
        vi.unstubAllGlobals();
      }
    },
  );

  it('re-enables by name with the library resent, and removes a quarantined archive font by digest', async () => {
    const storage = storageWith({ quarantined: [CRASHY, { ...OTHER, name: 'fonts/Embedded.otf' }] });
    vi.stubGlobal('localStorage', storage);
    installLocks();
    browserAssetMocks.loadBrowserAssets.mockResolvedValue([
      { category: 'fonts', id: 'Crashy.ttf', mime: 'font/ttf', bytes: new Uint8Array([1]) },
    ] as never);
    const sent = installFakeWorker({
      removeLocalAsset: (m) => ({
        result: { removedNames: [], removedDigests: [m.args[1]], removedArchive: true },
      }),
    });
    try {
      const client = new WasmWorkerQuireClient();
      await client.init();

      expect(await client.reenableQuarantinedFont('nothing.ttf')).toMatchObject({ changed: false });
      expect(await client.reenableQuarantinedFont('crashy.TTF')).toMatchObject({ changed: true });
      const reenable = sent.filter((m) => m.method === 'reenableQuarantinedFont').at(-1);
      expect(reenable?.args[1]).toBe('crashy.TTF');
      expect((reenable?.args[2] as Array<{ id: string }>).map((f) => f.id)).toEqual(['Crashy.ttf']);
      expect(storedState(storage).quarantined).toEqual([{ ...OTHER, name: 'fonts/Embedded.otf' }]);

      expect(await client.removeLocalAsset('fonts', D2)).toMatchObject({ changed: true });
      expect(sent.some((m) => m.method === 'removeQuarantinedFontRecord' && m.args[1] === D2)).toBe(true);
      const remove = sent.find((m) => m.method === 'removeLocalAsset');
      expect(remove?.args).toEqual(['fonts', D2, [D2], ['Crashy.ttf']]);
      expect(storedState(storage)).toEqual({
        decisions: { [D1]: [1, 'Reenabled'], [D2]: [2, 'Purged'] },
        policy_revision: 2,
      });
      expect((await client.listLocalAssets()).quarantined_fonts).toEqual([]);
      const before = storage.getItem(FONT_QUARANTINE_STORAGE_KEY);
      expect(await client.reenableQuarantinedFont(D1)).toMatchObject({ changed: false });
      expect(storage.getItem(FONT_QUARANTINE_STORAGE_KEY)).toBe(before);
      await client.dispose();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('starts loadBrowserAssets concurrently with worker init and forwards fetchPdf on compileBook', async () => {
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
        } else if (data.method === 'compileBook') {
          const [, fetchPdf] = data.args as [number, boolean];
          this.reply(data.id, {
            diagnostics: { total_pages: 16 },
            pdfBytes: fetchPdf ? new Uint8Array([0x25, 0x50]) : null,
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

      // IndexedDB hydration starts immediately while worker `init` is still pending.
      expect(initCallId).not.toBeNull();
      expect(browserAssetMocks.loadBrowserAssets).toHaveBeenCalledTimes(1);

      workers[0].reply(initCallId!, { version: '2026.12.01' });
      await initP;

      const noPdf = await client.compileBook(2, { fetchPdf: false });
      expect(noPdf.pdfBytes).toBeNull();
      expect(noPdf.diagnostics.total_pages).toBe(16);

      const withPdf = await client.compileBook(2);
      expect(withPdf.pdfBytes).toEqual(new Uint8Array([0x25, 0x50]));

      const compileMsgs = workers[0].sent.filter((m) => m.method === 'compileBook');
      expect(compileMsgs.map((m) => m.args)).toEqual([
        [2, false],
        [2, true],
      ]);

      await client.dispose();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('recompiles on getCompiledPdf cache miss without swallowing no_project, wasm_panic, or wasm_oom', async () => {
    const pdfBytes = new Uint8Array([0x25, 0x50, 0x44, 0x46]);
    let getPdfMode: 'hit' | 'miss' | 'no_project' | 'wasm_oom' | 'wasm_panic' = 'hit';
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
          this.onmessage?.({ data: { id: data.id, ok: true, result: { version: '2026.12.01' } } } as MessageEvent);
        } else if (data.method === 'getCompiledPdf') {
          if (getPdfMode === 'hit') {
            this.onmessage?.({ data: { id: data.id, ok: true, result: pdfBytes } } as MessageEvent);
          } else if (getPdfMode === 'miss') {
            this.onmessage?.({
              data: { id: data.id, ok: false, error: 'volume has not been compiled yet', errorCode: 'invalid_input' },
            } as MessageEvent);
          } else {
            this.onmessage?.({
              data: { id: data.id, ok: false, error: `failure: ${getPdfMode}`, errorCode: getPdfMode },
            } as MessageEvent);
          }
        } else if (data.method === 'compileBook') {
          this.onmessage?.({
            data: { id: data.id, ok: true, result: { diagnostics: { total_pages: 4 }, pdfBytes } },
          } as MessageEvent);
        }
      }
      terminate() {}
    }

    vi.stubGlobal('Worker', FakeWorker);
    try {
      const client = new WasmWorkerQuireClient();
      await client.init();

      // Cache hit returns directly without compiling.
      expect(await client.getCompiledPdf(1)).toEqual(pdfBytes);
      expect(workers[0].sent.filter((m) => m.method === 'compileBook')).toHaveLength(0);

      // Cache miss falls back to compileBook.
      getPdfMode = 'miss';
      expect(await client.getCompiledPdf(1)).toEqual(pdfBytes);
      expect(workers[0].sent.filter((m) => m.method === 'compileBook')).toHaveLength(1);

      // no_project, wasm_oom, and wasm_panic rethrow without falling back to compileBook.
      getPdfMode = 'no_project';
      await expect(client.getCompiledPdf(1)).rejects.toMatchObject({
        name: 'QuireError',
        code: 'no_project',
      });
      expect(workers[0].sent.filter((m) => m.method === 'compileBook')).toHaveLength(1);

      getPdfMode = 'wasm_oom';
      await expect(client.getCompiledPdf(1)).rejects.toMatchObject({
        name: 'QuireError',
        code: 'wasm_oom',
      });
      expect(workers[0].sent.filter((m) => m.method === 'compileBook')).toHaveLength(1);

      // Respawn after OOM and verify wasm_panic also rethrows without fallback.
      getPdfMode = 'wasm_panic';
      await expect(client.getCompiledPdf(1)).rejects.toMatchObject({
        name: 'QuireError',
        code: 'wasm_panic',
      });
      expect(workers[1].sent.filter((m) => m.method === 'compileBook')).toHaveLength(0);

      await client.dispose();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('scopes wasm_panic blame to the exact failing worker call id without blaming queued compiles or unguarded calls', async () => {
    const storage = memoryStorage();
    vi.stubGlobal('localStorage', storage);
    const locks = installLocks();
    let refCall = 0;
    let firstCompileId: number | null = null;
    let spawnedWorkers = 0;
    let commandCalls = 0;

    class ScopedFakeWorker {
      onmessage: ((event: MessageEvent) => void) | null = null;
      onerror: ((event: ErrorEvent) => void) | null = null;
      constructor() {
        spawnedWorkers += 1;
      }
      postMessage(data: PostedMessage) {
        if (data.method === 'init') {
          this.reply(data.id, { version: '2026.12.08' });
          return;
        }
        if (data.method === 'registerUserFont') {
          this.reply(data.id, {
            families: ['Crashy', 'Other'], filenames: [data.args[0]], skippedVariableCount: 0,
            extracted: [{ filename: data.args[0], bytes: data.args[1] }], stored: true,
          });
          return;
        }
        if (data.method === 'activeUserFontRefs' || data.method === 'previewUserFontRefs') {
          refCall += 1;
          this.reply(data.id, refCall === 1 ? [CRASHY] : [OTHER]);
          return;
        }
        if (CORE_TRANSITIONS.has(data.method)) {
          this.reply(data.id, coreTransition(data.method, data.args));
          return;
        }
        if (data.method === 'listLocalAssets') {
          this.reply(data.id, { quarantined_fonts: listedFonts(data.args), fonts: ['Crashy.ttf', 'Other.ttf'], initials: [], ornaments: [], pages: [], loaded_font_families: [] });
          return;
        }
        if (data.method === 'command') {
          commandCalls += 1;
          if (commandCalls === 1) {
            // Keep Call #1 in flight until Call #2 is also armed and queued behind it.
            firstCompileId = data.id;
            return;
          }
          // Now that Call #2 (using OTHER) is queued, fail ONLY Call #1 (using CRASHY) with wasm_panic.
          this.onmessage?.({
            data: { id: firstCompileId!, ok: false, error: 'WASM panic: boom in call 1', errorCode: 'wasm_panic' },
          } as MessageEvent);
          return;
        }
        this.reply(data.id, null);
      }
      reply(id: number, result: unknown) {
        this.onmessage?.({ data: { id, ok: true, result } } as MessageEvent);
      }
      terminate() {}
    }

    vi.stubGlobal('Worker', ScopedFakeWorker);
    try {
      const client = new WasmWorkerQuireClient();
      await client.registerUserFont('Crashy.ttf', new Uint8Array([7]));

      const first = client.previewChapterSvg(1);
      await vi.waitFor(() => expect(firstCompileId).not.toBeNull());
      const second = client.previewChapterSvg(2);

      await expect(first).rejects.toMatchObject({ code: 'wasm_panic' });
      await expect(second).rejects.toMatchObject({ code: 'wasm_panic' });

      // Next boot must quarantine ONLY Crashy.ttf (Call #1) and never Other.ttf (queued Call #2).
      const listing = await client.listLocalAssets();
      expect(listing.quarantined_fonts).toEqual([CRASHY]);
      expect(storedState(storage)).toEqual({ quarantined: [CRASHY], policy_revision: 1 });
      expect(locks.size).toBe(0);
      expect(spawnedWorkers).toBeGreaterThanOrEqual(2);

      await client.dispose();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('retains pending OOM batches and their Web Locks when recordOomFontOwners fails transiently on boot', async () => {
    const storage = memoryStorage();
    vi.stubGlobal('localStorage', storage);
    const locks = installLocks();
    let failRecordOomOnce = true;
    let compileShouldOom = true;

    class TransientOomWorker {
      onmessage: ((event: MessageEvent) => void) | null = null;
      onerror: ((event: ErrorEvent) => void) | null = null;
      postMessage(data: PostedMessage) {
        if (data.method === 'init') {
          this.reply(data.id, { version: '2026.12.08' });
          return;
        }
        if (data.method === 'registerUserFont') {
          this.reply(data.id, {
            families: ['Crashy'], filenames: [data.args[0]], skippedVariableCount: 0,
            extracted: [{ filename: data.args[0], bytes: data.args[1] }], stored: true,
          });
          return;
        }
        if (data.method === 'activeUserFontRefs' || data.method === 'previewUserFontRefs') {
          this.reply(data.id, [CRASHY]);
          return;
        }
        if (data.method === 'recordOomFontOwners') {
          if (failRecordOomOnce) {
            failRecordOomOnce = false;
            this.onmessage?.({
              data: { id: data.id, ok: false, error: 'transient storage read failure', errorCode: 'io_error' },
            } as MessageEvent);
            return;
          }
          this.reply(data.id, coreTransition(data.method, data.args));
          return;
        }
        if (CORE_TRANSITIONS.has(data.method)) {
          this.reply(data.id, coreTransition(data.method, data.args));
          return;
        }
        if (data.method === 'compileBook') {
          if (compileShouldOom) {
            compileShouldOom = false;
            this.onmessage?.({
              data: { id: data.id, ok: false, error: 'out of memory', errorCode: 'wasm_oom' },
            } as MessageEvent);
            return;
          }
          this.reply(data.id, { diagnostics: { total_pages: 4 }, pdfBytes: new Uint8Array([1]) });
          return;
        }
        this.reply(data.id, { fonts: ['Crashy.ttf'], initials: [], ornaments: [], pages: [], loaded_font_families: [] });
      }
      reply(id: number, result: unknown) {
        this.onmessage?.({ data: { id, ok: true, result } } as MessageEvent);
      }
      terminate() {}
    }

    vi.stubGlobal('Worker', TransientOomWorker);
    try {
      const client = new WasmWorkerQuireClient();
      await client.registerUserFont('Crashy.ttf', new Uint8Array([7]));

      // Trigger an OOM abort; the batch's Web Lock stays held pending boot settlement.
      await expect(client.compileBook(1)).rejects.toMatchObject({ code: 'wasm_oom' });
      expect(locks.size).toBe(1);

      // First boot encounters a transient failure in recordOomFontOwners: the batch and its Web
      // Lock MUST remain held so the strike is not lost or promoted prematurely by a sibling tab.
      await client.init();
      expect(locks.size).toBe(1);
      expect(storedState(storage).last_oom_key).toBeUndefined();

      // Simulate another fatal reset/respawn where recordOomFontOwners succeeds; the retained
      // batch now settles and releases its Web Lock cleanly.
      await (client as unknown as { settleFontSentinelsOnBoot: () => Promise<string[]> }).settleFontSentinelsOnBoot();
      expect(locks.size).toBe(0);
      expect(storedState(storage)).toEqual({ last_oom_key: D1 });

      await client.dispose();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('delegates artwork persistence and font names to the worker and surfaces skipped corrupt ZIP fonts', async () => {
    const sent: PostedMessage[] = [];
    class CraftAndFontWorker {
      onmessage: ((event: MessageEvent) => void) | null = null;
      onerror: ((event: ErrorEvent) => void) | null = null;
      postMessage(data: PostedMessage) {
        sent.push(data);
        if (data.method === 'init') {
          this.reply(data.id, { version: '2026.12.08' });
        } else if (data.method === 'registerCraftAsset') {
          this.reply(data.id, { replacedId: 'OldVine', project_changed: false });
        } else if (data.method === 'normalizeFontFilename') {
          this.reply(data.id, { zip: false, stored_name: '源ノ明朝.otf', key: 'from-engine' });
        } else if (data.method === 'registerUserFont') {
          this.reply(data.id, {
            families: ['Good Serif'],
            filenames: ['good.ttf'],
            stored: true,
            skippedVariableCount: 0,
            skippedCorruptCount: 1,
            skippedCorruptNames: ['broken.ttf'],
            extracted: [{ filename: 'good.ttf', bytes: new Uint8Array([1, 2, 3]) }],
          });
        } else {
          this.reply(data.id, null);
        }
      }
      reply(id: number, result: unknown) {
        this.onmessage?.({ data: { id, ok: true, result } } as MessageEvent);
      }
      terminate() {}
    }

    vi.stubGlobal('Worker', CraftAndFontWorker);
    try {
      const client = new WasmWorkerQuireClient();
      await client.init();

      // Only the worker knows the core-sniffed MIME and which IDs it replaced.
      const pngBytes = new Uint8Array([0x89, 0x50, 0x4e, 0x47]);
      expect(await client.registerCraftAsset('ornaments', 'vine', 'misnamed.jpg', pngBytes, true))
        .toEqual({ project_changed: false });
      expect(browserAssetMocks.replaceBrowserAssets).not.toHaveBeenCalled();

      // normalizeFontFilename delegates to the worker without mirroring Rust logic in TS.
      expect(await client.normalizeFontFilename('源ノ明朝.otf', new Uint8Array([0x4f, 0x54, 0x54, 0x4f]))).toEqual({
        zip: false, stored_name: '源ノ明朝.otf', key: 'from-engine',
      });
      expect(sent.some((m) => m.method === 'normalizeFontFilename')).toBe(true);

      // registerUserFont forwards skippedCorruptCount and skippedCorruptNames from ZIP extraction.
      const reg = await client.registerUserFont('mixed.zip', new Uint8Array([0x50, 0x4b, 0x03, 0x04]));
      expect(reg.skippedCorruptCount).toBe(1);
      expect(reg.skippedCorruptNames).toEqual(['broken.ttf']);

      await client.dispose();
    } finally {
      vi.unstubAllGlobals();
    }
  });
});
