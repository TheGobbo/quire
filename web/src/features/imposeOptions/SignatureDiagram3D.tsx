import { type ReactNode, type RefObject, useId, useLayoutEffect, useRef, useState } from 'react';
import type { ImpositionFormat, SewingLayout } from '@/client/types';
import { type I18nContextValue, useI18n } from '@/i18n';
import type { GatheringMode } from './imposeOptionsModel';
import type { ImposePreviewLink } from './imposePreviewStage';
import styles from './ImposeOptions.module.css';

export interface SignatureDiagram3DProps {
  /** Total signatures in the volume. */
  sigCount: number;
  /** Default sheets per signature (e.g. 4). */
  sheetsPerSig: number;
  /** Optional exact per-signature sheet counts (e.g. [4, 4, 4, 3]) for balanced/custom preview. */
  sheetsPerSigList?: number[];
  /** Total physical sheets across the volume. */
  totalSheets: number;
  /** Fold format label & geometry hint. */
  format: ImpositionFormat;
  /** Pages per physical sheet (from engine FoldLayout: 4, 8, 16, or 32). */
  pagesPerSheet: number;
  /** Nested bifolia per printed sheet (from engine FoldLayout: 1, 2, 4, or 8). */
  spineFoldLayers: number;
  /** A fixed schedule permits a short last signature. A uniform schedule pads it. */
  gatheringMode: GatheringMode;
  /** Core positions on the folded spine. Absent when marks are off or do not fit. */
  sewingLayout?: SewingLayout | null;
  /** Whether stepped spine collation marks are enabled. */
  collationMarks: boolean;
  /** Ink CSS color for printed collation marks (follows engine MarkTone). */
  collationInk?: string;
  /** Optional creep compensation in mm (subtle visual hint on nested leaves). */
  creepMm?: number;
  /** The form link being hovered or focused: its parts of the figure take the accent. */
  linked?: ImposePreviewLink | null;
  /** Optional CSS class for the outer <svg>. */
  className?: string;
}

/*
 * Both figures are drawn from one small 3D model through one camera, so the gathering and the
 * bookblock share page height, page width, light and bench. A point is (across, depth, height);
 * `CZ` and `CD` flatten it for a camera raised 33° above the bench.
 */
const VIEW_W = 378;
const VIEW_H = 256;
const ELEVATION = (33 * Math.PI) / 180;
const CZ = Math.cos(ELEVATION);
const CD = Math.sin(ELEVATION);

/*
 * Paper stays cream in both themes (as `--q-bg-paper` does), so anything drawn ON paper uses
 * the shared `--q-paper-*` tokens. Only what sits on the workbench follows the `--q-ink-*` tokens.
 */
const PAPER = 'var(--q-bg-paper)';
const PAPER_EDGE = 'var(--q-page-edge)';
const PAPER_DEEP = 'var(--q-paper-shade)';
const PAPER_SHADE = 'var(--q-paper-shade-deep)';
const PAPER_INK = 'var(--q-paper-ink)';
/** Contact and cast shadows on the bench, drawn at low opacity. */
const SHADOW = 'var(--q-paper-ink)';
const THREAD = 'var(--q-accent-fill)';
const BENCH_INK = 'var(--q-ink-primary)';
const BENCH_INK_2 = 'var(--q-ink-secondary)';
const BENCH_INK_3 = 'var(--q-ink-muted)';
const BENCH_ACCENT = 'var(--q-accent)';
/* The accent on paper, as in the sheet figures: `--q-accent` is too pale on cream paper in the dark theme. */
const PAPER_ACCENT = 'var(--q-figure-accent)';
/** Invisible band, in CSS px at any stage size, that catches the pointer on a thin linked part. */
const HIT_PX = 14;

/** Head-edge nesting lines drawn per bookblock rib. */
const MAX_NESTED = 6;
/** Bifolia drawn in the fanned gathering; whole printed sheets are dropped to stay under it. */
const MAX_DRAWN_BIFOLIA = 8;
/** Leaf and fold outlines by `bifoliumWeight`. */
const LEAF_OUTLINE = {
  heavy: { opacity: 0.9, width: 1 },
  medium: { opacity: 0.62, width: 0.75 },
  light: { opacity: 0.42, width: 0.55 },
} as const;
const FOLD_OUTLINE = {
  heavy: { opacity: 0.9, width: 1 },
  medium: { opacity: 0.6, width: 0.6 },
  light: { opacity: 0.42, width: 0.45 },
} as const;
const MAX_RIBS = 7;
/** Collation marks start near the head and step down by their own height, signature by signature. */
const STAIR_TOP = 0.81;
const STAIR_BOTTOM = 0.17;

type Pt = readonly [number, number];
type Ground = readonly [number, number];
type Projector = (across: number, depth: number, height: number) => Pt;

const clamp = (v: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, v));
const rad = (deg: number) => (deg * Math.PI) / 180;
const num = (v: number) => String(Math.round(v * 100) / 100);
const at = (p: Pt) => `${num(p[0])} ${num(p[1])}`;
const through = (pts: readonly Pt[]) => pts.map(at).join(' L ');

/**
 * Printed sheets the gathering draws. A folded quarto sheet is 2 nested bifolia and an octavo
 * sheet 4, so the cap counts bifolia, but only whole sheets are dropped: each sheet stays a unit.
 */
function drawnSheetsOf(sheets: number, bifoliaPerSheet: number): number {
  return clamp(Math.round(sheets), 1, Math.max(1, Math.floor(MAX_DRAWN_BIFOLIA / bifoliaPerSheet)));
}

/**
 * Outline weight of bifolium `k`. The outer bifolium of every printed sheet carries the sheet's
 * outline; bifolia folded inside the same sheet are lighter. A folio sheet is one bifolium, so
 * there only the outermost sheet is heavy, as before.
 */
function bifoliumWeight(k: number, perSheet: number): 'heavy' | 'medium' | 'light' {
  if (k % perSheet !== 0) return 'light';
  return k === 0 || perSheet > 1 ? 'heavy' : 'medium';
}

interface ProjectedSewing {
  stations: number[];
  hasTape: boolean;
  stitchHalf: number;
}

function projectSewing(layout: SewingLayout, height: number): ProjectedSewing {
  const scale = height / layout.spine_height_mm;
  const stations = layout.station_centres_mm.map((mm) => mm * scale);
  const pitch = Math.min(...stations.slice(1).map((z, i) => z - stations[i]));
  const halfTape = (layout.tape_width_mm * scale) / 2;
  // In this schematic only, widen a tiny tape about its centre if adjacent stitches leave room.
  const stitchHalf =
    halfTape > 0
      ? Math.max(halfTape, Math.min(2.2, (pitch - 1) / 2))
      : Math.min(pitch * 0.16, 4.2);
  return { stations, hasTape: halfTape > 0, stitchHalf };
}

function Stitch({
  centre: [x, y],
  sewing,
  width,
  radius,
}: {
  centre: Pt;
  sewing: ProjectedSewing;
  width: number;
  radius: number;
}) {
  const half = sewing.stitchHalf * CZ;
  const holes = sewing.hasTape ? [y - half, y + half] : [y];
  return (
    <g>
      <line x1={x} y1={y - half} x2={x} y2={y + half} strokeWidth={width} />
      {holes.map((cy, i) => (
        <circle key={i} cx={x} cy={cy} r={radius} fill={PAPER_INK} stroke="none" />
      ))}
    </g>
  );
}

