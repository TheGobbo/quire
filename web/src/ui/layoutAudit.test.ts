import { readFileSync } from 'node:fs';
import { describe, expect, it } from 'vitest';
import { ACCENT_PRESETS, DEFAULT_ACCENT } from '@/theme/accents';
import {
  type CentringStyle,
  centreOffset,
  centringAxes,
  composite,
  containerName,
  contrastRatio,
  cutsItsContent,
  findNonScrollableClipIndex,
  groupContrastIssues,
  intersection,
  isDisabledParityTarget,
  isPointScrolledAway,
  isScrollableOverflow,
  parseCssColor,
  scrollsByDesign,
  topModalLayer,
} from './layoutAudit';

const tokensCss = readFileSync(new URL('../styles/tokens.css', import.meta.url), 'utf8');

type Rgba = [number, number, number, number];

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
  if (c1[3] === 0) return [c2[0], c2[1], c2[2], c2[3] * p2];
  const [L1, C1, H1, a1] = rgbaToOklch(c1);
  const [L2, C2, H2, a2] = rgbaToOklch(c2);
  const alpha = a1 * p1 + a2 * p2;
  const L = L1 * p1 + L2 * p2;
  const C = C1 * p1 + C2 * p2;
  let H: number;
  if (Number.isNaN(H1) && Number.isNaN(H2)) {
    H = 0;
  } else if (Number.isNaN(H1)) {
    H = H2;
  } else if (Number.isNaN(H2)) {
    H = H1;
  } else {
    let diff = H2 - H1;
    if (diff > 180) diff -= 360;
    if (diff < -180) diff += 360;
    H = (H1 + diff * p2 + 360) % 360;
  }
  return oklchToRgba(L, C, H, alpha);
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

function splitTopLevelCommas(expr: string): string[] {
  const parts: string[] = [];
  let depth = 0;
  let start = 0;
  for (let i = 0; i < expr.length; i += 1) {
    const ch = expr[i];
    if (ch === '(') depth += 1;
    else if (ch === ')') depth -= 1;
    else if (ch === ',' && depth === 0) {
      parts.push(expr.slice(start, i).trim());
      start = i + 1;
    }
  }
  parts.push(expr.slice(start).trim());
  return parts;
}

function oklabDistance(x: Rgba, y: Rgba): number {
  const [L1, a1, b1] = rgbaToOklab(x);
  const [L2, a2, b2] = rgbaToOklab(y);
  return Math.hypot(L1 - L2, a1 - a2, b1 - b2);
}

function resolveTokenColor(value: string, tokens: Record<string, string>, depth = 0): Rgba {
  if (depth > 10) throw new Error(`Cyclic token reference: ${value}`);
  const trimmed = value.trim();
  if (trimmed === 'transparent') return [0, 0, 0, 0];
  if (trimmed === 'black') return [0, 0, 0, 1];
  if (trimmed === 'white') return [255, 255, 255, 1];

  const varMatch = /^var\(\s*(--q-[a-z0-9-]+)(?:\s*,\s*([^)]+))?\s*\)$/.exec(trimmed);
  if (varMatch) {
    const target = tokens[varMatch[1]] ?? varMatch[2];
    if (!target) throw new Error(`Missing token ${varMatch[1]}`);
    return resolveTokenColor(target, tokens, depth + 1);
  }

  const relOklchMatch =
    /^oklch\(\s*from\s+(var\(--q-[a-z0-9-]+\)|#[0-9a-f]{3,6})\s+([0-9.]+)\s+min\(\s*c\s*,\s*([0-9.]+)\s*\)\s+h(?:\s*\/\s*([0-9.]+))?\s*\)$/i.exec(
      trimmed,
    );
  if (relOklchMatch) {
    const src = resolveTokenColor(relOklchMatch[1], tokens, depth + 1);
    const [, srcC, srcH] = rgbaToOklch(src);
    const targetL = Number(relOklchMatch[2]);
    const targetC = Math.min(srcC, Number(relOklchMatch[3]));
    const targetA = relOklchMatch[4] !== undefined ? Number(relOklchMatch[4]) : src[3];
    return oklchToRgba(targetL, targetC, srcH, targetA);
  }

  if (trimmed.startsWith('color-mix(') && trimmed.endsWith(')')) {
    const args = splitTopLevelCommas(trimmed.slice('color-mix('.length, -1));
    const spaceMatch = args.length === 3 ? /^in\s+(oklch|oklab|srgb)$/i.exec(args[0]) : null;
    if (spaceMatch) {
      const space = spaceMatch[1].toLowerCase();
      const firstPart = /^(.+?)\s+([0-9.]+)%$/.exec(args[1]);
      if (!firstPart) throw new Error(`Unsupported color-mix first arg: ${value}`);
      const c1 = resolveTokenColor(firstPart[1], tokens, depth + 1);
      const p1 = Number(firstPart[2]) / 100;
      const c2 = resolveTokenColor(args[2], tokens, depth + 1);
      if (space === 'srgb') {
        const p2 = 1 - p1;
        if (c2[3] === 0) return [c1[0], c1[1], c1[2], c1[3] * p1];
        if (c1[3] === 0) return [c2[0], c2[1], c2[2], c2[3] * p2];
        return [
          c1[0] * p1 + c2[0] * p2,
          c1[1] * p1 + c2[1] * p2,
          c1[2] * p1 + c2[2] * p2,
          c1[3] * p1 + c2[3] * p2,
        ];
      }
      if (space === 'oklab') return mixOklab(c1, p1, c2);
      return mixOklch(c1, p1, c2);
    }
  }

  const hex = /^#([0-9a-f]{3}|[0-9a-f]{6})$/i.exec(trimmed);
  if (hex) {
    const digits = hex[1];
    if (digits.length === 3) {
      return [
        Number.parseInt(digits[0] + digits[0], 16),
        Number.parseInt(digits[1] + digits[1], 16),
        Number.parseInt(digits[2] + digits[2], 16),
        1,
      ];
    }
    return [
      Number.parseInt(digits.slice(0, 2), 16),
      Number.parseInt(digits.slice(2, 4), 16),
      Number.parseInt(digits.slice(4, 6), 16),
      1,
    ];
  }
  const parsed = parseCssColor(trimmed);
  if (!parsed) throw new Error(`Unsupported token color syntax: ${value}`);
  return parsed;
}

