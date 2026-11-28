import { test as base } from '@playwright/test';

export { expect } from '@playwright/test';
export type { Download, Locator, Page } from '@playwright/test';

/**
 * Playwright `test` that ends each Local Native test the way a closing tab does.
 *
 * The native server keeps at most 32 sessions with a loaded book and frees one only when the
 * tab's `pagehide` sends `DELETE /mcp`. Closing a browser context skips `pagehide`, so without
 * this every test would hold its session for the rest of the run and later tests would get
 * "HTTP 503: maximum active MCP sessions" on start.
 */
export const test = base.extend<{ releaseNativeSession: void }>({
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
