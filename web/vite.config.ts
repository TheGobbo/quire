import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import react from '@vitejs/plugin-react';
import { defineConfig, type Plugin } from 'vite';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const devProxyTarget = process.env.QUIRE_DEV_PROXY;

/**
 * Stamps a unique per-build cache name and the complete list of emitted `/assets/*` files
 * (JS, CSS, WASM, worker, and pdf.js chunks) into `dist/sw.js` so offline PWA usage works
 * cleanly on the very first visit and every deploy rotates the cache cleanly.
 */
function quireSwPrecachePlugin(): Plugin {
  return {
    name: 'quire-sw-precache',
    apply: 'build',
    closeBundle() {
      const distDir = path.join(__dirname, 'dist');
      const swPath = path.join(distDir, 'sw.js');
      const assetsDir = path.join(distDir, 'assets');
      if (!fs.existsSync(swPath) || !fs.existsSync(assetsDir)) return;

      const assetFiles = fs
        .readdirSync(assetsDir)
        .filter((name) => !name.endsWith('.map'))
        .sort()
        .map((name) => `/assets/${name}`);
      const hasher = crypto.createHash('sha256');
      const walkHash = (relDir: string) => {
        const abs = path.join(distDir, relDir);
        if (!fs.existsSync(abs)) return;
        for (const entry of fs.readdirSync(abs, { withFileTypes: true }).sort((a, b) => a.name.localeCompare(b.name))) {
          const rel = relDir ? `${relDir}/${entry.name}` : entry.name;
          if (entry.isDirectory()) {
            walkHash(rel);
          } else if (entry.isFile() && rel !== 'sw.js' && !rel.endsWith('.map')) {
            hasher.update(rel);
            hasher.update(fs.readFileSync(path.join(distDir, rel)));
          }
        }
      };
      walkHash('');
      const buildHash = hasher.digest('hex').slice(0, 10);

      let sw = fs.readFileSync(swPath, 'utf8');
      sw = sw.replace(
        /\/\* __QUIRE_CACHE_NAME__ \*\/ '[^']*'/,
        `'quire-pwa-${buildHash}'`,
      );
      sw = sw.replace(
        '/* __QUIRE_PRECACHE_ASSETS__ */',
        assetFiles.map((url) => JSON.stringify(url)).join(',\n  '),
      );
      fs.writeFileSync(swPath, sw, 'utf8');
    },
  };
}

function quireSpaRoutesPlugin(): Plugin {
  const rewrite = (req: { url?: string }, _res: unknown, next: () => void) => {
    if (req.url) {
      const [pathname, search = ''] = req.url.split('?');
      if (
        pathname === '/studio' ||
        pathname.startsWith('/studio/') ||
        pathname === '/download' ||
        pathname.startsWith('/download/')
      ) {
        req.url = `/studio.html${search ? `?${search}` : ''}`;
      }
    }
    next();
  };
  return {
    name: 'quire-spa-routes',
    configureServer(server) {
      server.middlewares.use(rewrite);
    },
    configurePreviewServer(server) {
      server.middlewares.use(rewrite);
    },
  };
}

/**
 * The zero-JS landing page links the same repository the Studio does (`VITE_GITHUB_REPO_URL`,
 * normalised as in `src/client/version.ts`). While the variable is unset, everything between
 * `<!-- github-link -->` and `<!-- /github-link -->` is dropped so no dead link ships.
 */
function quireLandingGithubLinkPlugin(): Plugin {
  let repoUrl = '';
  return {
    name: 'quire-landing-github-link',
    configResolved(config) {
      repoUrl = String(config.env.VITE_GITHUB_REPO_URL ?? '')
        .trim()
        .replace(/\/+$/, '');
    },
    transformIndexHtml: {
      order: 'pre',
      handler(html) {
        if (!repoUrl) {
          return html.replace(/[ \t]*<!-- github-link -->[\s\S]*?<!-- \/github-link -->\n?/g, '');
        }
        const href = repoUrl.replace(/&/g, '&amp;').replace(/"/g, '&quot;');
        return html.replaceAll('%VITE_GITHUB_REPO_URL%', href);
      },
    },
  };
}

export default defineConfig({
  appType: 'mpa',
  plugins: [
    react(),
    quireSpaRoutesPlugin(),
    quireLandingGithubLinkPlugin(),
    quireSwPrecachePlugin(),
  ],
  resolve: {
    alias: {
      '@': path.resolve(__dirname, 'src'),
    },
  },
  worker: {
    format: 'es',
  },
  server: {
    port: 5173,
    proxy: devProxyTarget
      ? {
          '/api': devProxyTarget,
          '/mcp': devProxyTarget,
          '/health': devProxyTarget,
        }
      : undefined,
  },
  build: {
    outDir: 'dist',
    emptyOutDir: true,
    target: 'es2022',
    rollupOptions: {
      input: {
        landing: path.resolve(__dirname, 'index.html'),
        studio: path.resolve(__dirname, 'studio.html'),
      },
    },
  },
});
