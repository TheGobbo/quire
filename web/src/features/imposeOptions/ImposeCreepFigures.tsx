import { useId } from 'react';
import type { ImpositionSpec, SheetGeometry } from '@/client/types';
import studioStyles from '@/components/studio.module.css';
import { type I18nContextValue, useI18n } from '@/i18n';
import { exaggerationFactor, snapCreepMm } from './exaggeration';
import {
  BENCH_ACCENT,
  BENCH_INK,
  BENCH_INK_2,
  BENCH_INK_3,
  DottedBlock,
  HitArea,
  type ImposePreviewLink,
  PAGE_INK,
  PAPER,
  PAPER_RULE,
  PageLabel,
  PaperStage,
  STAGE_W,
  type ScaleText,
  SheetGuides,
  SolidBlock,
  blockRoom,
  cellAngle,
  frameAt,
  glide,
  labelSizeFor,
  layoutKey,
  minOf,
  pageBlock,
  sampleLadder,
} from './imposePreviewStage';
import styles from '@/features/ribbon/OptionsDialog.module.css';

/** Every creep number the preview prints, at the creep field's 0.001 mm. */
function creepMmText(formatNumber: I18nContextValue['formatNumber'], mm: number): string {
  return formatNumber(snapCreepMm(mm), 3, 2);
}

/** The cross-section's summary line for a signature of `bifolia` nested bifolia. */
function creepSummaryLine(
  { t, formatNumber }: Pick<I18nContextValue, 't' | 'formatNumber'>,
  bifolia: number,
  creepMm: number,
  stepMm: number,
  suggestedCreepMm: number | null,
): string | null {
  if (bifolia <= 1) return t('impose.preview.creepSingleSheet');
  if (creepMm > 0) {
    return t('impose.preview.creepLine', {
      total: creepMmText(formatNumber, creepMm),
      step: creepMmText(formatNumber, stepMm),
    });
  }
  return suggestedCreepMm !== null
    ? t('impose.preview.creepNone', { drift: creepMmText(formatNumber, suggestedCreepMm) })
    : null;
}

/** The Creep Sheet figure's pages and the factor it draws their creep at. */
export function creepSheetLayout(model: SheetGeometry | null) {
  const cells = (model?.cells ?? []).filter((c) => c.w > 0 && c.h > 0);
  const room = blockRoom(minOf(cells.map((c) => c.page_w)));
  return { cells, k: exaggerationFactor(Math.max(0, ...cells.map((c) => Math.abs(c.creep_dx_mm))), room) };
}

/**
 * Creep, Sheet view: the front of the sheet that creeps most. Each page's text block shows twice,
 * dotted where it would sit without creep and solid where creep moves it, the gap exaggerated.
 */
export function CreepSheet({
  imp,
  model,
  rotated,
  showGuides,
  linked,
  ariaLabel,
  withScale,
  scaleNote,
}: {
  imp: ImpositionSpec;
  model: SheetGeometry | null;
  rotated: boolean;
  showGuides: boolean;
  linked: ImposePreviewLink | null;
  ariaLabel: string;
} & ScaleText) {
  const { cells, k } = creepSheetLayout(model);
  const creepLinked = linked === 'creep';
  return (
    <PaperStage
      model={model}
      fallback={{ w: imp.sheet_width_mm, h: imp.sheet_height_mm }}
      rotated={rotated}
      contentKey={layoutKey(model, rotated)}
      ariaLabel={withScale(ariaLabel, k)}
      tip={scaleNote(k)}
      testId="impose-preview-creep-sheet"
      data={{ 'shift-drawn': k.toFixed(2) }}
    >
      {(frame, m) => {
        const size = labelSizeFor(m);
        return (
          <>
            {cells.map((c) => {
              const flatX = c.page_x - c.creep_dx_mm;
              // The block sits on the whole placed page (`page_w`), not on the part left after clipping.
              const base = frame.box(pageBlock(flatX, c.y, c.page_w, c.h));
              const moved = frame.box(pageBlock(flatX + c.creep_dx_mm * k, c.y, c.page_w, c.h));
              return (
                <g key={`${c.col}-${c.row}`} data-creep-mm={Math.abs(c.creep_dx_mm)}>
                  <DottedBlock r={base} />
                  <g data-link="creep" className={styles.previewGlide} style={glide(moved.x - base.x)}>
                    <SolidBlock r={base} linked={creepLinked} testId="impose-preview-creep-block" />
                    <HitArea r={base} band={10} inside />
                    <PageLabel
                      cx={base.x + base.w / 2}
                      cy={base.y + base.h / 2}
                      label={c.label}
                      angle={cellAngle(c, m)}
                      size={Math.max(6, Math.min(size, base.h * 0.4, base.w * 0.4))}
                      fill={PAGE_INK}
                    />
                  </g>
                </g>
              );
            })}
            {showGuides && <SheetGuides model={m} frame={frame} />}
          </>
        );
      }}
    </PaperStage>
  );
}

