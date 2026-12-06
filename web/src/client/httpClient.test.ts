import { describe, expect, it, vi } from 'vitest';
import { makeTestVolumeSettings } from '@/state/store/testFixtures';
import { isSessionExpiredError, LocalHttpQuireClient } from './httpClient';
import { type ImpositionPreviewResult, QuireError } from './types';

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

function makeClient() {
  return new LocalHttpQuireClient('http://127.0.0.1:7420', {
    mode: 'local_native',
    version: '2026.11.25',
    local_mcp_url: 'http://127.0.0.1:7420/mcp',
  });
}

describe('LocalHttpQuireClient', () => {
  it('detects 404 session-expired errors via isSessionExpiredError', () => {
    expect(isSessionExpiredError(404, '{"error":"gone","code":"session_expired"}')).toBe(true);
    expect(isSessionExpiredError(404, '{"error":"session asset missing","code":"asset_not_found"}')).toBe(false);
    expect(isSessionExpiredError(404, 'Unknown or expired Mcp-Session-Id')).toBe(true);
    expect(isSessionExpiredError(404, '{"error":"session expired"}')).toBe(true);
    expect(isSessionExpiredError(404, 'Asset not found')).toBe(false);
    expect(isSessionExpiredError(500, 'session expired')).toBe(false);
  });

  it('avoids copying full ArrayBuffer uploads while still copying subarray slices', async () => {
    const uploadedBodies: BodyInit[] = [];
    let sidCounter = 1;
    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      if (url.endsWith('/mcp')) {
        if (init?.method === 'DELETE') {
          return new Response(null, { status: 204 });
        }
        const req = JSON.parse(String(init?.body ?? '{}')) as { id: number; method: string };
        if (req.method === 'initialize') {
          return jsonResponse(
            { jsonrpc: '2.0', id: req.id, result: {} },
            200,
            { 'Mcp-Session-Id': `sid-${sidCounter++}` },
          );
        }
        return jsonResponse({
          jsonrpc: '2.0',
          id: req.id,
          result: { content: [{ type: 'text', text: '{"title":"Test"}' }] },
        });
      }
      if (url.includes('/api/upload')) {
        uploadedBodies.push(init?.body as BodyInit);
        return jsonResponse({ upload_id: 'up-1' });
      }
      throw new Error(`Unexpected URL: ${url}`);
    });
    vi.stubGlobal('fetch', fetchMock);
    try {
      const client = makeClient();
      await client.init();

      const fullBytes = new Uint8Array([1, 2, 3, 4]);
      await client.importEpub('full.epub', fullBytes);
      expect(uploadedBodies[0]).toBe(fullBytes.buffer);

      const backing = new Uint8Array([9, 10, 11, 12, 13]);
      const slice = backing.subarray(1, 4);
      await client.importEpub('slice.epub', slice);
      expect(uploadedBodies[1]).toBeInstanceOf(Uint8Array);
      expect(Array.from(uploadedBodies[1] as Uint8Array)).toEqual([10, 11, 12]);
      expect((uploadedBodies[1] as Uint8Array).buffer).not.toBe(backing.buffer);

      await client.dispose();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('waits for session init on getAssetBytes and previewImposition, and handles 404 session expiry cleanly', async () => {
    let releaseInit!: () => void;
    let initCalls = 0;
    let assetCalls = 0;
    const callOrder: string[] = [];
    const previewRes: ImpositionPreviewResult = {
      sheet: {
        sheet_w: 297,
        sheet_h: 210,
        cols: 2,
        rows: 1,
        margin: 5,
        cells: [],
        rotate_180: false,
        off_x: 0,
        off_y: 0,
        vertical_folds: [],
        horizontal_folds: [],
        marks: {
          fold: [],
          trim: [],
          spine_bounds: [],
          collation: [],
          sewing_lines: [],
          sewing_dots: [],
        },
      },
      plan: {
        logical_pages: 4,
        padded_pages: 4,
        blank_pages: 0,
        front_flyleaf_pages: 0,
        back_flyleaf_pages: 0,
        leading_blank_pages: 0,
        trailing_blank_pages: 0,
        sheets_per_sig: [1],
        total_sheets: 1,
        pages_per_sheet: 4,
      },
      bifolium_creep_mm: [0],
      summary: makeTestVolumeSettings().imposition_summary,
      structured_warnings: [],
    };

    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      if (url.endsWith('/mcp') && init?.method === 'POST') {
        const req = JSON.parse(String(init.body ?? '{}')) as { id: number; method: string };
        if (req.method === 'initialize') {
          initCalls += 1;
          callOrder.push(`init:${initCalls}`);
          if (initCalls === 1) {
            await new Promise<void>((resolve) => {
              releaseInit = resolve;
            });
          }
          return jsonResponse(
            { jsonrpc: '2.0', id: req.id, result: {} },
            200,
            { 'Mcp-Session-Id': `sid-${initCalls}` },
          );
        }
      }
      if (url.endsWith('/mcp') && init?.method === 'DELETE') {
        return new Response(null, { status: 204 });
      }
      if (url.includes('/api/impose/preview')) {
        callOrder.push('preview');
        return jsonResponse(previewRes);
      }
      if (url.includes('/api/asset')) {
        assetCalls += 1;
        callOrder.push(`asset:${assetCalls}`);
        // First library-category asset call simulates expired session -> should re-init and retry.
        if (assetCalls === 1) {
          return new Response('Unknown or expired Mcp-Session-Id', { status: 404 });
        }
        if (assetCalls === 2) {
          return new Response(new Uint8Array([7, 8]), {
            status: 200,
            headers: { 'Content-Type': 'image/png' },
          });
        }
        // Third call (book illustration, no category) hits expired session -> unrecoverable.
        return new Response('Unknown or expired Mcp-Session-Id', { status: 404 });
      }
      throw new Error(`Unexpected request: ${init?.method ?? 'GET'} ${url}`);
    });
    vi.stubGlobal('fetch', fetchMock);
    try {
      const client = makeClient();
      const onSessionLost = vi.fn();
      client.onSessionLost(onSessionLost);

      const initP = client.init();
      const previewP = client.previewImposition(makeTestVolumeSettings().imposition, {});
      const assetP = client.getAssetBytes('fleuron', 'ornaments');

      // Neither previewImposition nor getAssetBytes should fire before init resolves.
      await Promise.resolve();
      await Promise.resolve();
      expect(callOrder).toEqual(['init:1']);

      releaseInit();
      const [, , craftAsset] = await Promise.all([initP, previewP, assetP]);
      expect(Array.from(craftAsset.bytes)).toEqual([7, 8]);
      expect(onSessionLost).not.toHaveBeenCalled();

      // Book illustration asset (no library category) cannot be recovered on a fresh empty session.
      await expect(client.getAssetBytes('fig-1')).rejects.toThrow(/session expired/i);
      expect(onSessionLost).toHaveBeenCalledTimes(1);

      await client.dispose();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('notifies onSessionLost once on unrecoverable tool expiry and retries stateless tools cleanly', async () => {
    let initCalls = 0;
    let listCalls = 0;
    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      if (url.endsWith('/mcp') && init?.method === 'DELETE') {
        return new Response(null, { status: 204 });
      }
      const req = JSON.parse(String(init?.body ?? '{}')) as {
        id: number;
        method: string;
        params?: { name?: string };
      };
      if (req.method === 'initialize') {
        initCalls += 1;
        return jsonResponse(
          { jsonrpc: '2.0', id: req.id, result: {} },
          200,
          { 'Mcp-Session-Id': `sid-${initCalls}` },
        );
      }
      if (req.params?.name === 'local_assets') {
        listCalls += 1;
        if (listCalls === 1) {
          return new Response('Unknown or expired Mcp-Session-Id', { status: 404 });
        }
        return jsonResponse({
          jsonrpc: '2.0',
          id: req.id,
          result: {
            content: [
              {
                type: 'text',
                text: JSON.stringify(
                  listCalls === 2
                    ? {
                        library: { fonts: [], initials: [], ornaments: [], pages: [] },
                        loaded_font_families: [],
                      }
                    : {
                        library: {
                          fonts: ['times.ttf'],
                          font_families: { 'times.ttf': ['Times New Roman'] },
                          initials: [],
                          ornaments: [],
                          pages: [],
                        },
                        loaded_font_families: ['Times New Roman'],
                      },
                ),
              },
            ],
          },
        });
      }
      // Project-scoped tool hits expired session.
      return new Response('Unknown or expired Mcp-Session-Id', { status: 404 });
    });
    vi.stubGlobal('fetch', fetchMock);
    try {
      const client = makeClient();
      const onSessionLost = vi.fn();
      client.onSessionLost(onSessionLost);
      await client.init();

      // Stateless tool recovers cleanly without firing onSessionLost.
      const assets = await client.listLocalAssets();
      expect(assets.fonts).toEqual([]);
      // A host that predates `font_families` reads as no parsed families.
      expect(assets.font_families).toEqual({});
      expect(onSessionLost).not.toHaveBeenCalled();
      const listed = await client.listLocalAssets();
      expect(listed.fonts).toEqual(['times.ttf']);
      expect(listed.font_families).toEqual({ 'times.ttf': ['Times New Roman'] });

      // Project-scoped tool fires onSessionLost and rejects.
      await expect(client.inspectStructure()).rejects.toThrow(/session expired/i);
      expect(onSessionLost).toHaveBeenCalledTimes(1);

      await client.dispose();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('throws structured QuireError from MCP _meta.quire_error and JSON-RPC error.data.quire_error', async () => {
    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      if (url.endsWith('/mcp') && init?.method === 'DELETE') {
        return new Response(null, { status: 204 });
      }
      const req = JSON.parse(String(init?.body ?? '{}')) as {
        id: number;
        method: string;
        params?: { name?: string };
      };
      if (req.method === 'initialize') {
        return jsonResponse({ jsonrpc: '2.0', id: req.id, result: {} }, 200, {
          'Mcp-Session-Id': 'sid-err',
        });
      }
      if (req.params?.name === 'compile_book') {
        return jsonResponse({
          jsonrpc: '2.0',
          id: req.id,
          result: {
            isError: true,
            content: [{ type: 'text', text: 'reworded oversize failure' }],
            _meta: {
              quire_error: {
                code: 'volume_too_large',
                message: 'reworded oversize failure',
                oversize: {
                  volume_id: 1,
                  words: 520_000,
                  estimated_pages: 1_800,
                  max_words: 450_000,
                  max_pages: 1_500,
                },
              },
            },
          },
        });
      }
      return jsonResponse({
        jsonrpc: '2.0',
        id: req.id,
        error: {
          code: -32000,
          message: 'reworded missing project',
          data: {
            quire_error: {
              code: 'no_project',
              message: 'reworded missing project',
            },
          },
        },
      });
    });
    vi.stubGlobal('fetch', fetchMock);
    try {
      const client = makeClient();
      await client.init();

      let caughtCompile: unknown;
      try {
        await client.compileBook(1);
      } catch (err) {
        caughtCompile = err;
      }
      expect(caughtCompile).toBeInstanceOf(QuireError);
      expect((caughtCompile as QuireError).code).toBe('volume_too_large');
      expect((caughtCompile as QuireError).oversize).toEqual({
        volume_id: 1,
        words: 520_000,
        estimated_pages: 1_800,
        max_words: 450_000,
        max_pages: 1_500,
      });

      let caughtInspect: unknown;
      try {
        await client.inspectStructure();
      } catch (err) {
        caughtInspect = err;
      }
      expect(caughtInspect).toBeInstanceOf(QuireError);
      expect((caughtInspect as QuireError).code).toBe('no_project');

      await client.dispose();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('guards sessionId against non-initialize overwrites, closes projects via POST /api/close, forwards volume_id on replaceBookAsset, and extracts JSON shutdown errors', async () => {
    const seenSessions: string[] = [];
    const seenToolCalls: Array<{ name: string; arguments: Record<string, unknown> }> = [];
    let closeCalls = 0;
    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      const headers = new Headers(init?.headers);
      if (url.endsWith('/mcp') && init?.method === 'DELETE') {
        return new Response(null, { status: 204 });
      }
      if (url.endsWith('/mcp')) {
        const req = JSON.parse(String(init?.body ?? '{}')) as {
          id: number;
          method: string;
          params?: { name?: string; arguments?: Record<string, unknown> };
        };
        if (req.method === 'initialize') {
          return jsonResponse({ jsonrpc: '2.0', id: req.id, result: {} }, 200, {
            'Mcp-Session-Id': 'sid-original',
          });
        }
        seenSessions.push(headers.get('Mcp-Session-Id') ?? '');
        if (req.params?.name) {
          seenToolCalls.push({
            name: req.params.name,
            arguments: req.params.arguments ?? {},
          });
        }
        // Return a different header on a non-initialize call; the client must ignore it.
        const payload =
          req.params?.name === 'replace_book_asset'
            ? {
                asset_id: 'fig-1',
                mime: 'image/png',
                width_px: 1200,
                height_px: 900,
                placement: 'inline',
                width_percent: 85,
                cap_to_natural_size: true,
                grayscale: false,
                contrast: 1,
                brightness: 0,
                rotation: 'deg0',
                alignment: 'center',
                plate_fit: 'margins',
                zoom: 1,
                offset_x: 0,
                offset_y: 0,
                effective_dpi: 300,
                severity: 'ok',
                used_in_node_ids: [1],
                message: 'ok',
              }
            : { title: 'Test' };
        return jsonResponse(
          {
            jsonrpc: '2.0',
            id: req.id,
            result: { content: [{ type: 'text', text: JSON.stringify(payload) }] },
          },
          200,
          { 'Mcp-Session-Id': 'sid-rogue' },
        );
      }
      if (url.includes('/api/upload')) {
        return jsonResponse({ upload_id: 'up-img' });
      }
      if (url.endsWith('/api/close')) {
        closeCalls += 1;
        seenSessions.push(headers.get('Mcp-Session-Id') ?? '');
        return closeCalls === 1
          ? jsonResponse({ closed: true })
          : new Response('Unknown or expired Mcp-Session-Id', { status: 404 });
      }
      if (url.endsWith('/api/shutdown')) {
        return jsonResponse({ error: 'Shutdown is only allowed from localhost' }, 403);
      }
      throw new Error(`Unexpected request: ${url}`);
    });
    vi.stubGlobal('fetch', fetchMock);
    try {
      const client = new LocalHttpQuireClient('http://127.0.0.1:7420', {
        mode: 'local_native',
        version: '2026.11.25',
        local_mcp_url: 'http://127.0.0.1:7420/mcp',
      });
      await client.init();

      await client.inspectStructure();
      await client.replaceBookAsset('fig-1', 'fig.png', new Uint8Array([1, 2]), 'image/png', 2);
      await client.closeProject();
      // Second closeProject tolerates 404 from an already-expired session.
      await client.closeProject();

      expect(seenSessions).toEqual(['sid-original', 'sid-original', 'sid-original', 'sid-original']);
      expect(seenToolCalls[1]).toEqual({
        name: 'replace_book_asset',
        arguments: {
          asset_id: 'fig-1',
          upload_id: 'up-img',
          filename: 'fig.png',
          mime: 'image/png',
          volume_id: 2,
        },
      });
      expect(closeCalls).toBe(2);

      await expect(client.shutdownServer()).rejects.toThrow(
        'Shutdown is only allowed from localhost',
      );

      await client.dispose();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('preserves structured QuireError on HTTP endpoints and never retries stale upload_id after session expiry', async () => {
    let initCalls = 0;
    let importToolCalls = 0;
    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      if (url.endsWith('/mcp') && init?.method === 'DELETE') {
        return new Response(null, { status: 204 });
      }
      if (url.endsWith('/mcp')) {
        const req = JSON.parse(String(init?.body ?? '{}')) as {
          id: number;
          method: string;
          params?: { name?: string };
        };
        if (req.method === 'initialize') {
          initCalls += 1;
          return jsonResponse({ jsonrpc: '2.0', id: req.id, result: {} }, 200, {
            'Mcp-Session-Id': `sid-${initCalls}`,
          });
        }
        if (req.params?.name === 'import_source') {
          importToolCalls += 1;
          return new Response('Unknown or expired Mcp-Session-Id', { status: 404 });
        }
      }
      if (url.includes('/api/upload')) {
        return jsonResponse({ upload_id: 'up-revoked' });
      }
      if (url.endsWith('/api/structure/toggle-exclude')) {
        return jsonResponse(
          { error: 'cannot exclude the only printed chapter', code: 'invalid_input' },
          400,
        );
      }
      if (url.endsWith('/api/test-print')) {
        return jsonResponse({ error: 'unsupported for pdf', code: 'unsupported_for_pdf' }, 400);
      }
      if (url.endsWith('/api/impose/preview')) {
        return jsonResponse({ error: 'invalid sheet dims', code: 'invalid_input' }, 400);
      }
      if (url.endsWith('/api/compile-limit')) {
        return jsonResponse({ error: 'invalid compile limit', code: 'invalid_input' }, 400);
      }
      if (url.endsWith('/api/memory-profile')) {
        return jsonResponse({ error: 'bad profile', code: 'invalid_input' }, 400);
      }
      throw new Error(`Unexpected URL: ${url}`);
    });
    vi.stubGlobal('fetch', fetchMock);
    try {
      const client = makeClient();
      const onSessionLost = vi.fn();
      client.onSessionLost(onSessionLost);
      await client.init();

      const assertCoded = async (p: Promise<unknown>, expectedCode: string) => {
        try {
          await p;
          expect.unreachable('expected coded QuireError');
        } catch (err) {
          expect(err).toBeInstanceOf(QuireError);
          expect((err as QuireError).code).toBe(expectedCode);
        }
      };

      await assertCoded(client.toggleNodeExcluded(1), 'invalid_input');
      await assertCoded(
        client.exportTestPrintPdf(1, { page: 1, imposedSheet: false }),
        'unsupported_for_pdf',
      );
      await assertCoded(
        client.previewImposition(makeTestVolumeSettings().imposition, {}),
        'invalid_input',
      );
      await assertCoded(client.setMaxCompilePagesOverride(1000), 'invalid_input');
      await assertCoded(client.setMemoryProfile('balanced'), 'invalid_input');

      // import_source carries a session-scoped upload_id; on session expiry it must fail instead
      // of retrying with the revoked upload token.
      await expect(client.importEpub('book.epub', new Uint8Array([1, 2]))).rejects.toThrow(
        /session expired/i,
      );
      expect(importToolCalls).toBe(1);
      expect(onSessionLost).toHaveBeenCalledTimes(1);

      await client.dispose();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('propagates structured QuireError codes from /api/upload, /api/close, and /mcp HTTP errors', async () => {
    let uploadAttempt = 0;
    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      if (url.endsWith('/mcp') && init?.method === 'DELETE') {
        return new Response(null, { status: 204 });
      }
      if (url.endsWith('/mcp')) {
        const req = JSON.parse(String(init?.body ?? '{}')) as { id: number; method: string };
        if (req.method === 'initialize') {
          return jsonResponse({ jsonrpc: '2.0', id: req.id, result: {} }, 200, {
            'Mcp-Session-Id': 'sid-coded',
          });
        }
        return jsonResponse({ error: 'Host header is forbidden', code: 'forbidden' }, 403);
      }
      if (url.includes('/api/upload')) {
        uploadAttempt += 1;
        if (uploadAttempt === 1) {
          return jsonResponse(
            { error: 'request body exceeds 134217728 byte limit', code: 'payload_too_large' },
            413,
          );
        }
        return jsonResponse({ error: 'empty upload body', code: 'invalid_input' }, 400);
      }
      if (url.endsWith('/api/close')) {
        return jsonResponse({ error: 'server busy', code: 'server_busy' }, 503);
      }
      throw new Error(`Unexpected URL: ${url}`);
    });
    vi.stubGlobal('fetch', fetchMock);
    try {
      const client = makeClient();
      await client.init();

      await expect(client.importEpub('huge.epub', new Uint8Array([1]))).rejects.toMatchObject({
        name: 'QuireError',
        code: 'payload_too_large',
      });
      await expect(client.importPdf('empty.pdf', new Uint8Array())).rejects.toMatchObject({
        name: 'QuireError',
        code: 'invalid_input',
      });
      await expect(client.closeProject()).rejects.toMatchObject({
        name: 'QuireError',
        code: 'server_busy',
      });
      await expect(client.inspectStructure()).rejects.toMatchObject({
        name: 'QuireError',
        code: 'forbidden',
      });

      await client.dispose();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('tags uncoded HTTP 5xx responses as internal and /api/info network failures as network_error', async () => {
    const fetchMock = vi.fn(async (input: string | URL) => {
      const url = String(input);
      if (url.endsWith('/api/info')) {
        throw new TypeError('Failed to fetch');
      }
      if (url.endsWith('/mcp')) {
        return new Response('Internal server boom', { status: 500, statusText: 'Internal Server Error' });
      }
      throw new Error(`Unexpected URL: ${url}`);
    });
    vi.stubGlobal('fetch', fetchMock);
    try {
      const networkClient = new LocalHttpQuireClient('http://127.0.0.1:7420');
      await expect(networkClient.init()).rejects.toMatchObject({
        name: 'QuireError',
        code: 'network_error',
      });

      const httpClient = makeClient();
      await expect(httpClient.init()).rejects.toMatchObject({
        name: 'QuireError',
        code: 'internal',
      });
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('passes include_system_fonts=false for draft exportProjectArchive and true with structured warnings for portable exportProjectArchiveWithReport', async () => {
    const seenArgs: Array<Record<string, unknown>> = [];
    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      if (url.endsWith('/mcp') && init?.method === 'DELETE') {
        return new Response(null, { status: 204 });
      }
      if (url.endsWith('/mcp')) {
        const req = JSON.parse(String(init?.body ?? '{}')) as {
          id: number;
          method: string;
          params?: { name?: string; arguments?: Record<string, unknown> };
        };
        if (req.method === 'initialize') {
          return jsonResponse({ jsonrpc: '2.0', id: req.id, result: {} }, 200, {
            'Mcp-Session-Id': 'sid-export',
          });
        }
        seenArgs.push(req.params?.arguments ?? {});
        const includeSys = req.params?.arguments?.include_system_fonts;
        return jsonResponse({
          jsonrpc: '2.0',
          id: req.id,
          result: {
            content: [
              {
                type: 'text',
                text: JSON.stringify({
                  download_url: 'http://127.0.0.1:7420/api/files/tok-archive',
                  bytes: 4,
                  warnings: includeSys ? ['system font skipped'] : [],
                  structured_warnings: includeSys
                    ? [
                        {
                          code: 'general',
                          message: 'system font skipped',
                          detail: {
                            kind: 'system_font_not_embedded',
                            family: 'Locked Serif',
                            reason: 'restricted_license',
                          },
                        },
                      ]
                    : [],
                }),
              },
            ],
          },
        });
      }
      if (url.endsWith('/api/files/tok-archive')) {
        return new Response(new Uint8Array([0x50, 0x4b, 0x03, 0x04]), { status: 200 });
      }
      throw new Error(`Unexpected URL: ${url}`);
    });
    vi.stubGlobal('fetch', fetchMock);
    try {
      const client = makeClient();
      await client.init();

      const draftBytes = await client.exportProjectArchive();
      expect(Array.from(draftBytes)).toEqual([0x50, 0x4b, 0x03, 0x04]);

      const portable = await client.exportProjectArchiveWithReport();
      expect(Array.from(portable.bytes)).toEqual([0x50, 0x4b, 0x03, 0x04]);
      expect(portable.structured_warnings).toHaveLength(1);
      expect(portable.structured_warnings[0]?.detail).toEqual({
        kind: 'system_font_not_embedded',
        family: 'Locked Serif',
        reason: 'restricted_license',
      });

      expect(seenArgs).toEqual([
        { action: 'save', include_system_fonts: false },
        { action: 'save', include_system_fonts: true },
      ]);

      await client.dispose();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('forwards Wave 1A dry-run split previews, page_kind, and expected_state_version over MCP', async () => {
    const calls: Array<{ name: string; args: Record<string, unknown> }> = [];
    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      if (url.endsWith('/mcp') && init?.method === 'DELETE') {
        return new Response(null, { status: 204 });
      }
      const req = JSON.parse(String(init?.body ?? '{}')) as {
        id: number;
        method: string;
        params?: { name?: string; arguments?: Record<string, unknown> };
      };
      if (req.method === 'initialize') {
        return jsonResponse({ jsonrpc: '2.0', id: req.id, result: {} }, 200, {
          'Mcp-Session-Id': 'sid-w1a',
        });
      }
      calls.push({ name: req.params?.name ?? '', args: req.params?.arguments ?? {} });
      return jsonResponse({
        jsonrpc: '2.0',
        id: req.id,
        result: { content: [{ type: 'text', text: '{}' }] },
      });
    });
    vi.stubGlobal('fetch', fetchMock);
    try {
      const client = makeClient();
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
      await client.previewChapterSvg(1, undefined, 2, 0, false, 'title_page');
      await client.replaceText({
        find: 'a',
        replace: 'b',
        caseSensitive: false,
        wholeWord: false,
        includeTitles: false,
        dryRun: false,
        expectedStateVersion: 8,
      });
      await client.applySmartTypography({ dryRun: false, expectedStateVersion: 9 });
      await client.nudgeTrailingPages({
        volumeId: 1,
        maxLeadingDeltaPt: 0.5,
        maxTrackingEm: 0.015,
        dryRun: false,
        expectedStateVersion: 10,
      });

      expect(calls).toEqual([
        {
          name: 'set_physical_splits',
          args: {
            mode: 'explicit',
            splits: [{ title: 'Book I', node_ids: [1] }],
            subtitle_pattern: 'Vol {n}',
            dry_run: true,
          },
        },
        {
          name: 'set_physical_splits',
          args: {
            mode: 'auto',
            target_pages: 280,
            respect_containers: true,
            subtitle_pattern: 'Vol {n}',
            dry_run: true,
          },
        },
        {
          name: 'set_physical_splits',
          args: {
            mode: 'explicit',
            splits: [{ title: 'Book I', node_ids: [1] }],
            expected_state_version: 7,
          },
        },
        {
          name: 'preview_chapter',
          args: {
            volume_id: 1,
            max_pages: 2,
            format: 'svg',
            inline_svg: true,
            page_kind: 'title_page',
          },
        },
        {
          name: 'edit_text',
          args: {
            action: 'replace',
            find: 'a',
            replace: 'b',
            case_sensitive: false,
            include_titles: false,
            dry_run: false,
            expected_state_version: 8,
          },
        },
        {
          name: 'edit_text',
          args: {
            action: 'smart_typography',
            dry_run: false,
            expected_state_version: 9,
          },
        },
        {
          name: 'nudge_trailing_pages',
          args: {
            volume_id: 1,
            max_leading_delta_pt: 0.5,
            max_tracking_em: 0.015,
            dry_run: false,
            expected_state_version: 10,
          },
        },
      ]);

      await client.dispose();
    } finally {
      vi.unstubAllGlobals();
    }
  });
});