/** Height fraction of the collation mark on signature `index`, and the mark's own height. */
function collationStair(sigCount: number, spineHeight: number) {
  const span = (STAIR_TOP - STAIR_BOTTOM) * spineHeight;
  const step = sigCount > 1 ? Math.min(11, span / (sigCount - 1)) : 11;
  return {
    markHeight: clamp(step, 3.2, 11),
    centre: (index: number) => STAIR_TOP * spineHeight - index * step,
  };
}

/** Front half of a folded spine seen in plan: a half-ellipse bulging toward the viewer. */
function foldArc(
  project: Projector,
  centre: number,
  halfWidth: number,
  bulge: number,
  backDepth: number,
  height: number,
  from = Math.PI,
  to = 0,
): Pt[] {
  const steps = 14;
  const pts: Pt[] = [];
  for (let i = 0; i <= steps; i++) {
    const th = from + ((to - from) * i) / steps;
    pts.push(project(centre + halfWidth * Math.cos(th), backDepth - bulge * Math.sin(th), height));
  }
  return pts;
}

/** A strip wrapped round the fold between two heights. */
function foldBand(
  project: Projector,
  centre: number,
  halfWidth: number,
  bulge: number,
  backDepth: number,
  top: number,
  bottom: number,
  from = Math.PI,
  to = 0,
): string {
  const upper = foldArc(project, centre, halfWidth, bulge, backDepth, top, from, to);
  const lower = foldArc(project, centre, halfWidth, bulge, backDepth, bottom, to, from);
  return `M ${through(upper)} L ${through(lower)} Z`;
}

function cubicAt(c: readonly Ground[], t: number): Ground {
  const u = 1 - t;
  const a = u * u * u;
  const b = 3 * u * u * t;
  const d = 3 * u * t * t;
  const e = t * t * t;
  return [
    a * c[0][0] + b * c[1][0] + d * c[2][0] + e * c[3][0],
    a * c[0][1] + b * c[1][1] + d * c[2][1] + e * c[3][1],
  ];
}

interface PaintIds {
  leafRight: string;
  leafLeft: string;
  fold: string;
  boardFace: string;
  headFace: string;
}

/** An invisible band over a thin linked part, so the pointer can catch it. */
function LinkHit({ d, link }: { d: string; link: ImposePreviewLink }) {
  return (
    <path
      d={d}
      data-link={link}
      fill="transparent"
      stroke="transparent"
      strokeWidth={HIT_PX}
      strokeLinejoin="round"
      vectorEffect="non-scaling-stroke"
      pointerEvents="all"
    />
  );
}

/* ───────────────────────────── Fanned gathering (hero) ───────────────────────────── */

interface GatheringSpec {
  /** Screen position of the front of the fold, at the tail. */
  ox: number;
  oy: number;
  leafW: number;
  leafH: number;
  /** True printed-sheet count; whole sheets up to MAX_DRAWN_BIFOLIA bifolia are drawn. */
  sheets: number;
  /** Nested bifolia one folded sheet makes: 1 folio, 2 quarto, 4 octavo. */
  bifoliaPerSheet: number;
  creepMm: number;
  sewing: ProjectedSewing | null;
  /** Draw this gathering's own collation mark (it is S1 of the volume). */
  collationMark: { centre: number; height: number } | null;
  collationInk: string;
  format: SignatureDiagram3DProps['format'];
  linked: ImposePreviewLink | null;
  /** Single-booklet stage: there is margin on both sides for notes. */
  wide: boolean;
  /** Font size of the sheet numerals, in drawing units. */
  labelSize: number;
  /** The words sit under the drawing: the bolt note goes there, and numerals too close to read are left out. */
  compact: boolean;
}

interface Leaf {
  side: 'L' | 'R';
  /** 0 is the outermost bifolium; bifolia of one printed sheet are consecutive. */
  bifolium: number;
  phiDeg: number;
  curve: readonly Ground[];
  shade: number;
}

/** The fan opens about this direction (degrees from "straight right", turning away from the viewer). */
const FAN_BISECTOR = 60;
const FAN_HALF_ANGLE = 68;