function parseThemeTokens(css: string, selector: RegExp): Record<string, string> {
  const match = selector.exec(css);
  if (!match) throw new Error(`Could not find theme block matching ${selector}`);
  const tokens: Record<string, string> = {};
  for (const decl of match[1].matchAll(/(--q-[a-z0-9-]+)\s*:\s*([^;]+);/g)) {
    tokens[decl[1]] = decl[2].trim();
  }
  return tokens;
}

const RESTING_SURFACES = [
  '--q-bg-workbench',
  '--q-bg-chrome',
  '--q-bg-ribbon',
  '--q-bg-surface',
  '--q-bg-surface-subtle',
  '--q-bg-input',
  '--q-bg-card',
  '--q-warn-surface',
] as const;

const STATE_OVERLAYS = ['--q-bg-hover', '--q-bg-active'] as const;

// State overlays apply on room control surfaces; bench, cards, and warn banners never take state fills.
const STATE_OVERLAY_BASES = new Set<string>([
  '--q-bg-chrome',
  '--q-bg-ribbon',
  '--q-bg-surface',
  '--q-bg-surface-subtle',
  '--q-bg-input',
]);

// Semantic tints sit on resting room surfaces, never on the bench, cards, or state overlays.
const TINT_BASES = [
  '--q-bg-surface',
  '--q-bg-surface-subtle',
  '--q-bg-chrome',
  '--q-bg-ribbon',
] as const;

const INK_TOKENS = ['--q-ink-primary', '--q-ink-secondary', '--q-ink-muted'] as const;

const STATUS_TOKENS = ['--q-ok', '--q-warn', '--q-danger'] as const;

// Keep at least two just-noticeable differences between distinct inks. Only Forest and success
// share ink. Garnet's danger (0.041 in dark) is the closest distinct pair the presets ship.
const MIN_STATUS_ACCENT_DELTA_E = 0.04;

const SEMANTIC_TINTS = [
  ['--q-accent', ['--q-accent-subtle', '--q-accent-strong-subtle']],
  ['--q-ok', ['--q-ok-subtle']],
  ['--q-warn', ['--q-warn-subtle']],
  ['--q-danger', ['--q-danger-subtle']],
] as const;

