import os from 'node:os';
import { defineConfig, devices } from '@playwright/test';

const recordAll = process.env.QUIRE_E2E_RECORD === '1';
const defaultWorkers = Math.min(6, Math.max(2, Math.floor(os.cpus().length / 2)));
const workers = process.env.QUIRE_E2E_WORKERS
  ? Math.max(1, Number.parseInt(process.env.QUIRE_E2E_WORKERS, 10) || 1)
  : defaultWorkers;
// A preview server already on this port is reused, whichever checkout started it. Give each
// worktree that runs at the same time its own port, or the tests read another checkout's build.
const previewPort = process.env.QUIRE_E2E_PORT || '4173';
const previewURL = `http://127.0.0.1:${previewPort}`;

export default defineConfig({
  testDir: './e2e',
  fullyParallel: true,
  workers,
  retries: 0,
  timeout: 120_000,
  expect: {
    timeout: 20_000,
  },
  reporter: recordAll
    ? [['list'], ['html', { open: 'never', outputFolder: 'playwright-report' }]]
    : [['list']],
  use: {
    trace: recordAll ? 'on' : 'retain-on-failure',
    video: recordAll
      ? { mode: 'on', size: { width: 1280, height: 800 } }
      : 'retain-on-failure',
    viewport: { width: 1366, height: 860 },
    acceptDownloads: true,
  },
  projects: [
    {
      name: 'browser-wasm',
      use: {
        ...devices['Desktop Chrome'],
        baseURL: previewURL,
      },
    },
    {
      name: 'local-native',
      // The Kitchen Sink is dev-only. Run its component checks once in the browser project.
      testIgnore: /40-kitchen-sink\.spec\.ts$/,
      use: {
        ...devices['Desktop Chrome'],
        // Overridden per Playwright worker by the isolated server fixture in `e2e/test.ts`.
        baseURL: 'http://127.0.0.1:7429',
      },
    },
    {
      name: 'firefox-smoke',
      testMatch: /32-cross-engine-smoke\.spec\.ts/,
      use: {
        ...devices['Desktop Firefox'],
        baseURL: previewURL,
      },
    },
    {
      name: 'webkit-smoke',
      testMatch: /32-cross-engine-smoke\.spec\.ts/,
      use: {
        ...devices['Desktop Safari'],
        baseURL: previewURL,
      },
    },
  ],
  webServer: [
    {
      command: `pnpm preview --host 127.0.0.1 --port ${previewPort} --strictPort`,
      url: previewURL,
      reuseExistingServer: !process.env.CI,
      timeout: 30_000,
    },
  ],
});
