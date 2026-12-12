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

/** @param {number} c */
function srgbByteToLin(c) {
  const s = c / 255;
  return s <= 0.04045 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
}

/** @param {number} c */
function linToSrgbByte(c) {
  const cl = Math.max(0, Math.min(1, c));
  return (cl <= 0.0031308 ? cl * 12.92 : 1.055 * cl ** (1 / 2.4) - 0.055) * 255;
}

/**
 * Parses a concrete `#rrggbb` or `rgb(r g b [/ a])` / `rgba(r, g, b, a)` color into `[r, g, b, a]`.
 * @param {string} raw
 * @returns {[number, number, number, number] | null}
 */
function parseBaseColor(raw) {
  const s = raw.trim();
  const hex = /^#([0-9a-f]{6})$/i.exec(s);
  if (hex) {
    return [
      Number.parseInt(hex[1].slice(0, 2), 16),
      Number.parseInt(hex[1].slice(2, 4), 16),
      Number.parseInt(hex[1].slice(4, 6), 16),
      1,
    ];
  }
  const rgb =
    /^rgba?\(\s*([0-9.]+)\s*[,\s]\s*([0-9.]+)\s*[,\s]\s*([0-9.]+)(?:\s*[,/]\s*([0-9.]+%?))?\s*\)$/i.exec(
      s,
    );
  if (rgb) {
    const rawA = rgb[4];
    const alpha =
      rawA === undefined
        ? 1
        : rawA.endsWith('%')
          ? Number.parseFloat(rawA) / 100
          : Number.parseFloat(rawA);
    return [Number(rgb[1]), Number(rgb[2]), Number(rgb[3]), alpha];
  }
  return null;
}

/**
 * Converts `[r, g, b, a]` sRGB (0..255, alpha 0..1) into `[L, a, b, alpha]` OKLab.
 * @param {[number, number, number, number]} rgba
 * @returns {[number, number, number, number]}
 */
function rgbaToOklab([r, g, b, alpha]) {
  const lr = srgbByteToLin(r);
  const lg = srgbByteToLin(g);
  const lb = srgbByteToLin(b);
  const l = Math.cbrt(0.4122214708 * lr + 0.5363325363 * lg + 0.0514459929 * lb);
  const m = Math.cbrt(0.2119034982 * lr + 0.6806995451 * lg + 0.1073969566 * lb);
  const s = Math.cbrt(0.0883024619 * lr + 0.2817188376 * lg + 0.6299787005 * lb);
  return [
    0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s,
    1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s,
    0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s,
    alpha,
  ];
}

/**
 * Converts `[L, a, b, alpha]` OKLab into `[r, g, b, alpha]` sRGB (0..255).
 * @param {[number, number, number, number]} lab
 * @returns {[number, number, number, number]}
 */
function oklabToRgba([L, A, B, alpha]) {
  const l = (L + 0.3963377774 * A + 0.2158037573 * B) ** 3;
  const m = (L - 0.1055613458 * A - 0.0638541728 * B) ** 3;
  const s = (L - 0.0894841775 * A - 1.291485548 * B) ** 3;
  return [
    linToSrgbByte(+4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s),
    linToSrgbByte(-1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s),
    linToSrgbByte(-0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s),
    Math.max(0, Math.min(1, alpha)),
  ];
}

/**
 * Evaluates a relative OKLCH expression `oklch(from <color> <L> min(c, <cMax>) h [ / <alpha>])`
 * directly into unbounded OKLab `[L, a, b, alpha]` per CSS Color 5.
 * @param {string} expr
 * @returns {[number, number, number, number] | null}
 */