describe('contrast math', () => {
  it('matches the WCAG reference ratios', () => {
    expect(contrastRatio([0, 0, 0, 1], [255, 255, 255, 1])).toBeCloseTo(21, 5);
    expect(contrastRatio([255, 255, 255, 1], [255, 255, 255, 1])).toBe(1);
    // #767676 is the lightest gray that passes 4.5:1 on white; #777777 fails it.
    expect(contrastRatio([0x76, 0x76, 0x76, 1], [255, 255, 255, 1])).toBeGreaterThanOrEqual(4.5);
    expect(contrastRatio([0x77, 0x77, 0x77, 1], [255, 255, 255, 1])).toBeLessThan(4.5);
  });

  it('reads sRGB, oklch, oklab, and color(srgb) syntaxes and rejects unsupported color spaces', () => {
    expect(parseCssColor('rgb(34, 29, 24)')).toEqual([34, 29, 24, 1]);
    expect(parseCssColor('rgba(24, 21, 18, 0.45)')).toEqual([24, 21, 18, 0.45]);
    expect(parseCssColor('rgb(34 29 24 / 0.5)')).toEqual([34, 29, 24, 0.5]);
    const oklch = parseCssColor('oklch(0.5 0.1 30 / 0.25)');
    expect(oklch).not.toBeNull();
    expect(oklch![3]).toBeCloseTo(0.25, 4);
    const oklab = parseCssColor('oklab(0.5 0.08 0.04 / 0.5)');
    expect(oklab).not.toBeNull();
    expect(oklab![3]).toBeCloseTo(0.5, 4);
    const srgb = parseCssColor('color(srgb 0.5 0.2 0.1 / 0.4)');
    expect(srgb).not.toBeNull();
    expect(srgb![0]).toBeCloseTo(127.5, 2);
    expect(srgb![3]).toBeCloseTo(0.4, 4);
    expect(parseCssColor('lab(50 20 -10)')).toBeNull();
  });

  it('composites a translucent layer onto an opaque one', () => {
    expect(composite([0, 0, 0, 0.5], [255, 255, 255, 1])).toEqual([127.5, 127.5, 127.5, 1]);
    expect(composite([10, 20, 30, 0], [1, 2, 3, 1])).toEqual([1, 2, 3, 1]);
  });
});

describe('finding helpers', () => {
  it('groups contrast findings by test id, colors, and threshold', () => {
    const base = { testId: 'status-bar', tag: 'span', text: 'a', required: 4.5, color: 'rgb(1, 1, 1)', background: 'rgb(9, 9, 9)' };
    const grouped = groupContrastIssues([
      { ...base, ratio: 3.1 },
      { ...base, text: 'b', ratio: 2.4 },
      { ...base, required: 3, ratio: 2.4 },
      { ...base, testId: 'top-bar', ratio: 3.1 },
    ]);
    expect(grouped).toEqual([
      { ...base, ratio: 2.4, count: 2 },
      { ...base, required: 3, ratio: 2.4, count: 1 },
      { ...base, testId: 'top-bar', ratio: 3.1, count: 1 },
    ]);
  });

  it('scopes occlusion to the last visible modal layer, so a lightbox hides the dialog behind it', () => {
    const dialog = { slot: 'dialog', visible: true };
    const lightbox = { slot: 'lightbox', visible: true };
    const isShown = (layer: { visible: boolean }) => layer.visible;
    expect(topModalLayer([dialog, lightbox], isShown)).toBe(lightbox);
    expect(topModalLayer([dialog, { ...lightbox, visible: false }], isShown)).toBe(dialog);
    expect(topModalLayer([dialog], isShown)).toBe(dialog);
    expect(topModalLayer([], isShown)).toBeUndefined();
  });

  it('measures box intersections and ignores boxes that only touch', () => {
    const box = (left: number, top: number, right: number, bottom: number) => ({ left, top, right, bottom });
    expect(intersection(box(0, 0, 10, 10), box(6, 2, 20, 8))).toEqual({ ...box(6, 2, 10, 8), width: 4, height: 6 });
    expect(intersection(box(0, 0, 10, 10), box(10, 0, 20, 10))).toBeNull();
    expect(intersection(box(0, 0, 10, 10), box(20, 20, 30, 30))).toBeNull();
  });
});

