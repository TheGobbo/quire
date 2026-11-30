import { readFileSync } from 'node:fs';
import { describe, expect, it } from 'vitest';
import { composite, contrastRatio, groupContrastIssues, intersection, parseCssColor } from './layoutAudit';

const tokensCss = readFileSync(new URL('../styles/tokens.css', import.meta.url), 'utf8');

type Rgba = [number, number, number, number];

function parseTokenColor(value: string): Rgba {
  const trimmed = value.trim();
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

const OPAQUE_SURFACES = [
  '--q-bg-workbench',
  '--q-bg-chrome',
  '--q-bg-ribbon',
  '--q-bg-surface',
  '--q-bg-surface-subtle',
  '--q-bg-hover',
  '--q-bg-active',
  '--q-bg-input',
  '--q-warn-surface',
] as const;

const TINT_BASES = [
  '--q-bg-surface',
  '--q-bg-surface-subtle',
  '--q-bg-chrome',
  '--q-bg-workbench',
  '--q-bg-hover',
  '--q-bg-active',
] as const;

const INK_TOKENS = ['--q-ink-primary', '--q-ink-secondary', '--q-ink-muted'] as const;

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

  it('reads both computed-style color syntaxes and rejects other color spaces', () => {
    expect(parseCssColor('rgb(34, 29, 24)')).toEqual([34, 29, 24, 1]);
    expect(parseCssColor('rgba(24, 21, 18, 0.45)')).toEqual([24, 21, 18, 0.45]);
    expect(parseCssColor('rgb(34 29 24 / 0.5)')).toEqual([34, 29, 24, 0.5]);
    expect(parseCssColor('oklch(0.5 0.1 30)')).toBeNull();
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

  it('measures box intersections and ignores boxes that only touch', () => {
    const box = (left: number, top: number, right: number, bottom: number) => ({ left, top, right, bottom });
    expect(intersection(box(0, 0, 10, 10), box(6, 2, 20, 8))).toEqual({ ...box(6, 2, 10, 8), width: 4, height: 6 });
    expect(intersection(box(0, 0, 10, 10), box(10, 0, 20, 10))).toBeNull();
    expect(intersection(box(0, 0, 10, 10), box(20, 20, 30, 30))).toBeNull();
  });
});

describe('semantic token contrast invariants (WCAG AA >= 4.5:1)', () => {
  const themes = [
    ['light', parseThemeTokens(tokensCss, /:root,\s*:root\[data-theme='light'\]\s*\{([\s\S]*?)\n\}/)],
    ['dark', parseThemeTokens(tokensCss, /:root\[data-theme='dark'\]\s*\{([\s\S]*?)\n\}/)],
  ] as const;

  for (const [themeName, tokens] of themes) {
    const color = (name: string): Rgba => {
      const raw = tokens[name];
      expect(raw, `${themeName}: missing token ${name}`).toBeDefined();
      return parseTokenColor(raw);
    };

    it(`${themeName} ink tokens clear 4.5:1 on every opaque surface and selected accent-tinted row`, () => {
      for (const ink of INK_TOKENS) {
        const fg = color(ink);
        for (const surface of OPAQUE_SURFACES) {
          const ratio = contrastRatio(fg, color(surface));
          expect(ratio, `${themeName}: ${ink} (${tokens[ink]}) on ${surface} (${tokens[surface]})`).toBeGreaterThanOrEqual(4.5);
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
      for (const fill of ['--q-accent-fill', '--q-accent-fill-hover', '--q-danger-fill'] as const) {
        const ratio = contrastRatio(onAccent, color(fill));
        expect(ratio, `${themeName}: --q-ink-on-accent on ${fill} (${tokens[fill]})`).toBeGreaterThanOrEqual(4.5);
      }
      const paperRatio = contrastRatio(color('--q-ink-on-paper-muted'), color('--q-bg-paper'));
      expect(
        paperRatio,
        `${themeName}: --q-ink-on-paper-muted on --q-bg-paper`,
      ).toBeGreaterThanOrEqual(4.5);
    });

    it(`${themeName} semantic foregrounds clear 4.5:1 on opaque, subtle-tinted, and stacked-tint surfaces`, () => {
      for (const [fgName, tints] of SEMANTIC_TINTS) {
        const fg = color(fgName);
        for (const surface of OPAQUE_SURFACES) {
          const ratio = contrastRatio(fg, color(surface));
          expect(ratio, `${themeName}: ${fgName} (${tokens[fgName]}) on ${surface}`).toBeGreaterThanOrEqual(4.5);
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

    it(`${themeName} preserves primary > secondary > muted contrast hierarchy on --q-bg-surface`, () => {
      const surface = color('--q-bg-surface');
      const primary = contrastRatio(color('--q-ink-primary'), surface);
      const secondary = contrastRatio(color('--q-ink-secondary'), surface);
      const muted = contrastRatio(color('--q-ink-muted'), surface);
      expect(primary).toBeGreaterThan(secondary);
      expect(secondary).toBeGreaterThan(muted);
    });
  }
});