function evalRelativeOklchToOklab(expr) {
  const m =
    /^oklch\(\s*from\s+(#[0-9a-f]{6}|rgba?\([^)]+\))\s+([0-9.]+)\s+(?:min\(\s*c\s*,\s*([0-9.]+)\s*\)|([0-9.]+))\s+h(?:\s*\/\s*([0-9.]+))?\s*\)$/i.exec(
      expr.trim(),
    );
  if (!m) return null;
  const srcRgba = parseBaseColor(m[1]);
  if (!srcRgba) return null;
  const [, srcA, srcB, srcAlpha] = rgbaToOklab(srcRgba);
  const srcC = Math.hypot(srcA, srcB);
  const targetL = Number(m[2]);
  const targetC = m[3] !== undefined ? Math.min(srcC, Number(m[3])) : Number(m[4]);
  const scale = srcC > 1e-6 ? targetC / srcC : 0;
  const alpha = m[5] !== undefined ? Number(m[5]) : srcAlpha;
  return [targetL, srcA * scale, srcB * scale, alpha];
}

/**
 * Formats an RGBA tuple as 6-digit `#rrggbb` when opaque or `rgb(r g b / a)` when translucent.
 * @param {[number, number, number, number]} rgba
 * @returns {string}
 */
function formatRgba([r, g, b, a]) {
  const rr = Math.round(r);
  const gg = Math.round(g);
  const bb = Math.round(b);
  if (a >= 0.9999) {
    return `#${[rr, gg, bb].map((v) => v.toString(16).padStart(2, '0')).join('')}`;
  }
  const alphaStr = Number(a.toFixed(4)).toString();
  return `rgb(${rr} ${gg} ${bb} / ${alphaStr})`;
}

/**
 * Resolves `color-mix(in oklab, <base> <p>%, oklch(from ...))` room-surface mixes into concrete
 * `#rrggbb` (opaque) or `rgb(r g b / a)` (translucent) colors so `<meta name="theme-color">`,
 * `manifest.webmanifest`, and standalone `light-dark(...)` HTML shells always carry concrete colors.
 * @param {string} value
 * @returns {string}
 */
function evaluateRoomOklabMixes(value) {
  return value.replace(
    /color-mix\(\s*in\s+oklab\s*,\s*(#[0-9a-f]{6}|rgba?\([^)]+\))\s+([0-9.]+)%\s*,\s*(oklch\(\s*from\s+(?:[^()]|\([^)]*\))*\))\s*\)/gi,
    (full, baseRaw, pctRaw, relOklch) => {
      const baseRgba = parseBaseColor(baseRaw);
      const relLab = evalRelativeOklchToOklab(relOklch);
      if (!baseRgba || !relLab) return full;
      const lab1 = rgbaToOklab(baseRgba);
      const p1 = Number(pctRaw) / 100;
      const p2 = 1 - p1;
      const alpha = lab1[3] * p1 + relLab[3] * p2;
      if (alpha <= 1e-6) return 'transparent';
      const L = (lab1[0] * lab1[3] * p1 + relLab[0] * relLab[3] * p2) / alpha;
      const A = (lab1[1] * lab1[3] * p1 + relLab[1] * relLab[3] * p2) / alpha;
      const B = (lab1[2] * lab1[3] * p1 + relLab[2] * relLab[3] * p2) / alpha;
      return formatRgba(oklabToRgba([L, A, B, alpha]));
    },
  );
}

/**
 * Reads light (`:root`) and dark (`:root[data-theme='dark']`) token maps from `tokens.css`
 * with nested `var(--q-...)` references and OKLab room mixes resolved for standalone HTML shells.
 * @param {string} tokensCss
 * @returns {{ light: Record<string, string>, dark: Record<string, string> }}
 */
export function readTokensPalette(tokensCss) {
  const lightRaw = extractBlock(tokensCss, ':root');
  const darkRaw = { ...lightRaw, ...extractBlock(tokensCss, ":root[data-theme='dark']") };

  /** @type {Record<string, string>} */
  const light = {};
  for (const [k, v] of Object.entries(lightRaw)) {
    light[k] = evaluateRoomOklabMixes(resolveVars(v, lightRaw));
  }
  /** @type {Record<string, string>} */
  const dark = {};
  for (const [k, v] of Object.entries(darkRaw)) {
    dark[k] = evaluateRoomOklabMixes(resolveVars(v, darkRaw));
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
