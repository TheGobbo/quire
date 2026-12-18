import type { CSSProperties, ReactNode } from 'react';
import type { MarkBox, PlacedCellGeometry, SheetGeometry } from '@/client/types';
import studioStyles from '@/components/studio.module.css';
import { useI18n } from '@/i18n';
import { findPreviewLink } from '@/ui';
import styles from '@/ui/options/options.module.css';

export type ImposePreviewTab = 'signatures' | 'sheet' | 'duplex' | 'creep';
export type ImposePreviewSide = 'front' | 'back';
/** One printed face of a signature's sheet: the outermost or the innermost sheet, front or back. */
export interface ImposeSheetFace {
  inner: boolean;
  side: ImposePreviewSide;
}
/**
 * A form field and the figure parts that show its effect: hovering either accents those parts, and
 * clicking a part takes the user to its field.
 */
export type ImposePreviewLink =
  | 'sheet'
  | 'sheetMargin'
  | 'cells'
  | 'creep'
  | 'center'
  | 'registration'
  | 'flip'
  | 'printer'
  | 'format'
  | 'gathering'
  | 'foldMarks'
  | 'trimMarks'
  | 'collation'
  | 'spineTicks'
  | 'sewing';

export const IMPOSE_PREVIEW_LINKS: readonly ImposePreviewLink[] = [
  'sheet',
  'sheetMargin',
  'cells',
  'creep',
  'center',
  'registration',
  'flip',
  'printer',
  'format',
  'gathering',
  'foldMarks',
  'trimMarks',
  'collation',
  'spineTicks',
  'sewing',
];

/** The `data-link` of the nearest linked element at or above `target`, if any. */
export function linkOf(target: EventTarget | null): ImposePreviewLink | null {
  return findPreviewLink(target, IMPOSE_PREVIEW_LINKS);
}

/* Paper stays cream in both themes, so anything drawn ON paper uses the shared --q-paper-* tokens.
   Every sheet figure draws one flat paper tone that no setting changes: only what prints moves. */
export const PAPER = 'var(--q-paper-tint)';
export const PAPER_RULE = 'var(--q-paper-border)';
export const PAGE_INK = 'var(--q-paper-ink)';
export const PAGE_INK_2 = 'var(--q-paper-ink-muted)';
/* The accent on paper (`--q-accent` is too pale on cream paper in the dark theme): every mark,
   hover and link highlight drawn on paper. Non-printing guides keep their own token. */
export const PAPER_ACCENT = 'var(--q-figure-accent)';
export const PAPER_GUIDE = 'var(--q-guide-nonprint)';
export const BENCH_INK = 'var(--q-ink-primary)';
export const BENCH_INK_2 = 'var(--q-ink-secondary)';
export const BENCH_INK_3 = 'var(--q-ink-muted)';
export const BENCH_ACCENT = 'var(--q-accent)';
export const LABEL_FONT = 'var(--q-font-ui), system-ui, sans-serif';

export type ScaleText = {
  /** The figure's aria label plus the scale notice when shifts are enlarged or compressed. */
  withScale: (aria: string, k: number) => string;
  /** The scale notice when shifts are enlarged (>= 2x) or compressed (<= 0.95x), else `null`. */
  scaleNote: (k: number) => string | null;
};

/** Width of every paper figure's viewBox; the sheet's long side always spans it. */
export const STAGE_W = 378;
const STAGE_PAD = 8;

export type SheetFrame = ReturnType<typeof frameAt>;

/** Fits the sheet, centred, in a `boxW` × `boxH` box at (`left`, `top`) and maps millimetres to SVG. */
export function sheetFrame(model: SheetGeometry, left: number, top: number, boxW: number, boxH: number) {
  const s = Math.min(boxW / model.sheet_w, boxH / model.sheet_h);
  return frameAt(model, s, left + (boxW - model.sheet_w * s) / 2, top + (boxH - model.sheet_h * s) / 2);
}

