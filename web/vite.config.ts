import crypto from 'node:crypto';
import fs from 'node:fs';
import type { ServerResponse } from 'node:http';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import react from '@vitejs/plugin-react';
import { defineConfig, type Plugin, type ResolvedConfig } from 'vite';
import { injectHtmlPalette, readTokensPaletteFromFile } from './scripts/html-palette.mjs';
import { readWorkspaceMeta } from './scripts/workspace-meta.mjs';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const devProxyTarget = process.env.QUIRE_DEV_PROXY;
const workspace = readWorkspaceMeta();

/**
 * The public site, `homepage` in `Cargo.toml`. There is no override: the native binary's CSP
 * allows exactly this origin for the update check.
 */
const SITE_ORIGIN = workspace.homepage;

const STUDIO_LOCALES_DIR = path.join(__dirname, 'src/i18n/locales');

/**
 * Collects only the lightweight critical entry `/assets/*` files referenced by the built HTML
 * shells (`index.html` and `studio.html`). Heavy or on-demand assets (WASM binary, PDF.js and its
 * worker, non-English locale catalogs, and lazy dialog chunks) stay out of eager install
 * precaching so `/` landing visits remain fast.
 */
function collectEntryPrecacheAssets(distDir: string, assetsDir: string): string[] {
  const existing = new Set(fs.readdirSync(assetsDir));
  const selected = new Set<string>();
  for (const htmlName of ['index.html', 'studio.html']) {
    const htmlPath = path.join(distDir, htmlName);
    if (!fs.existsSync(htmlPath)) continue;
    const html = fs.readFileSync(htmlPath, 'utf8');
    for (const match of html.matchAll(/["']\/assets\/([^"'?#\s]+)["']/g)) {
      const name = match[1];
      if (existing.has(name) && !name.endsWith('.map') && !name.endsWith('.wasm')) {
        selected.add(`/assets/${name}`);
      }
    }
  }
  return Array.from(selected).sort();
}

function localeChunkCode(filename: string, nonEnglishLocales: readonly string[]): string | undefined {
  return nonEnglishLocales.find((code) => {
    const prefix = `${code}-`;
    return (
      filename.startsWith(prefix) &&
      filename.endsWith('.js') &&
      /^[A-Za-z0-9_-]+$/.test(filename.slice(prefix.length, -3))
    );
  });
}

/**
 * Collects all Studio assets (entry chunks, worker, WASM binary, PDF.js worker, and lazy Studio
 * JS/CSS/media chunks) for idle background warming. Keep locale chunks separate so the
 * first visit can cache its chosen language without fetching every catalog.
 */
export function collectStudioWarmAssets(
  assetsDir: string,
  localesDir = STUDIO_LOCALES_DIR,
) {
  const nonEnglishLocales = fs.existsSync(localesDir)
    ? fs
        .readdirSync(localesDir)
        .filter((f) => f.endsWith('.json') && f !== 'en.json')
        .map((f) => f.slice(0, -'.json'.length))
    : ['de', 'es', 'fr', 'pt-BR'];
  const assets: string[] = [];
  const locales: Record<string, string> = {};
  for (const entry of fs.readdirSync(assetsDir, { withFileTypes: true })) {
    if (!entry.isFile() || entry.name.endsWith('.map')) continue;
    const url = `/assets/${entry.name}`;
    const code = localeChunkCode(entry.name, nonEnglishLocales);
    if (code) locales[code] = url;
    else assets.push(url);
  }
  return { assets: assets.sort(), locales };
}

// Hosting can change whitespace or attributes. Identify this shell without hashing the served HTML.
export function stampStudioBuild(html: string, worker: string, cacheName: string) {
  const studio = html.replace(/<html\b/i, `<html data-quire-build="${cacheName}"`);
  const sw = worker.replace(/\/\* __QUIRE_CACHE_NAME__ \*\/ '[^']*'/, `'${cacheName}'`);
  if (studio === html || sw === worker) throw new Error('Cannot identify the offline Studio build');
  return { studio, sw };
}

/**
 * Stamps a unique per-build cache name (hashed over the full `dist/` tree), the critical entry
 * `/assets/*` precache list, and the idle Studio warm list into `dist/sw.js` so deploys rotate
 * caches cleanly without forcing an eager multi-megabyte install download on `/` landing visits.
 */
