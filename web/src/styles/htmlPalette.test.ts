import { existsSync, readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';
import { injectHtmlPalette, readTokensPalette } from '../../scripts/html-palette.mjs';

const WEB_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const tokensCss = readFileSync(path.join(WEB_ROOT, 'src/styles/tokens.css'), 'utf8');
const endpaperCss = readFileSync(path.join(WEB_ROOT, 'src/styles/endpaper.css'), 'utf8');
const indexHtml = readFileSync(path.join(WEB_ROOT, 'index.html'), 'utf8');
const studioHtml = readFileSync(path.join(WEB_ROOT, 'studio.html'), 'utf8');
const notFoundHtml = readFileSync(path.join(WEB_ROOT, 'public/404.html'), 'utf8');
const landingWipeJs = readFileSync(path.join(WEB_ROOT, 'public/landing-wipe.js'), 'utf8');
const landingEn = JSON.parse(
  readFileSync(path.join(WEB_ROOT, 'src/i18n/landing/en.json'), 'utf8'),
) as Record<string, string>;
const manifestJson = JSON.parse(
  readFileSync(path.join(WEB_ROOT, 'public/manifest.webmanifest'), 'utf8'),
) as { background_color: string; theme_color: string };

describe('HTML shell palette single source of truth (tokens.css)', () => {
  const palette = readTokensPalette(tokensCss);

  it('extracts resolved light and dark tokens from tokens.css', () => {
    expect(palette.light['--q-bg-chrome']).toMatch(/^#[0-9a-f]{6}$/i);
    expect(palette.dark['--q-bg-chrome']).toMatch(/^#[0-9a-f]{6}$/i);
    expect(palette.light['--q-accent']).toMatch(/^#[0-9a-f]{6}$/i);
    expect(palette.light['--q-accent-fill']).toMatch(/^#[0-9a-f]{6}$/i);
    expect(palette.dark['--q-accent']).toMatch(/^#[0-9a-f]{6}$/i);
    expect(palette.dark['--q-accent-fill']).toMatch(/^#[0-9a-f]{6}$/i);
    expect(palette.light['--q-ground-mark']).not.toBe('');
    expect(palette.dark['--q-ground-mark']).not.toBe('');
    expect(palette.light['--q-ground-mark-strong']).not.toBe('');
    expect(palette.dark['--q-ground-mark-strong']).not.toBe('');
    // Nested var(--q-...) inside color-mix() and shadows must resolve to concrete values.
    expect(palette.light['--q-accent-fill-hover']).not.toContain('var(');
    expect(palette.dark['--q-accent-fill-hover']).not.toContain('var(');
    expect(palette.light['--q-accent-fill-hover']).toContain(palette.light['--q-accent-fill']);
    expect(palette.dark['--q-accent-fill-hover']).toContain(palette.dark['--q-accent-fill']);
    expect(palette.light['--q-shadow-paper-bench']).not.toContain('var(');
    expect(palette.dark['--q-shadow-paper-bench']).not.toContain('var(');
    expect(palette.light['--q-focus-shadow']).not.toContain('var(');
    expect(palette.dark['--q-focus-shadow']).not.toContain('var(');
    expect(palette.light['--q-focus-shadow-inset']).not.toContain('var(');
    expect(palette.dark['--q-focus-shadow-inset']).not.toContain('var(');
    expect(palette.light['--q-bg-surface']).toMatch(/^#[0-9a-f]{6}$/i);
    expect(palette.dark['--q-bg-surface']).toMatch(/^#[0-9a-f]{6}$/i);
    expect(palette.light['--q-bg-workbench']).toMatch(/^#[0-9a-f]{6}$/i);
    expect(palette.dark['--q-bg-workbench']).toMatch(/^#[0-9a-f]{6}$/i);
  });

  it('injects every placeholder cleanly in index.html, studio.html, and public/404.html without drift', () => {
    for (const [name, template] of [
      ['index.html', indexHtml],
      ['studio.html', studioHtml],
      ['public/404.html', notFoundHtml],
    ] as const) {
      // Source templates must not hard-code hex theme-color values.
      expect(template, `${name} theme-color must use tokens.css placeholder`).not.toMatch(
        /<meta\s+name="theme-color"\s+content="#/i,
      );

      const rendered = injectHtmlPalette(template, palette);
      expect(rendered, `${name} must have no unresolved token placeholders`).not.toContain(
        '%QUIRE_TOKEN_',
      );
      expect(rendered, `${name} light theme-color`).toContain(
        `<meta name="theme-color" content="${palette.light['--q-bg-chrome']}" media="(prefers-color-scheme: light)" />`,
      );
      expect(rendered, `${name} dark theme-color`).toContain(
        `<meta name="theme-color" content="${palette.dark['--q-bg-chrome']}" media="(prefers-color-scheme: dark)" />`,
      );
    }

    for (const [name, template] of [
      ['index.html', indexHtml],
      ['public/404.html', notFoundHtml],
    ] as const) {
      // Standalone <style> blocks must contain no hand-copied hex literals.
      const styleBlock = /<style>([\s\S]*?)<\/style>/.exec(template)?.[1] ?? '';
      expect(styleBlock, `${name} <style> block`).not.toBe('');
      expect(styleBlock, `${name} <style> must not hand-copy hex colors`).not.toMatch(
        /#[0-9a-f]{3,6}\b/i,
      );

      const rendered = injectHtmlPalette(template, palette);
      expect(rendered, `${name} --q-bg-chrome`).toContain(
        `--q-bg-chrome: light-dark(${palette.light['--q-bg-chrome']}, ${palette.dark['--q-bg-chrome']});`,
      );
      expect(rendered, `${name} --q-border-subtle`).toContain(
        `--q-border-subtle: light-dark(${palette.light['--q-border-subtle']}, ${palette.dark['--q-border-subtle']});`,
      );
      expect(rendered, `${name} --q-accent`).toContain(
        `--q-accent: light-dark(${palette.light['--q-accent']}, ${palette.dark['--q-accent']});`,
      );
      expect(rendered, `${name} --q-accent-fill`).toContain(
        `--q-accent-fill: light-dark(${palette.light['--q-accent-fill']}, ${palette.dark['--q-accent-fill']});`,
      );
      expect(rendered, `${name} --q-ink-on-accent`).toContain(
        `--q-ink-on-accent: light-dark(${palette.light['--q-ink-on-accent']}, ${palette.dark['--q-ink-on-accent']});`,
      );
      expect(rendered, `${name} --q-grad-fill`).toContain(
        `--q-grad-fill: ${palette.light['--q-grad-fill']};`,
      );
      expect(rendered, `${name} --q-focus-shadow`).toContain(
        `--q-focus-shadow: ${palette.light['--q-focus-shadow']};`,
      );
      expect(rendered, `${name} --q-focus-shadow-inset`).toContain(
        `--q-focus-shadow-inset: ${palette.light['--q-focus-shadow-inset']};`,
      );
    }

    // Landing additionally injects bench, endpaper marks, and flat paper shadow tokens.
    const renderedLanding = injectHtmlPalette(indexHtml, palette);
    const normalizedLanding = renderedLanding
      .replace(/\s+/g, ' ')
      .replace(/\(\s+/g, '(')
      .replace(/\s+\)/g, ')');
    expect(normalizedLanding).toContain(
      `--q-bg-workbench: light-dark(${palette.light['--q-bg-workbench']}, ${palette.dark['--q-bg-workbench']});`,
    );
    expect(normalizedLanding).toContain(
      `--q-ground-mark: light-dark(${palette.light['--q-ground-mark']}, ${palette.dark['--q-ground-mark']});`,
    );
    expect(normalizedLanding).toContain(
      `--q-ground-mark-strong: light-dark(${palette.light['--q-ground-mark-strong']}, ${palette.dark['--q-ground-mark-strong']});`,
    );
    expect(renderedLanding).toContain(`--q-bg-paper: ${palette.light['--q-bg-paper']};`);
    expect(renderedLanding).toContain(`--q-grad-bench: ${palette.light['--q-grad-bench']};`);
    expect(renderedLanding).toContain(
      `--q-shadow-paper-bench: ${palette.light['--q-shadow-paper-bench']};`,
    );
  });

  it('keeps public/manifest.webmanifest ground colors in sync with tokens.css', () => {
    expect(manifestJson.background_color).toBe(palette.light['--q-bg-chrome']);
    expect(manifestJson.theme_color).toBe(palette.light['--q-bg-chrome']);
  });

  it('rejects unknown or malformed placeholders', () => {
    expect(() => injectHtmlPalette('%QUIRE_TOKEN_LIGHT:--q-does-not-exist%', palette)).toThrow(
      /Unknown light token placeholder/,
    );
    expect(() => injectHtmlPalette('%QUIRE_TOKEN_BAD:--q-accent%', palette)).toThrow(
      /Malformed or unresolved/,
    );
  });
});

describe('public landing and 404 contracts', () => {
  it('loads endpaper.css, self-hosted landing fonts, and references every landing/en.json key', () => {
    expect(endpaperCss).toContain('.q-ground-endpaper');
    expect(endpaperCss).toContain('var(--q-ground-mark)');
    expect(endpaperCss).toContain('var(--q-ground-mark-strong)');
    expect(indexHtml).toContain('<link rel="stylesheet" href="/src/styles/endpaper.css" />');
    expect(indexHtml).toMatch(/class="[^"]*\bq-ground-endpaper\b[^"]*"/);

    for (const [name, html] of [
      ['index.html', indexHtml],
      ['public/404.html', notFoundHtml],
    ] as const) {
      const preloads = [...html.matchAll(/<link\s+rel="preload"\s+href="(\/fonts\/[^"]+)"/g)].map(
        (m) => m[1],
      );
      expect(preloads, `${name} font preloads`).toEqual([
        '/fonts/ibm-plex-sans-latin-wght-normal.woff2',
        '/fonts/tinos-latin-400-normal.woff2',
      ]);
      for (const url of preloads) {
        expect(existsSync(path.join(WEB_ROOT, 'public', url.slice(1))), `${name}: ${url}`).toBe(true);
      }
      expect(html, `${name} removes legacy 3px top accent bar`).not.toMatch(/border-top:\s*3px/i);
    }

    // Every key in landing/en.json must be referenced by index.html (zero unused keys).
    const usedKeys = new Set<string>();
    for (const m of indexHtml.matchAll(/data-i18n(?:-html)?="([^"]+)"/g)) {
      usedKeys.add(m[1]);
    }
    for (const m of indexHtml.matchAll(/data-i18n-attr="([^"]+)"/g)) {
      for (const pair of m[1].split(';')) {
        const key = pair.split(':')[1]?.trim();
        if (key) usedKeys.add(key);
      }
    }
    for (const m of indexHtml.matchAll(/\{\{([\w.-]+)\}\}/g)) {
      usedKeys.add(m[1]);
    }
    const unused = Object.keys(landingEn).filter((k) => !usedKeys.has(k));
    expect(unused, 'Unused keys in web/src/i18n/landing/en.json').toEqual([]);
  });

  it('enforces two hero actions, still flat seam slider, and keyboard-only pointer focus tracking', () => {
    const ctaBlock = /<div class="cta-row">([\s\S]*?)<\/div>/.exec(indexHtml)?.[1] ?? '';
    expect(ctaBlock).toContain('data-testid="landing-open-studio"');
    expect(ctaBlock).toContain('data-testid="landing-download-app"');
    expect(ctaBlock).not.toContain('landing-try-tutorial');

    const footerBlock = /<footer\b[\s\S]*?<\/footer>/.exec(indexHtml)?.[0] ?? '';
    expect(footerBlock).toContain('data-testid="landing-try-tutorial"');
    expect(footerBlock.indexOf('href="/download"')).toBeLessThan(
      footerBlock.indexOf('data-testid="landing-try-tutorial"'),
    );

    expect(indexHtml).not.toContain('@keyframes');
    expect(indexHtml).not.toContain('backdrop-filter');
    expect(indexHtml).not.toContain('data-wipe-status');
    expect(indexHtml).toContain('data-wipe-handle');
    expect(indexHtml).toContain('role="slider"');
    expect(indexHtml).toContain(':focus-visible:not(.is-pointer)');

    expect(landingWipeJs).not.toContain('is-idle');
    expect(landingWipeJs).not.toContain('data-wipe-status');
    expect(landingWipeJs).toContain('setPointerCapture');
    expect(landingWipeJs).toContain('is-pointer');
  });

  it('keeps 404.html locale hooks and shared landing masthead controls', () => {
    for (const id of [
      'err-heading',
      'err-body',
      'err-nav',
      'err-studio',
      'err-overview',
      'err-download',
      'theme',
    ]) {
      expect(notFoundHtml, `404.html missing #${id}`).toContain(`id="${id}"`);
    }
    expect(notFoundHtml).toContain('data-testid="landing-lang-switcher"');
    expect(notFoundHtml).toContain('<script src="/theme-init.js"></script>');
    expect(notFoundHtml).toContain('<script src="/landing-locale.js"></script>');
    expect(notFoundHtml).toContain('<script src="/404-locale.js"></script>');
  });
});