/** Maps sheet millimetres to SVG at scale `s`, with the sheet's top-left corner at (`ox`, `oy`). */
export function frameAt(model: SheetGeometry, s: number, ox: number, oy: number) {
  const W = model.sheet_w;
  const H = model.sheet_h;

  // Sheet (paper) coordinates → SVG.
  const px = (x: number) => ox + x * s;
  const py = (y: number) => oy + (H - y) * s;
  // Printed content passes through the side's PDF transform first (180° turn and back offset).
  // mirrors crates/quire-core/src/impose/render.rs (back-side CTM)
  const cx = (x: number) => (model.rotate_180 ? W - model.off_x - x : x + model.off_x);
  const cy = (y: number) => (model.rotate_180 ? H - model.off_y - y : y + model.off_y);
  const box = (b: MarkBox) => {
    const xa = px(cx(b.x));
    const xb = px(cx(b.x + b.w));
    const ya = py(cy(b.y));
    const yb = py(cy(b.y + b.h));
    return { x: Math.min(xa, xb), y: Math.min(ya, yb), w: Math.abs(xb - xa), h: Math.abs(yb - ya) };
  };
  /** A rectangle already in this face's paper coordinates (no print transform). */
  const paperBox = (b: MarkBox) => ({ x: px(b.x), y: py(b.y + b.h), w: b.w * s, h: b.h * s });
  return { W, H, s, px, py, cx, cy, box, paperBox };
}

/**
 * The paper every sheet figure draws on. Its long side always spans the viewBox, so one paper
 * size keeps one figure size in both orientations; a portrait sheet lies on its side, top to the
 * left. Rotate view turns the whole drawing a quarter turn. The content remounts when `contentKey`
 * changes, so a layout change swaps at once instead of gliding.
 */
export function PaperStage({
  model,
  fallback,
  rotated,
  contentKey,
  ariaLabel,
  tip,
  testId,
  accent = false,
  data,
  children,
}: {
  model: SheetGeometry | null;
  /** Sheet size (mm) used until the engine's geometry arrives. */
  fallback: { w: number; h: number };
  rotated: boolean;
  contentKey: string;
  ariaLabel: string;
  tip?: string | null;
  testId?: string;
  /** Accents the paper's outline (its link is hovered or focused). */
  accent?: boolean;
  data?: Record<string, string | number | undefined>;
  children: (frame: SheetFrame, model: SheetGeometry) => ReactNode;
}) {
  const W = model?.sheet_w ?? fallback.w;
  const H = model?.sheet_h ?? fallback.h;
  const long = Math.max(1, W, H);
  const short = Math.max(1, Math.min(W, H));
  const s = (STAGE_W - 2 * STAGE_PAD) / long;
  const viewH = short * s + 2 * STAGE_PAD;
  const portrait = H > W;
  const frame = model
    ? portrait
      ? sheetFrame(model, 0, 0, model.sheet_w * s, model.sheet_h * s)
      : sheetFrame(model, STAGE_PAD, STAGE_PAD, long * s, short * s)
    : null;
  const dataAttrs = Object.fromEntries(
    Object.entries(data ?? {}).map(([k, v]) => [`data-${k}`, v]),
  );
  return (
    <svg
      viewBox={rotated ? `0 0 ${viewH} ${STAGE_W}` : `0 0 ${STAGE_W} ${viewH}`}
      className={styles.bookOptSvgPlain}
      role="img"
      aria-label={ariaLabel}
      data-testid={testId}
      data-sheet-portrait={portrait ? 'true' : 'false'}
      data-rotated={rotated ? 'true' : undefined}
      data-q-tip={tip ?? undefined}
      data-q-tip-place={tip ? 'pointer' : undefined}
      {...dataAttrs}
    >
      <g transform={rotated ? `translate(${viewH} 0) rotate(90)` : undefined}>
        <rect
          x={STAGE_PAD}
          y={STAGE_PAD}
          width={long * s}
          height={short * s}
          rx={2}
          fill={PAPER}
          stroke={accent ? PAPER_ACCENT : PAPER_RULE}
          strokeWidth={accent ? 1.6 : 1.1}
          className={styles.paperSheetRect}
          data-testid="impose-preview-paper"
        />
        {model && frame && (
          <g
            key={contentKey}
            transform={portrait ? `translate(${STAGE_PAD} ${STAGE_PAD + short * s}) rotate(-90)` : undefined}
          >
            {children(frame, model)}
          </g>
        )}
      </g>
    </svg>
  );
}