function Gathering({ spec, ids }: { spec: GatheringSpec; ids: PaintIds }) {
  const { t, tp } = useI18n();
  const { ox, oy, leafW: W, leafH: H, sewing } = spec;
  const scale = W / 90;
  const per = spec.bifoliaPerSheet;
  const drawnSheets = drawnSheetsOf(spec.sheets, per);
  /** Bifolia drawn: every leaf, fold and creep step below counts these, not printed sheets. */
  const n = drawnSheets * per;
  const clamped = spec.sheets > drawnSheets;
  const project: Projector = (x, y, z) => [ox + x, oy - z * CZ - y * CD];

  // The fold is a narrow rounded back, as wide as the nested paper it holds: thicker than a bare
  // crease, far thinner than a book spine. Each bifolium's fold sits concentrically inside the
  // last, and its two leaves open symmetrically, the outer bifolium widest.
  const foldR = (1.8 + 0.7 * n) * scale;
  const radiusOf = (k: number) => (foldR * (n - k)) / n;
  // Inner bifolia wrap less paper round the fold, so their fore-edges creep outward.
  const creepStep =
    spec.creepMm > 0 && n > 1
      ? Math.min(clamp(0.6 + spec.creepMm * 1.2, 0.8, 1.6), 5 / (n - 1)) * scale
      : 0;

  const makeLeaf = (side: 'L' | 'R', k: number): Leaf => {
    const spread = (FAN_HALF_ANGLE * (n - k)) / n;
    let phiDeg = side === 'R' ? FAN_BISECTOR - spread : FAN_BISECTOR + spread;
    // A leaf pointing straight away from the camera would be drawn edge-on, with no face to shade.
    if (Math.abs(phiDeg - 90) < 3) phiDeg = phiDeg < 90 ? 87 : 93;
    const phi = rad(phiDeg);
    const length = W + k * creepStep;
    const start: Ground = [side === 'R' ? radiusOf(k) : -radiusOf(k), foldR];
    const end: Ground = [start[0] + length * Math.cos(phi), start[1] + length * Math.sin(phi)];
    // Paper is held at the fold, so each leaf leaves it running straight back, turns within a
    // few millimetres, and then lies nearly flat: a tight shoulder, never a book's deep gutter.
    const lean = clamp((FAN_BISECTOR - phiDeg) * 0.22, -13, 13);
    const leave = rad(90 + (phiDeg - 90) * 0.3);
    const arrive = rad(phiDeg - lean * 0.3);
    const shoulder = 0.075 * W;
    const curve: Ground[] = [
      start,
      [start[0] + shoulder * Math.cos(leave), start[1] + shoulder * Math.sin(leave)],
      [end[0] - 0.4 * length * Math.cos(arrive), end[1] - 0.4 * length * Math.sin(arrive)],
      end,
    ];
    // Light comes from the front-left; leaves turned away from it fall into shade.
    const facesRight = phiDeg < 90;
    const nx = facesRight ? Math.sin(phi) : -Math.sin(phi);
    const ny = facesRight ? -Math.cos(phi) : Math.cos(phi);
    const lambert = nx * -0.5 + ny * -0.866;
    return { side, bifolium: k, phiDeg, curve, shade: clamp((0.95 - lambert) * 0.42, 0, 0.4) };
  };

  const edge = (leaf: Leaf, z: number) => leaf.curve.map((g) => project(g[0], g[1], z));
  const leafPath = (leaf: Leaf) => {
    const top = edge(leaf, H);
    const bot = edge(leaf, 0);
    return `M ${at(top[0])} C ${at(top[1])} ${at(top[2])} ${at(top[3])} L ${at(bot[3])} C ${at(bot[2])} ${at(bot[1])} ${at(bot[0])} Z`;
  };
  /** A line running across the leaf at one height, following its bow. */
  const across = (leaf: Leaf, z: number, t0: number, t1: number) => {
    const pts: Pt[] = [];
    for (let i = 0; i <= 10; i++) {
      const g = cubicAt(leaf.curve, t0 + ((t1 - t0) * i) / 10);
      pts.push(project(g[0], g[1], z));
    }
    return `M ${through(pts)}`;
  };
  const leaves: Leaf[] = [];
  for (let k = 0; k < n; k++) leaves.push(makeLeaf('L', k), makeLeaf('R', k));
  const front = leaves[1];
  const back = leaves[0];
  // Leaves pointing straight away from the camera are furthest back; paint those first.
  const backToFront = [...leaves].sort((a, b) => Math.abs(a.phiDeg - 90) - Math.abs(b.phiDeg - 90));

  // Page furniture on the two outside pages: a heading, text lines, and a folio at the foot.
  const typeLines = (leaf: Leaf, opacity: number) => {
    const rows = 11;
    const out: ReactNode[] = [];
    for (let i = 0; i < rows; i++) {
      const z = H * (0.83 - i * 0.059);
      const heading = i === 0;
      const paragraphEnd = i === 5 || i === rows - 1;
      if (i === 1) continue;
      out.push(
        <path
          key={i}
          d={across(leaf, z, 0.24, heading ? 0.54 : paragraphEnd ? 0.62 : 0.87)}
          fill="none"
          stroke={PAPER_INK}
          strokeOpacity={heading ? opacity * 1.9 : opacity}
          strokeWidth={heading ? 1.5 * scale : 0.85 * scale}
          strokeLinecap="round"
        />,
      );
    }
    const folio = cubicAt(leaf.curve, 0.86);
    const [fx, fy] = project(folio[0], folio[1], H * 0.085);
    out.push(
      <circle key="folio" cx={fx} cy={fy} r={1.15 * scale} fill={PAPER_INK} fillOpacity={opacity * 2.2} />,
    );
    return out;
  };

  const crestY = (z: number) => oy - z * CZ;
  const sheetsLinked = spec.linked === 'gathering';
  const tailKettleY = crestY(sewing?.stations[0] ?? 0);

  // Uncut bolts: until the book is trimmed, the bifolia folded inside one printed sheet stay joined
  // to its outer bifolium along the head (quarto and octavo) and, in an octavo, along the
  // fore-edge too. The dashes run across those inner bifolia, so each sheet reads as one unit.
  const hasBolt = per > 1;
  const boltInset = 3 * scale;
  const boltLeaves = leaves.filter((l) => l.bifolium % per !== 0);
  /** Bolt dashes on one leaf, painted with it so nearer leaves hide them. */
  const boltPaths = (leaf: Leaf): string[] => {
    if (leaf.bifolium % per === 0) return [];
    const head = across(leaf, H - boltInset, 0.12, 0.97);
    if (spec.bifoliaPerSheet < 4) return [head];
    const g = cubicAt(leaf.curve, 0.965);
    return [head, `M ${at(project(g[0], g[1], H - boltInset))} L ${at(project(g[0], g[1], H * 0.04))}`];
  };
  // The note points at the back-most inner leaf on the left, the one nearest the note.
  const boltLeaf =
    boltLeaves.filter((l) => l.side === 'L').sort((x, y) => y.phiDeg - x.phiDeg)[0] ?? back;
  const leftTips = leaves.filter((l) => l.side === 'L').map((l) => edge(l, H)[3]);
  const boltNoteX = edge(back, H)[3][0] - 2;
  const boltNoteY = Math.max(38, Math.min(...leftTips.map((p) => p[1])) - 6.5);
  const boltAnchor = project(...cubicAt(boltLeaf.curve, 0.9), H - boltInset);

  const footprint = `M ${through(
    [1, 0.75, 0.5, 0.25, 0].map((t) => project(...cubicAt(back.curve, t), 0)),
  )} L ${through(foldArc(project, 0, foldR, foldR, foldR, 0))} L ${through(
    [0, 0.25, 0.5, 0.75, 1].map((t) => project(...cubicAt(front.curve, t), 0)),
  )}`;

  const collationPath =
    spec.collationMark &&
    foldBand(
      project,
      0,
      foldR,
      foldR,
      foldR,
      spec.collationMark.centre + spec.collationMark.height / 2,
      spec.collationMark.centre - spec.collationMark.height / 2,
      Math.PI * 0.76,
      Math.PI * 0.24,
    );

  /** One numeral per printed sheet, on the right leaf of its outer bifolium. */
  const rightLeaves = leaves.filter((l) => l.side === 'R' && l.bifolium % per === 0);
  const badge = project(-0.44 * W, 0, 0);
  const grow = spec.labelSize / 7;
  const numerals = rightLeaves.map((leaf, i) => {
    const corner = edge(leaf, H)[3];
    const g0 = leaf.curve[0];
    const g3 = leaf.curve[3];
    const len = Math.hypot(g3[0] - g0[0], g3[1] - g0[1]) || 1;
    const dx = ((g3[0] - g0[0]) / len) * 7.5 * grow;
    const dy = (-(g3[1] - g0[1]) / len) * CD * 7.5 * grow - 3.4 * grow;
    return { leaf, i, x: corner[0] + dx, y: corner[1] + dy + 2.4 * grow };
  });
  // Large numerals on a small stage can crowd. Then only the outer and the centre sheet keep
  // theirs: a gap in the count would read as sheets that are not there.
  const crowded =
    spec.compact && numerals.some((n, i) => i > 0 && Math.abs(numerals[i - 1].y - n.y) < spec.labelSize * 1.1);
  const shownNumerals = crowded ? numerals.filter((n) => n.i === 0 || n.i === numerals.length - 1) : numerals;
  // The count badge keeps its right and top edges, so a larger badge grows away from the fold.
  const badgeBox = {
    x: badge[0] + 19 - 38 * grow,
    y: badge[1] - 9,
    w: 38 * grow,
    h: 12 * grow,
  };

  return (
    <g>
      {/* Contact shadow on the bench */}
      <path
        d={footprint}
        transform="translate(1.6 2.6)"
        fill="none"
        stroke={SHADOW}
        strokeOpacity={0.13}
        strokeWidth={5 * scale}
        strokeLinecap="round"
        strokeLinejoin="round"
      />
      <g
        style={{ filter: 'var(--q-paper-filter, none)' }}
        data-link="gathering"
        data-testid="impose-preview-gathering-shape"
      >
        {backToFront.map((leaf) => {
          const d = leafPath(leaf);
          const weight = bifoliumWeight(leaf.bifolium, per);
          return (
            <g key={`${leaf.side}${leaf.bifolium}`}>
              <path d={d} fill={`url(#${leaf.phiDeg < 90 ? ids.leafRight : ids.leafLeft})`} />
              {leaf.shade > 0.01 && <path d={d} fill={PAPER_SHADE} fillOpacity={leaf.shade} />}
              <path
                d={d}
                fill="none"
                stroke={sheetsLinked ? PAPER_ACCENT : PAPER_INK}
                strokeOpacity={sheetsLinked ? 1 : LEAF_OUTLINE[weight].opacity}
                strokeWidth={LEAF_OUTLINE[weight].width + (sheetsLinked ? 0.5 : 0)}
                strokeLinejoin="round"
              />
              {boltPaths(leaf).map((d) => (
                <path
                  key={d}
                  d={d}
                  fill="none"
                  stroke={THREAD}
                  strokeWidth={0.8}
                  strokeDasharray="2.6 2"
                  strokeLinecap="round"
                />
              ))}
            </g>
          );
        })}
        <g>{typeLines(front, 0.3)}</g>
        <g>{typeLines(back, 0.2)}</g>

        {/* The folded back: inner sheets first, so their folds show nested at the head */}
        {Array.from({ length: n }, (_, i) => {
          const k = n - 1 - i;
          const r = radiusOf(k);
          const weight = bifoliumWeight(k, per);
          return (
            <path
              key={`fold-${k}`}
              d={foldBand(project, 0, r, r, foldR, H, 0)}
              fill={`url(#${ids.fold})`}
              stroke={PAPER_INK}
              strokeOpacity={FOLD_OUTLINE[weight].opacity}
              strokeWidth={FOLD_OUTLINE[weight].width}
              strokeLinejoin="round"
            />
          );
        })}


        {collationPath && (
          <path
            d={collationPath}
            fill={spec.linked === 'collation' ? PAPER_ACCENT : spec.collationInk}
            data-testid="impose-preview-sig-collation"
          />
        )}

        {sewing && (
          <g
            data-link="sewing"
            stroke={spec.linked === 'sewing' ? PAPER_ACCENT : THREAD}
            strokeLinecap="round"
            fill="none"
          >
            {sewing.hasTape &&
              sewing.stations.map((z, i) => {
                if (i === 0 || i === sewing.stations.length - 1) return null;
                const tape = foldBand(
                  project,
                  0,
                  foldR,
                  foldR,
                  foldR,
                  z + sewing.stitchHalf,
                  z - sewing.stitchHalf,
                  Math.PI * 0.86,
                  Math.PI * 0.14,
                );
                return (
                  <path
                    key={`tape-${i}`}
                    d={tape}
                    fill={PAPER_DEEP}
                    fillOpacity={0.78}
                    stroke={spec.linked === 'sewing' ? PAPER_ACCENT : PAPER_INK}
                    strokeOpacity={spec.linked === 'sewing' ? 0.8 : 0.35}
                    strokeWidth={0.55 * scale}
                    strokeLinejoin="round"
                    data-testid="impose-preview-sewing-tape"
                  />
                );
              })}
            <line
              x1={ox}
              y1={tailKettleY}
              x2={ox}
              y2={crestY(sewing.stations[sewing.stations.length - 1])}
              stroke="transparent"
              strokeWidth={HIT_PX}
              vectorEffect="non-scaling-stroke"
              pointerEvents="stroke"
            />
            {sewing.stations.map((z, i) => {
              const y = crestY(z);
              const kettle = i === 0 || i === sewing.stations.length - 1;
              if (kettle) {
                return (
                  <g key={i} data-testid={i === 0 ? 'impose-preview-kettle-tail' : 'impose-preview-kettle-head'}>
                    <circle cx={ox} cy={y} r={2.3 * scale} strokeWidth={1.25 * scale} fill={PAPER} />
                    <circle cx={ox} cy={y} r={0.75 * scale} fill={THREAD} stroke="none" />
                  </g>
                );
              }
              return (
                <Stitch key={i} centre={[ox, y]} sewing={sewing} width={2 * scale} radius={0.8 * scale} />
              );
            })}
          </g>
        )}
        {/* After the thread, so the mark wins where the two bands cross. */}
        {collationPath && <LinkHit d={collationPath} link="collation" />}
      </g>

      {/* Loose thread end running off the tail kettle stitch onto the bench */}
      {sewing && (
        <path
          d={`M ${num(ox)} ${num(tailKettleY + 2.3 * scale)} C ${num(ox)} ${num(oy + 7 * scale)} ${num(ox + 5 * scale)} ${num(oy + 13 * scale)} ${num(ox + 13 * scale)} ${num(oy + 11.5 * scale)} S ${num(ox + 21 * scale)} ${num(oy + 6 * scale)} ${num(ox + 25 * scale)} ${num(oy + 10 * scale)}`}
          fill="none"
          stroke={THREAD}
          strokeWidth={1.05 * scale}
          strokeLinecap="round"
        />
      )}

      {/* Sheet numerals at the head fore-edge corners: 1 is the outer printed sheet. */}
      <g fontSize={spec.labelSize} fontWeight={600} fill={BENCH_INK_2} textAnchor={spec.wide ? 'start' : 'middle'}>
        {shownNumerals.map(({ i, x, y }) => {
          const last = i === rightLeaves.length - 1;
          const label =
            clamped && last
              ? String(spec.sheets)
              : clamped && drawnSheets > 2 && i === drawnSheets - 2
                ? '···'
                : String(i + 1);
          const note =
            !spec.wide || drawnSheets < 2
              ? null
              : i === 0
                ? t('impose.preview.diagram.outerSheet')
                : last
                  ? t('impose.preview.diagram.centreSheet')
                  : null;
          return (
            <text key={i} x={x} y={y}>
              {label}
              {note && (
                <tspan dx={5 * grow} fontWeight={500} fill={BENCH_INK_3}>
                  {note}
                </tspan>
              )}
            </text>
          );
        })}
      </g>

      {clamped && (
        <g>
          <rect
            x={badgeBox.x}
            y={badgeBox.y}
            width={badgeBox.w}
            height={badgeBox.h}
            rx={6 * grow}
            fill="var(--q-accent-subtle)"
            stroke={BENCH_ACCENT}
            strokeWidth={0.7}
          />
          <text
            x={badgeBox.x + badgeBox.w / 2}
            y={badgeBox.y + 9 * grow}
            textAnchor="middle"
            fontSize={7.2 * grow}
            fontWeight={650}
            fill={BENCH_ACCENT}
          >
            {tp('impose.preview.sheetCount', spec.sheets)}
          </text>
        </g>
      )}

      {hasBolt && !spec.compact && (
        <g>
          <path
            d={
              spec.wide
                ? `M ${num(boltNoteX - 4)} ${num(boltAnchor[1])} L ${at(boltAnchor)}`
                : `M ${num(boltAnchor[0])} ${num(boltNoteY + 2.5)} L ${at(boltAnchor)}`
            }
            fill="none"
            stroke={BENCH_INK_3}
            strokeWidth={0.6}
          />
          <circle cx={boltAnchor[0]} cy={boltAnchor[1]} r={1.1} fill={THREAD} />
          <text
            x={spec.wide ? boltNoteX - 7 : boltNoteX}
            y={spec.wide ? boltAnchor[1] + 2.4 : boltNoteY}
            textAnchor={spec.wide ? 'end' : 'start'}
            fontSize={6.8}
            fontWeight={600}
            fill={BENCH_INK_2}
          >
            {spec.bifoliaPerSheet >= 4
              ? t('impose.preview.diagram.uncutBolts')
              : t('impose.preview.diagram.uncutHeadBolt')}
          </text>
        </g>
      )}
    </g>
  );
}

