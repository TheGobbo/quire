import { BRAND_MARK_PATHS, BRAND_PAPER, BRAND_TILE_RADIUS } from './brandMarkSvg';
import styles from './buttons.module.css';

export interface BrandMarkProps {
  /** `tile`: the mark on a bookcloth tile. `glyph`: the unboxed mark in accent ink. */
  variant: 'tile' | 'glyph';
  size?: number;
  className?: string;
  /** Accessible name. Without one the mark is decorative and hidden from assistive tech. */
  title?: string;
  testId?: string;
}

/** The Quire mark, Nip A. Its colours follow the live UI accent in both themes. */
export function BrandMark({ variant, size = 18, className, title, testId }: BrandMarkProps) {
  const glyph = variant === 'glyph';
  const a11y = title ? { role: 'img', 'aria-label': title } : { 'aria-hidden': true, focusable: false };
  return (
    <svg
      xmlns="http://www.w3.org/2000/svg"
      viewBox={glyph ? '8 8 48 48' : '0 0 64 64'}
      width={size}
      height={size}
      className={[glyph ? styles.brandGlyph : undefined, className].filter(Boolean).join(' ') || undefined}
      data-testid={testId}
      data-brand-variant={variant}
      {...a11y}
    >
      {glyph ? (
        <>
          <path d={BRAND_MARK_PATHS.recto} fill="currentColor" />
          <path d={BRAND_MARK_PATHS.verso} fill="currentColor" fillOpacity={0.72} />
          <path d={BRAND_MARK_PATHS.mull} className={styles.brandGlyphMull} />
        </>
      ) : (
        <>
          <rect width="64" height="64" rx={BRAND_TILE_RADIUS} className={styles.brandTile} />
          <path d={BRAND_MARK_PATHS.recto} fill={BRAND_PAPER.recto} />
          <path d={BRAND_MARK_PATHS.verso} fill={BRAND_PAPER.verso} />
          <path d={BRAND_MARK_PATHS.mull} className={styles.brandTileMull} />
        </>
      )}
    </svg>
  );
}
