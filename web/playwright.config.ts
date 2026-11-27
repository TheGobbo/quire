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
      command:
        'rm -rf /tmp/quire-e2e-data && mkdir -p /tmp/quire-e2e-data && XDG_DATA_HOME=/tmp/quire-e2e-data ../target/debug/quire serve --host 127.0.0.1 --port 7429',
      url: 'http://127.0.0.1:7429/health',
      reuseExistingServer: !process.env.CI,
      timeout: 30_000,
    },
  ],
});