/** Layout key of a sheet figure: a change remounts the drawing (an instant swap, no glide). */
export function layoutKey(model: SheetGeometry | null, rotated: boolean, extra = ''): string {
  return model
    ? `${model.sheet_w}|${model.sheet_h}|${model.cols}|${model.rows}|${rotated}|${extra}`
    : 'none';
}

/** Page-number size for a sheet's grid of pages. */
export function labelSizeFor(model: SheetGeometry): number {
  return model.rows >= 4 ? 9.5 : model.cols >= 4 ? 11 : 14;
}

/** How a placed page's number turns on the face it is drawn on (SVG y runs down: clockwise). */
export function cellAngle(c: PlacedCellGeometry, model: SheetGeometry): number {
  return (c.quarter_turn * 90 + (c.rotate_180 !== model.rotate_180 ? 180 : 0) + 360) % 360;
}

/** The schematic text block of a placed page: 14% of its width in from each side, 15% of its height. */
export function pageBlock(x: number, y: number, w: number, h: number): MarkBox {
  return { x: x + w * 0.14, y: y + h * 0.15, w: w * 0.72, h: h * 0.7 };
}

/** How far a page's text block can move sideways before it leaves the page. */
export function blockRoom(w: number): number {
  return 0.14 * w;
}

/** The smallest of `values`, or 0 when there are none (a figure with no pages draws at 1×). */
export function minOf(values: number[]): number {
  return values.length > 0 ? Math.min(...values) : 0;
}

/** Evenly spaced indices into `values`, at most `max`, always the first and the last. */
export function sampleLadder(values: readonly number[], max: number): number[] {
  const n = values.length;
  if (n <= max) return Array.from({ length: n }, (_, i) => i);
  return Array.from({ length: max }, (_, i) => Math.round((i * (n - 1)) / (max - 1)));
}

/**
 * A page number; a turned number carries the printer's baseline rule, so a 6 never reads as 9.
 * The book's page 1 takes the paper accent and a rounded square around the number and its rule.
 */
export function PageLabel({
  cx,
  cy,
  label,
  angle,
  size,
  fill,
  weight = 700,
  ruled = angle !== 0,
}: {
  cx: number;
  cy: number;
  label: number;
  angle: number;
  size: number;
  fill: string;
  weight?: number;
  /** Draw the baseline rule; by default when the number is turned. Set it when a parent group also turns. */
  ruled?: boolean;
}) {
  const half = String(label).length * size * 0.3;
  const pageOne = label === 1;
  const ink = pageOne ? PAPER_ACCENT : fill;
  // One digit: a square about the digit, lowered to take in the rule below it.
  const side = size * (ruled ? 1.5 : 1.3);
  const markCy = cy + (ruled ? size * 0.15 : 0);
  return (
    <g transform={angle ? `rotate(${angle} ${cx} ${cy})` : undefined} data-turn={angle}>
      <text
        x={cx}
        y={cy}
        textAnchor="middle"
        dominantBaseline="central"
        fontSize={size}
        fontWeight={weight}
        fill={ink}
        fontFamily={LABEL_FONT}
        style={{ fontVariantNumeric: 'lining-nums tabular-nums' }}
      >
        {label}
      </text>
      {ruled && (
        <line
          x1={cx - half}
          y1={cy + size * 0.62}
          x2={cx + half}
          y2={cy + size * 0.62}
          stroke={ink}
          strokeWidth={1.2}
          data-testid="impose-preview-turned-baseline"
        />
      )}
      {pageOne && (
        <rect
          x={cx - side / 2}
          y={markCy - side / 2}
          width={side}
          height={side}
          rx={side * 0.2}
          fill="none"
          stroke={PAPER_ACCENT}
          strokeWidth={1.1}
          data-testid="impose-preview-page-one"
        />
      )}
    </g>
  );
}

