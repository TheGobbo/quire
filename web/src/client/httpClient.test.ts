import { setImmediate as flushRequests } from 'node:timers/promises';
import { describe, expect, it, vi } from 'vitest';
import { makeTestVolumeSettings } from '@/state/store/testFixtures';
import { buildStoredZip, isSessionExpiredError, LocalHttpQuireClient } from './httpClient';
import {
  BeforeCommandError,
  type ExportManuscriptInput,
  type ImpositionPreviewResult,
  isPatternFault,
  QuireError,
  type StagedBatchFilePayload,
} from './types';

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

function toolReply(payload: unknown) {
  return { result: { content: [{ type: 'text', text: JSON.stringify(payload) }] } };
}

describe('LocalHttpQuireClient', () => {
  it('processes peer edits once even if a later thumbnail arrives before the older command', async () => {
    const client = makeClient();
    const headers = (revision: number, book: number, sid = 'current') => ({
      'Mcp-Session-Id': sid,
      'X-Quire-Library-Revision': String(revision),
      'X-Quire-Book-Asset-Revision': String(book),
    });
    const limits = toolReply({ memory_profile: 'balanced' });
    const replies = [
      jsonResponse({ result: {} }, 200, headers(0, 0)),
      new Response(null, { status: 204, headers: headers(8, 5) }),
      jsonResponse(limits, 200, headers(5, 5)),
      jsonResponse(limits, 200, headers(8, 5)),
      jsonResponse(limits, 200, headers(14, 14, 'retired')),
      jsonResponse(limits, 200, headers(9, 5)),
      jsonResponse(limits, 200, headers(10, 10)),
    ];
    vi.stubGlobal('fetch', async () => replies.shift() ?? new Response(null, { status: 204 }));
    const listener = vi.fn();
    try {
      await client.init();
      const unsubscribe = client.onLibraryChange(listener);
      expect(await client.getAssetPreview('gone', 'pages')).toBeNull();
      for (let i = 0; i < 4; i++) await client.checkLibrary();
      expect(listener.mock.calls).toEqual([[true], [false]]);
      unsubscribe();
      await client.checkLibrary();
      expect(listener).toHaveBeenCalledTimes(2);
    } finally {
      await client.dispose();
      vi.unstubAllGlobals();
    }
  });

  it('detects 404 session-expired errors via isSessionExpiredError', () => {
    expect(isSessionExpiredError(404, '{"error":"gone","code":"session_expired"}')).toBe(true);
    expect(isSessionExpiredError(404, '{"error":"session asset missing","code":"asset_not_found"}')).toBe(false);
    expect(isSessionExpiredError(404, 'Unknown or expired Mcp-Session-Id')).toBe(false);
    expect(isSessionExpiredError(404, '{"error":"session expired"}')).toBe(false);
    expect(isSessionExpiredError(404, 'Asset not found')).toBe(false);
    expect(isSessionExpiredError(500, 'session expired')).toBe(false);
  });

  it.each(['upload', 'command'])('distinguishes a lost %s reply during an import', async (stage) => {
    const client = makeClient();
    vi.stubGlobal('fetch', async (input: RequestInfo | URL, init?: RequestInit) => {
      if (init?.method === 'DELETE') return new Response(null, { status: 204 });
      if (String(input).includes('/api/upload')) {
        if (stage === 'command') return jsonResponse({ upload_id: 'up' });
      } else if (JSON.parse(String(init?.body)).method === 'initialize') {
        return jsonResponse({ result: {} }, 200, { 'Mcp-Session-Id': 'sid' });
      }
      throw new TypeError('Failed to fetch');
    });
    try {
      await client.init();
      const result = await client.importManuscript('book.md', new Uint8Array([1])).catch((e) => e);
      expect(result).toMatchObject({ code: 'network_error' });
      expect(result instanceof BeforeCommandError).toBe(stage === 'upload');
    } finally {
      await client.dispose();
      vi.unstubAllGlobals();
    }
  });

  it('rejects unreadable native replies without acknowledging or repeating a write', async () => {
    const client = makeClient();
    const invalid = [
      new Response(''), new Response('{'), jsonResponse({}), jsonResponse({ result: {} }),
      jsonResponse({ result: { content: [{ text: '{' }] } }), jsonResponse(toolReply(null)), jsonResponse(toolReply({})),
      jsonResponse({ ...toolReply({ node_id: 1 }), id: -1 }),
    ];
    const fetchMock = vi.fn()
      .mockResolvedValueOnce(jsonResponse({ result: {} }, 200, { 'Mcp-Session-Id': 'sid' }));
    for (const reply of invalid) fetchMock.mockResolvedValueOnce(reply);
    const failure = { code: 'invalid_input', message: 'Rejected', reason: 'empty_file' };
    fetchMock.mockResolvedValueOnce(jsonResponse({
      result: { isError: true, _meta: { quire_error: failure } },
    }));
    fetchMock.mockResolvedValueOnce(jsonResponse(toolReply([])));
    vi.stubGlobal('fetch', fetchMock);
    try {
      await client.init();
      for (let i = 0; i < invalid.length; i++) {
        await expect(client.updateNode(1, 'New title')).rejects.toMatchObject({ code: 'invalid_response' });
      }
      await expect(client.updateNode(1, 'Rejected')).rejects.toMatchObject({
        code: failure.code, message: failure.message, detail: { reason: failure.reason },
      });
      await expect(client.inspectImages(1)).resolves.toEqual([]);
      expect(fetchMock).toHaveBeenCalledTimes(invalid.length + 3);
    } finally {
      await client.dispose();
      vi.unstubAllGlobals();
    }
  });

  it('reports a refused pattern and a PDF refusal of a replace by code and reason', async () => {
    const client = makeClient();
    const refuse = (failure: object) => jsonResponse(failure, 400);
    vi.stubGlobal('fetch', vi.fn()
      .mockResolvedValueOnce(jsonResponse({ result: {} }, 200, { 'Mcp-Session-Id': 'sid' }))
      .mockResolvedValueOnce(refuse({
        code: 'invalid_input', error: 'not valid', reason: 'invalid_pattern', causes: ['unclosed group'],
      }))
      .mockResolvedValueOnce(refuse({
        code: 'invalid_input', error: 'too complex', reason: 'pattern_too_complex', limit: 1_048_576,
      }))
      .mockResolvedValueOnce(refuse({ code: 'unsupported_for_pdf', error: 'pages are fixed' }))
      .mockResolvedValue(new Response(null, { status: 204 })));
    const search = () => client.replaceText({
      find: '(', caseSensitive: false, regex: true, includeTitles: true, dryRun: true,
    }).catch((error: unknown) => error);
    try {
      await client.init();
      const invalid = await search();
      const [url, request] = vi.mocked(fetch).mock.lastCall!;
      expect(String(url)).toBe('http://127.0.0.1:7420/api/replace-text');
      expect(JSON.parse(String(request!.body))).toEqual({
        find: '(',
        options: { case_sensitive: false, regex: true, include_titles: true },
        dry_run: true,
      });
      expect(invalid).toMatchObject({
        message: 'not valid',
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

  it('only acknowledges shutdown on an explicit positive response and never retries it', async () => {
    const client = makeClient();
    const invalid = [
      new Response(null, { status: 204 }), new Response('{'), jsonResponse({}),
      ...[null, false, 1, 'true'].map((shutting_down) => jsonResponse({ shutting_down })),
    ];
    const send = vi.fn();
    for (const reply of invalid) send.mockResolvedValueOnce(reply);
    send.mockResolvedValueOnce(jsonResponse({ shutting_down: true }));
    vi.stubGlobal('fetch', send);
    try {
      for (let i = 0; i < invalid.length; i++) {
        await expect(client.shutdownServer()).rejects.toMatchObject({ code: 'invalid_response' });
      }
      await expect(client.shutdownServer()).resolves.toBeUndefined();
      expect(send).toHaveBeenCalledTimes(invalid.length + 1);
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('returns control after a stalled shutdown without repeating the request', async () => {
    vi.useFakeTimers();
    const send = vi.fn((_url: string, { signal }: RequestInit) =>
      new Promise<Response>((_, reject) => signal?.addEventListener('abort', () => reject(signal.reason))),
    );
    vi.stubGlobal('fetch', send);
    try {
      const reply = makeClient().shutdownServer();
      const failed = expect(reply).rejects.toMatchObject({ code: 'network_error' });
      expect(vi.getTimerCount()).toBeGreaterThan(0);
      await vi.runAllTimersAsync();
      await failed;
      expect(send).toHaveBeenCalledOnce();
    } finally {
      vi.unstubAllGlobals();
      vi.useRealTimers();
    }
  });

  it('a missing upload handle stops before the tool call', async () => {
    const client = makeClient();
    const fetchMock = vi.fn()
      .mockResolvedValueOnce(jsonResponse({ result: {} }, 200, { 'Mcp-Session-Id': 'sid' }))
      .mockResolvedValueOnce(jsonResponse({}));
    vi.stubGlobal('fetch', fetchMock);
    try {
      await client.init();
      const failure = await client.importManuscript('book.md', new Uint8Array([1])).catch((e) => e);
      expect(failure).toBeInstanceOf(BeforeCommandError);
      expect(failure).toMatchObject({ code: 'invalid_response' });
      expect(fetchMock).toHaveBeenCalledTimes(2);
    } finally {
      await client.dispose();
      vi.unstubAllGlobals();
    }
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

  it('requests proofs only for the full-volume views that precede print preflight', async () => {
    const requests: unknown[] = [];
    const warnings = [{ code: 'dropped_content', page: 6, message: 'Missing annotation', informational: false }];
    vi.stubGlobal('fetch', async (input: RequestInfo | URL, init?: RequestInit) => {
      if (init?.method === 'DELETE') return new Response(null, { status: 204 });
      if (String(input).includes('/api/files/')) return new Response(new Uint8Array([1]));
      const { id, method, params } = JSON.parse(String(init?.body));
      if (method === 'initialize') {
        return jsonResponse({ jsonrpc: '2.0', id, result: {} }, 200, { 'Mcp-Session-Id': 'sid' });
      }
      requests.push(params);
      return jsonResponse({
        jsonrpc: '2.0', id,
        result: { content: [{ type: 'text', text: JSON.stringify({
          download_url: '/api/files/print', structured_warnings: warnings,
        }) }] },
      });
    });
    const client = makeClient();
    try {
      await client.init();
      await client.compileBook(2);
      await client.imposePdf(2);
      await client.imposePdf(2, 3);
      expect(await client.exportAllSignaturesZip(2)).toEqual({
        bytes: new Uint8Array([1]), structured_warnings: warnings,
      });
      expect(requests).toEqual([
        { name: 'compile_book', arguments: { volume_id: 2, proof: true } },
        { name: 'impose_pdf', arguments: { volume_id: 2, proof: true } },
        { name: 'impose_pdf', arguments: { volume_id: 2, signature_index: 3 } },
        { name: 'impose_pdf', arguments: { volume_id: 2, all_signatures_zip: true } },
      ]);
    } finally {
      await client.dispose();
      vi.unstubAllGlobals();
    }
  });

  it('bounds mixed bursts through body completion, keeping commands independent of retired previews', async () => {
    const started: string[] = [];
    const held: Array<() => void> = [];
    let peak = 0;
    vi.stubGlobal('fetch', async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = new URL(String(input));
      if (init?.method === 'DELETE') return new Response(null, { status: 204 });
      const rpc = JSON.parse(String(init?.body ?? '{}'));
      if (rpc.method === 'initialize') {
        return jsonResponse({ result: {} }, 200, { 'Mcp-Session-Id': 'sid' });
      }
      const name = url.searchParams.get('id') ?? rpc.params.name;
      started.push(name);
      if (name === 'undo') return jsonResponse({ code: 'server_busy', error: 'busy' }, 503);
      if (name === 'offline') throw new TypeError('offline');
      // Headers arrive immediately. The server still owns the slot until it finishes writing.
      return new Response(new ReadableStream({
        start(controller) {
          held.push(() => {
            controller.enqueue(new TextEncoder().encode(rpc.method ? '{"result":{}}' : name));
            controller.close();
          });
          peak = Math.max(peak, held.length);
        },
      }));
    });
    const client = makeClient();
    try {
      await client.init();
      const categories = ['initials', 'ornaments', 'pages', undefined] as const;
      const previews = Array.from({ length: 40 }, (_, i) => ({
        id: `thumb-${i}`,
        category: categories[i % categories.length],
        controller: new AbortController(),
      }));
      const batch = Promise.all(previews.map(({ id, category, controller }) =>
        client.getAssetPreview(id, category, controller.signal),
      ));
      await flushRequests();
      for (let i = 1; i < previews.length; i += 3) previews[i].controller.abort();

      const reads = Array.from({ length: 8 }, (_, i) => client.getAssetBytes(`original-${i}`));
      const mutation = expect(client.undo()).rejects.toMatchObject({ code: 'server_busy' });
      const offline = expect(client.getAssetPreview('offline')).rejects.toMatchObject({
        code: 'network_error',
      });
      const last = client.getAssetPreview('last');
      await flushRequests();
      expect(started).toEqual(['thumb-0', 'original-0', 'original-1']);
      // Let all the interactive work finish while the first preview is still streaming.
      while (held.length > 1) {
        held.pop()!();
        await flushRequests();
      }
      await Promise.all([...reads, mutation]);
      expect(started.filter((id) => id === 'undo')).toHaveLength(1);
      while (held.length) {
        held.shift()!();
        await flushRequests();
      }
      await Promise.all([batch, offline, last]);
      expect(peak).toBe(3);
      expect(started.filter((id) => id.startsWith('thumb-'))).toEqual(
        previews.filter(({ controller }) => !controller.signal.aborted).map(({ id }) => id),
      );
      expect(started.slice(-2)).toEqual(['offline', 'last']);
    } finally {
      await client.dispose();
      vi.unstubAllGlobals();
    }
  });

  it.each(['closeProject', 'dispose'] as const)(
    'lets %s bypass a saturated session and retires waiting commands and previews',
    async (exit) => {
      const started: string[] = [];
      let release!: () => void;
      const gate = new Promise<void>((resolve) => { release = resolve; });
      vi.stubGlobal('fetch', async (input: RequestInfo | URL, init?: RequestInit) => {
        const url = new URL(String(input));
        const rpc = JSON.parse(String(init?.body ?? '{}'));
        if (rpc.method === 'initialize') {
          return jsonResponse({ result: {} }, 200, { 'Mcp-Session-Id': 'sid' });
        }
        if (init?.method === 'DELETE' || url.pathname === '/api/close') {
          started.push('exit');
          return jsonResponse({ closed: true });
        }
        started.push(url.searchParams.get('id') ?? rpc.params.name);
        await gate;
        return sessionExpiredResponse();
      });
      const client = makeClient();
      try {
        await client.init();
        const settled = Promise.allSettled([
          client.getAssetPreview('first'), client.getAssetPreview('queued', 'ornaments'),
          client.inspectStructure(), client.inspectStructure(), client.undo(),
        ]);
        await flushRequests();
        await client[exit]();
        release();
        const results = await settled;
        expect(started).toEqual(['first', 'inspect_structure', 'inspect_structure', 'exit']);
        for (const result of results) {
          expect(result).toMatchObject({ status: 'rejected', reason: { code: 'no_project' } });
        }
      } finally {
        release();
        await client.dispose();
        vi.unstubAllGlobals();
      }
    },
  );

  it.each(['preview', 'command'])(
    'retires the session on an expired %s before sending waiting book or library reads',
    async (source) => {
      let session = 0;
      const reads: string[] = [];
      let release!: () => void;
      const gate = new Promise<void>((resolve) => { release = resolve; });
      vi.stubGlobal('fetch', async (input: RequestInfo | URL, init?: RequestInit) => {
        if (init?.method === 'DELETE') return new Response(null, { status: 204 });
        const url = new URL(String(input));
        const rpc = JSON.parse(String(init?.body ?? '{}'));
        if (rpc.method === 'initialize') {
          return jsonResponse({ result: {} }, 200, { 'Mcp-Session-Id': `sid-${++session}` });
        }
        if (rpc.params?.name === 'set_session_limits') return jsonResponse(toolReply({ memory_profile: 'fast' }));
        if (rpc.params?.name === 'inspect_structure') return sessionExpiredResponse();
        const sid = new Headers(init?.headers).get('Mcp-Session-Id');
        reads.push(`${sid}:${url.searchParams.get('id')}`);
        if (source === 'preview' && sid === 'sid-1') return sessionExpiredResponse();
        await gate;
        return new Response('asset');
      });
      const client = makeClient();
      try {
        await client.init();
        await client.setMemoryProfile('fast');
        const lost = vi.fn();
        client.onSessionLost(lost);
        const first = client.getAssetPreview('first');
        const book = client.getAssetPreview('book');
        const library = client.getAssetPreview('library', 'pages');
        const results = Promise.allSettled([first, book, library]);
        if (source === 'command') {
          await expect(client.inspectStructure()).rejects.toMatchObject({ code: 'session_expired' });
        }
        release();
        const [, stale, recovered] = await results;
        expect(stale).toMatchObject({ status: 'rejected', reason: { code: 'session_expired' } });
        expect(recovered.status).toBe('fulfilled');
        expect(reads).toEqual(['sid-1:first', 'sid-2:library']);
        expect(lost).toHaveBeenCalledTimes(1);
        expect(session).toBe(2);
      } finally {
        release();
        await client.dispose();
        vi.unstubAllGlobals();
      }
    },
  );

  it.each(['closeProject', 'dispose'] as const)(
    'finishes a replacement handshake during %s without replaying old reads',
    async (exit) => {
      const calls: string[] = [];
      let session = 0;
      let release!: () => void;
      const gate = new Promise<void>((resolve) => { release = resolve; });
      vi.stubGlobal('fetch', async (input: RequestInfo | URL, init?: RequestInit) => {
        const rpc = JSON.parse(String(init?.body ?? '{}'));
        if (rpc.method === 'initialize') {
          if (++session > 1) await gate;
          return jsonResponse({ result: {} }, 200, { 'Mcp-Session-Id': `sid-${session}` });
        }
        const id = new URL(String(input)).searchParams.get('id');
        const name = id ?? rpc.params?.name ?? init?.method;
        calls.push(`${name}:${new Headers(init?.headers).get('Mcp-Session-Id')}`);
        if (id) return sessionExpiredResponse();
        return jsonResponse({ result: { content: [{ text: '{"projects":[]}' }] } });
      });
      const client = makeClient();
      try {
        await client.init();
        const old = expect(client.getAssetPreview('old', 'pages')).rejects.toMatchObject({ code: 'no_project' });
        await flushRequests();
        expect(session).toBe(2);
        const closing = client[exit]();
        release();
        await Promise.all([old, closing]);
        if (exit === 'closeProject') await client.listBookshelf();
        const final = exit === 'closeProject' ? 'list_bookshelf' : 'DELETE';
        expect(calls).toEqual(['old:sid-1', `${final}:sid-2`]);
      } finally {
        release();
        await client.dispose();
        vi.unstubAllGlobals();
      }
    },
  );

  it('preserves archive metadata and binary pairs and never replays an edit in a recovered session', async () => {
    let session = 0;
    const deliveries: { path: string; sid: string | null; body: BodyInit | null | undefined }[] = [];
    vi.stubGlobal('fetch', async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = new URL(String(input));
      if (url.pathname === '/mcp') {
        if (init?.method === 'DELETE') return new Response(null, { status: 204 });
        return jsonResponse({ result: {} }, 200, { 'Mcp-Session-Id': 'session-' + ++session });
      }
      deliveries.push({
        path: url.pathname + url.search, sid: new Headers(init?.headers).get('Mcp-Session-Id'), body: init?.body,
      });
      if (url.pathname === '/api/accepted-words') return sessionExpiredResponse();
      if (url.pathname === '/api/review-words') return jsonResponse({ error: 'No dictionary', code: 'asset_not_found' }, 400);
      return jsonResponse({ dictionaries: [] });
    });
    const client = makeClient();
    try {
      await client.init();
      const bytes = Uint8Array.from({ length: 65537 }, (_, i) => i % 256);
      await client.installDictionaryArchive({ bytes, name: 'Littré + prose', preferredStem: 'fr books/index' });
      expect(deliveries[0].path).toBe('/api/dictionaries?format=zip&name=Littr%C3%A9%20%2B%20prose&stem=fr%20books%2Findex');
      expect(deliveries[0].body).toEqual(bytes);
      await client.installDictionaryPair({ id: 'fr', name: 'Littré', affBytes: bytes.subarray(0, 2), dicBytes: bytes });
      expect(JSON.parse(String(deliveries[1].body))).toEqual({
        id: 'fr', name: 'Littré', aff_b64: 'AAE=', dic_b64: Buffer.from(bytes).toString('base64'),
      });
      await expect(client.reviewWords({}, 'absent')).rejects.toMatchObject({ code: 'asset_not_found' });
      await expect(client.acceptWords(['test'], 7)).rejects.toMatchObject({ code: 'session_expired' });
      expect(JSON.parse(String(deliveries[3].body))).toEqual({ words: ['test'], expected_state_version: 7 });
      expect(await client.listDictionaries()).toEqual([]);
      expect(deliveries.map((d) => d.sid)).toEqual(['session-1', 'session-1', 'session-1', 'session-1', 'session-2']);
    } finally {
      await client.dispose();
      vi.unstubAllGlobals();
    }
  });

  it('preserves preview mode across library retries and keeps raw downloads separate', async () => {
    const requests: string[] = [];
    vi.stubGlobal('fetch', async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = new URL(String(input));
      if (init?.method === 'DELETE') return new Response(null, { status: 204 });
      if (url.pathname === '/mcp') {
        const req = JSON.parse(String(init?.body)) as { id: number };
        return jsonResponse({ jsonrpc: '2.0', id: req.id, result: {} }, 200, {
          'Mcp-Session-Id': `sid-${requests.length}`,
        });
      }
      requests.push(url.search);
      if (requests.length === 1) return sessionExpiredResponse();
      if (url.searchParams.has('preview')) return new Response(null, { status: 204 });
      return new Response(new Uint8Array([1, 2, 3]), {
        headers: { 'Content-Disposition': 'attachment; filename="plate_2.png"' },
      });
    });
    try {
      const client = makeClient();
      await client.init();
      expect(await client.getAssetPreview('plate', 'pages')).toBeNull();
      expect(await client.getAssetPreview('plate')).toBeNull();
      expect(await client.getAssetBytes('plate')).toMatchObject({
        bytes: new Uint8Array([1, 2, 3]), export_name: 'plate_2.png',
      });
      expect(requests).toEqual([
        '?id=plate&category=pages&preview=1',
        '?id=plate&category=pages&preview=1',
        '?id=plate&preview=1',
        '?id=plate&download=1',
      ]);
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
      sig_index: 0,
      sheet_index: 0,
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
        minimum_sheets: 1,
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
        const { source_volume_id } = JSON.parse(String(init?.body));
        if (source_volume_id != null) {
          callOrder.push('pdf:' + source_volume_id);
          return sessionExpiredResponse();
        }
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

      // A new session has no measured PDF pages. Never retry it as a schematic.
      await expect(client.previewImposition(makeTestVolumeSettings().imposition, {}, 3))
        .rejects.toMatchObject({ code: 'session_expired' });
      expect(callOrder.filter((call) => call.startsWith('pdf:') || call === 'preview'))
        .toEqual(['preview', 'pdf:3']);
      expect(onSessionLost).toHaveBeenCalledTimes(2);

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
      if (req.params?.name === 'list_local_assets') {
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

  it('never retries a call that carries upload tokens at any depth on a fresh session', async () => {
    const toolNames: string[] = [];
    let initCalls = 0;
    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      if (url.endsWith('/mcp') && init?.method === 'DELETE') {
        return new Response(null, { status: 204 });
      }
      if (url.includes('/api/upload')) {
        return jsonResponse({ upload_id: 'up-1' });
      }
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
      toolNames.push(req.params?.name ?? '');
      return sessionExpiredResponse();
    });
    vi.stubGlobal('fetch', fetchMock);
    try {
      const client = makeClient();
      const onSessionLost = vi.fn();
      client.onSessionLost(onSessionLost);
      await client.init();
      const bytes = new Uint8Array([1, 2, 3]);

      await expect(
        client.importManuscripts([
          { filename: 'a.md', bytes },
          { filename: 'b.md', bytes },
        ]),
      ).rejects.toMatchObject({ code: 'session_expired' });
      await expect(client.importManuscript('a.md', bytes)).rejects.toMatchObject({
        code: 'session_expired',
      });
      expect(toolNames).toEqual(['import_manuscripts', 'import_source']);
      expect(onSessionLost).toHaveBeenCalledTimes(2);

      await client.dispose();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  /** A native server whose upload number `expiresAt` finds the session expired. */
  function expiredUploadServer(expiresAt = 1) {
    const uploads: Array<string | undefined> = [];
    const toolNames: string[] = [];
    let initCalls = 0;
    vi.stubGlobal('fetch', vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      if (url.endsWith('/mcp') && init?.method === 'DELETE') return new Response(null, { status: 204 });
      if (url.includes('/api/upload')) {
        uploads.push((init?.headers as Record<string, string> | undefined)?.['Mcp-Session-Id']);
        return uploads.length === expiresAt ? sessionExpiredResponse() : jsonResponse({ upload_id: `up-${uploads.length}` });
      }
      const req = JSON.parse(String(init?.body ?? '{}')) as { id: number; method: string; params?: { name?: string } };
      if (req.method === 'initialize') {
        initCalls += 1;
        return jsonResponse({ jsonrpc: '2.0', id: req.id, result: {} }, 200, { 'Mcp-Session-Id': `sid-${initCalls}` });
      }
      toolNames.push(req.params?.name ?? '');
      return jsonResponse(toolReply({ volumes: [] }));
    }));
    return { uploads, toolNames };
  }

  it.each([
    ['import', (c: LocalHttpQuireClient, bytes: Uint8Array) => c.importManuscript('a.md', bytes), 'import_source'],
    ['PDF import', (c: LocalHttpQuireClient, bytes: Uint8Array) => c.importPdf('a.pdf', bytes), 'import_source'],
    ['archive', (c: LocalHttpQuireClient, bytes: Uint8Array) => c.loadProjectArchive('a.quire', bytes), 'load_project_archive'],
  ] as const)('an upload that opens a project (%s) sends again on the new session after an expiry', async (_name, run, tool) => {
    const server = expiredUploadServer();
    const client = makeClient();
    const onSessionLost = vi.fn();
    client.onSessionLost(onSessionLost);
    try {
      await client.init();
      await run(client, new Uint8Array([1, 2]));
      expect(server.uploads).toEqual(['sid-1', 'sid-2']);
      expect(server.toolNames).toEqual([tool]);
      expect(onSessionLost).not.toHaveBeenCalled();
    } finally {
      await client.dispose();
      vi.unstubAllGlobals();
    }
  });

  it.each([
    ['append', (c: LocalHttpQuireClient, bytes: Uint8Array) => c.appendManuscript('b.md', bytes)],
    ['replace manuscript', (c: LocalHttpQuireClient, bytes: Uint8Array) => c.stageReplaceManuscript('b.md', bytes)],
    ['book asset', (c: LocalHttpQuireClient, bytes: Uint8Array) => c.replaceBookAsset('img', 'b.png', bytes)],
    ['font', (c: LocalHttpQuireClient, bytes: Uint8Array) => c.registerUserFont('b.ttf', bytes)],
    ['second file of a batch', (c: LocalHttpQuireClient, bytes: Uint8Array) =>
      c.importManuscripts([{ filename: 'a.md', bytes }, { filename: 'b.md', bytes }]), 2],
  ] as const)('an upload that joins an open project or batch (%s) reports the lost session instead of filling an empty one', async (_name, run, expiresAt: number = 1) => {
    const server = expiredUploadServer(expiresAt);
    const client = makeClient();
    const onSessionLost = vi.fn();
    client.onSessionLost(onSessionLost);
    try {
      await client.init();
      const result = await run(client, new Uint8Array([1, 2])).catch((e: unknown) => e);
      expect(result).toBeInstanceOf(BeforeCommandError);
      expect(result).toMatchObject({ code: 'session_expired' });
      expect(server.uploads).toEqual(Array(expiresAt).fill('sid-1'));
      expect(server.toolNames).toEqual([]);
      expect(onSessionLost).toHaveBeenCalledOnce();
    } finally {
      await client.dispose();
      vi.unstubAllGlobals();
    }
  });

  it('lists quarantined fonts with file digests and re-enables one through reenable_font', async () => {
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
      const name = req.params?.name ?? '';
      toolCalls.push({ name, ...args });
      const body =
        name === 'reenable_font'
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
      expect(await client.reenableQuarantinedFont(digest)).toMatchObject({ changed: true });
      expect(await client.reenableQuarantinedFont('other.ttf')).toMatchObject({ changed: false });
      expect(toolCalls.filter((a) => a.name === 'reenable_font')).toEqual([
        { name: 'reenable_font', asset_id: digest },
        { name: 'reenable_font', asset_id: 'other.ttf' },
      ]);
      await client.dispose();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('drops cached compiled PDFs after every apply that changes the book', async () => {
    const tools: string[] = [];
    let compiles = 0;
    let changes = 0;
    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      if (url.endsWith('/mcp') && init?.method === 'DELETE') {
        return new Response(null, { status: 204 });
      }
      if (url.includes('/api/files/')) {
        return new Response(new Uint8Array([37, 80, 68, 70]), { status: 200 });
      }
      if (url.endsWith('/api/replace-text')) return jsonResponse({ replacements: changes });
      if (url.endsWith('/api/smart-typography')) return jsonResponse({ substitutions: changes });
      const req = JSON.parse(String(init?.body ?? '{}')) as {
        id: number;
        method: string;
        params?: { name?: string };
      };
      if (req.method === 'initialize') {
        return jsonResponse({ jsonrpc: '2.0', id: req.id, result: {} }, 200, {
          'Mcp-Session-Id': 'sid-cache',
        });
      }
      const name = req.params?.name ?? '';
      tools.push(name);
      if (name === 'compile_book') compiles += 1;
      const payload = name === 'compile_book'
        ? { download_url: `/api/files/pdf-${compiles}` }
        : { state_version: 1 };
      return jsonResponse({
        jsonrpc: '2.0',
        id: req.id,
        result: { content: [{ type: 'text', text: JSON.stringify(payload) }] },
      });
    });
    vi.stubGlobal('fetch', fetchMock);
    try {
      const client = makeClient();
      await client.init();
      await client.compileBook(1);
      await client.getCompiledPdf(1);
      expect(compiles).toBe(1);

      await client.inspectPreset('{}');
      expect(tools.at(-1)).toBe('inspect_preset');
      await client.getCompiledPdf(1);
      expect(compiles).toBe(1);

      await client.applyPreset('{}');
      await client.getCompiledPdf(1);
      expect(compiles).toBe(2);

      await client.applyReplaceManuscript({
        stage_id: 's',
        expected_state_version: 1,
        source_digest: 'd',
      });
      await client.getCompiledPdf(1);
      expect(compiles).toBe(3);
      expect(tools).toContain('apply_replace_manuscript');

      const edits = [
        (dryRun: boolean) => client.replaceText({
          find: '(a)', replace: '$1', regex: true, caseSensitive: false, includeTitles: false, dryRun,
        }),
        (dryRun: boolean) => client.applySmartTypography({ dryRun }),
      ];
      for (const edit of edits) {
        const compiled = compiles;
        // Neither a preview nor an apply that changes nothing touches the compiled book.
        changes = 1;
        await edit(true);
        changes = 0;
        await edit(false);
        await client.getCompiledPdf(1);
        expect(compiles).toBe(compiled);
        changes = 1;
        await edit(false);
        await client.getCompiledPdf(1);
        expect(compiles).toBe(compiled + 1);
      }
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

  it('preserves structured QuireError on tool and HTTP errors and never retries stale upload_id after session expiry', async () => {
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
        const toolErrors: Record<string, { code: string; message: string }> = {
          update_node: { code: 'invalid_input', message: 'cannot exclude the only printed chapter' },
          export_test_print: { code: 'unsupported_for_pdf', message: 'unsupported for pdf' },
          set_session_limits: { code: 'invalid_input', message: 'invalid session limits' },
        };
        const toolError = toolErrors[req.params?.name ?? ''];
        if (toolError) {
          return jsonResponse({
            jsonrpc: '2.0',
            id: req.id,
            result: {
              isError: true,
              content: [{ type: 'text', text: toolError.message }],
              _meta: { quire_error: toolError },
            },
          });
        }
      }
      if (url.includes('/api/upload')) {
        return jsonResponse({ upload_id: 'up-revoked' });
      }
      if (url.endsWith('/api/impose/preview')) {
        return jsonResponse({ error: 'invalid sheet dims', code: 'invalid_input' }, 400);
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

      await assertCoded(client.setNodeExcluded(1, true), 'invalid_input');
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
        seenArgs.push({ name: req.params?.name, ...req.params?.arguments });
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
        { name: 'save_project_archive', include_system_fonts: false },
        { name: 'save_project_archive', include_system_fonts: true },
      ]);

      await client.dispose();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('sends every option of a manuscript export, and none that was left out', async () => {
    const seenArgs: unknown[] = [];
    vi.stubGlobal('fetch', async (input: RequestInfo | URL, init?: RequestInit) => {
      if (String(input).endsWith('/api/files/tok-export')) return new Response(new Uint8Array([1]));
      if (init?.method === 'DELETE') return new Response(null, { status: 204 });
      const req = JSON.parse(String(init?.body ?? '{}')) as {
        method: string;
        params?: { arguments?: unknown };
      };
      if (req.method === 'initialize') {
        return jsonResponse({ result: {} }, 200, { 'Mcp-Session-Id': 'sid-export' });
      }
      seenArgs.push(req.params?.arguments);
      return jsonResponse(
        toolReply({
          format: 'docx',
          filename_ext: 'docx',
          mime_type: 'application/octet-stream',
          download_url: '/api/files/tok-export',
        }),
      );
    });
    try {
      const client = makeClient();
      await client.init();
      // `Required` stops the build when core gains an option that this test does not send.
      const every: Required<ExportManuscriptInput> = {
        format: 'docx',
        scope: 'volume',
        volume_id: 2,
        include_excluded: true,
        bundle_images: false,
        include_system_fonts: false,
        include_hidden_images: true,
        include_book_layout: true,
        modified_utc: '2026-12-22T00:00:00Z',
      };
      await client.exportManuscript(every);
      await client.exportManuscript({ format: 'docx' });
      expect(seenArgs).toEqual([every, { format: 'docx' }]);
      await client.dispose();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('forwards dry-run split previews, page_kind, and expected_state_version', async () => {
    const calls: Array<{ name: string; args: Record<string, unknown> }> = [];
    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      if (url.endsWith('/mcp') && init?.method === 'DELETE') {
        return new Response(null, { status: 204 });
      }
      const route = /\/api\/(replace-text|smart-typography)$/.exec(url)?.[1];
      if (route) {
        calls.push({ name: route, args: JSON.parse(String(init?.body)) as Record<string, unknown> });
        return jsonResponse({ state_version: 1 });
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
        ...toolReply({ state_version: 1 }),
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
        regex: false,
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
      await client.undo(11);
      await client.redo(12);

      expect(calls).toEqual([
        {
          name: 'set_explicit_splits',
          args: {
            splits: [{ title: 'Book I', node_ids: [1] }],
            subtitle_pattern: 'Vol {n}',
            dry_run: true,
          },
        },
        {
          name: 'auto_split_books',
          args: {
            target_pages: 280,
            respect_containers: true,
            subtitle_pattern: 'Vol {n}',
            dry_run: true,
          },
        },
        {
          name: 'set_explicit_splits',
          args: {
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
          name: 'replace-text',
          args: {
            find: 'a',
            replace: 'b',
            options: {
              case_sensitive: false,
              include_titles: false,
              whole_word: false,
              regex: false,
            },
            dry_run: false,
            expected_state_version: 8,
          },
        },
        {
          name: 'smart-typography',
          args: {
            options: {},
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
        { name: 'undo', args: { expected_state_version: 11 } },
        { name: 'redo', args: { expected_state_version: 12 } },
      ]);

      await client.dispose();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('forwards batch replace, book-pages dry-run/added_page preview, and edit skip/only arguments', async () => {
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
          name === 'discard_staged'
            ? JSON.stringify({ discarded: true })
            : JSON.stringify({ state_version: 1 });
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
      const route = /\/api\/(replace-text|smart-typography)$/.exec(url)?.[1];
      if (route) {
        expect(new Headers(init?.headers).get('Mcp-Session-Id')).toBe('sid-w2a');
        toolCalls.push({ name: route, args: JSON.parse(String(init?.body)) as Record<string, unknown> });
        return jsonResponse({ state_version: 1 });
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
      await client.setTypography(1, { font_size_pt: 11 }, { expectedStateVersion: 13 });
      await client.previewChapterSvg(1, undefined, 1, 0, false, 'added_page', 'dedication-1');
      await client.replaceText({
        find: '(foo)',
        replace: '$1bar',
        caseSensitive: true,
        regex: true,
        dryRun: false,
        includeTitles: false,
        captionPlacements: true,
        only: [{ node_id: 2, block_index: 0, ordinal: 1 }],
        expectedStateVersion: 14,
      });
      await client.applySmartTypography({
        scopeNodeIds: [2],
        ownOnly: true,
        dryRun: false,
        captionPlacements: true,
        skip: [{ node_id: 2, block_index: 3, ordinal: 0 }],
        expectedStateVersion: 15,
      });

      expect(uploadedFilenames).toEqual(['plates.zip', 'images.bin']);
      expect(toolCalls).toEqual([
        {
          name: 'stage_asset_batch',
          args: {
            upload_id: 'up-1',
            filename: 'plates.zip',
            volume_id: 2,
          },
        },
        {
          name: 'stage_asset_batch',
          args: {
            bundle_upload_id: 'up-2',
            files: [
              { filename: 'plate-01.png', mime: 'image/png', byte_offset: 0, byte_len: 3 },
              {
                filename: 'huge.png',
                byte_offset: 3, byte_len: 0, declared_size_bytes: 70 * 1024 * 1024,
              },
            ],
            volume_id: 1,
          },
        },
        {
          name: 'apply_asset_batch',
          args: {
            batch_id: 'batch-1',
            selected_asset_ids: ['img-1'],
            expected_state_version: 12,
            dry_run: true,
          },
        },
        {
          name: 'apply_asset_batch',
          args: {
            batch_id: 'batch-1',
            selected_asset_ids: ['img-1'],
            expected_state_version: 12,
          },
        },
        {
          name: 'discard_staged',
          args: { kind: 'asset_batch', id: 'batch-1' },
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
          name: 'replace-text',
          args: {
            find: '(foo)',
            replace: '$1bar',
            options: {
              case_sensitive: true,
              regex: true,
              include_titles: false,
              caption_placements: true,
              only: [{ node_id: 2, block_index: 0, ordinal: 1 }],
            },
            dry_run: false,
            expected_state_version: 14,
          },
        },
        {
          name: 'smart-typography',
          args: {
            scope_node_ids: [2],
            options: {
              own_only: true,
              caption_placements: true,
              skip: [{ node_id: 2, block_index: 3, ordinal: 0 }],
            },
            dry_run: false,
            expected_state_version: 15,
          },
        },
      ]);

      await client.dispose();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  describe('one upload preserves the original illustration selection', () => {
    const png = (i: number) => ({
      filename: 'plate-' + i + '.png',
      bytes: new Uint8Array([255, i, i >> 8, 0, 255]).subarray(1, 4),
      mime: 'image/png',
    });
    const archive = { filename: 'plates.zip', bytes: new Uint8Array([0x50, 0x4b, 3, 4]) };
    const skipped = { filename: 'huge.png', declaredSizeBytes: 70 * 1024 * 1024 };
    const empty = { filename: 'empty.png', bytes: new Uint8Array(0), declaredSizeBytes: 0 };
    const many = Array.from({ length: 257 }, (_, i) => png(i));
    it('refuses missing bytes before upload and never replays a token on a fresh session', async () => {
      const requests: string[] = [];
      vi.stubGlobal('fetch', async (input: RequestInfo | URL, init?: RequestInit) => {
        if (init?.method === 'DELETE') return new Response(null, { status: 204 });
        if (String(input).includes('/api/upload')) {
          requests.push('upload');
          return jsonResponse({ upload_id: 'old-token' });
        }
        const req = JSON.parse(String(init?.body));
        if (req.method === 'initialize') {
          return jsonResponse({ result: {} }, 200, { 'Mcp-Session-Id': 'sid' });
        }
        requests.push(req.params.name);
        return sessionExpiredResponse();
      });
      const client = makeClient();
      try {
        await client.init();
        const lost = vi.fn();
        client.onSessionLost(lost);
        await expect(client.stageBookAssetBatchFiles([archive, { filename: 'missing.png' }]))
          .rejects.toMatchObject({ code: 'invalid_input' });
        expect(requests).toEqual([]);
        await expect(client.stageBookAssetBatchFiles([png(0), archive]))
          .rejects.toMatchObject({ code: 'session_expired' });
        expect(requests).toEqual(['upload', 'stage_asset_batch']);
        expect(lost).toHaveBeenCalledOnce();
      } finally {
        await client.dispose();
        vi.unstubAllGlobals();
      }
    });

    const picks: Array<[string, StagedBatchFilePayload[]]> = [
      ['two loose images', [png(0), png(1)]],
      ['more loose files than upload slots', many],
      ['empty and skipped files', [empty, skipped]],
      ['a skipped file between loaded files', [png(0), skipped, png(1)]],
      ['unusual and duplicate names', [png(0), { ...png(1), filename: '../outside.png' }, png(0)]],
      ['an archive among named files', [archive]],
      ['an archive before loose files', [archive, ...many]],
      ['an archive after loose files', [...many, archive]],
      ['two archives around loose files', [archive, ...many, { ...archive, filename: 'other.zip' }]],
    ];

    it.each(picks)('%s', async (_, files) => {
      const uploads: Uint8Array[] = [];
      const calls: unknown[] = [];
      const source = files.includes(archive) ? archive.filename : undefined;
      vi.stubGlobal('fetch', async (input: RequestInfo | URL, init?: RequestInit) => {
        if (init?.method === 'DELETE') return new Response(null, { status: 204 });
        if (String(input).includes('/api/upload')) {
          uploads.push(new Uint8Array(init?.body as ArrayBuffer));
          return jsonResponse({ upload_id: 'bundle' });
        }
        const req = JSON.parse(String(init?.body));
        if (req.method === 'initialize') {
          return jsonResponse({ result: {} }, 200, { 'Mcp-Session-Id': 'sid' });
        }
        calls.push(req.params);
        return jsonResponse(toolReply({ batch_id: 'staged', source_zip_name: source }));
      });
      const client = makeClient();
      try {
        await client.init();
        const report = await client.stageBookAssetBatchFiles(files, 1);
        expect(report.source_zip_name).toBe(source);
        expect('source_zip_name' in report).toBe(source !== undefined);
        const expected = files.flatMap((file) => Array.from(file.bytes ?? []));
        expect(uploads).toEqual(expected.length ? [new Uint8Array(expected)] : []);
        let offset = 0;
        const ranges = files.map((file) => {
          const byteLen = file.bytes?.length ?? 0;
          const entry = {
            filename: file.filename,
            mime: file.mime,
            byte_offset: offset,
            byte_len: byteLen,
            declared_size_bytes: file.declaredSizeBytes,
          };
          offset += byteLen;
          return entry;
        });
        expect(calls).toEqual([{
          name: 'stage_asset_batch',
          arguments: {
            ...(expected.length ? { bundle_upload_id: 'bundle' } : {}),
            volume_id: 1,
            files: ranges,
          },
        }]);
      } finally {
        await client.dispose();
        vi.unstubAllGlobals();
      }
    });
  });

  it('retains the Stored ZIP framing and IEEE CRC32 of Combine bundles', () => {
    const bytes = new TextEncoder().encode('123456789');
    const entries = Array.from({ length: 257 }, (_, i) => ({ name: 'f' + i + '.bin', bytes }));
    for (const files of [entries.slice(0, 1), entries]) {
      const zip = buildStoredZip(files);
      const view = new DataView(zip.buffer, zip.byteOffset, zip.byteLength);
      expect(view.getUint32(0, true)).toBe(0x04034b50);
      expect(view.getUint16(6, true)).toBe(0x0800);
      expect(view.getUint16(8, true)).toBe(0);
      expect(view.getUint32(14, true)).toBe(0xcbf43926);
      const eocdPos = zip.byteLength - 22;
      expect(view.getUint32(eocdPos, true)).toBe(0x06054b50);
      expect(view.getUint16(eocdPos + 8, true)).toBe(files.length);
      expect(view.getUint16(eocdPos + 10, true)).toBe(files.length);
    }
  });

  it('sends chapter boundary actions to their routes and structure policies only when set', async () => {
    const calls: Array<{ name: string; args: Record<string, unknown> }> = [];
    const replies: Record<string, unknown> = {
      merge_with_previous: { merged_node_id: 5, target_node_id: 4 },
      'split-at': { nodes_created: 1, created_node_ids: [12] },
      'chapter-breaks': { total_candidates: 0, candidates: [] },
    };
    let uploads = 0;
    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      const route = /\/api\/(split-at|chapter-breaks)$/.exec(url)?.[1];
      if (route) {
        expect(new Headers(init?.headers).get('Mcp-Session-Id')).toBe('sid-boundary');
        calls.push({ name: route, args: JSON.parse(String(init?.body)) as Record<string, unknown> });
        return jsonResponse(replies[route]);
      }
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
      const name = req.params?.name ?? '';
      calls.push({ name, args });
      const reply = replies[name] ?? { state_version: 1 };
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
      await expect(
        client.splitAt([{ node_id: 5, block_index: 3, keep_block: false }]),
      ).resolves.toEqual({ nodes_created: 1, created_node_ids: [12] });
      await client.splitAt([{ node_id: 5, block_index: 3 }], 9, true);
      await expect(
        client.findChapterBreaks({ rule: { headings: { levels: [2] } } }),
      ).resolves.toEqual({ total_candidates: 0, candidates: [] });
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
        { name: 'merge_with_previous', args: { node_id: 5 } },
        {
          name: 'split-at',
          args: { points: [{ node_id: 5, block_index: 3, keep_block: false }] },
        },
        {
          name: 'split-at',
          args: {
            points: [{ node_id: 5, block_index: 3 }],
            expected_state_version: 9,
            dry_run: true,
          },
        },
        { name: 'chapter-breaks', args: { rule: { headings: { levels: [2] } } } },
        { name: 'import_source', args: { upload_id: 'up-1', filename: 'a.md' } },
        {
          name: 'import_source',
          args: { upload_id: 'up-2', filename: 'b.md', structure_policy: 'h2_chapters' },
        },
        {
          name: 'import_manuscripts',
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
          name: 'stage_replace_manuscript',
          args: {
            upload_id: 'up-5',
            filename: 'e.md',
            structure_policy: 'h1_parts_h2_chapters',
          },
        },
        { name: 'stage_replace_manuscript', args: { upload_id: 'up-6', filename: 'f.md' } },
        {
          name: 'stage_replace_manuscript',
          args: {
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

  it('sends each structure, text, host, and session-limit call as its own MCP tool with flat arguments', async () => {
    const calls: Array<{ name: string; args: Record<string, unknown> }> = [];
    const proofWarnings = [{
      code: 'general',
      page: 4,
      message: 'Unreadable annotation',
      detail: { kind: 'source_pdf_unflattened_annotations', page: 4, count: 1 },
    }];
    const replies: Record<string, unknown> = {
      group_nodes: { created_node_id: 9 },
      ungroup_node: { node_id: 9, restored_children: 2 },
      update_node: { node_id: 4, excluded: false },
      delete_blocks: { deleted: 1 },
      export_test_print: { download_url: '/api/files/tok-test-print', structured_warnings: proofWarnings },
      export_preset: { name: 'House', preset_json: '{}', bytes: 2 },
      discard_staged: { kind: 'manuscript', discarded: true },
      list_local_assets: { library: { library_revision: 'reviewed' } },
      reenable_font: { reenabled: true },
      register_font: { filenames: ['a.ttf'], loaded_font_families: ['A'] },
      register_local_asset: { project_changed: true },
      remove_local_asset: { removed: true },
      remove_fonts: { removed: true, project_changed: false, state_version: 9 },
      list_bookshelf: { projects: [] },
      delete_from_bookshelf: { project_id: 'p', deleted: true },
    };
    let uploads = 0;
    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      if (url.includes('/api/upload')) {
        uploads += 1;
        return jsonResponse({ upload_id: `up-${uploads}` });
      }
      if (url.endsWith('/api/files/tok-test-print')) {
        return new Response(new Uint8Array([0x25, 0x50, 0x44, 0x46]), { status: 200 });
      }
      if (url.endsWith('/mcp') && init?.method === 'DELETE') {
        return new Response(null, { status: 204 });
      }
      if (!url.endsWith('/mcp')) throw new Error(`Unexpected URL: ${url}`);
      const req = JSON.parse(String(init?.body ?? '{}')) as {
        id: number;
        method: string;
        params?: { name?: string; arguments?: Record<string, unknown> };
      };
      if (req.method === 'initialize') {
        return jsonResponse({ jsonrpc: '2.0', id: req.id, result: {} }, 200, {
          'Mcp-Session-Id': 'sid-split',
        });
      }
      const name = req.params?.name ?? '';
      calls.push({ name, args: req.params?.arguments ?? {} });
      return jsonResponse({
        jsonrpc: '2.0',
        id: req.id,
        result: { content: [{ type: 'text', text: JSON.stringify(replies[name] ?? { state_version: 1 }) }] },
      });
    });
    vi.stubGlobal('fetch', fetchMock);
    try {
      const client = makeClient();
      await client.init();
      const bytes = new Uint8Array([1]);

      expect(await client.organizeLiteraryGroup('part', 'Part I', [1, 2])).toBe(9);
      expect(await client.ungroupLiterary(9)).toBe(2);
      await client.updateNode(4, 'Renamed');
      await client.updateNode(4, undefined, 'part', true);
      expect(await client.setNodeExcluded(4, false)).toBe(false);
      await client.editBlock(4, 0, { align: 'center' });
      await client.deleteBlock(4, 2);
      const pdf = await client.exportTestPrintPdf(1, { page: 3, imposedSheet: true });
      expect(pdf).toEqual({
        bytes: new Uint8Array([0x25, 0x50, 0x44, 0x46]),
        structured_warnings: proofWarnings,
      });
      expect((await client.exportPreset({ name: 'House' })).bytes).toBe(2);
      await client.applyPreset('{}', { volumeId: 2 });
      expect(await client.discardReplaceManuscript('stage-1')).toBe(true);
      await client.loadProjectArchive('p.quire', bytes);
      const revision = (await client.listLocalAssets()).library_revision;
      expect((await client.registerUserFont('a.ttf', bytes, true, revision)).filenames).toEqual(['a.ttf']);
      expect(await client.reenableQuarantinedFont('a.ttf', revision)).toMatchObject({ changed: true });
      expect(await client.registerCraftAsset('initials', 'drop-a', 'a.png', bytes, true, revision)).toMatchObject({
        project_changed: true,
      });
      expect(await client.removeLocalAsset('initials', 'drop-a', revision)).toMatchObject({ changed: true });
      await client.removeLocalAsset('initials', 'other');
      expect(await client.removeFonts(['a.ttf', 'b.ttf'], revision, 7)).toEqual({
        changed: true, project_changed: false, state_version: 9,
      });
      await client.removeFonts(['c.ttf'], revision);
      replies.remove_fonts = { removed: true };
      await expect(client.removeFonts(['d.ttf'], revision, 9)).rejects.toMatchObject({ code: 'invalid_response' });
      expect(await client.listBookshelf()).toEqual([]);
      await client.saveToBookshelf(undefined, 'Draft');
      await client.openFromBookshelf('p', 'cp-1', 'original');
      expect(await client.deleteFromBookshelf('p', 'original')).toBe(true);
      await client.setMemoryProfile('low_memory');
      await client.setMaxCompilePagesOverride(null);

      expect(calls).toEqual([
        { name: 'group_nodes', args: { kind: 'part', title: 'Part I', member_ids: [1, 2] } },
        { name: 'ungroup_node', args: { node_id: 9 } },
        { name: 'update_node', args: { node_id: 4, title: 'Renamed' } },
        { name: 'update_node', args: { node_id: 4, kind: 'part', excluded: true } },
        { name: 'update_node', args: { node_id: 4, excluded: false } },
        { name: 'edit_block', args: { node_id: 4, block_index: 0, align: 'center' } },
        { name: 'delete_blocks', args: { node_id: 4, block_indices: [2] } },
        { name: 'export_test_print', args: { volume_id: 1, page: 3, imposed_sheet: true } },
        { name: 'export_preset', args: { name: 'House' } },
        { name: 'apply_preset', args: { preset_json: '{}', volume_id: 2 } },
        { name: 'discard_staged', args: { kind: 'manuscript', id: 'stage-1' } },
        { name: 'load_project_archive', args: { upload_id: 'up-1' } },
        { name: 'list_local_assets', args: {} },
        {
          name: 'register_font',
          args: { upload_id: 'up-2', overwrite: true, expected_library_revision: 'reviewed' },
        },
        {
          name: 'reenable_font',
          args: { asset_id: 'a.ttf', expected_library_revision: 'reviewed' },
        },
        {
          name: 'register_local_asset',
          args: {
            category: 'initials', asset_id: 'drop-a', upload_id: 'up-3', overwrite: true,
            expected_library_revision: 'reviewed',
          },
        },
        {
          name: 'remove_local_asset',
          args: { category: 'initials', asset_id: 'drop-a', expected_library_revision: 'reviewed' },
        },
        { name: 'remove_local_asset', args: { category: 'initials', asset_id: 'other' } },
        {
          name: 'remove_fonts',
          args: { filenames: ['a.ttf', 'b.ttf'], expected_library_revision: 'reviewed', expected_state_version: 7 },
        },
        { name: 'remove_fonts', args: { filenames: ['c.ttf'], expected_library_revision: 'reviewed' } },
        {
          name: 'remove_fonts',
          args: { filenames: ['d.ttf'], expected_library_revision: 'reviewed', expected_state_version: 9 },
        },
        { name: 'list_bookshelf', args: {} },
        { name: 'save_to_bookshelf', args: { label: 'Draft' } },
        { name: 'open_from_bookshelf', args: { project_id: 'p', checkpoint: 'cp-1', book_key: 'original' } },
        { name: 'delete_from_bookshelf', args: { project_id: 'p', book_key: 'original' } },
        { name: 'set_session_limits', args: { memory_profile: 'low_memory' } },
        { name: 'set_session_limits', args: { max_compile_pages: null } },
      ]);
      await client.dispose();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('resets settings through the reset_settings tool and retypesets after a page-moving reset or sheet edit', async () => {
    const settings = makeTestVolumeSettings();
    const calls: Array<{ name?: string; arguments?: Record<string, unknown> }> = [];
    let compileCalls = 0;
    vi.stubGlobal('fetch', async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      if (init?.method === 'DELETE') return new Response(null, { status: 204 });
      if (url.includes('/api/files/')) return new Response(new Uint8Array([compileCalls]));
      const req = JSON.parse(String(init?.body ?? '{}'));
      if (req.method === 'initialize') return jsonResponse({ result: {} }, 200, { 'Mcp-Session-Id': 'sid-1' });
      calls.push(req.params);
      if (req.params?.name === 'compile_book') {
        compileCalls += 1;
        return jsonResponse(toolReply({ total_pages: 8, download_url: `/api/files/c-${compileCalls}.pdf` }));
      }
      return jsonResponse(toolReply(settings));
    });
    const client = makeClient();
    /** Whether the next PDF read had to typeset the book again. */
    const retypesets = async () => {
      const before = compileCalls;
      await client.getCompiledPdf(1);
      return compileCalls > before;
    };
    try {
      await client.init();
      await client.compileBook(1, { fetchPdf: false });

      expect(await client.resetSettings(1, { imposition: ['fold_marks'] })).toEqual(settings);
      expect(calls.at(-1)).toEqual({
        name: 'reset_settings',
        arguments: { volume_id: 1, typography: [], imposition: ['fold_marks'] },
      });
      expect(await retypesets()).toBe(false);
      await client.resetSettings(1, { imposition: ['format'] });
      expect(await retypesets()).toBe(true);
      await client.resetSettings(1, { typography: ['margin_inner_mm', 'margin_outer_mm', 'margin_top_mm', 'margin_bottom_mm'] });
      expect(await retypesets()).toBe(true);

      // A fold change can refit the page, whether or not the reply says Fit.
      await client.setImposition(1, { format: 'quarto' });
      expect(await retypesets()).toBe(true);
      await client.setImposition(1, { sheet_margin_mm: 4 });
      expect(await retypesets()).toBe(true);
      // A mark leaves the typeset pages alone.
      await client.setImposition(1, { fold_marks: true });
      expect(await retypesets()).toBe(false);
    } finally {
      await client.dispose();
      vi.unstubAllGlobals();
    }
  });

  it('rejects a limit change if its retry also expires', async () => {
    let sid = 0;
    vi.stubGlobal('fetch', async (_url: RequestInfo | URL, init?: RequestInit) => {
      if (init?.method === 'DELETE') return new Response(null, { status: 204 });
      const req = JSON.parse(String(init?.body));
      return req.method === 'initialize'
        ? jsonResponse({ result: {} }, 200, { 'Mcp-Session-Id': `sid-${++sid}` })
        : sessionExpiredResponse();
    });
    const client = makeClient();
    try {
      await client.init();
      await expect(client.setMemoryProfile('low_memory')).rejects.toMatchObject({ code: 'session_expired' });
      expect(sid).toBe(2);
    } finally {
      await client.dispose();
      vi.unstubAllGlobals();
    }
  });

  it('re-sends only accepted session limits while a fresh session initializes without waiting on itself', async () => {
    let initCalls = 0;
    let inspectCalls = 0;
    const limitCalls: Array<{ sid: string; args: Record<string, unknown> }> = [];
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
        initCalls += 1;
        return jsonResponse({ jsonrpc: '2.0', id: req.id, result: {} }, 200, {
          'Mcp-Session-Id': `sid-${initCalls}`,
        });
      }
      const sid = new Headers(init?.headers).get('Mcp-Session-Id') ?? '';
      if (req.params?.name === 'set_session_limits') {
        const args = req.params.arguments ?? {};
        limitCalls.push({ sid, args });
        if (args.memory_profile === 'low_memory' || args.max_compile_pages === 200) {
          const failure = { code: 'invalid_input', message: 'Refused' };
          return jsonResponse({ result: { isError: true, _meta: { quire_error: failure } } });
        }
      } else if (req.params?.name === 'inspect_structure') {
        inspectCalls += 1;
        if (inspectCalls === 1) return sessionExpiredResponse();
      }
      return jsonResponse({
        jsonrpc: '2.0',
        id: req.id,
        ...toolReply({ state_version: 1 }),
      });
    });
    vi.stubGlobal('fetch', fetchMock);
    try {
      const client = makeClient();
      await client.init();
      await client.setMemoryProfile('fast');
      await client.setMaxCompilePagesOverride(0);
      await expect(client.setMemoryProfile('low_memory')).rejects.toMatchObject({ code: 'invalid_input' });
      await expect(client.setMaxCompilePagesOverride(200)).rejects.toMatchObject({ code: 'invalid_input' });

      await expect(client.inspectStructure()).rejects.toMatchObject({ code: 'session_expired' });
      expect(initCalls).toBe(2);
      expect(limitCalls).toEqual([
        { sid: 'sid-1', args: { memory_profile: 'fast' } },
        { sid: 'sid-1', args: { max_compile_pages: 0 } },
        { sid: 'sid-1', args: { memory_profile: 'low_memory' } },
        { sid: 'sid-1', args: { max_compile_pages: 200 } },
        { sid: 'sid-2', args: { memory_profile: 'fast', max_compile_pages: 0 } },
      ]);
      await client.dispose();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('skips downloading reading PDF bytes when compileBook sets fetchPdf false while caching download_url for getCompiledPdf', async () => {
    let compileCalls = 0;
    const downloadedUrls: string[] = [];
    const expectedPdf = new Uint8Array([0x25, 0x50, 0x44, 0x46, 0x2d, 0x31]);

    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      if (url.endsWith('/mcp') && init?.method === 'DELETE') {
        return new Response(null, { status: 204 });
      }
      if (url.includes('/api/files/')) {
        downloadedUrls.push(url);
        return new Response(expectedPdf, {
          status: 200,
          headers: { 'Content-Type': 'application/pdf' },
        });
      }
      const req = JSON.parse(String(init?.body ?? '{}')) as {
        id: number;
        method: string;
        params?: { name?: string };
      };
      if (req.method === 'initialize') {
        return jsonResponse({ jsonrpc: '2.0', id: req.id, result: {} }, 200, {
          'Mcp-Session-Id': 'sid-fetch-opt',
        });
      }
      if (req.params?.name === 'compile_book') {
        compileCalls += 1;
        return jsonResponse({
          jsonrpc: '2.0',
          id: req.id,
          result: {
            content: [
              {
                type: 'text',
                text: JSON.stringify({
                  total_pages: 12,
                  download_url: '/api/files/compiled-vol-1.pdf',
                }),
              },
            ],
          },
        });
      }
      throw new Error(`Unexpected request: ${url} ${req.method}`);
    });
    vi.stubGlobal('fetch', fetchMock);
    try {
      const client = makeClient();
      await client.init();

      const skipped = await client.compileBook(1, { fetchPdf: false });
      expect(compileCalls).toBe(1);
      expect(skipped.diagnostics.total_pages).toBe(12);
      expect(skipped.pdfBytes).toBeNull();
      expect(downloadedUrls).toEqual([]);

      const lazyBytes = await client.getCompiledPdf(1);
      expect(compileCalls).toBe(1);
      expect(downloadedUrls).toEqual(['http://127.0.0.1:7420/api/files/compiled-vol-1.pdf']);
      expect(Array.from(lazyBytes)).toEqual(Array.from(expectedPdf));

      await client.dispose();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it.each([
    ['typography', 'before'],
    ['imposition direction', 'after'],
    ['undo', 'after'],
  ] as const)('never reuses a compile predating %s that replies %s a Sheets compile', async (edit, order) => {
    let started!: () => void;
    let release!: () => void;
    const firstCompile = new Promise<void>((resolve) => { started = resolve; });
    const held = new Promise<void>((resolve) => { release = resolve; });
    let revision = 1;
    vi.stubGlobal('fetch', async (input: RequestInfo | URL, init?: RequestInit) => {
      if (init?.method === 'DELETE') return new Response(null, { status: 204 });
      const url = String(input);
      if (url.includes('/api/files/')) return new Response(new Uint8Array([Number(url.split('/').at(-1))]));
      const { id, method, params } = JSON.parse(String(init?.body));
      if (method === 'initialize') {
        return jsonResponse({ jsonrpc: '2.0', id, result: {} }, 200, { 'Mcp-Session-Id': 'sid' });
      }
      let payload: object = { state_version: 1 };
      if (params.name === 'compile_book') {
        const skip = new Headers(init?.headers).has('X-Quire-Skip-File-Output');
        payload = { total_pages: revision, ...(!skip && { download_url: `/api/files/${revision}` }) };
        if (revision === 1) {
          started();
          await held;
        }
      } else {
        revision += 1;
      }
      return jsonResponse({
        jsonrpc: '2.0', id,
        result: { content: [{ type: 'text', text: JSON.stringify(payload) }] },
      });
    });
    const client = makeClient();
    try {
      await client.init();
      const old = client.compileBook(1);
      await firstCompile;
      if (edit === 'typography') await client.setTypography(1, { font_size_pt: 12 });
      else if (edit === 'imposition direction') await client.setImposition(1, { page_direction: 'rtl' });
      else await client.undo();
      if (order === 'before') {
        release();
        await old;
      }
      const sheets = await client.compileBook(1, { fetchPdf: false });
      expect(sheets.diagnostics.total_pages).toBe(2);
      release();
      await old;
      expect(await client.getCompiledPdf(1)).toEqual(new Uint8Array([2]));
    } finally {
      release();
      await client.dispose();
      vi.unstubAllGlobals();
    }
  });

  it('skips fetching revoked download_url and rejects with no_project when closeProject races with exportProjectArchive or compileBook', async () => {
    let releaseArchive!: () => void;
    let releaseCompile!: () => void;
    const downloadedUrls: string[] = [];

    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      if (url.endsWith('/mcp') && init?.method === 'DELETE') {
        return new Response(null, { status: 204 });
      }
      if (url.endsWith('/api/close')) {
        return jsonResponse({ closed: true });
      }
      if (url.includes('/api/files/')) {
        downloadedUrls.push(url);
        return new Response('Not Found', { status: 404 });
      }
      const req = JSON.parse(String(init?.body ?? '{}')) as {
        id: number;
        method: string;
        params?: { name?: string };
      };
      if (req.method === 'initialize') {
        return jsonResponse({ jsonrpc: '2.0', id: req.id, result: {} }, 200, {
          'Mcp-Session-Id': 'sid-close-race',
        });
      }
      if (req.params?.name === 'save_project_archive') {
        await new Promise<void>((resolve) => {
          releaseArchive = resolve;
        });
        return jsonResponse({
          jsonrpc: '2.0',
          id: req.id,
          result: {
            content: [{ type: 'text', text: JSON.stringify({ download_url: '/api/files/revoked-archive.quire' }) }],
          },
        });
      }
      if (req.params?.name === 'compile_book') {
        await new Promise<void>((resolve) => {
          releaseCompile = resolve;
        });
        return jsonResponse({
          jsonrpc: '2.0',
          id: req.id,
          result: {
            content: [
              {
                type: 'text',
                text: JSON.stringify({ total_pages: 10, download_url: '/api/files/revoked-vol-1.pdf' }),
              },
            ],
          },
        });
      }
      throw new Error(`Unexpected request: ${url} ${req.method}`);
    });

    vi.stubGlobal('fetch', fetchMock);
    try {
      const client = makeClient();
      await client.init();

      const archiveP = client.exportProjectArchive();
      const compileP = client.compileBook(1);
      await Promise.resolve();
      await Promise.resolve();

      await client.closeProject();
      releaseArchive();
      releaseCompile();

      await expect(archiveP).rejects.toMatchObject({ name: 'QuireError', code: 'no_project' });
      await expect(compileP).rejects.toMatchObject({ name: 'QuireError', code: 'no_project' });
      expect(downloadedUrls).toEqual([]);

      await client.dispose();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('rethrows session_expired and network_error in getCompiledPdf, preserves cached PDF URLs on dry-run typography, and clears them on low_memory', async () => {
    let compileCalls = 0;
    let fileMode: 'ok' | 'expired' | 'network' = 'ok';
    const expectedPdf = new Uint8Array([0x25, 0x50, 0x44, 0x46]);

    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      if (url.endsWith('/mcp') && init?.method === 'DELETE') {
        return new Response(null, { status: 204 });
      }
      if (url.includes('/api/files/')) {
        if (fileMode === 'expired') return sessionExpiredResponse();
        if (fileMode === 'network') throw new TypeError('Failed to fetch');
        return new Response(expectedPdf, {
          status: 200,
          headers: { 'Content-Type': 'application/pdf' },
        });
      }
      const req = JSON.parse(String(init?.body ?? '{}')) as {
        id: number;
        method: string;
        params?: { name?: string };
      };
      if (req.method === 'initialize') {
        return jsonResponse({ jsonrpc: '2.0', id: req.id, result: {} }, 200, {
          'Mcp-Session-Id': `sid-pdf-${compileCalls}`,
        });
      }
      if (req.params?.name === 'compile_book') {
        compileCalls += 1;
        return jsonResponse({
          jsonrpc: '2.0',
          id: req.id,
          result: {
            content: [
              {
                type: 'text',
                text: JSON.stringify({
                  total_pages: 8,
                  download_url: `/api/files/compiled-${compileCalls}.pdf`,
                }),
              },
            ],
          },
        });
      }
      return jsonResponse({
        jsonrpc: '2.0',
        id: req.id,
        ...toolReply({ state_version: 1 }),
      });
    });

    vi.stubGlobal('fetch', fetchMock);
    try {
      const client = makeClient();
      await client.init();

      await client.compileBook(1, { fetchPdf: false });
      expect(compileCalls).toBe(1);

      // Dry-run typography preview must NOT invalidate cached compiled PDF URL.
      await client.previewTypographyImpact(1, { font_size_pt: 12 });
      const cached = await client.getCompiledPdf(1);
      expect(Array.from(cached)).toEqual(Array.from(expectedPdf));
      expect(compileCalls).toBe(1);

      // network_error must be rethrown rather than falling back to compileBook.
      fileMode = 'network';
      await expect(client.getCompiledPdf(1)).rejects.toMatchObject({
        name: 'QuireError',
        code: 'network_error',
      });
      expect(compileCalls).toBe(1);

      // session_expired must be rethrown rather than falling back to compileBook.
      fileMode = 'expired';
      await expect(client.getCompiledPdf(1)).rejects.toMatchObject({
        name: 'QuireError',
        code: 'session_expired',
      });
      expect(compileCalls).toBe(1);

      // Re-cache and verify switching to low_memory clears cached PDF URLs.
      fileMode = 'ok';
      await client.compileBook(1, { fetchPdf: false });
      expect(compileCalls).toBe(2);
      await client.setMemoryProfile('low_memory');
      await client.getCompiledPdf(1);
      expect(compileCalls).toBe(3);

      await client.dispose();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('sends X-Quire-Skip-File-Output when fetchPdf is false, maps structured 404/empty-upload errors, downloads bookshelf archives, normalizes font names, and surfaces skipped corrupt ZIP fonts', async () => {
    const seenSkipHeaders: Array<string | null> = [];
    let bookshelfCalls = 0;
    const archiveBytes = new Uint8Array([0x50, 0x4b, 0x03, 0x04, 0x01]);
    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      const headers = new Headers(init?.headers);
      if (url.endsWith('/mcp') && init?.method === 'DELETE') {
        return new Response(null, { status: 204 });
      }
      if (url.includes('/api/upload')) {
        if (url.includes('empty.epub')) {
          return jsonResponse(
            { code: 'invalid_input', reason: 'empty_file', error: 'Uploaded file is empty' },
            400,
          );
        }
        return jsonResponse({ upload_id: 'up-font' });
      }
      if (url.includes('/api/files/missing-dl')) {
        return jsonResponse({ code: 'asset_not_found', error: 'File not found' }, 404);
      }
      if (url.includes('/api/asset?id=missing-asset')) {
        return jsonResponse({ code: 'asset_not_found', error: 'Asset not found' }, 404);
      }
      if (url.includes('/api/bookshelf/download')) {
        bookshelfCalls += 1;
        if (url.includes('id=missing-book')) {
          return jsonResponse({ code: 'asset_not_found', error: 'Bookshelf project not found' }, 404);
        }
        expect(url).toContain('book_key=original');
        if (bookshelfCalls === 1) {
          return sessionExpiredResponse();
        }
        return new Response(archiveBytes, {
          status: 200,
          headers: { 'Content-Type': 'application/octet-stream' },
        });
      }
      if (url.endsWith('/api/ornament-name')) {
        const body = JSON.parse(String(init?.body)) as { typed: string };
        return jsonResponse(body.typed === 'missing' ? {} : { id: body.typed || null });
      }
      if (url.endsWith('/api/font-name')) {
        const body = JSON.parse(String(init?.body ?? '{}')) as { filename: string; header_base64?: string };
        if (body.filename.endsWith('.txt')) {
          return jsonResponse({
            stored_name: null,
            error: 'Unsupported font file extension.',
            code: 'invalid_input',
          });
        }
        return jsonResponse({
          stored_name: body.header_base64 ? `${body.filename}.otf` : body.filename,
          key: 'from-engine',
        });
      }
      const req = JSON.parse(String(init?.body ?? '{}')) as {
        id: number;
        method: string;
        params?: { name?: string };
      };
      if (req.method === 'initialize') {
        return jsonResponse({ jsonrpc: '2.0', id: req.id, result: {} }, 200, {
          'Mcp-Session-Id': `sid-opt-${bookshelfCalls}`,
        });
      }
      if (req.params?.name === 'compile_book') {
        const skipHdr = headers.get('X-Quire-Skip-File-Output');
        seenSkipHeaders.push(skipHdr);
        const payload =
          skipHdr === '1'
            ? { total_pages: 12 }
            : { total_pages: 12, download_url: '/api/files/missing-dl' };
        return jsonResponse({
          jsonrpc: '2.0',
          id: req.id,
          result: { content: [{ type: 'text', text: JSON.stringify(payload) }] },
        });
      }
      if (req.params?.name === 'export_book_assets_zip') {
        return jsonResponse({
          jsonrpc: '2.0',
          id: req.id,
          ...toolReply({ state_version: 1 }),
        });
      }
      if (req.params?.name === 'register_font') {
        return jsonResponse({
          jsonrpc: '2.0',
          id: req.id,
          result: {
            content: [
              {
                type: 'text',
                text: JSON.stringify({
                  filenames: ['good.ttf'],
                  project_changed: true,
                  loaded_font_families: ['Good Serif'],
                  skipped_variable_count: 1,
                  skipped_corrupt_count: 2,
                  skipped_corrupt_names: ['bad1.ttf', 'bad2.otf'],
                }),
              },
            ],
          },
        });
      }
      throw new Error(`Unexpected request: ${url}`);
    });
    vi.stubGlobal('fetch', fetchMock);
    try {
      const client = makeClient();
      await client.init();

      // 1. compileBook({ fetchPdf: false }) sends X-Quire-Skip-File-Output: 1 and succeeds with no download_url.
      const diagOnly = await client.compileBook(1, { fetchPdf: false });
      expect(diagOnly.pdfBytes).toBeNull();
      expect(diagOnly.diagnostics.total_pages).toBe(12);

      // 2. Normal compileBook omits the skip header, and 404 on /api/files/* rejects with structured asset_not_found.
      await expect(client.compileBook(1)).rejects.toMatchObject({
        name: 'QuireError',
        code: 'asset_not_found',
      });
      expect(seenSkipHeaders).toEqual(['1', null]);

      // 3. 404 on /api/asset and missing download_url reject with structured QuireError codes.
      await expect(client.getAssetBytes('missing-asset')).rejects.toMatchObject({
        name: 'QuireError',
        code: 'asset_not_found',
      });
      await expect(client.exportBookAssetsZip()).rejects.toMatchObject({
        name: 'QuireError',
        code: 'internal',
      });

      // 4. Empty upload surfaces reason: 'empty_file' for localized error parity with WASM.
      let emptyErr: unknown;
      try {
        await client.importManuscript('empty.epub', new Uint8Array());
      } catch (e) {
        emptyErr = e;
      }
      expect(emptyErr).toBeInstanceOf(QuireError);
      expect((emptyErr as QuireError).code).toBe('invalid_input');
      expect((emptyErr as QuireError).detail.reason).toBe('empty_file');

      // 5. Bookshelf download retries transparently on expired session and maps 404 to asset_not_found.
      const dl = await client.downloadBookshelfArchive('book-1', undefined, 'original');
      expect(Array.from(dl)).toEqual(Array.from(archiveBytes));
      await expect(client.downloadBookshelfArchive('missing-book')).rejects.toMatchObject({
        name: 'QuireError',
        code: 'asset_not_found',
      });

      await expect(client.ornamentUploadId('leaf.svg', 'Étoile', [])).resolves.toBe('Étoile');
      await expect(client.ornamentUploadId('leaf.svg', '', [])).resolves.toBeNull();
      await expect(client.ornamentUploadId('leaf.svg', 'missing', [])).rejects.toMatchObject({
        code: 'invalid_response',
      });

      // 6. normalizeFontFilename routes to /api/font-name (throwing QuireError on HTTP 200 rejection),
      //    and registerUserFont forwards skipped corrupt ZIP entries.
      expect(await client.normalizeFontFilename('源ノ明朝.otf')).toEqual({
        zip: false, stored_name: '源ノ明朝.otf', key: 'from-engine',
      });
      await expect(client.normalizeFontFilename('notes.txt')).rejects.toMatchObject({
        name: 'QuireError',
        code: 'invalid_input',
      });
      const reg = await client.registerUserFont('bundle.zip', new Uint8Array([0x50, 0x4b, 0x03, 0x04]));
      expect(reg.skippedVariableCount).toBe(1);
      expect(reg.project_changed).toBe(true);
      expect(reg.skippedCorruptCount).toBe(2);
      expect(reg.skippedCorruptNames).toEqual(['bad1.ttf', 'bad2.otf']);

      await client.dispose();
    } finally {
      vi.unstubAllGlobals();
    }
  });
});