/* ───────────────────────────── Pressed bookblock (spine) ───────────────────────────── */

interface BookblockSpec {
  /** Horizontal centre of the block on the stage, and the screen height of its nearest tail corner. */
  centreX: number;
  baseY: number;
  pageW: number;
  pageH: number;
  /** Width available along the spine. */
  maxSpine: number;
  sigCount: number;
  sheetsOf: (index: number) => number;
  /** Nested bifolia one folded sheet makes: 1 folio, 2 quarto, 4 octavo. */
  bifoliaPerSheet: number;
  sewing: ProjectedSewing | null;
  collation: boolean;
  collationInk: string;
  linked: ImposePreviewLink | null;
  /** Font size of the signature labels under the ribs, in drawing units. */
  labelSize: number;
}

interface Rib {
  /** Index of this signature in the whole volume. */
  index: number;
  from: number;
  to: number;
  mid: number;
  half: number;
  bulge: number;
  nested: number;
  /** Last rib before the break in the drawing, or the last rib of all. */
  endsRun: boolean;
}

const YAW = rad(-16);
const SPINE_X = Math.cos(YAW);
const SPINE_DEPTH = Math.sin(YAW);
const PAGE_X = -Math.sin(YAW);
const PAGE_DEPTH = Math.cos(YAW);