describe('semantic token contrast invariants (WCAG AA >= 4.5:1)', () => {
  const blockTokens = (selector: string) => {
    const escaped = selector.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
    return parseThemeTokens(tokensCss, new RegExp(`^${escaped}\\s*\\{([\\s\\S]*?)\\n\\}`, 'm'));
  };
  const rootTokens = blockTokens(':root');
  const darkRootTokens = blockTokens(`:root[data-theme='dark']`);
  // Cascade: light presets override :root, the dark root overrides both, dark presets win last.
  const themes = ACCENT_PRESETS.flatMap((preset) => {
    const isDefault = preset.id === DEFAULT_ACCENT;
    const light = {
      ...rootTokens,
      ...(isDefault ? {} : blockTokens(`:root:where([data-accent='${preset.id}'])`)),
    };
    const dark = {
      ...light,
      ...darkRootTokens,
      ...(isDefault ? {} : blockTokens(`:root[data-theme='dark']:where([data-accent='${preset.id}'])`)),
    };
    return [
      [`${preset.id} light`, light, rootTokens, preset.id],
      [`${preset.id} dark`, dark, darkRootTokens, preset.id],
    ] as const;
  });

  for (const [themeName, tokens, base, presetId] of themes) {
    const color = (name: string): Rgba => {
      const raw = tokens[name];
      expect(raw, `${themeName}: missing token ${name}`).toBeDefined();
      return resolveTokenColor(raw, tokens);
    };

    const surfacePairs = (): Array<readonly [string, Rgba]> => {
      const resting = RESTING_SURFACES.map((surface) => [surface, color(surface)] as const);
      const composited: Array<readonly [string, Rgba]> = [];
      for (const overlayName of STATE_OVERLAYS) {
        const overlay = color(overlayName);
        for (const [baseName, baseColor] of resting) {
          if (!STATE_OVERLAY_BASES.has(baseName)) continue;
          composited.push([`${overlayName}@${baseName}`, composite(overlay, baseColor)] as const);
        }
      }
      return [...resting, ...composited];
    };

    it(`${themeName} ink tokens clear 4.5:1 on every resting surface, state overlay, and selected accent-tinted row`, () => {
      const surfaces = surfacePairs();
      for (const ink of INK_TOKENS) {
        const fg = color(ink);
        for (const [surfaceName, bg] of surfaces) {
          const ratio = contrastRatio(fg, bg);
          expect(ratio, `${themeName}: ${ink} (${tokens[ink]}) on ${surfaceName}`).toBeGreaterThanOrEqual(4.5);
        }
        for (const base of ['--q-bg-surface', '--q-bg-surface-subtle', '--q-bg-chrome', '--q-bg-workbench'] as const) {
          const tinted = composite(color('--q-accent-subtle'), color(base));
          const ratio = contrastRatio(fg, tinted);
          expect(
            ratio,
            `${themeName}: ${ink} (${tokens[ink]}) on --q-accent-subtle over ${base}`,
          ).toBeGreaterThanOrEqual(4.5);
        }
      }
    });

    it(`${themeName} filled control labels clear 4.5:1`, () => {
      const onAccent = color('--q-ink-on-accent');
      const fillLit = color('--q-fill-lit');
      const fillShade = color('--q-fill-shade');
      for (const fill of [
        '--q-accent-fill',
        '--q-accent-fill-hover',
        '--q-accent-fill-active',
        '--q-danger-fill',
        '--q-danger-fill-hover',
        '--q-danger-fill-active',
      ] as const) {
        const bg = color(fill);
        expect(
          contrastRatio(onAccent, bg),
          `${themeName}: --q-ink-on-accent on ${fill} (${tokens[fill]})`,
        ).toBeGreaterThanOrEqual(4.5);
        if (fill.startsWith('--q-accent-fill')) {
          expect(
            contrastRatio(onAccent, composite(fillLit, bg)),
            `${themeName}: --q-ink-on-accent on ${fill} top gradient stop`,
          ).toBeGreaterThanOrEqual(4.5);
          expect(
            contrastRatio(onAccent, composite(fillShade, bg)),
            `${themeName}: --q-ink-on-accent on ${fill} foot gradient stop`,
          ).toBeGreaterThanOrEqual(4.5);
        }
      }
      const paperRatio = contrastRatio(color('--q-ink-on-paper-muted'), color('--q-bg-paper'));
      expect(
        paperRatio,
        `${themeName}: --q-ink-on-paper-muted on --q-bg-paper`,
      ).toBeGreaterThanOrEqual(4.5);
    });

    it(`${themeName} semantic foregrounds clear 4.5:1 on resting, state-overlay, subtle-tinted, and stacked-tint surfaces`, () => {
      const surfaces = surfacePairs();
      for (const [fgName, tints] of SEMANTIC_TINTS) {
        const fg = color(fgName);
        for (const [surfaceName, bg] of surfaces) {
          const ratio = contrastRatio(fg, bg);
          expect(ratio, `${themeName}: ${fgName} (${tokens[fgName]}) on ${surfaceName}`).toBeGreaterThanOrEqual(4.5);
        }
        for (const tint of tints) {
          for (const base of TINT_BASES) {
            const bg = composite(color(tint), color(base));
            const ratio = contrastRatio(fg, bg);
            expect(
              ratio,
              `${themeName}: ${fgName} (${tokens[fgName]}) on ${tint} over ${base}`,
            ).toBeGreaterThanOrEqual(4.5);
          }
          // Badges seated inside selected rows stack their tint over --q-accent-subtle.
          for (const base of ['--q-bg-surface', '--q-bg-chrome'] as const) {
            const selected = composite(color('--q-accent-subtle'), color(base));
            const stacked = composite(color(tint), selected);
            const ratio = contrastRatio(fg, stacked);
            expect(
              ratio,
              `${themeName}: ${fgName} (${tokens[fgName]}) on ${tint} over --q-accent-subtle over ${base}`,
            ).toBeGreaterThanOrEqual(4.5);
          }
        }
      }
    });

    it(`${themeName} keeps success in Forest ink and all other status and accent pairs distinct`, () => {
      expect(color('--q-ok')).toEqual(resolveTokenColor(base['--q-accent'], base));
      for (const status of STATUS_TOKENS) {
        if (status === '--q-ok' && presetId === 'forest') continue;
        const distance = oklabDistance(color(status), color('--q-accent'));
        expect(distance, `${themeName}: ${status} (${tokens[status]}) vs --q-accent`).toBeGreaterThanOrEqual(
          MIN_STATUS_ACCENT_DELTA_E,
        );
      }
    });

    it(`${themeName} non-printing guides and preview accent ink clear contrast on paper and workbench`, () => {
      const onPaper = contrastRatio(color('--q-guide-nonprint'), color('--q-bg-paper'));
      expect(onPaper, `${themeName}: --q-guide-nonprint on --q-bg-paper`).toBeGreaterThanOrEqual(3);
      // Guide tags (`dgTagGuide`) are words drawn in guide ink on --q-paper-tint.
      const onPaperTint = contrastRatio(color('--q-guide-nonprint'), color('--q-paper-tint'));
      expect(onPaperTint, `${themeName}: --q-guide-nonprint on --q-paper-tint`).toBeGreaterThanOrEqual(4.5);
      // ImposePreview draws page-1 and linked numerals in the paper accent on --q-paper-tint.
      const accentOnPaperTint = contrastRatio(color('--q-figure-accent'), color('--q-paper-tint'));
      expect(accentOnPaperTint, `${themeName}: --q-figure-accent on --q-paper-tint`).toBeGreaterThanOrEqual(4.5);
      const onBench = contrastRatio(color('--q-guide-nonprint-bench'), color('--q-bg-workbench'));
      expect(onBench, `${themeName}: --q-guide-nonprint-bench on --q-bg-workbench`).toBeGreaterThanOrEqual(3);
    });

    // auditLayout() skips SVG text, so this guards the preview's muted page numbers on paper tint.
    it(`${themeName} muted paper ink clears 4.5:1 on paper and paper tint`, () => {
      const muted = color('--q-paper-ink-muted');
      const onPaper = contrastRatio(muted, color('--q-bg-paper'));
      expect(onPaper, `${themeName}: --q-paper-ink-muted on --q-bg-paper`).toBeGreaterThanOrEqual(4.5);
      const onTint = contrastRatio(muted, color('--q-paper-tint'));
      expect(onTint, `${themeName}: --q-paper-ink-muted on --q-paper-tint`).toBeGreaterThanOrEqual(4.5);
    });

    it(`${themeName} preserves primary > secondary > muted contrast hierarchy on --q-bg-surface`, () => {
      const surface = color('--q-bg-surface');
      const primary = contrastRatio(color('--q-ink-primary'), surface);
      const secondary = contrastRatio(color('--q-ink-secondary'), surface);
      const muted = contrastRatio(color('--q-ink-muted'), surface);
      expect(primary).toBeGreaterThan(secondary);
      expect(secondary).toBeGreaterThan(muted);
    });

    it(`${themeName} keeps paper uniform and brightest, Pool: Picked bench contrast, and Ring focus + Ring target contrast`, () => {
      expect(tokens['--q-bg-paper']).toBe('#f7f2e7');
      expect(tokens['--q-paper-filter']).toBe('none');
      expect(tokens['--q-paper-halo']).toBe('0 0 0 0 transparent');
      expect(tokens['--q-target-ring']).toBe('var(--q-accent)');

      // Focus: every focus mark drawn on a surface is the accent (the ring, the ring outside a
      // filled button, and the field line inside its border), so the accent's own per-preset
      // contrast ratchet holds them all; each clears >= 3:1 WCAG AA UI contrast on every resting
      // surface. The ring stands apart from an accent fill by its gap (offset > 0) outside and its
      // light ink inside.
      const ACCENT_FOCUS_MARKS = ['--q-focus-ring', '--q-focus-ring-on-fill', '--q-border-focus'] as const;
      for (const mark of ACCENT_FOCUS_MARKS) {
        expect(tokens[mark], `${themeName}: ${mark}`).toBe('var(--q-accent)');
        for (const surface of RESTING_SURFACES) {
          expect(
            contrastRatio(color(mark), color(surface)),
            `${themeName}: ${mark} on ${surface}`,
          ).toBeGreaterThanOrEqual(3);
        }
      }
      expect(tokens['--q-focus-shadow-field']).toContain('var(--q-border-focus)');
      expect(parseFloat(tokens['--q-focus-offset-mark'])).toBeGreaterThan(0);
      expect(parseFloat(tokens['--q-focus-offset-on-fill'])).toBeGreaterThan(0);
      const focusRingOnFill = color('--q-focus-ring-on-fill-inset');
      for (const fill of ['--q-accent-fill', '--q-danger-fill'] as const) {
        expect(
          contrastRatio(focusRingOnFill, color(fill)),
          `${themeName}: --q-focus-ring-on-fill-inset on ${fill}`,
        ).toBeGreaterThanOrEqual(3);
      }

      // Tutorial target: Ring uses --q-accent and clears >= 3:1 on every resting surface.
      const targetRing = color('--q-target-ring');
      for (const surface of RESTING_SURFACES) {
        expect(
          contrastRatio(targetRing, color(surface)),
          `${themeName}: --q-target-ring on ${surface}`,
        ).toBeGreaterThanOrEqual(3);
      }

      // Pool: Picked bench stops (--q-pool-lit, --q-pool-edge) preserve ink and guide contrast.
      const bench = color('--q-bg-workbench');
      const poolLit = composite(color('--q-pool-lit'), bench);
      const poolEdge = composite(color('--q-pool-edge'), bench);
      for (const [label, bg] of [
        ['pool-lit', poolLit],
        ['pool-edge', poolEdge],
      ] as const) {
        for (const ink of INK_TOKENS) {
          expect(
            contrastRatio(color(ink), bg),
            `${themeName}: ${ink} on bench ${label}`,
          ).toBeGreaterThanOrEqual(4.5);
        }
        expect(
          contrastRatio(color('--q-guide-nonprint-bench'), bg),
          `${themeName}: --q-guide-nonprint-bench on bench ${label}`,
        ).toBeGreaterThanOrEqual(3);
      }

      if (themeName.endsWith('light')) {
        const paper = color('--q-bg-paper');
        const white: Rgba = [255, 255, 255, 1];
        const paperRatioToWhite = contrastRatio(paper, white);
        for (const surface of RESTING_SURFACES) {
          expect(
            contrastRatio(color(surface), white),
            `${themeName}: ${surface} must not be lighter than --q-bg-paper`,
          ).toBeGreaterThan(paperRatioToWhite);
        }
      }
    });
  }
});

