import type { CSSProperties, ReactNode } from 'react';
import type {
  ImpositionSpec,
  ImpositionSummary,
  SheetGeometry,
} from '@/client/types';
import studioStyles from '@/components/studio.module.css';
import type { I18nContextValue } from '@/i18n';
import type { OptionsPreviewRenderContext } from '@/ui';
import {
  createDiagramScale,
  DIAGRAM_DIM_PX,
  DIAGRAM_LABEL_PX,
  DiagramBook,
  DiagramBox,
  DiagramPaper,
  DiagramPart,
  DiagramTag,
  type DiagramScale,
} from '@/ui/diagram';
import {
  computeCreepEdge,
  computeSheetDiagramGeo,
  formatDimMm,
  formatScaleNote,
  IMPOSE_SHEET_LONG,
  type ImposeScaleSpecs,
  sampleBifoliumLadder,
  type SheetRect,
} from './imposeDiagramGeometry';
import { ImposeFigure, ImposeSheetFigure, SheetGuides } from './ImposeFigure';
import {
  type ImposeOptionsFormValues,
  type ImposePreviewLink,
  type ImposePreviewTab,
  snapCreepMm,
} from './imposeOptionsModel';
import styles from './ImposeOptions.module.css';

export type CreepView = 'sheet' | 'stacked' | 'edge';

type CssVars = CSSProperties & Record<`--${string}`, string | number | undefined>;

/** Every creep number the preview prints, at the creep field's 0.001 mm precision. */
export function creepMmText(formatNumber: I18nContextValue['formatNumber'], mm: number): string {
  return formatNumber(snapCreepMm(mm), 3, 2);
}