function Bookblock({ spec, ids }: { spec: BookblockSpec; ids: PaintIds }) {
  const { t } = useI18n();
  const { pageW: V, pageH: H, sigCount, sewing } = spec;
  const broken = sigCount > MAX_RIBS;
  const shown = broken
    ? [...Array.from({ length: MAX_RIBS - 2 }, (_, i) => i), sigCount - 1]
    : Array.from({ length: sigCount }, (_, i) => i);
  const gap = broken ? 11 : 0;

  // Thickness follows the true bifolium count, so a short final signature is visibly thinner and
  // an octavo signature is as thick as a folio one of the same page count.
  const bifoliaOf = (index: number) => spec.sheetsOf(index) * spec.bifoliaPerSheet;
  const weights = shown.map((i) => clamp(bifoliaOf(i), 1, 48));
  const room = spec.maxSpine - gap;
  const perBifolium = Math.min(8, room / weights.reduce((a, b) => a + b, 0));
  let widths = weights.map((w) => Math.max(7, w * perBifolium));
  const total = widths.reduce((a, b) => a + b, 0);
  if (total > room) widths = widths.map((w) => (w * room) / total);

  const ribs: Rib[] = [];
  let cursor = 0;
  shown.forEach((index, i) => {
    const half = widths[i] / 2;
    const lastBeforeBreak = broken && i === shown.length - 2;
    ribs.push({
      index,
      from: cursor,
      to: cursor + widths[i],
      mid: cursor + half,
      half,
      bulge: Math.min(half * 0.9, 6.5),
      nested: clamp(Math.round(bifoliaOf(index)), 1, MAX_NESTED),
      endsRun: lastBeforeBreak || i === shown.length - 1,
    });
    cursor += widths[i] + (lastBeforeBreak ? gap : 0);
  });
  const spineLen = cursor;

  const screenW = spineLen * SPINE_X + V * PAGE_X;
  const bx = spec.centreX - screenW / 2;
  const by = spec.baseY - spineLen * -SPINE_DEPTH * CD;
  const project: Projector = (u, v, z) => [
    bx + u * SPINE_X + v * PAGE_X,
    by - z * CZ - (u * SPINE_DEPTH + v * PAGE_DEPTH) * CD,
  ];

  const stair = collationStair(sigCount, H);

  const ground: ReactNode[] = [];
  const faces: ReactNode[] = [];
  const marks: ReactNode[] = [];
  const tapes: ReactNode[] = [];
  const thread: ReactNode[] = [];
  const markHits: ReactNode[] = [];
  const labels: ReactNode[] = [];
  const sheetsLinked = spec.linked === 'gathering';
  const lift = spec.labelSize / 7.2;
  const labelEvery = ribs.every((r) => (r.to - r.from) * SPINE_X >= 10.5 * lift);

  ribs.forEach((rib, i) => {
    const { from, to, mid, half, bulge } = rib;
    const headArc = foldArc(project, mid, half, bulge, 0, H);
    const tailArc = foldArc(project, mid, half, bulge, 0, 0);

    if (rib.endsRun) {
      // The outside leaf of the run, turned away from the light, and its shadow on the bench.
      ground.push(
        <path
          key={`cast-${i}`}
          d={`M ${through([project(to, 0, 0), project(to, V, 0), project(to + 9, V + 3, 0), project(to + 9, 3, 0)])} Z`}
          fill={SHADOW}
          fillOpacity={0.1}
        />,
      );
      faces.push(
        <path
          key={`board-${i}`}
          d={`M ${through([project(to, 0, 0), project(to, V, 0), project(to, V, H), project(to, 0, H)])} Z`}
          fill={`url(#${ids.boardFace})`}
          stroke={PAPER_INK}
          strokeOpacity={0.85}
          strokeWidth={0.9}
          strokeLinejoin="round"
        />,
      );
    }
    ground.push(
      <path
        key={`contact-${i}`}
        d={`M ${through(tailArc)}`}
        transform="translate(1.2 2.4)"
        fill="none"
        stroke={SHADOW}
        strokeOpacity={0.13}
        strokeWidth={4}
        strokeLinecap="round"
      />,
    );

    // Head edge: each bifolium shows as a U (two page edges running to the fore-edge, joined by its fold).
    faces.push(
      <path
        key={`head-${i}`}
        d={`M ${at(project(from, V, H))} L ${through(headArc)} L ${at(project(to, V, H))} Z`}
        fill={`url(#${ids.headFace})`}
        stroke={PAPER_INK}
        strokeOpacity={0.85}
        strokeWidth={0.85}
        strokeLinejoin="round"
      />,
    );
    for (let j = 1; j < rib.nested; j++) {
      const q = 1 - j / rib.nested;
      faces.push(
        <path
          key={`nest-${i}-${j}`}
          d={`M ${at(project(mid - half * q, V, H))} L ${through(foldArc(project, mid, half * q, bulge * q, 0, H))} L ${at(project(mid + half * q, V, H))}`}
          fill="none"
          stroke={PAPER_INK}
          strokeOpacity={0.5}
          strokeWidth={0.55}
          strokeLinejoin="round"
        />,
      );
    }

    // Spine: one rounded rib per folded signature.
    faces.push(
      <path
        key={`rib-${i}`}
        d={`M ${through(headArc)} L ${through([...tailArc].reverse())} Z`}
        fill={`url(#${ids.fold})`}
        stroke={sheetsLinked ? PAPER_ACCENT : PAPER_INK}
        strokeOpacity={sheetsLinked ? 1 : 0.88}
        strokeWidth={sheetsLinked ? 1.4 : 0.9}
        strokeLinejoin="round"
      />,
    );

    if (spec.collation) {
      const centre = stair.centre(rib.index);
      const d = foldBand(
        project,
        mid,
        half,
        bulge,
        0,
        centre + stair.markHeight / 2,
        centre - stair.markHeight / 2,
        Math.PI * 0.76,
        Math.PI * 0.24,
      );
      marks.push(
        <path
          key={`mark-${i}`}
          d={d}
          fill={spec.linked === 'collation' ? PAPER_ACCENT : spec.collationInk}
        />,
      );
      markHits.push(<LinkHit key={`mark-hit-${i}`} d={d} link="collation" />);
    }

    if (sewing) {
      const { stations, hasTape, stitchHalf } = sewing;
      // The stitched length of the rib catches the pointer as a whole, not only its thin threads.
      const tail = project(mid, -bulge, stations[0]);
      const head = project(mid, -bulge, stations[stations.length - 1]);
      thread.push(
        <path
          key={`thread-hit-${i}`}
          d={`M ${at(tail)} L ${at(head)}`}
          stroke="transparent"
          strokeWidth={HIT_PX}
          vectorEffect="non-scaling-stroke"
          pointerEvents="stroke"
        />,
      );
      stations.forEach((z, s) => {
        const kettle = s === 0 || s === stations.length - 1;
        if (!kettle) {
          if (hasTape) {
            tapes.push(
              <path
                key={`tape-${i}-${s}`}
                d={foldBand(
                  project,
                  mid,
                  half,
                  bulge,
                  0,
                  z + stitchHalf,
                  z - stitchHalf,
                  Math.PI * 0.96,
                  Math.PI * 0.04,
                )}
                fill={PAPER_DEEP}
                fillOpacity={0.78}
                stroke={spec.linked === 'sewing' ? PAPER_ACCENT : PAPER_INK}
                strokeOpacity={spec.linked === 'sewing' ? 0.8 : 0.35}
                strokeWidth={0.5}
                strokeLinejoin="round"
              />,
            );
          }
          thread.push(
            <Stitch
              key={`stitch-${i}-${s}`}
              centre={project(mid, -bulge, z)}
              sewing={sewing}
              width={Math.min(2, half * 0.5)}
              radius={0.75}
            />,
          );
          return;
        }
        // Kettle stitch: at head and tail the thread crosses the rib and knots to its neighbour.
        thread.push(
          <path
            key={`kettle-${i}-${s}`}
            d={`M ${through(foldArc(project, mid, half, bulge, 0, z, Math.PI * 0.92, Math.PI * 0.08))}`}
            strokeWidth={1.1}
          />,
        );
        if (!rib.endsRun) {
          const knot = project(to, 0, z);
          thread.push(
            <circle key={`knot-${i}-${s}`} cx={knot[0]} cy={knot[1]} r={1.5} fill={THREAD} stroke="none" />,
          );
        }
      });
    }

    const foot = project(mid, -bulge, 0);
    if (labelEvery || i === 0 || i === ribs.length - 1) {
      // Ribs too thin to carry a label each keep only the first and last, pushed apart.
      const anchor = labelEvery || ribs.length === 1 ? 'middle' : i === 0 ? 'end' : 'start';
      labels.push(
        <text key={`s-${i}`} x={foot[0] + 0.6} y={foot[1] + 3.3 + 7.2 * lift} textAnchor={anchor}>
          {t('impose.preview.diagram.sigLabel', { n: rib.index + 1 })}
        </text>,
      );
    }
    // Enlarged labels on only the first and last rib leave the dots no room.
    if (broken && (labelEvery || lift <= 1) && i === ribs.length - 2) {
      const dots = project(to + gap / 2, -bulge, 0);
      labels.push(
        <text key="ellipsis" x={dots[0]} y={dots[1] + 2.3 + 7.2 * lift} fill={BENCH_INK_3}>
          ···
        </text>,
      );
    }
  });

  return (
    <g data-rib-bifolia={shown.map(bifoliaOf).join(',')}>
      {ground}
      <g
        style={{ filter: 'var(--q-paper-filter, none)' }}
        data-link="gathering"
        data-testid="impose-preview-bookblock-shape"
      >
        {faces}
        {marks}
        {sewing && (
          <g
            data-link="sewing"
            fill="none"
            stroke={spec.linked === 'sewing' ? PAPER_ACCENT : THREAD}
            strokeLinecap="round"
            strokeLinejoin="round"
          >
            {tapes}
            {thread}
          </g>
        )}
        {/* After the thread, so a mark wins where the two bands cross. */}
        {markHits}
      </g>
      <g fontSize={spec.labelSize} fontWeight={600} fill={BENCH_INK_2} textAnchor="middle">
        {labels}
      </g>
    </g>
  );
}

