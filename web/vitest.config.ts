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
    include: ['src/**/*.test.ts', 'src/ui/options/QOptionsSheet.test.tsx'],
    exclude: ['e2e/**', 'dist/**', 'node_modules/**'],
  },
});
