import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { defineConfig } from 'vitest/config';
import { readWorkspaceMeta } from './scripts/workspace-meta.mjs';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const workspace = readWorkspaceMeta();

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
    environment: 'node',
    // Every test under src runs. A `.test.tsx` that mounts React into a document names its DOM with
    // `// @vitest-environment happy-dom` on its first line; the rest run in Node.
    include: ['src/**/*.test.{ts,tsx}'],
    exclude: ['e2e/**', 'dist/**', 'node_modules/**'],
  },
});