/* ───────────────────────────────────── Stage ───────────────────────────────────── */

const MODE_LABEL_KEY = {
  uniform: 'impose.preview.gatheringUniform',
  balanced: 'impose.preview.gatheringBalanced',
  fixed: 'impose.preview.gatheringFixed',
  custom: 'impose.preview.gatheringCustom',
} as const satisfies Record<SignatureDiagram3DProps['gatheringMode'], string>;

/** Smallest size, in CSS px, of a number drawn inside the figure when the words sit below it. */
const LABEL_PX = 11;
/** Sheet numerals at the figure's own scale, in drawing units. */
const NUMERAL_SIZE = 7;
/** Signature labels under the ribs at the figure's own scale, in drawing units. */
const SIG_LABEL_SIZE = 7.2;

/**
 * How the figure fits a stage too small for its words: `one` keeps both figures in one drawing,
 * `two` gives each figure a drawing of its own. Either way the words leave the drawing for text
 * that wraps, and the numbers left in the drawing measure at least `LABEL_PX`.
 */
export type SignatureFit = 'one' | 'two';

/** True when the figure's words, drawn at its own scale in `box` (CSS px), would measure under 10 px. */
export function signatureWordsTooSmall(box: { w: number; h: number }): boolean {
  return Math.min(box.w / VIEW_W, box.h / VIEW_H) * NUMERAL_SIZE < 10;
}

interface Rect {
  x: number;
  y: number;
  w: number;
  h: number;
}

const rect = (x0: number, y0: number, x1: number, y1: number): Rect => ({ x: x0, y: y0, w: x1 - x0, h: y1 - y0 });
const union = (a: Rect, b: Rect): Rect =>
  rect(Math.min(a.x, b.x), Math.min(a.y, b.y), Math.max(a.x + a.w, b.x + b.w), Math.max(a.y + a.h, b.y + b.h));

interface DiagramPart {
  name: string;
  notes: string[];
}

interface DiagramWords {
  title: string;
  subtitle: string;
  parts: DiagramPart[];
}

/** Everything both figures and their words are drawn from. */
function diagramModel(props: SignatureDiagram3DProps, t: I18nContextValue['t'], tp: I18nContextValue['tp']) {
  const {
    sigCount,
    sheetsPerSig,
    sheetsPerSigList,
    totalSheets,
    pagesPerSheet,
    spineFoldLayers,
    gatheringMode,
    sewingLayout,
  } = props;
  const sigs = Math.max(1, Math.round(sigCount) || 1);
  const defaultSheets = Math.max(1, Math.round(sheetsPerSig) || 1);
  const sheetsOf = (index: number) => {
    const listed = sheetsPerSigList?.[index];
    return listed && listed > 0 ? Math.round(listed) : defaultSheets;
  };
  const single = sigs === 1;
  const heroSheets = single
    ? Math.max(1, Math.round(sheetsPerSigList?.[0] ?? totalSheets) || defaultSheets)
    : sheetsOf(0);
  const bifoliaPerSheet = Math.max(1, spineFoldLayers);
  const drawnSheets = drawnSheetsOf(heroSheets, bifoliaPerSheet);

  const counts = Array.from({ length: sigs }, (_, i) => sheetsOf(i));
  const fewest = Math.min(...counts);
  const most = Math.max(...counts);
  const title = single
    ? tp('impose.preview.diagram.titleSingle', heroSheets)
    : fewest === most
      ? t('impose.preview.diagram.titleUniform', {
          sigs,
          sheets: tp('impose.preview.sheetCount', most),
          pages: most * pagesPerSheet,
        })
      : t('impose.preview.diagram.titleMixed', { sigs, fewest, most });
  // Format, pages per sheet and the sheet total are in the chips under every preview tab.
  const subtitle = t(MODE_LABEL_KEY[gatheringMode]);
  const nested = t('impose.preview.diagram.nested', {
    sheets: tp('impose.preview.sheetCount', heroSheets),
    pages: heroSheets * pagesPerSheet,
  });

  const heroLeafH = single ? 146 : 136;
  const sewing = sewingLayout ? projectSewing(sewingLayout, heroLeafH) : null;
  const hidden = sigs > MAX_RIBS ? sigs - (MAX_RIBS - 1) : 0;
  const bolt =
    bifoliaPerSheet >= 4
      ? t('impose.preview.diagram.uncutBolts')
      : bifoliaPerSheet > 1
        ? t('impose.preview.diagram.uncutHeadBolt')
        : null;

  // A uniform title already gives the sheets per gathering, so the caption only names the drawing.
  const gatheringNotes = single
    ? [nested, ...(sewing ? [t('impose.preview.diagram.sewnAt', { stations: sewing.stations.length })] : [])]
    : fewest === most
      ? []
      : [nested];
  const words: DiagramWords = {
    title,
    subtitle,
    parts: [
      {
        name: t(single ? 'impose.preview.diagram.oneFoldedGathering' : 'impose.preview.diagram.oneGathering'),
        notes: gatheringNotes,
      },
      ...(single
        ? []
        : [
            {
              name: t('impose.preview.diagram.bookblockSpine'),
              notes: hidden > 0 ? [t('impose.preview.diagram.moreSigs', { count: hidden })] : [],
            },
          ]),
    ],
  };
  return { sigs, sheetsOf, single, heroSheets, bifoliaPerSheet, drawnSheets, heroLeafH, sewing, words, bolt };
}

