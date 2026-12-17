import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { defineConfig, devices } from '@playwright/test';

const BENCH_DIR = path.dirname(fileURLToPath(import.meta.url));
const PORT = 4183;

// Timings need the release binary; the E2E suite runs the debug one.
process.env.QUIRE_E2E_NATIVE_BIN ??= path.resolve(BENCH_DIR, '../../target/release/quire');

/** The Studio latency probe of `make bench`. `make e2e` reads only `web/e2e`, so it never runs there. */
export default defineConfig({
  testDir: '.',
  testMatch: '*.bench.ts',
  // Two browsers at once would time each other.
  workers: 1,
  timeout: 1_800_000,
  expect: { timeout: 60_000 },
  reporter: [['list']],
  use: {
    ...devices['Desktop Chrome'],
    viewport: { width: 1366, height: 860 },
  },
  projects: [
    { name: 'browser-wasm', use: { baseURL: `http://127.0.0.1:${PORT}` } },
    { name: 'local-native' },
  ],
  webServer: {
    command: `pnpm preview --host 127.0.0.1 --port ${PORT} --strictPort`,
    cwd: path.resolve(BENCH_DIR, '..'),
    url: `http://127.0.0.1:${PORT}`,
    timeout: 30_000,
  },
});