describe('isPointScrolledAway', () => {
  const pane = { left: 0, top: 100, right: 400, bottom: 500 };

  it('identifies scrollable overflow keywords only', () => {
    expect(isScrollableOverflow('auto')).toBe(true);
    expect(isScrollableOverflow('scroll')).toBe(true);
    expect(isScrollableOverflow('hidden')).toBe(false);
    expect(isScrollableOverflow('clip')).toBe(false);
    expect(isScrollableOverflow('visible')).toBe(false);
  });

  it('marks points outside a scrollable axis as scrolled away', () => {
    expect(isPointScrolledAway(200, 540, [{ rect: pane, overflowX: 'hidden', overflowY: 'auto' }])).toBe(true);
    expect(isPointScrolledAway(420, 300, [{ rect: pane, overflowX: 'auto', overflowY: 'hidden' }])).toBe(true);
    expect(isPointScrolledAway(200, 300, [{ rect: pane, overflowX: 'auto', overflowY: 'auto' }])).toBe(false);
  });

  it('does NOT hide points pushed past non-scrollable hidden or clip boxes', () => {
    // A control clipped past a fixed workspaceBody (overflow: clip) is unreachable, not scrolled away.
    expect(isPointScrolledAway(200, 540, [{ rect: pane, overflowX: 'clip', overflowY: 'clip' }])).toBe(false);
    expect(isPointScrolledAway(200, 540, [{ rect: pane, overflowX: 'hidden', overflowY: 'hidden' }])).toBe(false);
    // Horizontal scroller does not excuse vertical overflow past a clipped Y axis.
    expect(isPointScrolledAway(200, 540, [{ rect: pane, overflowX: 'auto', overflowY: 'clip' }])).toBe(false);
  });
});