function quireSwPrecachePlugin(): Plugin {
  let distDir: string;
  return {
    name: 'quire-sw-precache',
    apply: 'build',
    configResolved(config) {
      distDir = path.resolve(config.root, config.build.outDir);
    },
    closeBundle() {
      const swPath = path.join(distDir, 'sw.js');
      const assetsDir = path.join(distDir, 'assets');
      if (!fs.existsSync(swPath) || !fs.existsSync(assetsDir)) return;

      const assetFiles = collectEntryPrecacheAssets(distDir, assetsDir);
      const { assets: warmFiles, locales } = collectStudioWarmAssets(assetsDir);
      // Include the unstamped worker so a cache-policy-only update also gets its own cache.
      const hasher = crypto.createHash('sha256');
      const walkHash = (relDir: string) => {
        const abs = path.join(distDir, relDir);
        if (!fs.existsSync(abs)) return;
        for (const entry of fs.readdirSync(abs, { withFileTypes: true }).sort((a, b) => a.name.localeCompare(b.name))) {
          const rel = relDir ? `${relDir}/${entry.name}` : entry.name;
          if (entry.isDirectory()) {
            walkHash(rel);
          } else if (
            entry.isFile() &&
            // Synced from GitHub Releases after the build; `sw.js` never caches it.
            rel !== 'release.json' &&
            !rel.endsWith('.map')
          ) {
            hasher.update(rel);
            hasher.update(fs.readFileSync(path.join(distDir, rel)));
          }
        }
      };
      walkHash('');
      const buildHash = hasher.digest('hex').slice(0, 10);

      const studioPath = path.join(distDir, 'studio.html');
      const stamped = stampStudioBuild(
        fs.readFileSync(studioPath, 'utf8'), fs.readFileSync(swPath, 'utf8'), `quire-pwa-${buildHash}`,
      );
      fs.writeFileSync(studioPath, stamped.studio);
      let sw = stamped.sw;
      sw = sw.replace(
        '/* __QUIRE_PRECACHE_ASSETS__ */',
        assetFiles.map((url) => JSON.stringify(url)).join(',\n  '),
      );
      sw = sw.replace(
        '/* __QUIRE_STUDIO_WARM_ASSETS__ */',
        warmFiles.map((url) => JSON.stringify(url)).join(',\n  '),
      );
      sw = sw.replace('/* __QUIRE_STUDIO_LOCALES__ */ {}', JSON.stringify(locales));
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
  const devKitchenSinkRewrite = (req: { url?: string }, _res: unknown, next: () => void) => {
    if (req.url) {
      const [pathname, search = ''] = req.url.split('?');
      if (pathname === '/kitchen-sink' || pathname === '/kitchen-sink/') {
        req.url = `/kitchen-sink.html${search ? `?${search}` : ''}`;
      }
      if (pathname === '/polish' || pathname === '/polish/') {
        req.url = `/polish.html${search ? `?${search}` : ''}`;
      }
    }
    next();
  };
  return {
    name: 'quire-spa-routes',
    configureServer(server) {
      server.middlewares.use(devKitchenSinkRewrite);
      server.middlewares.use(rewrite);
    },
    configurePreviewServer(server) {
      server.middlewares.use(rewrite);
    },
  };
}

/**
 * Injects concrete light/dark values from `src/styles/tokens.css` into standalone HTML shells
 * (`index.html`, `studio.html`, `public/404.html`) so `<meta name="theme-color">` and
 * `light-dark(...)` palettes never drift from Studio tokens.
 */
function quireHtmlPalettePlugin(): Plugin {
  const tokensPath = path.join(__dirname, 'src/styles/tokens.css');
  const public404Path = path.join(__dirname, 'public/404.html');
  let config: ResolvedConfig;

  return {
    name: 'quire-html-palette',
    configResolved(resolved) {
      config = resolved;
    },
    configureServer(server) {
      server.middlewares.use((req, res, next) => {
        const pathname = (req.url ?? '').split(/[?#]/)[0];
        if (pathname === '/404.html' && fs.existsSync(public404Path)) {
          const rendered = injectHtmlPalette(
            fs.readFileSync(public404Path, 'utf8'),
            readTokensPaletteFromFile(tokensPath),
          );
          res.statusCode = 200;
          res.setHeader('Content-Type', 'text/html; charset=utf-8');
          res.end(rendered);
          return;
        }
        next();
      });
    },
    transformIndexHtml: {
      order: 'pre',
      handler(html) {
        return injectHtmlPalette(html, readTokensPaletteFromFile(tokensPath));
      },
    },
    closeBundle() {
      if (config.command !== 'build') return;
      const outDir = path.resolve(config.root, config.build.outDir);
      const dist404 = path.join(outDir, '404.html');
      if (!fs.existsSync(dist404)) return;
      const rendered = injectHtmlPalette(
        fs.readFileSync(dist404, 'utf8'),
        readTokensPaletteFromFile(tokensPath),
      );
      fs.writeFileSync(dist404, rendered, 'utf8');
    },
  };
}

/** The landing page links the same repository the Studio does (`repository` in `Cargo.toml`). */
function quireLandingGithubLinkPlugin(repoUrl: string): Plugin {
  const href = repoUrl.replace(/&/g, '&amp;').replace(/"/g, '&quot;');
  return {
    name: 'quire-landing-github-link',
    transformIndexHtml: {
      order: 'pre',
      handler(html) {
        return html.replaceAll('%QUIRE_REPO_URL%', href);
      },
    },
  };
}

// ---------------------------------------------------------------------------------------------
// Localized landing pages
// ---------------------------------------------------------------------------------------------

const LANDING_DIR = path.join(__dirname, 'src/i18n/landing');
const LANDING_DEFAULT_LOCALE = 'en';

type LandingMessages = Record<string, string>;

interface LandingLocaleMeta {
  /** Path of the page, with a trailing slash. Only the default locale lives at `/`. */
  route: string;
  /** The language's own name, as the language menu shows it. */
  label: string;
  dir: 'ltr' | 'rtl';
}

/**
 * Landing pages that can be built. A locale ships once `src/i18n/landing/<code>.json` exists, so
 * a new language is one line here plus that file (and its routes in `public/_headers` and
 * `public/sitemap.xml`).
 */
const LANDING_LOCALE_META: Record<string, LandingLocaleMeta> = {
  en: { route: '/', label: 'English', dir: 'ltr' },
  'pt-BR': { route: '/pt-br/', label: 'Português (Brasil)', dir: 'ltr' },
  es: { route: '/es/', label: 'Español', dir: 'ltr' },
  fr: { route: '/fr/', label: 'Français', dir: 'ltr' },
  de: { route: '/de/', label: 'Deutsch', dir: 'ltr' },
};

/** Locales of {@link LANDING_LOCALE_META} whose catalog is on disk, in table order. */
function discoverLandingLocales(): string[] {
  return Object.keys(LANDING_LOCALE_META).filter(
    (code) => code === LANDING_DEFAULT_LOCALE || fs.existsSync(path.join(LANDING_DIR, `${code}.json`)),
  );
}

function readLandingCatalog(code: string): LandingMessages {
  const file = path.join(LANDING_DIR, `${code}.json`);
  const data: unknown = JSON.parse(fs.readFileSync(file, 'utf8'));
  if (
    data === null ||
    typeof data !== 'object' ||
    Array.isArray(data) ||
    Object.values(data).some((value) => typeof value !== 'string')
  ) {
    throw new Error(`${file} must be a flat object of strings.`);
  }
  return data as LandingMessages;
}

/** The inline tags of a message, in an order that ignores where a translation puts them. */
function inlineTagsOf(text: string): string {
  return (text.match(/<\/?[a-z][^>]*>/gi) ?? []).sort().join(' ');
}

/**
 * The messages of one locale, with English for every key the locale lacks. A translation must
 * carry exactly the inline tags of its English text. That is the whole rule for markup: a key
 * may hold HTML only where `en.json` does (`vs.body`), and every other key is plain
 * text.
 */
function loadLandingMessages(code: string, warn: (message: string) => void): LandingMessages {
  const english = readLandingCatalog(LANDING_DEFAULT_LOCALE);
  if (code === LANDING_DEFAULT_LOCALE) return english;

  const own = readLandingCatalog(code);
  const missing = Object.keys(english).filter((key) => !Object.hasOwn(own, key));
  const unknown = Object.keys(own).filter((key) => !Object.hasOwn(english, key));
  if (missing.length > 0) {
    warn(`landing/${code}.json: shown in English, key not translated: ${missing.join(', ')}`);
  }
  if (unknown.length > 0) {
    warn(`landing/${code}.json: ignored, key not in en.json: ${unknown.join(', ')}`);
  }

  const messages: LandingMessages = {};
  for (const [key, source] of Object.entries(english)) {
    const text = Object.hasOwn(own, key) ? own[key] : source;
    if (inlineTagsOf(text) !== inlineTagsOf(source)) {
      throw new Error(
        `landing/${code}.json: "${key}" must keep the inline tags of the English text (${inlineTagsOf(source) || 'none'}).`,
      );
    }
    messages[key] = text;
  }
  return messages;
}

function escapeHtml(text: string): string {
  return text.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
}

function escapeAttr(text: string): string {
  return escapeHtml(text).replace(/"/g, '&quot;');
}

/**
 * Renders the landing template (`index.html`) for one locale. The template holds structure and
 * no copy:
 *
 * - `data-i18n="key"` on an empty element: the message as escaped text.
 * - `data-i18n-html="key"` on an empty element: the message as trusted inline HTML.
 * - `data-i18n-attr="name:key; name:key"`: replaced, in place, by those attributes.
 * - `"{{key}}"` as a whole JSON-LD string: the message, escaped by `JSON.stringify`.
 * - `<!-- hreflang -->` and `<!-- lang-switcher -->`: one entry per active locale.
 *
 * `<html lang dir>`, the canonical link and `og:url` are set from {@link LANDING_LOCALE_META}.
 * No `data-i18n*` attribute reaches the output. A key the template uses and the messages lack
 * is an error.
 */
export function renderLandingHtml(
  templateHtml: string,
  localeCode: string,
  messages: LandingMessages,
  activeLocales: readonly string[],
): string {
  const meta = LANDING_LOCALE_META[localeCode];
  if (!meta) throw new Error(`Landing locale "${localeCode}" is not in LANDING_LOCALE_META.`);
  const pageUrl = `${SITE_ORIGIN}${meta.route}`;

  const message = (key: string): string => {
    if (!Object.hasOwn(messages, key)) {
      throw new Error(`Landing template uses "${key}", which the "${localeCode}" messages lack.`);
    }
    return messages[key];
  };
  /** Replaces a part the template must contain exactly once. */
  const replaceOne = (
    html: string,
    pattern: RegExp,
    what: string,
    replacement: (...groups: string[]) => string,
  ): string => {
    let count = 0;
    const out = html.replace(pattern, (_match, ...groups: string[]) => {
      count += 1;
      return replacement(...groups);
    });
    if (count !== 1) throw new Error(`Landing template: expected one ${what}, found ${count}.`);
    return out;
  };

  let html = templateHtml.replace(/[ \t]*<!-- i18n:[\s\S]*?-->\n?/, '');
  html = replaceOne(html, /<html\b[^>]*>/g, '<html> tag', () => {
    return `<html lang="${localeCode}" dir="${meta.dir}">`;
  });
  html = replaceOne(html, /(<link rel="canonical" href=")[^"]*"/g, 'canonical link', (head) => {
    return `${head}${pageUrl}"`;
  });
  html = replaceOne(html, /(<meta property="og:url" content=")[^"]*"/g, 'og:url meta', (head) => {
    return `${head}${pageUrl}"`;
  });
  html = replaceOne(html, /^([ \t]*)<!-- hreflang -->/gm, '<!-- hreflang -->', (indent) => {
    const alternate = (hreflang: string, route: string) =>
      `${indent}<link rel="alternate" hreflang="${hreflang}" href="${SITE_ORIGIN}${route}" />`;
    return [
      ...activeLocales.map((code) => alternate(code, LANDING_LOCALE_META[code].route)),
      alternate('x-default', LANDING_LOCALE_META[LANDING_DEFAULT_LOCALE].route),
    ].join('\n');
  });
  html = replaceOne(html, /^([ \t]*)<!-- lang-switcher -->/gm, '<!-- lang-switcher -->', (indent) => {
    return activeLocales
      .map((code) => {
        const { route, label } = LANDING_LOCALE_META[code];
        const current = code === localeCode ? ' aria-current="page"' : '';
        return `${indent}<li><a href="${route}" hreflang="${code}" lang="${code}" data-locale="${code}"${current}>${escapeHtml(label)}</a></li>`;
      })
      .join('\n');
  });

  // JSON-LD: parse, fill the "{{key}}" strings, serialize again. `<` is escaped so that no
  // message can close the script element.
  const fillJson = (node: unknown): unknown => {
    if (typeof node === 'string') {
      return node.replace(/^\{\{([\w.-]+)\}\}$/, (_match, key: string) => message(key));
    }
    if (Array.isArray(node)) return node.map(fillJson);
    if (node !== null && typeof node === 'object') {
      return Object.fromEntries(Object.entries(node).map(([k, v]) => [k, fillJson(v)]));
    }
    return node;
  };
  html = replaceOne(
    html,
    /^([ \t]*)<script type="application\/ld\+json">([\s\S]*?)<\/script>/gm,
    'JSON-LD script',
    (indent, json) => {
      const body = JSON.stringify(fillJson(JSON.parse(json)), null, 2)
        .replace(/</g, '\\u003c')
        .replace(/^/gm, `${indent}  `);
      return `${indent}<script type="application/ld+json">\n${body}\n${indent}</script>`;
    },
  );

  html = html.replace(
    /<([a-z][a-z0-9]*)\b([^<>]*?)\sdata-i18n(-html)?="([^"]*)"([^<>]*)>\s*<\/\1>/g,
    (_match, tag: string, before: string, asHtml: string | undefined, key: string, after: string) => {
      const content = asHtml ? message(key) : escapeHtml(message(key));
      return `<${tag}${before}${after}>${content}</${tag}>`;
    },
  );
  html = html.replace(/(\s)data-i18n-attr="([^"]*)"/g, (_match, space: string, pairs: string) => {
    return (
      space +
      pairs
        .split(';')
        .map((pair) => {
          const [name, key] = pair.split(':').map((part) => part.trim());
          return `${name}="${escapeAttr(message(key))}"`;
        })
        .join(' ')
    );
  });

  const leftover = /<[^<>]*\sdata-i18n[^<>]*>|\{\{[\w.-]+\}\}/.exec(html);
  if (leftover) {
    throw new Error(
      `Landing template: not filled: ${leftover[0]} (a data-i18n element must be empty; a {{key}} must be a whole JSON-LD string).`,
    );
  }
  return html;
}

