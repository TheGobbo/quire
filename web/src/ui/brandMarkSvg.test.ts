import { readFileSync } from 'node:fs';
import { describe, expect, it } from 'vitest';
import {
  BRAND_MARK_PATHS,
  BRAND_PAPER,
  brandFaviconDataUrl,
  brandTileMullHex,
  brandTileSvg,
  cssColorToHex,
} from './brandMarkSvg';

const staticFavicon = readFileSync(new URL('../../public/favicon.svg', import.meta.url), 'utf8');

describe('Nip A tile builder', () => {
  it('matches the reference tile mull for Russet and stays in the tile hue', () => {
    // Reference value from the mark spec's colour tool (OKLCH mix, tile hue kept).
    expect(brandTileMullHex('#8b5a3c')).toBe('#c6a38f');
    expect(brandTileMullHex('#83291d')).toBe('#c78f85');
    expect(brandTileMullHex('#cc4343')).toBe('#e89d98');
    // Achromatic tile drops floating-point hue noise to match CSS color-mix(..., oklch(... none)).
    expect(brandTileMullHex('#808080')).toBe('#c1b2b6');
  });

  it('draws the mull darker than the verso paper it crosses for every tile', () => {
    const lum = (hex: string) =>
      [1, 3, 5].reduce((sum, i) => sum + Number.parseInt(hex.slice(i, i + 2), 16), 0);
    for (const tile of [
      '#cc4343',
      '#bc3231',
      '#368362',
      '#3f77bb',
      '#b74c90',
      '#ad6215',
      '#537a96',
      '#83291d',
      '#00ffff',
      '#000000',
    ]) {
      expect(lum(brandTileMullHex(tile)), tile).toBeLessThan(lum(BRAND_PAPER.verso));
    }
  });

  it('builds a deterministic data URL with the Nip A paths and the given tile', () => {
    const url = brandFaviconDataUrl('#1a2b3c');
    expect(url).toBe(brandFaviconDataUrl('#1a2b3c'));
    expect(url.startsWith('data:image/svg+xml,')).toBe(true);
    const svg = decodeURIComponent(url.slice('data:image/svg+xml,'.length));
    expect(svg).toBe(brandTileSvg('#1a2b3c'));
    expect(svg).toContain(`fill="#1a2b3c"`);
    for (const d of Object.values(BRAND_MARK_PATHS)) expect(svg).toContain(`d="${d}"`);
    expect(svg).toContain(`fill="${brandTileMullHex('#1a2b3c')}"`);
    expect(brandFaviconDataUrl('#1a2b3d')).not.toBe(url);
  });

  it('keeps the static favicon equal to the builder output for its tile', () => {
    const tile = /<rect [^>]*fill="(#[0-9a-f]{6})"/.exec(staticFavicon)?.[1];
    expect(tile).toBeDefined();
    const paths = (svg: string) => [...svg.matchAll(/<path d="([^"]+)" fill="([^"]+)"\/>/g)].map((m) => [m[1], m[2]]);
    expect(paths(staticFavicon)).toHaveLength(3);
    expect(paths(staticFavicon)).toEqual(paths(brandTileSvg(tile!)));
    expect(staticFavicon).toContain('rx="14"');
  });

  it('normalizes computed colours to hex and rejects unreadable ones', () => {
    expect(cssColorToHex('#83291D')).toBe('#83291d');
    expect(cssColorToHex('rgb(131, 41, 29)')).toBe('#83291d');
    expect(cssColorToHex('oklch(0.4171 0.1258 30.62)')).toBe('#83291d');
    expect(cssColorToHex('lab(50 20 -10)')).toBeNull();
    expect(cssColorToHex('var(--q-accent-fill)')).toBeNull();
  });
});