/** The paints every drawing of the figure shares. */
function PaintDefs({ ids }: { ids: PaintIds }) {
  return (
    <defs>
      {/* Leaves: shadow pooling in the gutter, light opening toward the fore-edge. */}
      <linearGradient id={ids.leafRight} x1="0" y1="0" x2="1" y2="0">
        <stop offset="0" stopColor={PAPER_DEEP} />
        <stop offset="0.16" stopColor={PAPER_EDGE} />
        <stop offset="0.55" stopColor={PAPER} />
        <stop offset="1" stopColor={PAPER} />
      </linearGradient>
      <linearGradient id={ids.leafLeft} x1="1" y1="0" x2="0" y2="0">
        <stop offset="0" stopColor={PAPER_DEEP} />
        <stop offset="0.16" stopColor={PAPER_EDGE} />
        <stop offset="0.55" stopColor={PAPER} />
        <stop offset="1" stopColor={PAPER} />
      </linearGradient>
      {/* A folded spine is a half-round: groove, highlight, body, groove. */}
      <linearGradient id={ids.fold} x1="0" y1="0" x2="1" y2="0">
        <stop offset="0" stopColor={PAPER_SHADE} />
        <stop offset="0.14" stopColor={PAPER_EDGE} />
        <stop offset="0.34" stopColor={PAPER} />
        <stop offset="0.62" stopColor={PAPER_EDGE} />
        <stop offset="1" stopColor={PAPER_SHADE} />
      </linearGradient>
      <linearGradient id={ids.boardFace} x1="0" y1="0" x2="1" y2="0">
        <stop offset="0" stopColor={PAPER_DEEP} />
        <stop offset="1" stopColor={PAPER_SHADE} />
      </linearGradient>
      <linearGradient id={ids.headFace} x1="0" y1="1" x2="0" y2="0">
        <stop offset="0" stopColor={PAPER} />
        <stop offset="1" stopColor={PAPER_EDGE} />
      </linearGradient>
    </defs>
  );
}

function paintIds(prefix: string): PaintIds {
  return {
    leafRight: `${prefix}-leaf-r`,
    leafLeft: `${prefix}-leaf-l`,
    fold: `${prefix}-fold`,
    boardFace: `${prefix}-board`,
    headFace: `${prefix}-head`,
  };
}

/** The rendered size of `ref`, in CSS px, once it has one. */
function useRenderedSize(ref: RefObject<Element | null>): { w: number; h: number } | null {
  const [size, setSize] = useState<{ w: number; h: number } | null>(null);
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    const measure = () => {
      const { width: w, height: h } = el.getBoundingClientRect();
      if (w < 1 || h < 1) return;
      setSize((prev) => (prev && Math.abs(prev.w - w) < 0.5 && Math.abs(prev.h - h) < 0.5 ? prev : { w, h }));
    };
    measure();
    if (typeof ResizeObserver === 'undefined') return;
    const observer = new ResizeObserver(measure);
    observer.observe(el);
    return () => observer.disconnect();
  }, [ref]);
  return size;
}

/**
 * One drawing cropped to its figures, with its caption under it when it has one. Its numbers grow
 * in drawing units as the drawing shrinks, so on screen they keep `LABEL_PX`; the crop makes room.
 */
function FitDrawing({
  crop,
  ids,
  caption,
  children,
}: {
  crop: (labelSize: number) => Rect;
  ids: PaintIds;
  caption?: DiagramPart;
  children: (labelSize: number) => ReactNode;
}) {
  const ref = useRef<SVGSVGElement>(null);
  const size = useRenderedSize(ref);
  let labelSize = NUMERAL_SIZE;
  let box = crop(labelSize);
  for (let pass = 0; size && pass < 3; pass++) {
    labelSize = Math.max(NUMERAL_SIZE, LABEL_PX / Math.min(size.w / box.w, size.h / box.h));
    box = crop(labelSize);
  }
  const svg = (
    <svg
      ref={ref}
      viewBox={`${num(box.x)} ${num(box.y)} ${num(box.w)} ${num(box.h)}`}
      className={styles.sigFitSvg}
      aria-hidden="true"
      style={{ fontVariantNumeric: 'tabular-nums' }}
    >
      <PaintDefs ids={ids} />
      {children(labelSize)}
    </svg>
  );
  if (!caption) return svg;
  return (
    <div className={styles.sigFitCell}>
      {svg}
      <p className={styles.sigFitCaption}>
        <PartWords part={caption} />
      </p>
    </div>
  );
}

/** A separator that may end a wrapped line but never start one. */
const SEP = '\u00a0· ';

function PartWords({ part }: { part: DiagramPart }) {
  return (
    <span>
      <strong>{part.name}</strong>
      {part.notes.map((note) => `${SEP}${note}`).join('')}
    </span>
  );
}

/** The captions of the figures. The bolt note pointed at a leaf; out of the drawing it joins the gathering's caption. */
function captionsOf(words: DiagramWords, bolt: string | null): DiagramPart[] {
  return bolt
    ? words.parts.map((part, i) => (i === 0 ? { ...part, notes: [...part.notes, bolt] } : part))
    : words.parts;
}

/** Which of the figure's words the stage shows itself, outside the figure: see `SignatureDiagramWords`. */
export type SignatureWordsOutside = 'all' | 'head';

/** The title and the gathering mode, then (`all`) the captions of the figures, as text that wraps. */
function Words({
  words,
  bolt,
  show,
  place,
}: {
  words: DiagramWords;
  bolt: string | null;
  show: SignatureWordsOutside;
  place: 'figure' | 'stage';
}) {
  return (
    <div className={styles.sigWords} data-place={place} data-testid="impose-preview-signatures-words">
      <p className={styles.sigWordsRow}>
        <strong>{words.title}</strong>
        <span>{words.subtitle}</span>
      </p>
      {show === 'all' && (
        <p className={styles.sigWordsRow}>
          {captionsOf(words, bolt).map((part) => (
            <PartWords key={part.name} part={part} />
          ))}
        </p>
      )}
    </div>
  );
}

