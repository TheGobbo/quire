import { oklchToRgba, parseCssColor, rgbaToOklch } from './layoutAudit';

/**
 * Nip A, the Quire mark: an open folio with one nipped mull over the fold. The strings match the
 * owner-approved mark byte for byte (viewBox `0 0 64 64`; the unboxed glyph crops to `8 8 48 48`).
 */
export const BRAND_MARK_PATHS = {
  recto: 'M10 15 30 21V49L10 43Z',
  verso: 'M54 15 34 21V49L54 43Z',
  mull: 'M24 22.2 27 20.1 30 21H34L37 20.1 40 22.2V44.2L37 48.1 34 49H30L27 48.1 24 44.2Z',
} as const;

export const BRAND_PAPER = { recto: '#fff9f0', verso: '#eadfcb' } as const;
export const BRAND_TILE_RADIUS = 14;
/** Share of the tile colour in the tile mull; the rest is verso paper. */
const BRAND_TILE_MULL_SHARE = 0.42;

type Rgba = [number, number, number, number];

const HEX6_RE = /^#[0-9a-f]{6}$/i;

function hexToRgba(hex: string): Rgba {
  const h = hex.slice(1);
  return [
    Number.parseInt(h.slice(0, 2), 16),
    Number.parseInt(h.slice(2, 4), 16),
    Number.parseInt(h.slice(4, 6), 16),
    1,
  ];
}

function rgbaToHex(rgba: Rgba): string {
  return `#${rgba
    .slice(0, 3)
    .map((v) => Math.round(Math.max(0, Math.min(255, v))).toString(16).padStart(2, '0'))
    .join('')}`;
}

/** Normalizes a computed CSS colour (`#rrggbb`, `rgb()`, `oklch()`, ...) to `#rrggbb`, or `null`. */
export function cssColorToHex(value: string): string | null {
  const trimmed = value.trim();
  if (HEX6_RE.test(trimmed)) return trimmed.toLowerCase();
  const rgba = parseCssColor(trimmed);
  return rgba ? rgbaToHex(rgba) : null;
}

/**
 * Tile mull: the tile mixed toward verso paper in OKLCH, keeping the tile's hue so the mull stays
 * the same cloth. A data URL cannot read CSS variables, so the favicon needs it as a hex value.
 */
export function brandTileMullHex(tileHex: string): string {
  const p = BRAND_TILE_MULL_SHARE;
  const [tL, tC, tH] = rgbaToOklch(hexToRgba(tileHex));
  const [vL, vC] = rgbaToOklch(hexToRgba(BRAND_PAPER.verso));
  const hue = tC < 1e-4 ? 0 : tH;
  return rgbaToHex(oklchToRgba(tL * p + vL * (1 - p), tC * p + vC * (1 - p), hue, 1));
}

/** The Nip A tile as standalone SVG markup with literal hex fills. */
export function brandTileSvg(tileHex: string): string {
  const { recto, verso, mull } = BRAND_MARK_PATHS;
  return (
    '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64">' +
    `<rect width="64" height="64" rx="${BRAND_TILE_RADIUS}" fill="${tileHex}"/>` +
    `<path d="${recto}" fill="${BRAND_PAPER.recto}"/>` +
    `<path d="${verso}" fill="${BRAND_PAPER.verso}"/>` +
    `<path d="${mull}" fill="${brandTileMullHex(tileHex)}"/>` +
    '</svg>'
  );
}

export function brandFaviconDataUrl(tileHex: string): string {
  return `data:image/svg+xml,${encodeURIComponent(brandTileSvg(tileHex))}`;
}