describe('findNonScrollableClipIndex', () => {
  const outer = { left: 0, top: 0, right: 600, bottom: 500 };
  const bar = { left: 0, top: 0, right: 320, bottom: 44 };

  it('detects controls clipped past non-scrollable hidden or clip boxes', () => {
    expect(findNonScrollableClipIndex(350, 20, [{ rect: bar, overflowX: 'hidden', overflowY: 'hidden' }])).toBe(0);
    expect(findNonScrollableClipIndex(160, 56, [{ rect: bar, overflowX: 'clip', overflowY: 'clip' }])).toBe(0);
    expect(
      findNonScrollableClipIndex(160, 56, [
        { rect: outer, overflowX: 'hidden', overflowY: 'hidden' },
        { rect: bar, overflowX: 'hidden', overflowY: 'hidden' },
      ]),
    ).toBe(1);
  });

  it('ignores controls inside clip boxes or clipped only along a scrollable axis', () => {
    expect(findNonScrollableClipIndex(160, 22, [{ rect: bar, overflowX: 'hidden', overflowY: 'hidden' }])).toBe(-1);
    expect(findNonScrollableClipIndex(350, 22, [{ rect: bar, overflowX: 'auto', overflowY: 'hidden' }])).toBe(-1);
    expect(findNonScrollableClipIndex(160, 56, [{ rect: bar, overflowX: 'hidden', overflowY: 'auto' }])).toBe(-1);
  });
});