/** Non-printing guides: where the paper folds and the printer's safe margin. */
export function SheetGuides({ model, frame }: { model: SheetGeometry; frame: SheetFrame }) {
  const { W, H, s, px, py } = frame;
  // A new key replays the guides' entrance when the margin or folds move.
  return (
    <g
      key={`${model.margin}|${model.vertical_folds.join()}|${model.horizontal_folds.join()}`}
      data-testid="schematic-guides"
      aria-hidden="true"
    >
      {model.margin > 0 && (
        <rect
          className={studioStyles.npGuide}
          x={px(model.margin)}
          y={py(H - model.margin)}
          width={(W - 2 * model.margin) * s}
          height={(H - 2 * model.margin) * s}
        />
      )}
      {model.vertical_folds.map((fx) => (
        <line key={fx} className={studioStyles.npGuide} x1={px(fx)} y1={py(H) - 6} x2={px(fx)} y2={py(0) + 6} />
      ))}
      {model.horizontal_folds.map((fy) => (
        <line key={fy} className={studioStyles.npGuide} x1={px(0) - 6} y1={py(fy)} x2={px(W) + 6} y2={py(fy)} />
      ))}
    </g>
  );
}

/** Where a text block would sit, and sits when nothing moves it. */
export function DottedBlock({ r, stroke = PAGE_INK_2 }: { r: MarkBox; stroke?: string }) {
  return (
    <rect
      x={r.x}
      y={r.y}
      width={r.w}
      height={r.h}
      fill="none"
      stroke={stroke}
      strokeWidth={1.4}
      strokeDasharray="0.1 3.2"
      strokeLinecap="round"
    />
  );
}

/** A text block where it prints. Linked to a hovered field, it takes the paper accent. */
export function SolidBlock({ r, linked, testId }: { r: MarkBox; linked: boolean; testId?: string }) {
  return (
    <rect
      x={r.x}
      y={r.y}
      width={r.w}
      height={r.h}
      fill="none"
      stroke={linked ? PAPER_ACCENT : PAGE_INK}
      strokeWidth={linked ? 1.6 : 1.1}
      data-testid={testId}
    />
  );
}

/**
 * An invisible hit area for a linked part: a band along `r`'s outline `band` CSS px wide at any
 * stage size, plus the inside of `r` when `inside` is set.
 */
export function HitArea({ r, band, inside = false }: { r: MarkBox; band: number; inside?: boolean }) {
  return (
    <rect
      x={r.x}
      y={r.y}
      width={r.w}
      height={r.h}
      fill={inside ? 'transparent' : 'none'}
      stroke="transparent"
      strokeWidth={band}
      vectorEffect="non-scaling-stroke"
      pointerEvents={inside ? 'all' : 'stroke'}
    />
  );
}

/** CSS translate for a glide group (attributes would not transition). */
export function glide(x: number, y = 0): CSSProperties {
  return { transform: `translate(${x}px, ${y}px)` };
}

/**
 * Compact paper-backed symbol legend shared by Impose & Sewing Options and the Kitchen Sink
 * figure swatch. Shows only the symbols drawn by the active sheet mode so the row stays tidy.
 */
