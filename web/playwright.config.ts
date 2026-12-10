import { defineConfig, devices } from '@playwright/test';

const recordAll = process.env.QUIRE_E2E_RECORD === '1';

export default defineConfig({
  testDir: './e2e',
  fullyParallel: false,
  workers: 1,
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
        baseURL: 'http://127.0.0.1:4173',
      },
    },
    {
      name: 'local-native',
      use: {
        ...devices['Desktop Chrome'],
        baseURL: 'http://127.0.0.1:7429',
      },
    },
  ],
  webServer: [
    {
      command: 'pnpm preview --host 127.0.0.1 --port 4173 --strictPort',
      url: 'http://127.0.0.1:4173',
      reuseExistingServer: !process.env.CI,
      timeout: 30_000,
    },
    {
      // Every test empties this library (see `e2e/test.ts`), so the run always starts its own
      // server on a throwaway data directory and never reuses one a person started by hand.
      command:
        'rm -rf /tmp/quire-e2e-data && mkdir -p /tmp/quire-e2e-data && QUIRE_DATA_DIR=/tmp/quire-e2e-data ../target/debug/quire serve --host 127.0.0.1 --port 7429',
      url: 'http://127.0.0.1:7429/health',
      reuseExistingServer: false,
      timeout: 30_000,
    },
  ],
});