/** Layers drawn in the Stacked view. */
const MAX_STACKED_LAYERS = 12;
/** Paper shown around the spread in the Stacked view, as a share of a page's width. */
const STACKED_PAD_SHARE = 0.06;

/** The innermost spread of the largest signature: its pages, left to right, and the most it creeps. */
export function stackedSpread(model: SheetGeometry | null, ladder: readonly number[]) {
  const cells = (model?.cells ?? []).filter((c) => c.w > 0 && c.h > 0);
  const inner = Math.max(-1, ...cells.map((c) => c.bifolium));
  const pair = cells.filter((c) => c.bifolium === inner).sort((a, b) => a.page_x - b.page_x);
  const pages = pair.length > 1 ? [pair[0], pair[pair.length - 1]] : pair;
  const room = blockRoom(minOf(pages.map((c) => c.page_w)));
  return { pages, k: exaggerationFactor(ladder[ladder.length - 1] ?? 0, room) };
}

/**
 * Creep, Stacked view: a window onto the same sheet around the innermost spread of the largest
 * signature, with the text block of every nested bifolium laid over it, outermost faint, innermost
 * solid. Each layer moves toward the fold by its own creep.
 */
export function CreepStacked({
  model,
  ladder,
  showGuides,
  linked,
  ariaLabel,
  withScale,
  scaleNote,
}: {
  model: SheetGeometry | null;
  ladder: number[];
  showGuides: boolean;
  linked: ImposePreviewLink | null;
  ariaLabel: string;
} & ScaleText) {
  const clipId = `${useId().replace(/[^a-zA-Z0-9_-]/g, '')}-stacked`;
  const { pages, k } = stackedSpread(model, ladder);
  // Each page where it sits without creep, at its whole placed width (`w` is clipped to the cell).
  const flat = pages.map((c) => ({ x: c.page_x - c.creep_dx_mm, y: c.y, w: c.page_w, h: c.h }));
  const layers = sampleLadder(ladder, MAX_STACKED_LAYERS);
  const creepLinked = linked === 'creep';

  if (!model || pages.length === 0) {
    return (
      <svg
        viewBox={`0 0 ${STAGE_W} ${STAGE_W / 2}`}
        className={styles.bookOptSvgPlain}
        role="img"
        aria-label={ariaLabel}
        data-testid="impose-preview-creep-stacked"
        data-layers={0}
      />
    );
  }

  // The window: the spread and a little paper around it, never past the sheet's edges.
  const pad = STACKED_PAD_SHARE * Math.min(...flat.map((r) => r.w));
  const x0 = Math.max(0, Math.min(...flat.map((r) => r.x)) - pad);
  const x1 = Math.min(model.sheet_w, Math.max(...flat.map((r) => r.x + r.w)) + pad);
  const y0 = Math.max(0, Math.min(...flat.map((r) => r.y)) - pad);
  const y1 = Math.min(model.sheet_h, Math.max(...flat.map((r) => r.y + r.h)) + pad);
  const s = STAGE_W / (x1 - x0);
  const viewH = (y1 - y0) * s;
  const frame = frameAt(model, s, -x0 * s, (y1 - model.sheet_h) * s);
  // A pair printed head-down on this face is turned back up, so the spread reads as an open book.
  const turned = cellAngle(pages[0], model) === 180;
  const size = Math.min(16, Math.max(8, flat[0].h * s * 0.12));

  return (
    <svg
      viewBox={`0 0 ${STAGE_W} ${viewH}`}
      className={styles.bookOptSvgPlain}
      role="img"
      aria-label={withScale(ariaLabel, k)}
      data-testid="impose-preview-creep-stacked"
      data-layers={layers.length}
      data-shift-drawn={k.toFixed(2)}
      data-q-tip={scaleNote(k) ?? undefined}
      data-q-tip-place={scaleNote(k) ? 'pointer' : undefined}
    >
      <defs>
        <clipPath id={clipId}>
          <rect width={STAGE_W} height={viewH} rx={2} />
        </clipPath>
      </defs>
      <rect width={STAGE_W} height={viewH} rx={2} fill={PAPER} data-testid="impose-preview-paper" />
      <g clipPath={`url(#${clipId})`}>
        <g transform={turned ? `rotate(180 ${STAGE_W / 2} ${viewH / 2})` : undefined}>
          {showGuides && <SheetGuides model={model} frame={frame} />}
          {flat.map((r, i) => (
            <DottedBlock key={`d${i}`} r={frame.paperBox(pageBlock(r.x, r.y, r.w, r.h))} />
          ))}
          {layers.map((j, i) => {
            const value = ladder[j] ?? 0;
            const opacity = layers.length > 1 ? 0.25 + (0.75 * i) / (layers.length - 1) : 1;
            const innermost = i === layers.length - 1;
            return pages.map((c, p) => {
              const b = frame.paperBox(pageBlock(flat[p].x, flat[p].y, flat[p].w, flat[p].h));
              // Toward the fold: the same way the engine moves this page.
              const dx = Math.sign(c.creep_dx_mm) * value * k * s;
              return (
                <g
                  key={`${j}-${p}`}
                  data-link="creep"
                  className={styles.previewGlide}
                  style={glide(dx)}
                  opacity={opacity}
                >
                  <SolidBlock r={b} linked={creepLinked} testId={innermost ? 'impose-preview-creep-block' : undefined} />
                  <HitArea r={b} band={8} inside />
                  {innermost && (
                    <PageLabel
                      cx={b.x + b.w / 2}
                      cy={b.y + b.h / 2}
                      label={c.label}
                      // The number turns with its page; the turned group then turns it upright, so no rule.
                      angle={cellAngle(c, model)}
                      ruled={(cellAngle(c, model) + (turned ? 180 : 0)) % 360 !== 0}
                      size={size}
                      fill={PAGE_INK}
                    />
                  )}
                </g>
              );
            });
          })}
        </g>
      </g>
      <rect
        x={0.55}
        y={0.55}
        width={STAGE_W - 1.1}
        height={viewH - 1.1}
        rx={2}
        fill="none"
        stroke={PAPER_RULE}
        strokeWidth={1.1}
      />
    </svg>
  );
}

