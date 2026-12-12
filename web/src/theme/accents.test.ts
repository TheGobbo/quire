import { readFileSync } from 'node:fs';
import { describe, expect, it } from 'vitest';
import { composite, contrastRatio } from '@/ui/layoutAudit';
import {
  ACCENT_PRESETS,
  DEFAULT_ACCENT,
  customAccentHex,
  isAccentPresetId,
  makeCustomAccent,
  parseAccentPreference,
  serializeAccentPreference,
} from './accents';

const tokensCss = readFileSync(new URL('../styles/tokens.css', import.meta.url), 'utf8');

type Rgba = [number, number, number, number];

function hexToRgba(hex: string): Rgba {
  const m = /^#([0-9a-f]{6})$/i.exec(hex.trim());
  if (!m) throw new Error(`Invalid hex: ${hex}`);
  return [
    Number.parseInt(m[1].slice(0, 2), 16),
    Number.parseInt(m[1].slice(2, 4), 16),
    Number.parseInt(m[1].slice(4, 6), 16),
    1,
  ];
}

function srgbByteToLin(c: number): number {
  const s = c / 255;
  return s <= 0.04045 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
}

function linToSrgbByte(c: number): number {
  const clamped = Math.max(0, Math.min(1, c));
  return (clamped <= 0.0031308 ? clamped * 12.92 : 1.055 * clamped ** (1 / 2.4) - 0.055) * 255;
}

function rgbaToOklch([r, g, b, a]: Rgba): [number, number, number, number] {
  const lr = srgbByteToLin(r);
  const lg = srgbByteToLin(g);
  const lb = srgbByteToLin(b);
  const l = Math.cbrt(0.4122214708 * lr + 0.5363325363 * lg + 0.0514459929 * lb);
  const m = Math.cbrt(0.2119034982 * lr + 0.6806995451 * lg + 0.1073969566 * lb);
  const s = Math.cbrt(0.0883024619 * lr + 0.2817188376 * lg + 0.6299787005 * lb);
  const L = 0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s;
  const A = 1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s;
  const B = 0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s;
  const C = Math.hypot(A, B);
  const H = C < 1e-6 ? Number.NaN : ((Math.atan2(B, A) * 180) / Math.PI + 360) % 360;
  return [L, C, H, a];
}

function oklchToRgba(L: number, C: number, Hdeg: number, a: number): Rgba {
  const h = Number.isNaN(Hdeg) ? 0 : (Hdeg * Math.PI) / 180;
  const A = C * Math.cos(h);
  const B = C * Math.sin(h);
  const l = (L + 0.3963377774 * A + 0.2158037573 * B) ** 3;
  const m = (L - 0.1055613458 * A - 0.0638541728 * B) ** 3;
  const s = (L - 0.0894841775 * A - 1.291485548 * B) ** 3;
  const lr = +4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s;
  const lg = -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s;
  const lb = -0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s;
  return [linToSrgbByte(lr), linToSrgbByte(lg), linToSrgbByte(lb), Math.max(0, Math.min(1, a))];
}

function mixOklch(c1: Rgba, p1: number, c2: Rgba): Rgba {
  const p2 = 1 - p1;
  if (c2[3] === 0) return [c1[0], c1[1], c1[2], c1[3] * p1];
  const [L1, C1, H1, a1] = rgbaToOklch(c1);
  const [L2, C2, H2, a2] = rgbaToOklch(c2);
  const L = L1 * p1 + L2 * p2;
  const C = C1 * p1 + C2 * p2;
  const H = Number.isNaN(H1) ? (Number.isNaN(H2) ? 0 : H2) : Number.isNaN(H2) ? H1 : H1;
  return oklchToRgba(L, C, H, a1 * p1 + a2 * p2);
}