/** The figure's words for the stage to show beside the drawing, when the figure leaves them out. */
export function SignatureDiagramWords({
  show,
  ...props
}: SignatureDiagram3DProps & { show: SignatureWordsOutside }) {
  const { t, tp } = useI18n();
  const model = diagramModel(props, t, tp);
  return <Words words={model.words} bolt={model.bolt} show={show} place="stage" />;
}

export function SignatureDiagram3D(
  props: SignatureDiagram3DProps & {
    /** Set on a stage too small for the words: see `SignatureFit`. */
    fit?: SignatureFit | null;
    /** The words the stage shows itself with `SignatureDiagramWords`. */
    wordsOutside?: SignatureWordsOutside | null;
  },
) {
  const {
    format,
    sewingLayout,
    collationMarks,
    collationInk = PAPER_INK,
    creepMm = 0,
    linked = null,
    className,
    fit = null,
    wordsOutside = null,
  } = props;
  const { t, tp } = useI18n();
  const uid = useId().replace(/[^a-zA-Z0-9_-]/g, '');
  const ids = paintIds(uid);
  const model = diagramModel(props, t, tp);
  const { sigs, sheetsOf, single, heroSheets, bifoliaPerSheet, drawnSheets, heroLeafH, sewing, words } = model;
  const { title, subtitle } = words;

  const pageW = 93;
  const pageH = 136;
  const stair = collationStair(sigs, heroLeafH);
  const heroCollation = collationMarks ? { centre: stair.centre(0), height: stair.markHeight } : null;
  const hero = (labelSize: number, compact: boolean): GatheringSpec => ({
    ox: single ? 170 : 80,
    oy: single ? 215 : 210,
    leafW: single ? 100 : pageW,
    leafH: heroLeafH,
    sheets: heroSheets,
    bifoliaPerSheet,
    creepMm,
    sewing,
    collationMark: heroCollation,
    collationInk,
    format,
    linked,
    wide: single,
    labelSize,
    compact,
  });
  const bookblock = (labelSize: number, shift = 0) => (
    <Bookblock
      spec={{
        centreX: 288 + shift,
        baseY: 218,
        pageW,
        pageH,
        maxSpine: 114,
        sigCount: sigs,
        sheetsOf,
        bifoliaPerSheet,
        sewing,
        collation: collationMarks,
        collationInk,
        linked,
        labelSize,
      }}
      ids={ids}
    />
  );

  const data = {
    'data-bifolia-per-sheet': bifoliaPerSheet,
    'data-gathering-bifolia': heroSheets * bifoliaPerSheet,
    'data-drawn-sheets': drawnSheets,
    'data-drawn-bifolia': drawnSheets * bifoliaPerSheet,
    'data-sewing-margin': sewingLayout?.station_centres_mm[0],
    'data-sewing-tape': sewingLayout?.tape_width_mm,
    'data-testid': 'impose-preview-signatures',
    'data-linked': linked === 'gathering' ? '' : undefined,
  };

  if (fit) {
    const clamped = heroSheets > drawnSheets;
    // Figure bounds in drawing units, measured at the figure's own scale, plus room for the
    // numbers at `labelSize`. Notes beside a single gathering may run into the stage's spare width.
    const gatheringCrop = (labelSize: number) => {
      const grow = labelSize / NUMERAL_SIZE;
      const base = single
        ? rect(100, 40 - 1.1 * labelSize, 282 + 0.6 * labelSize, 225)
        : rect(12, 40 - 1.1 * labelSize, 178 + 1.4 * labelSize, 226);
      const badgeRight = single ? 146 : 59;
      const badgeTop = single ? 206 : 201;
      return clamped ? union(base, rect(badgeRight - 39 * grow, badgeTop, badgeRight, badgeTop + 1 + 12 * grow)) : base;
    };
    const bookblockCrop = (labelSize: number, shift = 0) =>
      rect(214 - 0.8 * labelSize + shift, 34, 367 + shift, 226 + 1.05 * labelSize);
    // In one drawing, large sheet numerals need the bookblock moved away from the gathering, or
    // the numeral of the outer sheet would read as a label of the first signature.
    const apart = (labelSize: number) => Math.max(0, 3 * labelSize - 38);
    const gathering = (labelSize: number) => <Gathering spec={hero(labelSize, true)} ids={ids} />;
    // `two`: each drawing carries its own caption, so only the head can be left to the stage.
    const two = fit === 'two';
    const captions = captionsOf(words, model.bolt);
    const inside: SignatureWordsOutside | null =
      wordsOutside === 'all' || (two && wordsOutside === 'head') ? null : two ? 'head' : 'all';
    return (
      <div className={styles.sigFit} data-fit={fit} {...data}>
        <div className={styles.sigFitDrawings}>
          {two || single ? (
            <FitDrawing ids={ids} crop={gatheringCrop} caption={two ? captions[0] : undefined}>
              {gathering}
            </FitDrawing>
          ) : (
            <FitDrawing ids={ids} crop={(size) => union(gatheringCrop(size), bookblockCrop(size, apart(size)))}>
              {(size) => (
                <>
                  {gathering(size)}
                  {bookblock(size, apart(size))}
                </>
              )}
            </FitDrawing>
          )}
          {two && !single && (
            <FitDrawing ids={paintIds(`${uid}-b`)} crop={bookblockCrop} caption={captions[1]}>
              {(size) => bookblock(size)}
            </FitDrawing>
          )}
        </div>
        {inside && <Words words={words} bolt={model.bolt} show={inside} place="figure" />}
      </div>
    );
  }

  const nestedNote = words.parts[0].notes.map((note) => ` · ${note}`).join('');
  const moreNote = words.parts[1]?.notes.map((note) => ` · ${note}`).join('') ?? '';

  return (
    <svg
      viewBox={`0 0 ${VIEW_W} ${VIEW_H}`}
      className={className}
      role="img"
      aria-label={`${title}. ${subtitle}.`}
      style={{ fontVariantNumeric: 'tabular-nums' }}
      {...data}
    >
      <PaintDefs ids={ids} />

      <text x={VIEW_W / 2} y={15} textAnchor="middle" fontSize={11} fontWeight={650} fill={BENCH_INK}>
        {title}
      </text>
      <text x={VIEW_W / 2} y={27.5} textAnchor="middle" fontSize={8.4} fill={BENCH_INK_2}>
        {subtitle}
      </text>

      <Gathering spec={hero(NUMERAL_SIZE, false)} ids={ids} />

      {single ? (
        <text x={VIEW_W / 2} y={246} textAnchor="middle" fontSize={8.6} fill={BENCH_INK_2}>
          <tspan fontWeight={650} fill={BENCH_INK}>
            {words.parts[0].name}
          </tspan>
          {nestedNote}
        </text>
      ) : (
        <>
          {bookblock(SIG_LABEL_SIZE)}
          <text x={96} y={246} textAnchor="middle" fontSize={8.6} fill={BENCH_INK_2}>
            <tspan fontWeight={650} fill={BENCH_INK}>
              {words.parts[0].name}
            </tspan>
            {nestedNote}
          </text>
          <text x={288} y={246} textAnchor="middle" fontSize={8.6} fill={BENCH_INK_2}>
            <tspan fontWeight={650} fill={BENCH_INK}>
              {words.parts[1].name}
            </tspan>
            {moreNote}
          </text>
        </>
      )}
    </svg>
  );
}
