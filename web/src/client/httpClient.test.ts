import { describe, expect, it, vi } from 'vitest';
import { makeTestVolumeSettings } from '@/state/store/testFixtures';
import { buildStoredZip, isSessionExpiredError, LocalHttpQuireClient } from './httpClient';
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

/** The body the server sends for an unknown or expired `Mcp-Session-Id`. */
function sessionExpiredResponse(): Response {
  return new Response(
    JSON.stringify({ error: 'unknown or expired Mcp-Session-Id', code: 'session_expired' }),
    { status: 404 },
  );
}

describe('LocalHttpQuireClient', () => {
  it('detects 404 session-expired errors via isSessionExpiredError', () => {
    expect(isSessionExpiredError(404, '{"error":"gone","code":"session_expired"}')).toBe(true);
    expect(isSessionExpiredError(404, '{"error":"session asset missing","code":"asset_not_found"}')).toBe(false);
    expect(isSessionExpiredError(404, 'Unknown or expired Mcp-Session-Id')).toBe(false);
    expect(isSessionExpiredError(404, '{"error":"session expired"}')).toBe(false);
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
      await client.importManuscript('full.epub', fullBytes);
      expect(uploadedBodies[0]).toBe(fullBytes.buffer);

      const backing = new Uint8Array([9, 10, 11, 12, 13]);
      const slice = backing.subarray(1, 4);
      await client.importManuscript('slice.epub', slice);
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
          return sessionExpiredResponse();
        }
        if (assetCalls === 2) {
          return new Response(new Uint8Array([7, 8]), {
            status: 200,
            headers: { 'Content-Type': 'image/png' },
          });
        }
        // Third call (book illustration, no category) hits expired session -> unrecoverable.
        return sessionExpiredResponse();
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
      await expect(client.getAssetBytes('fig-1')).rejects.toMatchObject({
        name: 'QuireError',
        code: 'session_expired',
      });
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
          return sessionExpiredResponse();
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
      return sessionExpiredResponse();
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
      // A host that predates `font_families` and `font_digests` reads as neither known.
      expect(assets.font_families).toEqual({});
      expect(assets.font_digests).toEqual({});
      expect(assets.quarantined_fonts).toEqual([]);
      expect(onSessionLost).not.toHaveBeenCalled();
      const listed = await client.listLocalAssets();
      expect(listed.fonts).toEqual(['times.ttf']);
      expect(listed.font_families).toEqual({ 'times.ttf': ['Times New Roman'] });

      // Project-scoped tool fires onSessionLost and rejects.
      await expect(client.inspectStructure()).rejects.toMatchObject({
        name: 'QuireError',
        code: 'session_expired',
      });
      expect(onSessionLost).toHaveBeenCalledTimes(1);

      await client.dispose();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('lists quarantined fonts with file digests and re-enables one through local_assets', async () => {
    const digest = 'f'.repeat(64);
    const systemDigest = 'c'.repeat(64);
    const toolCalls: Array<Record<string, unknown>> = [];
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
          'Mcp-Session-Id': 'sid-1',
        });
      }
      const args = req.params?.arguments ?? {};
      toolCalls.push(args);
      const body =
        args.action === 'reenable_font'
          ? {
              asset_id: args.asset_id,
              reenabled: args.asset_id === digest,
              quarantined_fonts: [],
              loaded_font_families: ['Crashy'],
            }
          : {
              library: {
                fonts: ['Crashy.ttf'],
                font_digests: { 'Crashy.ttf': digest },
                initials: [],
                ornaments: [],
                pages: [],
                quarantined_fonts: [
                  { digest, name: 'Crashy.ttf', is_system_font: false },
                  { digest: systemDigest, name: 'SystemSans.ttf', is_system_font: true },
                ],
              },
              loaded_font_families: [],
            };
      return jsonResponse({
        jsonrpc: '2.0',
        id: req.id,
        result: { content: [{ type: 'text', text: JSON.stringify(body) }] },
      });
    });
    vi.stubGlobal('fetch', fetchMock);
    try {
      const client = makeClient();
      await client.init();
      const listing = await client.listLocalAssets();
      expect(listing.font_digests).toEqual({ 'Crashy.ttf': digest });
      expect(listing.quarantined_fonts).toEqual([
        { digest, name: 'Crashy.ttf', is_system_font: false },
        { digest: systemDigest, name: 'SystemSans.ttf', is_system_font: true },
      ]);
      expect(await client.reenableQuarantinedFont(digest)).toBe(true);
      expect(await client.reenableQuarantinedFont('other.ttf')).toBe(false);
      expect(toolCalls.filter((a) => a.action === 'reenable_font')).toEqual([
        { action: 'reenable_font', asset_id: digest },
        { action: 'reenable_font', asset_id: 'other.ttf' },
      ]);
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
      expect((caughtCompile as QuireError).detail.oversize).toEqual({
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
          : sessionExpiredResponse();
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
          return sessionExpiredResponse();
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
      await expect(client.importManuscript('book.epub', new Uint8Array([1, 2]))).rejects.toThrow(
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

      await expect(client.importManuscript('huge.epub', new Uint8Array([1]))).rejects.toMatchObject({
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

  it('forwards Wave 2A batch replace, book-pages dry-run/added_page preview, and edit skip/only arguments', async () => {
    const toolCalls: Array<{ name: string; args: Record<string, unknown> }> = [];
    const uploadedFilenames: string[] = [];
    let uploadSeq = 1;
    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      if (url.endsWith('/mcp')) {
        if (init?.method === 'DELETE') return new Response(null, { status: 204 });
        const req = JSON.parse(String(init?.body ?? '{}')) as {
          id: number;
          method: string;
          params?: { name?: string; arguments?: Record<string, unknown> };
        };
        if (req.method === 'initialize') {
          return jsonResponse(
            { jsonrpc: '2.0', id: req.id, result: {} },
            200,
            { 'Mcp-Session-Id': 'sid-w2a' },
          );
        }
        const name = req.params?.name ?? '';
        toolCalls.push({ name, args: req.params?.arguments ?? {} });
        const text =
          name === 'replace_book_asset' && req.params?.arguments?.batch_action === 'discard'
            ? JSON.stringify({ discarded: true })
            : JSON.stringify({});
        return jsonResponse({
          jsonrpc: '2.0',
          id: req.id,
          result: { content: [{ type: 'text', text }] },
        });
      }
      if (url.includes('/api/upload')) {
        const parsed = new URL(url);
        uploadedFilenames.push(parsed.searchParams.get('filename') ?? '');
        return jsonResponse({ upload_id: `up-${uploadSeq++}` });
      }
      throw new Error(`Unexpected URL: ${url}`);
    });
    vi.stubGlobal('fetch', fetchMock);
    try {
      const client = makeClient();
      await client.init();

      await client.stageBookAssetBatchZip('plates.zip', new Uint8Array([0x50, 0x4b, 0x03, 0x04]), 2);
      await client.stageBookAssetBatchFiles(
        [
          { filename: 'plate-01.png', bytes: new Uint8Array([1, 2, 3]), mime: 'image/png' },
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
        expectedStateVersion: 14,
      });
      await client.applySmartTypography({
        dryRun: false,
        skip: [{ node_id: 2, block_index: 3, ordinal: 0 }],
        expectedStateVersion: 15,
      });

      expect(uploadedFilenames).toEqual(['plates.zip', 'batch.zip']);
      expect(toolCalls).toEqual([
        {
          name: 'replace_book_asset',
          args: {
            batch_action: 'stage',
            upload_id: 'up-1',
            filename: 'plates.zip',
            volume_id: 2,
          },
        },
        {
          name: 'replace_book_asset',
          args: {
            batch_action: 'stage',
            files: [
              { filename: 'batch.zip', upload_id: 'up-2' },
              { filename: 'huge.png', declared_size_bytes: 70 * 1024 * 1024 },
            ],
            volume_id: 1,
          },
        },
        {
          name: 'replace_book_asset',
          args: {
            batch_action: 'apply',
            batch_id: 'batch-1',
            selected_asset_ids: ['img-1'],
            expected_state_version: 12,
          },
        },
        {
          name: 'replace_book_asset',
          args: { batch_action: 'discard', batch_id: 'batch-1' },
        },
        {
          name: 'set_typography',
          args: {
            volume_id: 1,
            patch: { include_end_page: true },
            dry_run: true,
            expected_state_version: 13,
          },
        },
        {
          name: 'set_typography',
          args: {
            volume_id: 1,
            patch: { font_size_pt: 11 },
            expected_state_version: 13,
          },
        },
        {
          name: 'preview_chapter',
          args: {
            volume_id: 1,
            max_pages: 1,
            format: 'svg',
            inline_svg: true,
            page_kind: 'added_page',
            added_page_id: 'dedication-1',
          },
        },
        {
          name: 'edit_text',
          args: {
            action: 'replace',
            find: 'foo',
            replace: 'bar',
            case_sensitive: true,
            dry_run: false,
            include_titles: false,
            only: [{ node_id: 2, block_index: 0, ordinal: 1 }],
            expected_state_version: 14,
          },
        },
        {
          name: 'edit_text',
          args: {
            action: 'smart_typography',
            dry_run: false,
            skip: [{ node_id: 2, block_index: 3, ordinal: 0 }],
            expected_state_version: 15,
          },
        },
      ]);

      await client.dispose();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('packs 257 loose batch files into a single Stored ZIP upload so Local Native matches MAX_BATCH_FILES', async () => {
    const uploadedBodies: Uint8Array[] = [];
    const uploadedFilenames: string[] = [];
    const toolCalls: Array<{ name: string; args: Record<string, unknown> }> = [];
    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input instanceof URL ? input.href : input.url;
      if (url.endsWith('/mcp')) {
        const req = JSON.parse(String(init?.body ?? '{}')) as {
          id?: number;
          method: string;
          params?: { name?: string; arguments?: Record<string, unknown> };
        };
        if (req.method === 'initialize') {
          return jsonResponse(
            { jsonrpc: '2.0', id: req.id, result: { protocolVersion: '2025-03-26' } },
            200,
            { 'Mcp-Session-Id': 'sid-batch-257' },
          );
        }
        if (req.method === 'notifications/initialized') {
          return new Response('', { status: 202 });
        }
        const name = req.params?.name ?? '';
        toolCalls.push({ name, args: req.params?.arguments ?? {} });
        return jsonResponse({
          jsonrpc: '2.0',
          id: req.id,
          result: {
            content: [
              {
                type: 'text',
                text: JSON.stringify({
                  batch_id: 'batch-257',
                  volume_id: 1,
                  state_version: 2,
                  total_files: 257,
                  matched_count: 257,
                  unchanged_count: 0,
                  too_large_count: 0,
                  unreadable_count: 0,
                  ambiguous_count: 0,
                  unmatched_count: 0,
                  unmatched_omitted: 0,
                  rows: [],
                }),
              },
            ],
          },
        });
      }
      if (url.includes('/api/upload')) {
        const parsed = new URL(url);
        uploadedFilenames.push(parsed.searchParams.get('filename') ?? '');
        const body = init?.body;
        if (body instanceof Uint8Array) {
          uploadedBodies.push(body);
        } else if (body instanceof ArrayBuffer) {
          uploadedBodies.push(new Uint8Array(body));
        } else {
          throw new Error('Expected binary upload body');
        }
        return jsonResponse({ upload_id: 'up-batch-zip' });
      }
      throw new Error(`Unexpected URL: ${url}`);
    });
    vi.stubGlobal('fetch', fetchMock);
    try {
      const client = makeClient();
      await client.init();

      const files = Array.from({ length: 257 }, (_, i) => ({
        filename: `plate-${String(i + 1).padStart(3, '0')}.png`,
        bytes: new TextEncoder().encode(i === 0 ? '123456789' : `img-${i + 1}`),
        mime: 'image/png',
      }));
      const report = await client.stageBookAssetBatchFiles(files, 1);

      expect(report.batch_id).toBe('batch-257');
      expect(uploadedFilenames).toEqual(['batch.zip']);
      expect(uploadedBodies).toHaveLength(1);
      expect(toolCalls).toEqual([
        {
          name: 'replace_book_asset',
          args: {
            batch_action: 'stage',
            upload_id: 'up-batch-zip',
            filename: 'batch.zip',
            volume_id: 1,
          },
        },
      ]);

      // Verify Stored ZIP framing, EOCD count = 257, and standard IEEE CRC32 check vector.
      const zip = uploadedBodies[0]!;
      const view = new DataView(zip.buffer, zip.byteOffset, zip.byteLength);
      expect(view.getUint32(0, true)).toBe(0x04034b50);
      expect(view.getUint16(6, true)).toBe(0x0800);
      expect(view.getUint16(8, true)).toBe(0);
      expect(view.getUint32(14, true)).toBe(0xcbf43926);
      const eocdPos = zip.byteLength - 22;
      expect(view.getUint32(eocdPos, true)).toBe(0x06054b50);
      expect(view.getUint16(eocdPos + 8, true)).toBe(257);
      expect(view.getUint16(eocdPos + 10, true)).toBe(257);

      // Verify standalone helper also preserves exact filenames and payloads.
      const tiny = buildStoredZip([{ name: 'f0/plate-001.png', bytes: new Uint8Array([1, 2, 3]) }]);
      const tinyView = new DataView(tiny.buffer, tiny.byteOffset, tiny.byteLength);
      expect(tinyView.getUint32(0, true)).toBe(0x04034b50);
      expect(tinyView.getUint32(tiny.byteLength - 22, true)).toBe(0x06054b50);
      expect(tinyView.getUint16(tiny.byteLength - 14, true)).toBe(1);

      await client.dispose();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('sends chapter boundary actions and structure policies over MCP only when set', async () => {
    const calls: Array<{ name: string; args: Record<string, unknown> }> = [];
    const replies: Record<string, unknown> = {
      merge_with_previous: { merged_node_id: 5, target_node_id: 4 },
      split_at_heading: { original_node_id: 5, created_node_id: 12, title: 'Interlude' },
    };
    let uploads = 0;
    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      if (url.includes('/api/upload')) {
        uploads += 1;
        return jsonResponse({ upload_id: `up-${uploads}` });
      }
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
          'Mcp-Session-Id': 'sid-boundary',
        });
      }
      const args = req.params?.arguments ?? {};
      calls.push({ name: req.params?.name ?? '', args });
      const reply = replies[String(args.action)] ?? {};
      return jsonResponse({
        jsonrpc: '2.0',
        id: req.id,
        result: { content: [{ type: 'text', text: JSON.stringify(reply) }] },
      });
    });
    vi.stubGlobal('fetch', fetchMock);
    try {
      const client = makeClient();
      await client.init();
      await expect(client.mergeLiteraryWithPrevious(5)).resolves.toEqual({
        merged_node_id: 5,
        target_node_id: 4,
      });
      await expect(client.splitLiteraryAtHeading(5, 3)).resolves.toEqual({
        original_node_id: 5,
        created_node_id: 12,
        title: 'Interlude',
      });
      const bytes = new Uint8Array([1]);
      await client.importManuscript('a.md', bytes);
      await client.importManuscript('b.md', bytes, 'h2_chapters');
      await client.importManuscripts([{ filename: 'c.md', bytes }], {
        mode: 'auto',
        structure_policy: 'h1_chapters',
      });
      await client.appendManuscript('d.md', bytes, { mode: 'auto', structure_policy: 'single_chapter' });
      await client.stageReplaceManuscript('e.md', bytes, { structure_policy: 'h1_parts_h2_chapters' });
      await client.stageReplaceManuscript('f.md', bytes, { match_overrides: {} });
      await client.stageReplaceManuscript('g.md', bytes, {
        match_overrides: { 'chapter:2->1': 'keep' },
      });

      expect(calls).toEqual([
        { name: 'organize_literary', args: { action: 'merge_with_previous', node_id: 5 } },
        {
          name: 'organize_literary',
          args: { action: 'split_at_heading', node_id: 5, block_index: 3 },
        },
        { name: 'import_source', args: { upload_id: 'up-1', filename: 'a.md' } },
        {
          name: 'import_source',
          args: { upload_id: 'up-2', filename: 'b.md', structure_policy: 'h2_chapters' },
        },
        {
          name: 'import_source',
          args: {
            combine_mode: 'auto',
            structure_policy: 'h1_chapters',
            files: [{ upload_id: 'up-3', filename: 'c.md' }],
          },
        },
        {
          name: 'append_manuscript',
          args: {
            upload_id: 'up-4',
            filename: 'd.md',
            combine_mode: 'auto',
            structure_policy: 'single_chapter',
          },
        },
        {
          name: 'replace_manuscript_source',
          args: {
            action: 'stage',
            upload_id: 'up-5',
            filename: 'e.md',
            structure_policy: 'h1_parts_h2_chapters',
          },
        },
        {
          name: 'replace_manuscript_source',
          args: { action: 'stage', upload_id: 'up-6', filename: 'f.md' },
        },
        {
          name: 'replace_manuscript_source',
          args: {
            action: 'stage',
            upload_id: 'up-7',
            filename: 'g.md',
            match_overrides: { 'chapter:2->1': 'keep' },
          },
        },
      ]);
      await client.dispose();
    } finally {
      vi.unstubAllGlobals();
    }
  });
});