function rgbaToOklab([r, g, b, a]: Rgba): [number, number, number, number] {
  const lr = srgbByteToLin(r);
  const lg = srgbByteToLin(g);
  const lb = srgbByteToLin(b);
  const l = Math.cbrt(0.4122214708 * lr + 0.5363325363 * lg + 0.0514459929 * lb);
  const m = Math.cbrt(0.2119034982 * lr + 0.6806995451 * lg + 0.1073969566 * lb);
  const s = Math.cbrt(0.0883024619 * lr + 0.2817188376 * lg + 0.6299787005 * lb);
  const L = 0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s;
  const A = 1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s;
  const B = 0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s;
  return [L, A, B, a];
}

function oklabToRgba(L: number, A: number, B: number, a: number): Rgba {
  const l = (L + 0.3963377774 * A + 0.2158037573 * B) ** 3;
  const m = (L - 0.1055613458 * A - 0.0638541728 * B) ** 3;
  const s = (L - 0.0894841775 * A - 1.291485548 * B) ** 3;
  const lr = +4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s;
  const lg = -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s;
  const lb = -0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s;
  return [linToSrgbByte(lr), linToSrgbByte(lg), linToSrgbByte(lb), Math.max(0, Math.min(1, a))];
}

function mixOklab(c1: Rgba, p1: number, c2: Rgba): Rgba {
  const p2 = 1 - p1;
  if (c2[3] === 0) return [c1[0], c1[1], c1[2], c1[3] * p1];
  if (c1[3] === 0) return [c2[0], c2[1], c2[2], c2[3] * p2];
  const [L1, A1, B1, a1] = rgbaToOklab(c1);
  const [L2, A2, B2, a2] = rgbaToOklab(c2);
  const alpha = a1 * p1 + a2 * p2;
  if (alpha <= 0) return [0, 0, 0, 0];
  const w1 = a1 * p1;
  const w2 = a2 * p2;
  return oklabToRgba(
    (L1 * w1 + L2 * w2) / alpha,
    (A1 * w1 + A2 * w2) / alpha,
    (B1 * w1 + B2 * w2) / alpha,
    alpha,
  );
}

function parseRgbCss(raw: string): Rgba {
  const m = /^rgb\(\s*([0-9.]+)\s+([0-9.]+)\s+([0-9.]+)(?:\s*\/\s*([0-9.]+))?\s*\)$/i.exec(raw.trim());
  if (!m) return hexToRgba(raw);
  return [Number(m[1]), Number(m[2]), Number(m[3]), m[4] !== undefined ? Number(m[4]) : 1];
}