describe('centring a control declares', () => {
  const style = (over: Partial<CentringStyle>): CentringStyle => ({
    display: 'block',
    flexDirection: 'row',
    justifyContent: 'normal',
    justifyItems: 'normal',
    alignItems: 'normal',
    alignContent: 'normal',
    textAlign: 'start',
    ...over,
  });
  const axes = (over: Partial<CentringStyle>, nativeButton = false) => centringAxes(style(over), nativeButton);

  it('reads a row flex box from justify-content across and align-items down', () => {
    expect(axes({ display: 'inline-flex', justifyContent: 'center', alignItems: 'center' })).toEqual({
      x: true,
      y: true,
    });
    expect(axes({ display: 'flex', justifyContent: 'flex-start', alignItems: 'center' })).toEqual({ x: false, y: true });
    expect(axes({ display: 'flex', justifyContent: 'safe center' })).toEqual({ x: true, y: false });
  });

  it('swaps the axes for a column flex box', () => {
    const column = { display: 'flex', flexDirection: 'column', justifyContent: 'center', alignItems: 'stretch' };
    expect(axes(column)).toEqual({ x: false, y: true });
    expect(axes({ display: 'flex', flexDirection: 'column-reverse', alignItems: 'center' })).toEqual({ x: true, y: false });
  });

  it('reads a grid from its content or item alignment', () => {
    expect(axes({ display: 'grid', justifyItems: 'center', alignContent: 'center' })).toEqual({ x: true, y: true });
    expect(axes({ display: 'inline-grid' }, true)).toEqual({ x: false, y: false });
  });

  it('centres a block across by text-align, and down only in a native button', () => {
    expect(axes({ textAlign: 'center' }, true)).toEqual({ x: true, y: true });
    expect(axes({ textAlign: 'center' })).toEqual({ x: true, y: false });
    expect(axes({})).toEqual({ x: false, y: false });
  });
});

describe('offset of visible content from the centre of its control', () => {
  const frame = { left: 0, top: 0, right: 100, bottom: 30 };

  it('is zero for content centred as one group', () => {
    const icon = { left: 30, top: 7, right: 46, bottom: 23 };
    const label = { left: 52, top: 8, right: 70, bottom: 22 };
    expect(centreOffset(frame, [icon, label])).toEqual({ dx: 0, dy: 0 });
  });

  it('measures a label pushed right by an empty slot before it', () => {
    // A 14px slot and a 7px gap before a 30px label: the flex group is centred, the label is not.
    const label = { left: 45.5, top: 8, right: 75.5, bottom: 22 };
    expect(centreOffset(frame, [label])).toEqual({ dx: 10.5, dy: 0 });
  });

  it('measures a label that rides high', () => {
    expect(centreOffset(frame, [{ left: 35, top: 2, right: 65, bottom: 16 }])).toEqual({ dx: 0, dy: -6 });
  });

  it('has nothing to measure in an empty control', () => {
    expect(centreOffset(frame, [])).toBeNull();
  });
});

