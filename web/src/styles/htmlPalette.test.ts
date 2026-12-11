import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';
import { injectHtmlPalette, readTokensPalette } from '../../scripts/html-palette.mjs';

const WEB_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const tokensCss = readFileSync(path.join(WEB_ROOT, 'src/styles/tokens.css'), 'utf8');
const indexHtml = readFileSync(path.join(WEB_ROOT, 'index.html'), 'utf8');
const studioHtml = readFileSync(path.join(WEB_ROOT, 'studio.html'), 'utf8');
const notFoundHtml = readFileSync(path.join(WEB_ROOT, 'public/404.html'), 'utf8');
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
    // Nested var(--q-...) inside color-mix() must resolve to concrete colors for standalone HTML.
    expect(palette.light['--q-accent-fill-hover']).not.toContain('var(');
    expect(palette.dark['--q-accent-fill-hover']).not.toContain('var(');
    expect(palette.light['--q-accent-fill-hover']).toContain(palette.light['--q-accent-fill']);
    expect(palette.dark['--q-accent-fill-hover']).toContain(palette.dark['--q-accent-fill']);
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
      // Standalone :root palette blocks must contain no hand-copied hex literals.
      const rootBlock = /:root\s*\{([\s\S]*?)\n\s*\}/.exec(template)?.[1] ?? '';
      expect(rootBlock, `${name} :root block`).not.toBe('');
      expect(rootBlock, `${name} :root must not hand-copy hex colors`).not.toMatch(/#[0-9a-f]{3,6}\b/i);

      const rendered = injectHtmlPalette(template, palette);
      expect(rendered, `${name} --ground`).toContain(
        `--ground: light-dark(${palette.light['--q-bg-chrome']}, ${palette.dark['--q-bg-chrome']});`,
      );
      expect(rendered, `${name} --accent`).toContain(
        `--accent: light-dark(${palette.light['--q-accent']}, ${palette.dark['--q-accent']});`,
      );
      expect(rendered, `${name} --accent-fill`).toContain(
        `--accent-fill: light-dark(${palette.light['--q-accent-fill']}, ${palette.dark['--q-accent-fill']});`,
      );
      expect(rendered, `${name} --on-accent`).toContain(
        `--on-accent: light-dark(${palette.light['--q-ink-on-accent']}, ${palette.dark['--q-ink-on-accent']});`,
      );
    }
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
