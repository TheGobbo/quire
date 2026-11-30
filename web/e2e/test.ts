import { expect, test as base } from '@playwright/test';

export { expect } from '@playwright/test';
export type { Download, Locator, Page } from '@playwright/test';

/**
 * Errors that page loads log today, accepted in every test. Remove an entry once its cause is gone.
 * - Static hosting answers the runtime probe `GET /api/info` with 404, and Chrome logs it.
 * - Native `GET /api/theme.css` answers 204 with no Content-Type when there is no custom theme,
 *   and Chrome refuses it as a stylesheet (see TODO.md).
 */
const BASELINE_RUNTIME_ERRORS = [
  /status of 404 \(Not Found\) \(https?:\/\/[^/]+\/api\/info\)$/,
  /^console\.error: Refused to apply style from '[^']+\/api\/theme\.css/,
];

/**
 * Playwright `test` with two guards that run on every test.
 *
 * `runtimeErrors` fails a test that logs `console.error` or throws an uncaught page error. A
 * test that provokes one on purpose declares it first: `runtimeErrors.allow(/status of 401/)`.
 *
 * `releaseNativeSession` ends each Local Native test the way a closing tab does. The native
 * server keeps at most 32 sessions with a loaded book and frees one only when the tab's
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
    async ({ page }, use, testInfo) => {
      await use();
      if (testInfo.project.name !== 'local-native' || page.isClosed()) return;
      // Leave even when unsaved edits arm the beforeunload prompt.
      page.on('dialog', (dialog) => void dialog.accept().catch(() => undefined));
      // The keepalive DELETE outlives the page, so waiting for the page to go is enough.
      const closed = page.waitForEvent('close', { timeout: 5_000 }).catch(() => undefined);
      await page.close({ runBeforeUnload: true });
      await closed;
    },
    { auto: true },
  ],
});