describe('a label cut inside its control', () => {
  it('is a box that hides its overflow and holds more than it shows', () => {
    expect(cutsItsContent('hidden', 29, 25)).toBe(true);
    expect(cutsItsContent('clip', 49, 44)).toBe(true);
  });

  it('allows the 1px that rounding scrollWidth and clientWidth apart can leave', () => {
    expect(cutsItsContent('hidden', 26, 25)).toBe(false);
  });

  it('does not count a box that shows its overflow or scrolls it', () => {
    expect(cutsItsContent('visible', 60, 25)).toBe(false);
    expect(cutsItsContent('auto', 60, 25)).toBe(false);
    expect(cutsItsContent('scroll', 60, 25)).toBe(false);
  });
});

describe('a ribbon track, which scrolls by design', () => {
  it('is not an overflow by what it is, with no input from the arrows that may not have rendered yet', () => {
    expect(scrollsByDesign('ribbon-track')).toBe(true);
  });

  it('covers only the ribbon track, not its toolbar, a tab list or a plain box', () => {
    expect(scrollsByDesign('ribbon-toolbar')).toBe(false);
    expect(scrollsByDesign('tabs-list')).toBe(false);
    expect(scrollsByDesign(undefined)).toBe(false);
  });
});

describe('disabled parity target scope and container naming', () => {
  const fakeEl = (
    tagName: string,
    opts: { role?: string; testId?: string; slot?: string; classes?: string[]; id?: string } = {},
  ): HTMLElement => {
    const tag = tagName.toLowerCase();
    const role = opts.role ?? null;
    const dataset: Record<string, string> = {};
    if (opts.testId) dataset.testid = opts.testId;
    if (opts.slot) dataset.qSlot = opts.slot;
    return {
      tagName: tag.toUpperCase(),
      id: opts.id ?? '',
      classList: opts.classes ?? [],
      dataset,
      hasAttribute: (name: string) =>
        (name === 'role' && role !== null) ||
        (name === 'data-testid' && Boolean(opts.testId)) ||
        (name === 'data-q-slot' && Boolean(opts.slot)),
      getAttribute: (name: string) => {
        if (name === 'role') return role;
        if (name === 'data-testid') return opts.testId ?? null;
        if (name === 'data-q-slot') return opts.slot ?? null;
        return null;
      },
      matches: (selector: string) =>
        selector
          .split(',')
          .map((s) => s.trim())
          .some((part) => {
            if (part === tag) return true;
            const roleMatch = /^\[role="([^"]+)"\]$/.exec(part);
            return Boolean(roleMatch && roleMatch[1] === role);
          }),
    } as unknown as HTMLElement;
  };

  it('scopes disabled parity checks to interactive controls and skips non-control wrappers', () => {
    expect(isDisabledParityTarget(fakeEl('button'))).toBe(true);
    expect(isDisabledParityTarget(fakeEl('input'))).toBe(true);
    expect(isDisabledParityTarget(fakeEl('select'))).toBe(true);
    expect(isDisabledParityTarget(fakeEl('div', { role: 'switch' }))).toBe(true);
    expect(isDisabledParityTarget(fakeEl('div', { role: 'combobox' }))).toBe(true);
    expect(isDisabledParityTarget(fakeEl('div', { testId: 'book-opt-group-label' }))).toBe(false);
    expect(isDisabledParityTarget(fakeEl('div', { role: 'group' }))).toBe(false);
    expect(isDisabledParityTarget(fakeEl('section'))).toBe(false);
  });

  it('names containers from data-q-slot before falling back to hashed CSS module classes', () => {
    expect(
      containerName(fakeEl('div', { slot: 'options-scroll', classes: ['_optScroll_x9a12'] })),
    ).toBe('options-scroll');
    expect(
      containerName(fakeEl('div', { testId: 'book-options-preview', slot: 'options-scroll' })),
    ).toBe('book-options-preview');
    expect(containerName(fakeEl('div', { classes: ['_plainBox_123'] }))).toBe('_plainBox_123');
  });
});