/**
 * Builds one static landing page per locale from the same template: `/` in English, and each
 * other active locale at its own route (`/pt-br/`).
 *
 * Rendering comes after Vite's own HTML work, so every locale gets the same processed markup,
 * including the GitHub link from {@link quireLandingGithubLinkPlugin}.
 *
 * - Build: Vite writes the processed template to `dist/index.html`. `closeBundle` then renders
 *   every locale from that file, English over the template itself. Vite resolves its asset
 *   placeholders only after the last HTML hook, so a hook cannot render the final markup. This
 *   plugin must come before {@link quireSwPrecachePlugin} in `plugins`, so the build hash covers
 *   the rendered pages.
 * - Dev server: a locale route is rewritten to `/index.html`, and the HTML hook picks the locale
 *   from the URL that was asked for. Catalogs are read again on every render.
 */
function quireLandingI18nPlugin(): Plugin {
  let config: ResolvedConfig;
  let templateBuilt = false;

  const render = (template: string, code: string): string =>
    renderLandingHtml(
      template,
      code,
      loadLandingMessages(code, (message) => config.logger.warnOnce(message)),
      discoverLandingLocales(),
    );
  const localeOfUrl = (url: string): string => {
    const pathname = url.split(/[?#]/)[0].replace(/\/index\.html$/, '/');
    const match = discoverLandingLocales().find((code) => LANDING_LOCALE_META[code].route === pathname);
    return match ?? LANDING_DEFAULT_LOCALE;
  };
  /** `/pt-br` redirects to `/pt-br/`, as the static host does. `/pt-br/` is served by `serve`. */
  const routes =
    (serve: (req: { url?: string }, query: string) => void) =>
    (req: { url?: string }, res: ServerResponse, next: () => void) => {
      const [pathname, search = ''] = (req.url ?? '').split('?');
      const query = search ? `?${search}` : '';
      for (const code of discoverLandingLocales()) {
        const { route } = LANDING_LOCALE_META[code];
        if (route === '/') continue;
        if (pathname === route.slice(0, -1)) {
          res.writeHead(302, { Location: `${route}${query}` });
          res.end();
          return;
        }
        if (pathname === route || pathname === `${route}index.html`) serve(req, query);
      }
      next();
    };

  return {
    name: 'quire-landing-i18n',
    configResolved(resolved) {
      config = resolved;
    },
    configureServer(server) {
      server.middlewares.use(
        routes((req, query) => {
          req.url = `/index.html${query}`;
        }),
      );
      const reload = (file: string) => {
        if (path.dirname(file) === LANDING_DIR) server.ws.send({ type: 'full-reload' });
      };
      server.watcher.on('add', reload).on('change', reload).on('unlink', reload);
    },
    configurePreviewServer(server) {
      // The preview serves `dist/pt-br/index.html` itself.
      server.middlewares.use(routes(() => {}));
    },
    transformIndexHtml: {
      order: 'post',
      handler(html, ctx) {
        if (ctx.path !== '/index.html') return html;
        if (!ctx.server) {
          templateBuilt = true;
          return html;
        }
        return render(html, localeOfUrl(ctx.originalUrl ?? '/'));
      },
    },
    closeBundle() {
      // Without a template from this build there is nothing to render: the build failed early.
      if (!templateBuilt) return;
      templateBuilt = false;
      const outDir = path.resolve(config.root, config.build.outDir);
      const template = fs.readFileSync(path.join(outDir, 'index.html'), 'utf8');
      for (const code of discoverLandingLocales()) {
        const file = path.join(outDir, LANDING_LOCALE_META[code].route, 'index.html');
        fs.mkdirSync(path.dirname(file), { recursive: true });
        fs.writeFileSync(file, render(template, code), 'utf8');
      }
    },
  };
}

export default defineConfig({
  appType: 'mpa',
  define: {
    __QUIRE_VERSION__: JSON.stringify(workspace.calVer),
    __QUIRE_REPO_URL__: JSON.stringify(workspace.repository),
    __QUIRE_SITE_URL__: JSON.stringify(SITE_ORIGIN),
  },
  plugins: [
    react(),
    {
      name: 'quire-pdf-resource-licenses',
      apply: 'build',
      buildStart() {
        const files = [
          'cmaps/LICENSE',
          'standard_fonts/LICENSE_FOXIT',
          'wasm/LICENSE_JBIG2',
          'wasm/LICENSE_PDFJS_JBIG2',
          'wasm/LICENSE_OPENJPEG',
          'wasm/LICENSE_PDFJS_OPENJPEG',
        ];
        const notices = files.map((file) =>
          fs.readFileSync(path.join(__dirname, 'node_modules/pdfjs-dist', file), 'utf8'),
        );
        this.emitFile({ type: 'asset', fileName: 'pdf-resource-licenses.txt', source: notices.join('\n') });
      },
    },
    quireSpaRoutesPlugin(),
    quireHtmlPalettePlugin(),
    quireLandingGithubLinkPlugin(workspace.repository),
    quireLandingI18nPlugin(),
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
    rolldownOptions: {
      output: {
        codeSplitting: {
          groups: [
            // Stable libraries, controls and catalog survive unrelated Studio updates.
            // Keep SDK components used only by lazy dialogs out of the entry graph.
            { name: 'react', test: /node_modules[\\/](react(-dom)?|scheduler)[\\/]/ },
            { name: 'ui-sdk', tags: ['$initial'], test: /node_modules[\\/]@ui-sdk[\\/]/ },
            { name: 'controls', tags: ['$initial'], test: /[\\/]src[\\/]ui[\\/]/ },
            { name: 'english', test: /[\\/]i18n[\\/]locales[\\/]en\.json$/ },
            // Fetch only the requested map families while warming a handful of files offline.
            {
              debugName: 'pdf-cmap',
              test: /\.bcmap\?/,
              name(id) {
                const family = path.basename(id).match(/^(Uni(?:JIS(?:2004|X)?|GB|CNS|KS)|Adobe)/)?.[0] ?? 'legacy';
                return 'pdf-cmap-' + family;
              },
            },
          ],
        },
      },
      input: {
        landing: path.resolve(__dirname, 'index.html'),
        studio: path.resolve(__dirname, 'studio.html'),
      },
    },
  },
});
