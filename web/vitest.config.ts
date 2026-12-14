import { globSync, readFileSync } from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { defineConfig } from 'vitest/config';
import { readWorkspaceMeta } from './scripts/workspace-meta.mjs';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const workspace = readWorkspaceMeta();
const maxWorkers = Math.min(6, Math.max(2, Math.floor(os.cpus().length / 2)));

// Tests that call `vi.mock(...)` or `vi.doMock(...)` need per-file module isolation so module
// mocks do not leak across files sharing a worker; pure unit tests reuse the worker's module graph.
const moduleMockTests = globSync('src/**/*.test.{ts,tsx}', { cwd: __dirname })
  .map((rel) => rel.replaceAll('\\', '/'))
  .filter((rel) =>
    /\bvi\.(?:mock|doMock)\s*\(/.test(readFileSync(path.join(__dirname, rel), 'utf8')),
  );

const sharedTestConfig = {
  environment: 'node' as const,
  pool: 'threads' as const,
  maxWorkers,
  testTimeout: 15_000,
  exclude: ['e2e/**', 'dist/**', 'node_modules/**'],
};

export default defineConfig({
  define: {
    __QUIRE_VERSION__: JSON.stringify(workspace.calVer),
    __QUIRE_REPO_URL__: JSON.stringify(workspace.repository),
    __QUIRE_SITE_URL__: JSON.stringify(workspace.homepage),
  },
  resolve: {
    alias: {
      '@': path.resolve(__dirname, 'src'),
    },
  },
  test: {
    ...sharedTestConfig,
    projects: [
      {
        extends: true,
        test: {
          name: 'unit',
          isolate: false,
          // Every test under src runs. A `.test.tsx` that mounts React into a document names its
          // DOM with `// @vitest-environment happy-dom` on its first line; the rest run in Node.
          include: ['src/**/*.test.{ts,tsx}'],
          exclude: [...sharedTestConfig.exclude, ...moduleMockTests],
        },
      },
      {
        extends: true,
        test: {
          name: 'isolated',
          isolate: true,
          include: moduleMockTests,
        },
      },
    ],
  },
});
