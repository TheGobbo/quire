import { type ChildProcess, spawn } from 'node:child_process';
import fs from 'node:fs';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { type APIRequestContext, expect, test as base } from '@playwright/test';

export { expect } from '@playwright/test';
export type { Download, Locator, Page } from '@playwright/test';

const E2E_DIR = path.dirname(fileURLToPath(import.meta.url));
/** The debug binary, or the one `make bench` names. */
const NATIVE_BIN =
  process.env.QUIRE_E2E_NATIVE_BIN ??
  path.resolve(
    E2E_DIR,
    '../../target/debug',
    process.platform === 'win32' ? 'quire.exe' : 'quire',
  );

function pickFreePort(): Promise<number> {
  return new Promise((resolve, reject) => {
    const srv = net.createServer();
    srv.listen(0, '127.0.0.1', () => {
      const addr = srv.address();
      if (!addr || typeof addr === 'string') {
        srv.close(() => reject(new Error('failed to allocate free loopback port')));
        return;
      }
      const { port } = addr;
      srv.close((err) => (err ? reject(err) : resolve(port)));
    });
    srv.on('error', reject);
  });
}

async function waitForHealth(
  url: string,
  child: ChildProcess,
  getStderr: () => string,
  getSpawnError: () => Error | null,
  timeoutMs = 30_000,
): Promise<void> {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    const spawnErr = getSpawnError();
    if (spawnErr) {
      throw new Error(`Failed to spawn Local Native E2E server: ${spawnErr.message}`, {
        cause: spawnErr,
      });
    }
    if (child.exitCode !== null || child.signalCode !== null) {
      const status =
        child.exitCode !== null ? `code ${child.exitCode}` : `signal ${child.signalCode}`;
      const tail = getStderr().trim().slice(-2000);
      throw new Error(
        `Local Native E2E server at ${url} exited early (${status})${tail ? `\nquire serve stderr:\n${tail}` : ''}`,
      );
    }
    try {
      const resp = await fetch(`${url}/health`);
      if (resp.ok) return;
    } catch {
      // Server still booting.
    }
    await new Promise((r) => setTimeout(r, 25));
  }
  throw new Error(`Local Native E2E server at ${url} did not become healthy within ${timeoutMs}ms`);
}

/**
 * Errors that page loads log today, accepted in every test. Remove an entry once its cause is gone.
 * - Static hosting answers the runtime probe `GET /api/info` with 404, and Chrome logs it.
 */
const BASELINE_RUNTIME_ERRORS = [
  /status of 404 \(Not Found\) \(https?:\/\/[^/]+\/api\/info\)$/,
];

/**
 * Read the identities assigned by the native store. Only cleanup between specs empties
 * the isolated worker library, so the next spec starts with a first-visit shelf.
 */
export async function nativeLibraryEntries(request: APIRequestContext, options?: { clear: true }) {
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
  if (!sid) throw new Error('Could not start the native library test session');
  try {
    const listed = (await (await call(sid, 'tools/call', { name: 'list_bookshelf', arguments: {} }, 2)).json()) as {
      result?: { content?: Array<{ text?: string }> };
    };
    const projects = (JSON.parse(listed.result?.content?.[0]?.text ?? '{}') as {
      projects?: Array<{ project_id: string; book_key: string }>;
    }).projects ?? [];
    if (options?.clear) {
      let id = 3;
      for (const { project_id, book_key } of projects) {
        await call(sid, 'tools/call', { name: 'delete_from_bookshelf', arguments: { project_id, book_key } }, id++);
      }
    }
    return projects;
  } finally {
    await request.delete('/mcp', { headers: { 'Mcp-Session-Id': sid } });
  }
}

/**
 * Playwright `test` with per-worker isolated Local Native servers and two guards on every test.
 *
 * `nativeWorkerUrl` starts one isolated `quire serve` process per `local-native` Playwright worker
 * on a free loopback port with a throwaway `QUIRE_DATA_DIR`, allowing full parallel execution
 * without bookshelf, font, or theme.css cross-talk.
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
export const test = base.extend<
  {
    runtimeErrors: { allow: (pattern: RegExp) => void };
    releaseNativeSession: void;
  },
  {
    nativeWorkerUrl: string | null;
  }
>({
  nativeWorkerUrl: [
    // eslint-disable-next-line no-empty-pattern
    async ({}, use, workerInfo) => {
      if (workerInfo.project.name !== 'local-native') {
        await use(null);
        return;
      }
      const dataDir = fs.mkdtempSync(
        path.join(os.tmpdir(), `quire-e2e-w${workerInfo.workerIndex}-`),
      );
      const port = await pickFreePort();
      const url = `http://127.0.0.1:${port}`;
      const child = spawn(NATIVE_BIN, ['serve', '--host', '127.0.0.1', '--port', String(port)], {
        env: { ...process.env, QUIRE_DATA_DIR: dataDir },
        stdio: ['ignore', 'ignore', 'pipe'],
      });
      let spawnError: Error | null = null;
      child.once('error', (err) => {
        spawnError = err;
      });
      let stderr = '';
      child.stderr?.on('data', (chunk: Buffer) => {
        stderr += chunk.toString('utf8');
        if (stderr.length > 16_384) {
          stderr = stderr.slice(-16_384);
        }
      });
      try {
        await waitForHealth(
          url,
          child,
          () => stderr,
          () => spawnError,
        );
        await use(url);
      } catch (err) {
        if (
          stderr.trim() &&
          !(err instanceof Error && err.message.includes('quire serve stderr:'))
        ) {
          throw new Error(
            `${err instanceof Error ? err.message : String(err)}\nquire serve stderr:\n${stderr}`,
            { cause: err },
          );
        }
        throw err;
      } finally {
        if (child.exitCode === null && child.signalCode === null) {
          child.kill('SIGTERM');
          await new Promise<void>((resolve) => {
            const timer = setTimeout(() => {
              if (child.exitCode === null && child.signalCode === null) {
                child.kill('SIGKILL');
              }
              resolve();
            }, 3_000);
            child.once('exit', () => {
              clearTimeout(timer);
              resolve();
            });
          });
        }
        fs.rmSync(dataDir, { recursive: true, force: true });
      }
    },
    { scope: 'worker' },
  ],
  baseURL: async ({ baseURL, nativeWorkerUrl }, use) => {
    await use(nativeWorkerUrl ?? baseURL);
  },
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
      await nativeLibraryEntries(request, { clear: true });
    },
    { auto: true },
  ],
});