export function SheetFigureLegend({
  mode,
  showTurned = false,
}: {
  mode: 'sheet' | 'duplex' | 'creep';
  showTurned?: boolean;
}) {
  const { t } = useI18n();
  return (
    <div className={styles.sheetLegend} data-testid="impose-preview-legend">
      {mode === 'sheet' && (
        <span className={styles.sheetLegendItem}>
          <svg width="18" height="12" viewBox="0 0 18 12" aria-hidden="true">
            <rect x="0.5" y="0.5" width="17" height="11" rx="1.5" fill={PAPER} stroke={PAPER_RULE} strokeWidth="0.7" />
            <line x1="2.5" y1="6" x2="15.5" y2="6" stroke={PAPER_GUIDE} strokeWidth="1.3" strokeDasharray="4 2.5" />
          </svg>
          {t('impose.preview.legendFoldGuide')}
        </span>
      )}
      {mode === 'duplex' && (
        <>
          <span className={styles.sheetLegendItem}>
            <svg width="16" height="12" viewBox="0 0 16 12" aria-hidden="true">
              <rect x="0.5" y="0.5" width="15" height="11" rx="1.5" fill={PAPER} stroke={PAPER_RULE} strokeWidth="0.7" />
              <rect x="3" y="2.5" width="10" height="7" fill="none" stroke={PAGE_INK_2} strokeWidth="1.3" strokeDasharray="0.1 2.6" strokeLinecap="round" />
            </svg>
            {t('impose.preview.legendFront')}
          </span>
          <span className={styles.sheetLegendItem}>
            <svg width="16" height="12" viewBox="0 0 16 12" aria-hidden="true">
              <rect x="0.5" y="0.5" width="15" height="11" rx="1.5" fill={PAPER} stroke={PAPER_RULE} strokeWidth="0.7" />
              <rect x="3" y="2.5" width="10" height="7" fill="none" stroke={PAGE_INK} strokeWidth="1.1" />
            </svg>
            {t('impose.preview.legendBack')}
          </span>
          <span className={styles.sheetLegendItem}>
            <svg width="14" height="12" viewBox="0 0 14 12" aria-hidden="true">
              <rect x="0.5" y="0.5" width="13" height="11" rx="1.5" fill={PAPER} stroke={PAPER_RULE} strokeWidth="0.7" />
              <line x1="2.2" y1="2" x2="2.2" y2="10" stroke={PAPER_ACCENT} strokeWidth="2.4" strokeLinecap="round" />
            </svg>
            {t('impose.preview.legendTurnEdge')}
          </span>
        </>
      )}
      {mode === 'creep' && (
        <>
          <span className={styles.sheetLegendItem}>
            <svg width="16" height="12" viewBox="0 0 16 12" aria-hidden="true">
              <rect x="0.5" y="0.5" width="15" height="11" rx="1.5" fill={PAPER} stroke={PAPER_RULE} strokeWidth="0.7" />
              <rect x="3" y="2.5" width="10" height="7" fill="none" stroke={PAGE_INK_2} strokeWidth="1.3" strokeDasharray="0.1 2.6" strokeLinecap="round" />
            </svg>
            {t('impose.preview.legendOuter')}
          </span>
          <span className={styles.sheetLegendItem}>
            <svg width="16" height="12" viewBox="0 0 16 12" aria-hidden="true">
              <rect x="0.5" y="0.5" width="15" height="11" rx="1.5" fill={PAPER} stroke={PAPER_RULE} strokeWidth="0.7" />
              <rect x="3" y="2.5" width="10" height="7" fill="none" stroke={PAGE_INK} strokeWidth="1.1" />
            </svg>
            {t('impose.preview.legendInner')}
          </span>
        </>
      )}
      {mode !== 'creep' && (
        <span className={styles.sheetLegendItem}>
          <svg width="15" height="15" viewBox="0 0 15 15" aria-hidden="true">
            <rect x="0.5" y="0.5" width="14" height="14" rx="2" fill={PAPER} stroke={PAPER_RULE} strokeWidth="0.7" />
            <rect x="2.5" y="2.5" width="10" height="10" rx="2" fill="none" stroke={PAPER_ACCENT} strokeWidth="1.1" />
            <text x="7.5" y="8" textAnchor="middle" dominantBaseline="central" fontSize="7.5" fontWeight="700" fill={PAPER_ACCENT}>
              1
            </text>
          </svg>
          {t('impose.preview.legendPageOne')}
        </span>
      )}
      {showTurned && (
        <span className={styles.sheetLegendItem}>
          <svg width="15" height="15" viewBox="0 0 15 15" aria-hidden="true">
            <rect x="0.5" y="0.5" width="14" height="14" rx="2" fill={PAPER} stroke={PAPER_RULE} strokeWidth="0.7" />
            <g transform="rotate(180 7.5 7.5)">
              <text x="7.5" y="7" textAnchor="middle" dominantBaseline="central" fontSize="8" fontWeight="700" fill={PAGE_INK}>
                6
              </text>
              <line x1="4.5" y1="11.6" x2="10.5" y2="11.6" stroke={PAGE_INK} strokeWidth="1.1" />
            </g>
          </svg>
          {t('impose.preview.legendTurned')}
        </span>
      )}
    </div>
  );
}
