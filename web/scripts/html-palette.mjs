// Build-time palette extraction from `web/src/styles/tokens.css` for static HTML shells
// (`index.html`, `studio.html`, `public/404.html`). Keeps `<meta name="theme-color">` and
// standalone `light-dark(...)` rules synchronized with the Studio's single source of truth.

import fs from 'node:fs';

/**
 * Extracts `--q-*` custom properties from a top-level selector block in `tokens.css`.
 * @param {string} css
 * @param {string} selector
 * @returns {Record<string, string>}
 */
function extractBlock(css, selector) {
  const escaped = selector.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  const re = new RegExp(`^${escaped}\\s*\\{([\\s\\S]*?)\\n\\}`, 'm');
  const match = re.exec(css);
  if (!match) {
    throw new Error(`tokens.css is missing required block "${selector}"`);
  }
  /** @type {Record<string, string>} */
  const out = {};
  for (const decl of match[1].matchAll(/(--q-[a-z0-9-]+)\s*:\s*([^;]+);/g)) {
    out[decl[1]] = decl[2].trim();
  }
  return out;
}

/**
 * Recursively resolves `var(--q-...)` references inside a CSS token value.
 * @param {string} value
 * @param {Record<string, string>} vars
 * @param {number} [depth]
 * @returns {string}
 */
function resolveVars(value, vars, depth = 0) {
  if (depth > 8) {
    throw new Error(`Cyclic token reference while resolving "${value}"`);
  }
  return value.replace(
    /var\(\s*(--q-[a-z0-9-]+)(?:\s*,\s*([^)]+))?\s*\)/g,
    (_match, name, fallback) => {
      const target = Object.hasOwn(vars, name) ? vars[name] : fallback?.trim();
      if (!target) {
        throw new Error(`Unresolved CSS token reference "${name}" in "${value}"`);
      }
      return resolveVars(target, vars, depth + 1);
    },
  );
}

/**
 * Reads light (`:root`) and dark (`:root[data-theme='dark']`) token maps from `tokens.css`
 * with nested `var(--q-...)` references resolved for standalone HTML stylesheets.
 * @param {string} tokensCss
 * @returns {{ light: Record<string, string>, dark: Record<string, string> }}
 */
export function readTokensPalette(tokensCss) {
  const lightRaw = extractBlock(tokensCss, ':root');
  const darkRaw = { ...lightRaw, ...extractBlock(tokensCss, ":root[data-theme='dark']") };

  /** @type {Record<string, string>} */
  const light = {};
  for (const [k, v] of Object.entries(lightRaw)) {
    light[k] = resolveVars(v, lightRaw);
  }
  /** @type {Record<string, string>} */
  const dark = {};
  for (const [k, v] of Object.entries(darkRaw)) {
    dark[k] = resolveVars(v, darkRaw);
  }
  return { light, dark };
}

/**
 * Convenience reader from disk.
 * @param {string} tokensCssPath
 * @returns {{ light: Record<string, string>, dark: Record<string, string> }}
 */
export function readTokensPaletteFromFile(tokensCssPath) {
  return readTokensPalette(fs.readFileSync(tokensCssPath, 'utf8'));
}

/**
 * Replaces `%QUIRE_TOKEN_LIGHT:--q-...%` and `%QUIRE_TOKEN_DARK:--q-...%` placeholders
 * with concrete values extracted from `tokens.css`.
 * @param {string} html
 * @param {{ light: Record<string, string>, dark: Record<string, string> }} palette
 * @returns {string}
 */
export function injectHtmlPalette(html, palette) {
  const out = html.replace(
    /%QUIRE_TOKEN_(LIGHT|DARK):(--q-[a-z0-9-]+)%/g,
    (_match, mode, token) => {
      const map = mode === 'DARK' ? palette.dark : palette.light;
      if (!Object.hasOwn(map, token)) {
        throw new Error(`Unknown ${mode.toLowerCase()} token placeholder "${token}"`);
      }
      return map[token];
    },
  );
  const leftover = /%QUIRE_TOKEN_[^%]*%/.exec(out);
  if (leftover) {
    throw new Error(`Malformed or unresolved HTML palette placeholder: ${leftover[0]}`);
  }
  return out;
}
