import { type APIRequestContext, expect, test as base } from '@playwright/test';

export { expect } from '@playwright/test';
export type { Download, Locator, Page } from '@playwright/test';

/**
 * Errors that page loads log today, accepted in every test. Remove an entry once its cause is gone.
 * - Static hosting answers the runtime probe `GET /api/info` with 404, and Chrome logs it.
 */
const BASELINE_RUNTIME_ERRORS = [
  /status of 404 \(Not Found\) \(https?:\/\/[^/]+\/api\/info\)$/,
];

/**
 * Empties the Local Native library. The server keeps it for the whole run, and the empty shell
 * shows the first-visit pair only while it holds no book, so a spec that saves one must not
 * change what later specs see. The server Playwright starts reads a throwaway `QUIRE_DATA_DIR`
 * and is never reused (see `playwright.config.ts`), so this never reaches a real library.
 */
async function emptyNativeLibrary(request: APIRequestContext) {
  const call = async (sid: string | null, method: string, params: Record<string, unknown>, id: number) => {
    const resp = await request.post('/mcp', {
      headers: {
        'Content-Type': 'application/json',
        Accept: 'application/json',
        ...(sid ? { 'Mcp-Session-Id': sid } : {}),
      },
      data: { jsonrpc: '2.0', id, method, params },
    });
    return resp;
  };
  const init = await call(null, 'initialize', {
    protocolVersion: '2025-03-26',
    capabilities: {},
    clientInfo: { name: 'quire-e2e-cleanup', version: '1' },
  }, 1);
  const sid = init.headers()['mcp-session-id'];
  if (!sid) return;
  try {
    const listed = (await (await call(sid, 'tools/call', { name: 'list_bookshelf', arguments: {} }, 2)).json()) as {
      result?: { content?: Array<{ text?: string }> };
    };
    const projects = (JSON.parse(listed.result?.content?.[0]?.text ?? '{}') as {
      projects?: Array<{ project_id: string }>;
    }).projects ?? [];
    let id = 3;
    for (const { project_id } of projects) {
      await call(sid, 'tools/call', { name: 'delete_from_bookshelf', arguments: { project_id } }, id++);
    }
  } finally {
    await request.delete('/mcp', { headers: { 'Mcp-Session-Id': sid } });
  }
}

/**
 * Playwright `test` with two guards that run on every test.
 *
 * `runtimeErrors` fails a test that logs `console.error` or throws an uncaught page error. A
 * test that provokes one on purpose declares it first: `runtimeErrors.allow(/status of 403/)`.
 *
 * `releaseNativeSession` ends each Local Native test the way a closing tab does, then empties the
 * native library. The native server keeps at most 32 sessions with a loaded book and frees one only when the tab's
 * `pagehide` sends `DELETE /mcp`. Closing a browser context skips `pagehide`, so without this
 * every test would hold its session for the rest of the run and later tests would get
 * "HTTP 503: maximum active MCP sessions" on start.
 */
export const test = base.extend<{
  runtimeErrors: { allow: (pattern: RegExp) => void };
  releaseNativeSession: void;
}>({
  runtimeErrors: [
    async ({ page }, use) => {
      const accepted = [...BASELINE_RUNTIME_ERRORS];
      const errors: string[] = [];
      page.on('pageerror', (error) => errors.push(`pageerror: ${error.message}`));
      page.on('console', (message) => {
        if (message.type() !== 'error') return;
        const { url } = message.location();
        errors.push(`console.error: ${message.text()}${url ? ` (${url})` : ''}`);
      });
      await use({ allow: (pattern) => void accepted.push(pattern) });
      const unexpected = errors.filter((e) => !accepted.some((re) => re.test(e)));
      expect(unexpected, 'unexpected runtime errors in the page').toEqual([]);
    },
    { auto: true },
  ],
  releaseNativeSession: [
    async ({ page, request }, use, testInfo) => {
      await use();
      if (testInfo.project.name !== 'local-native') return;
      if (!page.isClosed()) {
        // Leave even when unsaved edits arm the beforeunload prompt.
        page.on('dialog', (dialog) => void dialog.accept().catch(() => undefined));
        // The keepalive DELETE outlives the page, so waiting for the page to go is enough.
        const closed = page.waitForEvent('close', { timeout: 5_000 }).catch(() => undefined);
        await page.close({ runBeforeUnload: true });
        await closed;
      }
      await emptyNativeLibrary(request);
    },
    { auto: true },
  ],
});