function resolveRoomColor(raw: string, accentFill: Rgba): Rgba {
  const trimmed = raw.trim();
  const mix =
    /^color-mix\(\s*in\s+oklab\s*,\s*(#[0-9a-f]{6}|rgb\([^)]+\))\s+([0-9.]+)%\s*,\s*oklch\(\s*from\s+var\(--q-accent-fill\)\s+([0-9.]+)\s+min\(\s*c\s*,\s*([0-9.]+)\s*\)\s+h(?:\s*\/\s*([0-9.]+))?\s*\)\s*\)$/i.exec(
      trimmed,
    );
  if (!mix) return parseRgbCss(trimmed);
  const base = parseRgbCss(mix[1]);
  const pct = Number(mix[2]) / 100;
  const [, srcC, srcH] = rgbaToOklch(accentFill);
  const tintL = Number(mix[3]);
  const tintC = Math.min(srcC, Number(mix[4]));
  const tintA = mix[5] !== undefined ? Number(mix[5]) : 1;
  return mixOklab(base, pct, oklchToRgba(tintL, tintC, srcH, tintA));
}

function clampOklch(hex: string, lMin: number, lMax: number, cMax: number): Rgba {
  const [L, C, H] = rgbaToOklch(hexToRgba(hex));
  return oklchToRgba(Math.max(lMin, Math.min(lMax, L)), Math.min(C, cMax), H, 1);
}

function extractBlock(css: string, selector: string): Record<string, string> {
  const escaped = selector.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  const re = new RegExp(`^${escaped}\\s*\\{([\\s\\S]*?)\\n\\}`, 'm');
  const m = re.exec(css);
  if (!m) throw new Error(`Missing CSS block for selector: ${selector}`);
  const out: Record<string, string> = {};
  for (const decl of m[1].matchAll(/(--q-[a-z0-9-]+)\s*:\s*([^;]+);/g)) {
    out[decl[1]] = decl[2].trim();
  }
  return out;
}

describe('accent preference parsing and serialization', () => {
  it('accepts every curated preset id and normalizes whitespace and case', () => {
    for (const preset of ACCENT_PRESETS) {
      expect(isAccentPresetId(preset.id)).toBe(true);
      expect(parseAccentPreference(preset.id)).toBe(preset.id);
      expect(parseAccentPreference(`  ${preset.id.toUpperCase()}  `)).toBe(preset.id);
      expect(serializeAccentPreference(preset.id)).toBe(preset.id);
      expect(customAccentHex(preset.id)).toBeNull();
    }
  });

  it('normalizes valid custom hex picks and builds custom preferences', () => {
    expect(parseAccentPreference('custom:#1A2B3C')).toBe('custom:#1a2b3c');
    expect(parseAccentPreference('  CUSTOM:#aBcDeF ')).toBe('custom:#abcdef');
    expect(customAccentHex('custom:#1a2b3c')).toBe('#1a2b3c');
    expect(makeCustomAccent('#2A5C45')).toBe('custom:#2a5c45');
    expect(makeCustomAccent('  #00ff88 ')).toBe('custom:#00ff88');
  });

  it('migrates legacy oxblood preferences to garnet', () => {
    expect(isAccentPresetId('oxblood')).toBe(false);
    expect(parseAccentPreference('oxblood')).toBe('garnet');
    expect(parseAccentPreference('  OXBLOOD ')).toBe('garnet');
  });

  it('falls back safely to garnet on invalid, malformed, or injection inputs', () => {
    const invalid = [
      null,
      undefined,
      '',
      '   ',
      'unknown',
      'custom:',
      'custom:red',
      'custom:#fff',
      'custom:#12345g',
      'custom:#1234567',
      'custom:#123456; background: red',
      'forest; color: red',
    ];
    for (const raw of invalid) {
      expect(parseAccentPreference(raw), `input: ${String(raw)}`).toBe(DEFAULT_ACCENT);
    }
    expect(isAccentPresetId('custom')).toBe(false);
    expect(makeCustomAccent('not-a-hex')).toBe(DEFAULT_ACCENT);
    expect(makeCustomAccent('#fff')).toBe(DEFAULT_ACCENT);
    expect(makeCustomAccent('#123456; color: red')).toBe(DEFAULT_ACCENT);
  });
});

describe('tokens.css cascade specificity and preset seed parity', () => {
  it('uses :root (0,1,0) for light defaults and :where() for presets so theme.css wins cleanly', () => {
    expect(tokensCss).not.toMatch(/:root\[data-theme='light'\]/);
    for (const preset of ACCENT_PRESETS) {
      if (preset.id === DEFAULT_ACCENT) continue;
      const lightBlock = extractBlock(tokensCss, `:root:where([data-accent='${preset.id}'])`);
      expect(lightBlock['--q-accent']).toBe(preset.light);
      expect(lightBlock['--q-accent-fill']).toBe(preset.lightFill);

      const darkBlock = extractBlock(
        tokensCss,
        `:root[data-theme='dark']:where([data-accent='${preset.id}'])`,
      );
      expect(darkBlock['--q-accent']).toBe(preset.dark);
      expect(darkBlock['--q-accent-fill']).toBe(preset.darkFill);
    }

    const lightRoot = extractBlock(tokensCss, ':root');
    const darkRoot = extractBlock(tokensCss, `:root[data-theme='dark']`);
    const garnet = ACCENT_PRESETS.find((p) => p.id === 'garnet')!;
    expect(lightRoot['--q-accent']).toBe(garnet.light);
    expect(lightRoot['--q-accent-fill']).toBe(garnet.lightFill);
    expect(darkRoot['--q-accent']).toBe(garnet.dark);
    expect(darkRoot['--q-accent-fill']).toBe(garnet.darkFill);

    const lightCustomFallback = extractBlock(tokensCss, `:root:where([data-accent='custom'])`);
    expect(lightCustomFallback['--q-accent']).toContain('--q-accent-custom');
    expect(lightCustomFallback['--q-accent-fill']).toContain('--q-accent-custom');
  });
});

describe('WCAG 2.1 AA contrast across all bookcloth presets and clamped custom extremes', () => {
  const lightRoot = extractBlock(tokensCss, ':root');
  const darkRoot = extractBlock(tokensCss, `:root[data-theme='dark']`);

  const RESTING_SURFACE_KEYS = [
    '--q-bg-workbench',
    '--q-bg-chrome',
    '--q-bg-ribbon',
    '--q-bg-surface',
    '--q-bg-surface-subtle',
    '--q-bg-input',
    '--q-bg-card',
    '--q-warn-surface',
  ] as const;

  // Accent tints sit on resting room surfaces, never on the bench, cards, or state overlays.
  const TINT_BASE_KEYS = [
    '--q-bg-surface',
    '--q-bg-surface-subtle',
    '--q-bg-chrome',
    '--q-bg-ribbon',
  ] as const;

  const STATE_OVERLAY_KEYS = ['--q-bg-hover', '--q-bg-active'] as const;

  function parseOverlay(raw: string, root: Record<string, string>): Rgba {
    const m = /^color-mix\(\s*in\s+srgb\s*,\s*var\((--q-[a-z0-9-]+)\)\s+([0-9.]+)%\s*,\s*transparent\s*\)$/.exec(
      raw.trim(),
    );
    if (!m) return hexToRgba(raw);
    const ink = hexToRgba(root[m[1]]);
    return [ink[0], ink[1], ink[2], Number(m[2]) / 100];
  }

  // State overlays (--q-bg-hover, --q-bg-active) apply to room control surfaces, never to the
  // bench, cards (which signal hover via border), or warn banners.
  const STATE_OVERLAY_BASES = new Set<string>([
    '--q-bg-chrome',
    '--q-bg-ribbon',
    '--q-bg-surface',
    '--q-bg-surface-subtle',
    '--q-bg-input',
  ]);

  function parseGlowAlpha(raw: string): number {
    const m = /^color-mix\(\s*in\s+srgb\s*,\s*var\(--q-accent\)\s+([0-9.]+)%\s*,\s*transparent\s*\)$/.exec(
      raw.trim(),
    );
    if (!m) throw new Error(`Unexpected --q-focus-glow syntax: ${raw}`);
    return Number(m[1]) / 100;
  }

  const lightGlowAlpha = parseGlowAlpha(lightRoot['--q-focus-glow']);
  const darkGlowAlpha = parseGlowAlpha(darkRoot['--q-focus-glow']);

  function expandSurfaces(root: Record<string, string>, accentFill: Rgba): Array<readonly [string, Rgba]> {
    const resting = RESTING_SURFACE_KEYS.map((k) => [k, resolveRoomColor(root[k], accentFill)] as const);
    const composited: Array<readonly [string, Rgba]> = [];
    for (const overlayKey of STATE_OVERLAY_KEYS) {
      const overlay = parseOverlay(root[overlayKey], root);
      for (const [baseName, baseRgba] of resting) {
        if (!STATE_OVERLAY_BASES.has(baseName)) continue;
        composited.push([`${overlayKey}@${baseName}`, composite(overlay, baseRgba)] as const);
      }
    }
    const bench = resolveRoomColor(root['--q-bg-workbench'], accentFill);
    const poolLit = resolveRoomColor(root['--q-pool-lit'], accentFill);
    const poolEdge = parseRgbCss(root['--q-pool-edge']);
    composited.push(['--q-pool-lit@bench', composite(poolLit, bench)] as const);
    composited.push(['--q-pool-edge@bench', composite(poolEdge, bench)] as const);
    return [...resting, ...composited];
  }

  function resolveTintBases(root: Record<string, string>, accentFill: Rgba): Array<readonly [string, Rgba]> {
    return TINT_BASE_KEYS.map((k) => [k, resolveRoomColor(root[k], accentFill)] as const);
  }

  // Simulated cream paper stays constant across Light and Dark themes.
  const lightPaperTint = hexToRgba(lightRoot['--q-paper-tint']);
  const darkPaperTint = hexToRgba(darkRoot['--q-paper-tint'] ?? lightRoot['--q-paper-tint']);

  const lightOnAccent = hexToRgba(lightRoot['--q-ink-on-accent']);
  const darkOnAccent = hexToRgba(darkRoot['--q-ink-on-accent']);

  // Primary button gradient stops (--q-grad-primary): clear-to-8%-black in Light, 3%-white-to-8%-black in Dark.
  const lightFillLit: Rgba = [255, 255, 255, 0];
  const darkFillLit: Rgba = [255, 255, 255, 0.03];
  const fillShade: Rgba = [0, 0, 0, 0.08];

  const lightInks = [
    ['--q-ink-primary', hexToRgba(lightRoot['--q-ink-primary'])],
    ['--q-ink-secondary', hexToRgba(lightRoot['--q-ink-secondary'])],
    ['--q-ink-muted', hexToRgba(lightRoot['--q-ink-muted'])],
  ] as const;

  const darkInks = [
    ['--q-ink-primary', hexToRgba(darkRoot['--q-ink-primary'])],
    ['--q-ink-secondary', hexToRgba(darkRoot['--q-ink-secondary'])],
    ['--q-ink-muted', hexToRgba(darkRoot['--q-ink-muted'])],
  ] as const;

  for (const preset of ACCENT_PRESETS) {
    it(`preset "${preset.id}" clears 4.5:1 on every Light and Dark surface, tint, and fill`, () => {
      // Light mode derivations from 2 seeds (--q-accent for ink, --q-accent-fill for fills, tints, and Room: Accent surfaces)
      const lAccent = hexToRgba(preset.light);
      const lFill = hexToRgba(preset.lightFill);
      const lightSurfaces = expandSurfaces(lightRoot, lFill);
      const lightTintBases = resolveTintBases(lightRoot, lFill);
      const lGlow: Rgba = [lAccent[0], lAccent[1], lAccent[2], lightGlowAlpha];
      const lFillHover = mixOklch(lFill, 0.86, [0, 0, 0, 1]);
      const lFillActive = mixOklch(lFill, 0.72, [0, 0, 0, 1]);
      const lSubtle: Rgba = [lFill[0], lFill[1], lFill[2], 0.1];
      const lStrongSubtle: Rgba = [lFill[0], lFill[1], lFill[2], 0.17];

      for (const [fillName, fillRgba] of [
        ['fill', lFill],
        ['fill-hover', lFillHover],
        ['fill-active', lFillActive],
      ] as const) {
        expect(contrastRatio(lightOnAccent, fillRgba), `${preset.id} light ${fillName}`).toBeGreaterThanOrEqual(4.5);
        expect(
          contrastRatio(lightOnAccent, composite(lightFillLit, fillRgba)),
          `${preset.id} light ${fillName} grad top`,
        ).toBeGreaterThanOrEqual(4.5);
        expect(
          contrastRatio(lightOnAccent, composite(fillShade, fillRgba)),
          `${preset.id} light ${fillName} grad foot`,
        ).toBeGreaterThanOrEqual(4.5);
      }
      expect(contrastRatio(lAccent, lightPaperTint), `${preset.id} light accent on paper tint`).toBeGreaterThanOrEqual(4.5);
      for (const [name, bg] of lightSurfaces) {
        expect(contrastRatio(lAccent, bg), `${preset.id} light on ${name}`).toBeGreaterThanOrEqual(4.5);
        expect(
          contrastRatio(composite(lGlow, bg), bg),
          `${preset.id} light focus-glow on ${name}`,
        ).toBeGreaterThanOrEqual(3);
      }
      for (const [name, base] of lightTintBases) {
        const subBg = composite(lSubtle, base);
        const strongBg = composite(lStrongSubtle, base);
        expect(contrastRatio(lAccent, subBg), `${preset.id} light on subtle@${name}`).toBeGreaterThanOrEqual(4.5);
        expect(contrastRatio(lAccent, strongBg), `${preset.id} light on strong-subtle@${name}`).toBeGreaterThanOrEqual(4.5);
        for (const [inkName, ink] of lightInks) {
          expect(contrastRatio(ink, subBg), `${preset.id} light ${inkName} on subtle@${name}`).toBeGreaterThanOrEqual(4.5);
        }
      }

      // Dark mode derivations from 2 seeds (--q-accent + --q-accent-fill)
      const dAccent = hexToRgba(preset.dark);
      const dFill = hexToRgba(preset.darkFill);
      const darkSurfaces = expandSurfaces(darkRoot, dFill);
      const darkTintBases = resolveTintBases(darkRoot, dFill);
      const dGlow: Rgba = [dAccent[0], dAccent[1], dAccent[2], darkGlowAlpha];
      const dFillHover = mixOklch(dFill, 0.93, [255, 255, 255, 1]);
      const dFillActive = mixOklch(dFill, 0.86, [0, 0, 0, 1]);
      const dSubtle: Rgba = [dFill[0], dFill[1], dFill[2], 0.22];
      const dStrongSubtle: Rgba = [dFill[0], dFill[1], dFill[2], 0.3];

      for (const [fillName, fillRgba] of [
        ['fill', dFill],
        ['fill-hover', dFillHover],
        ['fill-active', dFillActive],
      ] as const) {
        expect(contrastRatio(darkOnAccent, fillRgba), `${preset.id} dark ${fillName}`).toBeGreaterThanOrEqual(4.5);
        expect(
          contrastRatio(darkOnAccent, composite(darkFillLit, fillRgba)),
          `${preset.id} dark ${fillName} grad top`,
        ).toBeGreaterThanOrEqual(4.5);
        expect(
          contrastRatio(darkOnAccent, composite(fillShade, fillRgba)),
          `${preset.id} dark ${fillName} grad foot`,
        ).toBeGreaterThanOrEqual(4.5);
      }
      expect(contrastRatio(dFill, darkPaperTint), `${preset.id} dark accent fill on paper tint`).toBeGreaterThanOrEqual(4.5);
      for (const [name, bg] of darkSurfaces) {
        expect(contrastRatio(dAccent, bg), `${preset.id} dark on ${name}`).toBeGreaterThanOrEqual(4.5);
        expect(
          contrastRatio(composite(dGlow, bg), bg),
          `${preset.id} dark focus-glow on ${name}`,
        ).toBeGreaterThanOrEqual(3);
      }
      for (const [name, base] of darkTintBases) {
        const subBg = composite(dSubtle, base);
        const strongBg = composite(dStrongSubtle, base);
        expect(contrastRatio(dAccent, subBg), `${preset.id} dark on subtle@${name}`).toBeGreaterThanOrEqual(4.5);
        expect(contrastRatio(dAccent, strongBg), `${preset.id} dark on strong-subtle@${name}`).toBeGreaterThanOrEqual(4.5);
        for (const [inkName, ink] of darkInks) {
          expect(contrastRatio(ink, subBg), `${preset.id} dark ${inkName} on subtle@${name}`).toBeGreaterThanOrEqual(4.5);
        }
      }
    });
  }

  it('clamped custom accent picks clear 4.5:1 even at extreme hues and brightnesses', () => {
    const extremes = [
      '#ffff00',
      '#00ffff',
      '#ff00ff',
      '#00ff00',
      '#0000ff',
      '#ff0000',
      '#ffffff',
      '#000000',
      '#808080',
      '#f5a623',
    ];
    for (const pick of extremes) {
      // Relative-color OKLCH branch (Light + Dark) AND older-browser color-mix fallback branch.
      const lightVariants: Array<[string, Rgba, Rgba]> = [
        ['oklch', clampOklch(pick, 0.31, 0.39, 0.13), clampOklch(pick, 0.42, 0.5, 0.16)],
        [
          'fallback',
          mixOklch(hexToRgba(pick), 0.08, hexToRgba('#45372d')),
          mixOklch(hexToRgba(pick), 0.12, hexToRgba('#6b5348')),
        ],
      ];
      for (const [mode, lAccent, lFill] of lightVariants) {
        const lightSurfaces = expandSurfaces(lightRoot, lFill);
        const lightTintBases = resolveTintBases(lightRoot, lFill);
        const lGlow: Rgba = [lAccent[0], lAccent[1], lAccent[2], lightGlowAlpha];
        const lFillHover = mixOklch(lFill, 0.86, [0, 0, 0, 1]);
        const lSubtle: Rgba = [lFill[0], lFill[1], lFill[2], 0.1];
        const lStrongSubtle: Rgba = [lFill[0], lFill[1], lFill[2], 0.17];

        expect(contrastRatio(lightOnAccent, lFill), `custom ${pick} (${mode}) light fill`).toBeGreaterThanOrEqual(4.5);
        expect(contrastRatio(lAccent, lightPaperTint), `custom ${pick} (${mode}) light accent on paper tint`).toBeGreaterThanOrEqual(4.5);
        expect(contrastRatio(lightOnAccent, lFillHover), `custom ${pick} (${mode}) light fill-hover`).toBeGreaterThanOrEqual(4.5);
        for (const [name, bg] of lightSurfaces) {
          expect(contrastRatio(lAccent, bg), `custom ${pick} (${mode}) light on ${name}`).toBeGreaterThanOrEqual(4.5);
          expect(
            contrastRatio(composite(lGlow, bg), bg),
            `custom ${pick} (${mode}) light focus-glow on ${name}`,
          ).toBeGreaterThanOrEqual(3);
        }
        for (const [name, base] of lightTintBases) {
          const subBg = composite(lSubtle, base);
          const strongBg = composite(lStrongSubtle, base);
          expect(contrastRatio(lAccent, subBg), `custom ${pick} (${mode}) light subtle@${name}`).toBeGreaterThanOrEqual(4.5);
          expect(contrastRatio(lAccent, strongBg), `custom ${pick} (${mode}) light strong-subtle@${name}`).toBeGreaterThanOrEqual(4.5);
          for (const [inkName, ink] of lightInks) {
            expect(contrastRatio(ink, subBg), `custom ${pick} (${mode}) light ${inkName} on subtle@${name}`).toBeGreaterThanOrEqual(4.5);
          }
        }
      }

      const darkVariants: Array<[string, Rgba, Rgba]> = [
        ['oklch', clampOklch(pick, 0.79, 0.86, 0.13), clampOklch(pick, 0.36, 0.46, 0.14)],
        [
          'fallback',
          mixOklch(hexToRgba(pick), 0.22, hexToRgba('#fffaf3')),
          mixOklch(hexToRgba(pick), 0.3, hexToRgba('#1e1915')),
        ],
      ];
      for (const [mode, dAccent, dFill] of darkVariants) {
        const darkSurfaces = expandSurfaces(darkRoot, dFill);
        const darkTintBases = resolveTintBases(darkRoot, dFill);
        const dGlow: Rgba = [dAccent[0], dAccent[1], dAccent[2], darkGlowAlpha];
        const dFillHover = mixOklch(dFill, 0.93, [255, 255, 255, 1]);
        const dSubtle: Rgba = [dFill[0], dFill[1], dFill[2], 0.22];
        const dStrongSubtle: Rgba = [dFill[0], dFill[1], dFill[2], 0.3];

        expect(contrastRatio(darkOnAccent, dFill), `custom ${pick} (${mode}) dark fill`).toBeGreaterThanOrEqual(4.5);
        expect(contrastRatio(dFill, darkPaperTint), `custom ${pick} (${mode}) dark accent fill on paper tint`).toBeGreaterThanOrEqual(4.5);
        expect(contrastRatio(darkOnAccent, dFillHover), `custom ${pick} (${mode}) dark fill-hover`).toBeGreaterThanOrEqual(4.5);
        for (const [name, bg] of darkSurfaces) {
          expect(contrastRatio(dAccent, bg), `custom ${pick} (${mode}) dark on ${name}`).toBeGreaterThanOrEqual(4.5);
          expect(
            contrastRatio(composite(dGlow, bg), bg),
            `custom ${pick} (${mode}) dark focus-glow on ${name}`,
          ).toBeGreaterThanOrEqual(3);
        }
        for (const [name, base] of darkTintBases) {
          const subBg = composite(dSubtle, base);
          const strongBg = composite(dStrongSubtle, base);
          expect(contrastRatio(dAccent, subBg), `custom ${pick} (${mode}) dark subtle@${name}`).toBeGreaterThanOrEqual(4.5);
          expect(contrastRatio(dAccent, strongBg), `custom ${pick} (${mode}) dark strong-subtle@${name}`).toBeGreaterThanOrEqual(4.5);
          for (const [inkName, ink] of darkInks) {
            expect(contrastRatio(ink, subBg), `custom ${pick} (${mode}) dark ${inkName} on subtle@${name}`).toBeGreaterThanOrEqual(4.5);
          }
        }
      }
    }
  });

  it('keeps public/theme-init.js preset list in sync with ACCENT_PRESETS', async () => {
    const fs = await import('node:fs');
    const path = await import('node:path');
    const initJs = fs.readFileSync(
      path.resolve(process.cwd(), 'public/theme-init.js'),
      'utf8',
    );
    const nonDefaultIds = ACCENT_PRESETS.filter((p) => p.id !== DEFAULT_ACCENT).map((p) => p.id);
    for (const id of nonDefaultIds) {
      expect(initJs, `theme-init.js missing preset ${id}`).toContain(`'${id}'`);
    }
  });

  it('keeps busy spinner and top progress bar purely accent-derived', async () => {
    const fs = await import('node:fs');
    const path = await import('node:path');
    const studioCss = fs.readFileSync(
      path.resolve(process.cwd(), 'src/components/studio.module.css'),
      'utf8',
    );
    const busyRing = extractBlock(studioCss, '.busyMark::before');
    const progressThread = extractBlock(studioCss, '.progressThread');
    // extractBlock captures `--q-*` vars; also inspect raw rule text for both selectors.
    expect(Object.keys(busyRing)).toEqual([]);
    expect(Object.keys(progressThread)).toEqual([]);
    const busyRaw = /\.busyMark::before\s*\{([\s\S]*?)\n\}/.exec(studioCss)?.[1] ?? '';
    const progressRaw = /\.progressThread\s*\{([\s\S]*?)\n\}/.exec(studioCss)?.[1] ?? '';
    expect(busyRaw).toContain('--q-accent');
    expect(progressRaw).toContain('--q-accent');
  });
});