/** Bifolia drawn in the Edge view, always including the outermost and the innermost. */
const MAX_CREEP_BIFOLIA = 8;

/**
 * Creep, Edge view: the largest signature seen from its head, nested bifolia wrapping the spine.
 * Paper thickness is drawn larger than life (one bend stands for one caliper), and each leaf's
 * text block moves toward the spine by the engine's creep for that bifolium.
 */
export function CreepEdge({
  ladder,
  spineFoldLayers,
  creepMm,
  stepMm,
  suggestedCreepMm,
  caliperMm,
  showGuides,
  linked,
  ariaLabel,
}: {
  /** The engine's creep per nested bifolium of the largest signature, outermost first. */
  ladder: number[];
  spineFoldLayers: number;
  creepMm: number;
  stepMm: number;
  suggestedCreepMm: number | null;
  caliperMm: number;
  showGuides: boolean;
  linked: ImposePreviewLink | null;
  ariaLabel: string;
}) {
  const { t, formatNumber } = useI18n();
  const perSheet = Math.max(1, spineFoldLayers);
  const values = ladder.length > 0 ? ladder : [0];
  const bifolia = values.length;

  const cy = 48;
  const spineX = 58;
  const g = Math.min(8, 40 / bifolia);
  const halfLen = 296;
  // Each bifolium wraps the layers inside it, so its fore-edge sits one bend (π·g/2) further out.
  // That push-out stands for one caliper, which fixes the drawing's mm → px scale.
  // mirrors crates/quire-core/src/impose/geometry.rs (caliper_creep_mm)
  const pushPx = (Math.PI * g) / 2;
  const pxPerMm = pushPx / Math.max(0.01, caliperMm);
  // Along the paper from the fold; past the largest bend (π·40/2) so blocks sit on the flat leaf.
  const blockStart = 72;
  const blockLen = 160;
  const blockOff = Math.min(1.1, g * 0.4);
  const blockW = Math.min(1.6, g * 0.55);
  const creepLinked = linked === 'creep';

  const leaves = sampleLadder(values, MAX_CREEP_BIFOLIA).map((j) => {
    const r = (bifolia - j) * g;
    const bend = (Math.PI * r) / 2;
    const b0 = spineX + blockStart - bend;
    return {
      key: j,
      outerOfSheet: j % perSheet === 0,
      r,
      end: spineX + halfLen - bend,
      b0,
      b1: b0 + blockLen,
      // A drawn shift stops at the fold, however large the creep.
      shift: Math.min(blockStart - bend, values[j] * pxPerMm),
    };
  });
  const outer = leaves[0];
  const lineTip = t('impose.preview.creepEdgeLineTip');
  const tip = [
    t('impose.preview.creepExaggerated'),
    creepSummaryLine({ t, formatNumber }, bifolia, creepMm, stepMm, suggestedCreepMm),
  ]
    .filter(Boolean)
    .join(' · ');

  return (
    <svg
      viewBox={`0 0 ${STAGE_W} 96`}
      className={styles.bookOptSvgPlain}
      role="img"
      // The tip is hover-only, so a screen reader hears the same facts here.
      aria-label={[ariaLabel, tip, lineTip].join(' · ')}
      data-testid="impose-preview-creep"
      data-bifolia-per-sheet={perSheet}
      data-drawn-bifolia={leaves.length}
      data-q-tip={tip}
      data-q-tip-place="pointer"
    >
      {/* Transparent hit area so the tip answers anywhere over the figure, not only on its strokes. */}
      <rect width={STAGE_W} height={96} fill="transparent" pointerEvents="all" />
      {leaves.map((l) => (
        <g key={l.key}>
          {/* A printed sheet's outer bifolium carries its outline; bifolia folded inside it are lighter. */}
          <path
            d={`M ${l.end} ${cy - l.r} L ${spineX} ${cy - l.r} A ${l.r} ${l.r} 0 0 0 ${spineX} ${cy + l.r} L ${l.end} ${cy + l.r}`}
            fill="none"
            stroke={l.outerOfSheet ? BENCH_INK_2 : BENCH_INK_3}
            strokeWidth={l.outerOfSheet ? 0.9 : 0.6}
          />
          {/* Printed text block on each leaf: creep pulls inner bifolia toward the spine. */}
          <g data-link="creep" className={styles.previewGlide} style={glide(-l.shift)}>
            {[cy - l.r - blockOff, cy + l.r + blockOff].map((y) => (
              <g key={y}>
                <line
                  x1={l.b0}
                  y1={y}
                  x2={l.b1}
                  y2={y}
                  stroke="transparent"
                  strokeWidth={12}
                  vectorEffect="non-scaling-stroke"
                  pointerEvents="stroke"
                />
                <line
                  x1={l.b0}
                  y1={y}
                  x2={l.b1}
                  y2={y}
                  stroke={creepLinked ? BENCH_ACCENT : BENCH_INK}
                  strokeWidth={creepLinked ? 2 : blockW}
                  data-testid="impose-preview-creep-edge-block"
                />
              </g>
            ))}
          </g>
        </g>
      ))}
      {/* Where the outer bifolium's text block ends: inner blocks line up with it at the ideal creep. */}
      <g data-testid="impose-preview-creep-edge-line" data-q-tip={lineTip} data-q-tip-place="pointer">
        <line
          x1={outer.b1}
          y1={cy - outer.r - 6}
          x2={outer.b1}
          y2={cy + outer.r + 6}
          stroke="transparent"
          strokeWidth={16}
          vectorEffect="non-scaling-stroke"
          pointerEvents="stroke"
        />
        <line
          x1={outer.b1}
          y1={cy - outer.r - 6}
          x2={outer.b1}
          y2={cy + outer.r + 6}
          stroke={BENCH_INK_3}
          strokeWidth={0.8}
          strokeDasharray="1.5 2"
        />
      </g>
      {showGuides && (
        <line
          className={`${studioStyles.npGuide} ${studioStyles.npGuideBench}`}
          x1={outer.end}
          y1={cy - outer.r - 8}
          x2={outer.end}
          y2={cy + outer.r + 8}
        />
      )}
    </svg>
  );
}