/** True-value summary sentence for the Creep stage foot (never derived from schematic pixels). */
export function creepSummaryLine(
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

const BLOCK_INSET = 0.14;

function pageTextBlock(r: SheetRect): SheetRect {
  return {
    l: r.l + r.w * BLOCK_INSET,
    t: r.t + r.h * 0.12,
    w: r.w * (1 - 2 * BLOCK_INSET),
    h: r.h * 0.76,
  };
}

/** Leave a fifth of the gutter clear even at maximum creep. Shrink the whole curve so
 * every step still moves on pages narrower than the diagram kit's usual pixel floor. */
function drawnCreep(scale: DiagramScale, spec: ImposeScaleSpecs['creep'], mm: number, cellW: number) {
  const limit = cellW * BLOCK_INSET * 0.8;
  const peak = scale.scaled(spec, spec.max);
  return scale.scaled(spec, mm) * (peak > limit ? limit / peak : 1);
}

function boxVars(r: SheetRect): CssVars {
  return {
    '--x-l': Math.round(r.l * 100) / 100,
    '--x-t': Math.round(r.t * 100) / 100,
    '--x-w': Math.round(r.w * 100) / 100,
    '--x-h': Math.round(r.h * 100) / 100,
  };
}

export interface RenderCreepFigureInput {
  ctx: OptionsPreviewRenderContext<ImposeOptionsFormValues, ImposePreviewLink, ImposePreviewTab>;
  imp: ImpositionSpec;
  model: SheetGeometry | null;
  summary: ImpositionSummary | null;
  ladder: readonly number[];
  caliperMm: number;
  creepView: CreepView;
  rotated: boolean;
  showGuides: boolean;
  specs: ImposeScaleSpecs;
  t: I18nContextValue['t'];
  formatNumber: I18nContextValue['formatNumber'];
}

export interface RenderedCreepFigure {
  readonly figure: ReactNode;
  readonly caption: string;
  readonly notToScale: boolean;
  readonly notToScaleTip: string | null;
  readonly showLegend: boolean;
}

/** Max stacked sheets drawn so a 64-sheet signature stays legible at every viewport. */
const MAX_STACKED_SHEETS = 6;

/**
 * Renders the Creep preview (`sheet`, `stacked`, or `edge`) on `web/src/ui/diagram/` using the
 * monotonic schematic scale (`scale.ts`) and true-value dimension labels.
 */
export function renderCreepDiagram({
  ctx,
  imp,
  model,
  summary,
  ladder,
  caliperMm,
  creepView,
  rotated,
  showGuides,
  specs,
  t,
  formatNumber,
}: RenderCreepFigureInput): RenderedCreepFigure {
  const effectiveCreepMm = summary?.effective_creep_mm ?? imp.creep_mm ?? 0;
  const stepMm = summary?.creep_step_mm ?? 0;
  const suggestedCreepMm = summary?.suggested_creep_mm ?? null;
  const perSheet = Math.max(1, summary?.spine_fold_layers ?? 1);
  const values = ladder.length > 0 ? ladder : [0];
  // The ladder holds one entry per bifolium of the largest real signature; the spec's estimate
  // stands in only until the engine replies.
  const bifolia = ladder.length > 0 ? ladder.length : imp.sheets_per_signature * perSheet;
  const hasCreep = effectiveCreepMm > 0 && bifolia > 1;
  const mmUnit = t('unit.mm');
  const creepDimValue = formatDimMm(effectiveCreepMm, mmUnit, formatNumber, 2);
  const creepLinked = ctx.isLinked('creep');
  const summaryText = creepSummaryLine(
    { t, formatNumber },
    bifolia,
    effectiveCreepMm,
    stepMm,
    suggestedCreepMm,
  );
  // The legend already names dotted outer vs solid inner, so the caption carries the true-value
  // summary alone and stays one line as creep changes.
  const baseCaption = summaryText ?? t('impose.preview.captionCreep');

  const creepAria = t('impose.preview.creepAria', {
    format: t(
      imp.format === 'quarto'
        ? 'impose.preview.formatQuarto'
        : imp.format === 'octavo'
          ? 'impose.preview.formatOctavo'
          : imp.format === 'sextodecimo'
            ? 'impose.preview.formatSextodecimo'
            : 'impose.preview.formatFolio',
    ),
  });

  if (creepView === 'edge') {
    const { width: W, spineX, outerRadius, guideX, leaves } = computeCreepEdge(values, caliperMm, specs.caliper);
    const H = 130;
    const scale = createDiagramScale(ctx.box, W, H);
    const yc = H / 2;
    const inner = leaves[leaves.length - 1];
    const guideTop = yc - outerRadius - scale.u(6);
    const guideHeight = 2 * (outerRadius + scale.u(6));
    const dimRise = hasCreep ? Math.min(scale.u(12), guideTop / 2) : 0;
    const partWidth = Math.max(scale.u(DIAGRAM_DIM_PX), inner.shift);
    const partL = hasCreep ? inner.inkEnd - inner.shift : guideX - partWidth / 2;
    const lineTip = t('impose.preview.creepEdgeLineTip');

    const figure = (
      <ImposeFigure
        tab="creep"
        view="edge"
        testId="impose-preview-creep"
        data={{ 'data-bifolia-per-sheet': perSheet, 'data-drawn-bifolia': leaves.length }}
      >
        <DiagramBook
          scale={scale}
          w={W}
          h={H}
          ariaLabel={[creepAria, t('impose.preview.creepExaggerated'), summaryText, lineTip]
            .filter(Boolean)
            .join(' · ')}
        >
          <svg className={styles.guideSvg} viewBox={`0 0 ${W} ${H}`} aria-hidden="true">
            {leaves.map(({ index, radius, edge, inkStart, inkEnd, shift }) => {
              const top = yc - radius;
              const bottom = yc + radius;
              const outerOfSheet = index % perSheet === 0;
              return (
                <g key={index} data-testid="impose-preview-creep-edge-block" data-creep-mm={values[index]}>
                  <path
                    d={`M ${edge} ${top} H ${spineX} A ${radius} ${radius} 0 0 0 ${spineX} ${bottom} H ${edge}`}
                    fill="none"
                    stroke={outerOfSheet ? 'var(--q-ink-secondary)' : 'var(--q-ink-muted)'}
                    strokeWidth={outerOfSheet ? 0.9 : 0.6}
                  />
                  <path
                    className={styles.previewGlide}
                    style={{ transform: `translateX(${-shift}px)` }}
                    d={`M ${inkStart} ${top - 1.1} H ${inkEnd} M ${inkStart} ${bottom + 1.1} H ${inkEnd}`}
                    stroke="var(--q-accent)"
                    strokeWidth={1.5}
                  />
                </g>
              );
            })}
            <line
              className={`${studioStyles.npGuide} ${studioStyles.npGuideBench}`}
              x1={guideX}
              y1={guideTop}
              x2={guideX}
              y2={guideTop + guideHeight}
              vectorEffect="non-scaling-stroke"
            />
          </svg>
          <DiagramTag
            text={t('impose.preview.diagram.outerSheet')}
            l={spineX + 6}
            t={yc - outerRadius - scale.u(24)}
            w={95}
            h={scale.u(16)}
            align="start"
            bench
          />
          {leaves.length > 1 && (
            <DiagramTag
              text={t('impose.preview.diagram.centreSheet')}
              l={spineX + 6}
              t={yc - scale.u(8)}
              w={95}
              h={scale.u(16)}
              align="start"
              bench
            />
          )}
          <DiagramTag
            text={t('impose.preview.creepExaggerated')}
            l={0}
            t={yc + outerRadius + scale.u(8)}
            w={W}
            h={scale.u(16)}
            bench
          />
          <DiagramPart
            part="creep"
            l={partL}
            t={guideTop - dimRise}
            w={partWidth}
            h={guideHeight + dimRise}
            linked={creepLinked}
            alwaysShowDim={hasCreep}
            dim={hasCreep ? 'h' : undefined}
            dimValue={hasCreep ? creepDimValue : undefined}
            onClick={() => ctx.onPartClick('creep')}
          >
            <div
              className={styles.edgeGuideHit}
              style={{
                '--x-l': guideX - partL,
                '--x-t': dimRise,
                '--x-h': guideHeight,
              } as CssVars}
              data-testid="impose-preview-creep-edge-line"
              data-q-tip={lineTip}
              data-q-tip-place="pointer"
            />
          </DiagramPart>
        </DiagramBook>
      </ImposeFigure>
    );

    return {
      figure,
      caption: baseCaption,
      notToScale: true,
      notToScaleTip: t('impose.preview.creepExaggerated'),
      showLegend: false,
    };
  }

  if (creepView === 'stacked') {
    const sampled = sampleBifoliumLadder(values, MAX_STACKED_SHEETS);
    const n = Math.max(1, sampled.length);
    const realW = Math.max(1, model?.sheet_w ?? imp.sheet_width_mm);
    const realH = Math.max(1, model?.sheet_h ?? imp.sheet_height_mm);
    const K = IMPOSE_SHEET_LONG / Math.max(realW, realH);
    const sheetW = realW * K;
    const sheetH = realH * K;
    const off = 9;
    const W = sheetW + (n - 1) * off;
    const H = sheetH + (n - 1) * off;
    const scale = createDiagramScale(ctx.box, W, H);
    // Each layer is one bifolium: two pages side by side inside the sheet margin.
    const realMargin = Math.max(0, imp.sheet_margin_mm ?? 0);
    const mg =
      realMargin > 0
        ? scale.scaled(specs.sheetMargin, realMargin, Math.min(sheetW, sheetH) * 0.12)
        : 0;
    const pageW = Math.max(1, sheetW - 2 * mg) / 2;
    const pageH = Math.max(1, sheetH - 2 * mg);
    // Reserve a line on the paper for the caption. At extreme aspect ratios keep the
    // numbered blocks legible and omit the caption rather than drawing over them.
    const block = pageTextBlock({ l: mg, t: mg, w: pageW, h: pageH });
    const labelH = scale.u(DIAGRAM_LABEL_PX);
    const labelTop = sheetH - scale.edge - labelH;
    const available = labelTop - scale.edge - block.t;
    const showLabel = available >= scale.u(24) && sheetW >= scale.u(100);
    const lb = { ...block, h: showLabel ? Math.min(block.h, available) : block.h };
    const rb = { ...lb, l: lb.l + pageW };
    const drawn = hasCreep ? drawnCreep(scale, specs.creep, effectiveCreepMm, pageW) : 0;
    const maxLadder = values[values.length - 1] ?? effectiveCreepMm;
    const k = hasCreep && effectiveCreepMm * K > 0 ? drawn / (effectiveCreepMm * K) : 1;
    const scaleNoteText = hasCreep ? formatScaleNote({ t, formatNumber }, k) : null;

    // The innermost spread's page numbers come from the engine; until it replies none are drawn.
    const validCells = (model?.cells ?? []).filter((c) => c.w > 0 && c.h > 0);
    const innerBifolium = Math.max(-1, ...validCells.map((c) => c.bifolium));
    const innerPair = validCells
      .filter((c) => c.bifolium === innerBifolium)
      .sort((a, b) => a.page_x - b.page_x);
    const leftLabel = innerPair[0]?.label ?? null;
    const rightLabel = innerPair.length > 1 ? innerPair[innerPair.length - 1].label : null;

    const frontOx = (n - 1) * off;
    const frontOy = (n - 1) * off;

    const figure = (
      <ImposeFigure
        tab="creep"
        view="stacked"
        testId="impose-preview-creep-stacked"
        data={{ 'data-layers': n, 'data-shift-drawn': k.toFixed(2) }}
      >
        <DiagramBook
          scale={scale}
          w={W}
          h={H}
          ariaLabel={[creepAria, scaleNoteText].filter(Boolean).join(' · ')}
        >
          {Array.from({ length: n }, (_, layerIdx) => {
            const ox = layerIdx * off;
            const oy = layerIdx * off;
            const ladderIdx = sampled[layerIdx] ?? 0;
            const val = values[ladderIdx] ?? 0;
            const ratio =
              hasCreep && maxLadder > 0
                ? val / maxLadder
                : n > 1
                  ? layerIdx / (n - 1)
                  : 0;
            const shift = drawn * ratio;
            const innermost = layerIdx === n - 1;
            return (
              <div key={layerIdx} style={{ display: 'contents' }}>
                <DiagramPaper
                  l={ox}
                  t={oy}
                  w={sheetW}
                  h={sheetH}
                  testId={innermost ? 'impose-preview-paper' : undefined}
                >
                  {showGuides && (
                    <svg className={styles.guideSvg} aria-hidden="true">
                      <line className={studioStyles.npGuide} x1="50%" y1="0%" x2="50%" y2="100%" />
                    </svg>
                  )}
                </DiagramPaper>
                {innermost && (
                  <>
                    <DiagramBox
                      variant="outlineDotted"
                      l={ox + lb.l}
                      t={oy + lb.t}
                      w={lb.w}
                      h={lb.h}
                    />
                    <DiagramBox
                      variant="outlineDotted"
                      l={ox + rb.l}
                      t={oy + rb.t}
                      w={rb.w}
                      h={rb.h}
                    />
                  </>
                )}
                <div
                  className={`${styles.dgLayer} ${styles.previewGlide}`}
                  style={{ transform: `translateX(${(shift * scale.pz).toFixed(2)}px)` }}
                >
                  <DiagramBox
                    variant="outline"
                    l={ox + lb.l}
                    t={oy + lb.t}
                    w={lb.w}
                    h={lb.h}
                    testId={innermost ? 'impose-preview-creep-block' : undefined}
                  />
                  {innermost && leftLabel !== null && (
                    <div
                      className={styles.dgBlockLabel}
                      style={boxVars({ l: ox + lb.l, t: oy + lb.t, w: lb.w, h: lb.h })}
                    >
                      <span data-page-label={leftLabel}>{leftLabel}</span>
                    </div>
                  )}
                </div>
                <div
                  className={`${styles.dgLayer} ${styles.previewGlide}`}
                  style={{ transform: `translateX(${(-shift * scale.pz).toFixed(2)}px)` }}
                >
                  <DiagramBox
                    variant="outline"
                    l={ox + rb.l}
                    t={oy + rb.t}
                    w={rb.w}
                    h={rb.h}
                    testId={innermost ? 'impose-preview-creep-block' : undefined}
                  />
                  {innermost && rightLabel !== null && (
                    <div
                      className={styles.dgBlockLabel}
                      style={boxVars({ l: ox + rb.l, t: oy + rb.t, w: rb.w, h: rb.h })}
                    >
                      <span data-page-label={rightLabel}>{rightLabel}</span>
                    </div>
                  )}
                </div>
              </div>
            );
          })}
          {showLabel && (
            <DiagramTag
              text={t('impose.preview.diagram.centreSheet')}
              l={frontOx}
              t={frontOy + labelTop}
              w={sheetW}
              h={labelH}
              onPaperLabel
              strong
            />
          )}
          <DiagramPart
            part="creep"
            l={frontOx + sheetW / 2 - scale.u(40)}
            t={frontOy + scale.u(20)}
            w={scale.u(80)}
            h={Math.max(scale.u(24), sheetH - scale.u(48))}
            linked={creepLinked}
            dim={hasCreep ? 'h' : undefined}
            dimValue={hasCreep ? creepDimValue : undefined}
            onClick={() => ctx.onPartClick('creep')}
          />
        </DiagramBook>
      </ImposeFigure>
    );

    return {
      figure,
      caption: baseCaption,
      notToScale: Boolean(scaleNoteText) || (imp.sheet_margin_mm ?? 0) > 0,
      notToScaleTip: scaleNoteText,
      showLegend: true,
    };
  }

  // Sub-view: Creep Sheet (all cells on the innermost sheet of the largest signature).
  const g = computeSheetDiagramGeo(imp, model, ctx.box, specs, { rotated });
  const { scale } = g;
  const maxCellCreep = Math.max(0, ...g.cells.map((c) => Math.abs(c.creepDxMm)));
  const maxRefMm = maxCellCreep > 0 ? maxCellCreep : effectiveCreepMm;
  const minCellW = Math.min(...g.cells.map((c) => c.flatRect.w), g.cw);
  const drawnMax =
    hasCreep && maxRefMm > 0
      ? drawnCreep(scale, specs.creep, maxRefMm, minCellW)
      : 0;
  const k = hasCreep && maxRefMm * g.K > 0 ? drawnMax / (maxRefMm * g.K) : 1;
  const scaleNoteText = hasCreep ? formatScaleNote({ t, formatNumber }, k) : null;

  const firstLeft = g.cells[0]?.flatRect;
  const firstRight = g.cells[1]?.flatRect;
  const partBlock = firstRight ? pageTextBlock(firstRight) : firstLeft ? pageTextBlock(firstLeft) : null;
  const partL = partBlock
    ? hasCreep
      ? partBlock.l - drawnMax
      : Math.max(0, g.midX - scale.u(20))
    : g.midX - scale.u(20);
  const partW = hasCreep
    ? Math.max(scale.u(DIAGRAM_DIM_PX), drawnMax)
    : scale.u(40);
  const partT = partBlock ? partBlock.t : g.mg + scale.u(12);
  const partH = partBlock ? partBlock.h : Math.max(scale.u(24), g.H - 2 * g.mg - scale.u(24));

  const sheetContent = (
    <>
      <DiagramPaper l={0} t={0} w={g.W} h={g.H} testId="impose-preview-paper">
        {showGuides && <SheetGuides g={g} />}
      </DiagramPaper>
      {g.cells.map((c) => {
        const block = pageTextBlock(c.flatRect);
        const dir =
          c.creepDxMm !== 0
            ? Math.sign(c.creepDxMm)
            : c.col % 2 === 0
              ? 1
              : -1;
        const share =
          maxCellCreep > 0 ? Math.abs(c.creepDxMm) / maxCellCreep : 1;
        const shiftPx = hasCreep ? dir * drawnMax * share * scale.pz : 0;
        const small = Math.min(block.w, block.h) * scale.pz < 36;
        const turned = c.angle === 180;
        return (
          <div
            key={c.key}
            style={{ display: 'contents' }}
            data-creep-mm={Math.abs(c.creepDxMm)}
          >
            <DiagramBox
              variant="outlineDotted"
              l={block.l}
              t={block.t}
              w={block.w}
              h={block.h}
            />
            <div
              className={`${styles.dgLayer} ${styles.previewGlide}`}
              style={{ transform: `translateX(${shiftPx.toFixed(2)}px)` }}
            >
              <DiagramBox
                variant="outline"
                l={block.l}
                t={block.t}
                w={block.w}
                h={block.h}
                testId="impose-preview-creep-block"
              />
              <div
                className={[
                  styles.dgBlockLabel,
                  small ? styles.dgBlockLabelSmall : '',
                  turned ? styles.dgBlockLabelTurned : '',
                ]
                  .filter(Boolean)
                  .join(' ')}
                style={boxVars(block)}
              >
                <span data-page-label={c.label}>
                  {c.label}
                  {turned && (
                    <i className={styles.dgCellBaseline} data-testid="impose-preview-turned-baseline" />
                  )}
                </span>
              </div>
            </div>
          </div>
        );
      })}
      <DiagramPart
        part="creep"
        l={partL}
        t={partT}
        w={partW}
        h={partH}
        linked={creepLinked}
        dim={hasCreep ? 'h' : undefined}
        dimPlacement="in"
        dimValue={hasCreep ? creepDimValue : undefined}
        onClick={() => ctx.onPartClick('creep')}
      />
    </>
  );

  const figure = (
    <ImposeSheetFigure
      tab="creep"
      view="sheet"
      testId="impose-preview-creep-sheet"
      g={g}
      rotated={rotated}
      ariaLabel={[creepAria, scaleNoteText].filter(Boolean).join(' · ')}
      data={{ 'data-shift-drawn': k.toFixed(2) }}
    >
      {sheetContent}
    </ImposeSheetFigure>
  );

  return {
    figure,
    caption: baseCaption,
    notToScale: Boolean(scaleNoteText) || (imp.sheet_margin_mm ?? 0) > 0,
    notToScaleTip: scaleNoteText,
    showLegend: true,
  };
}
