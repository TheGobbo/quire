import { type CSSProperties, type ReactNode, useState } from 'react';
import {
  Creep,
  FlipSide,
  RotateSheet,
  Ruler,
  SheetFold,
  StackedPages,
} from '@/ui/icons';
import type {
  ContractBounds,
  DuplexMode,
  ImpositionFormat,
  ImpositionPreviewResult,
  ImpositionSpec,
  ImpositionSummary,
  MarkLineStyle,
  MarkTone,
} from '@/client/types';
import type { I18nContextValue } from '@/i18n';
import {
  type OptionsPreviewRenderContext,
  type OptionsPreviewRenderResult,
  QButton,
  QSegmentedControl,
} from '@/ui';
import {
  DiagramBar,
  DiagramBox,
  DiagramPaper,
  DiagramPart,
  DiagramTag,
} from '@/ui/diagram';
import {
  buildImposeScaleSpecs,
  computeSchematicDuplexShift,
  computeSchematicSewingStations,
  computeSheetDiagramGeo,
  type DrawnMarkLine,
  formatDimMm,
  formatScaleNote,
  lineRect,
  mapMarkBoxes,
  mapMarkLines,
  mapThroughCellsToDiagram,
  markHitRects,
  type SheetDiagramCell,
  type SheetDiagramGeo,
  type SheetRect,
} from './imposeDiagramGeometry';
import { type CreepView, renderCreepDiagram } from './ImposeCreepFigures';
import { ImposeSheetFigure } from './ImposeFigure';
import {
  buildDefaultSewing,
  type ImposeOptionsFormValues,
  type ImposePreviewLink,
  type ImposePreviewSide,
  type ImposePreviewTab,
} from './imposeOptionsModel';
import { linkOf } from './imposePreviewStage';
import { SignatureDiagram3D } from './SignatureDiagram3D';
import styles from './ImposeOptions.module.css';

export type { CreepView };

type CssVars = CSSProperties & Record<`--${string}`, string | number | undefined>;

// mirrors crates/quire-core/src/model/imposition.rs (MarkTone)
export function markInk(tone: MarkTone): string {
  const gray = tone === 'light_gray' ? 0.62 : tone === 'dark_gray' ? 0.35 : 0;
  const v = Math.round(gray * 255);
  return `rgb(${v}, ${v}, ${v})`;
}

// Dash pattern, in CSS px, of a printed mark stroke for each MarkLineStyle (enlarged from the PDF's
// pt dashes for legibility; dashed keeps dash > gap and dotted dash < gap, as the PDF does).
export function markDash(style: MarkLineStyle): string | undefined {
  return style === 'dashed' ? '3.1 2.5' : style === 'dotted' ? '1 2.1' : undefined;
}

const FORMAT_LABEL_KEY = {
  folio: 'impose.preview.formatFolio',
  quarto: 'impose.preview.formatQuarto',
  octavo: 'impose.preview.formatOctavo',
  sextodecimo: 'impose.preview.formatSextodecimo',
} as const satisfies Record<ImpositionFormat, string>;

function boxVars(l: number, t: number, w: number, h: number): CssVars {
  return {
    '--x-l': Math.round(l * 100) / 100,
    '--x-t': Math.round(t * 100) / 100,
    '--x-w': Math.round(w * 100) / 100,
    '--x-h': Math.round(h * 100) / 100,
  };
}

function markClass(tone: MarkTone): string {
  return [
    styles.dgMark,
    tone === 'dark_gray' ? styles.dgMarkDark : tone === 'light_gray' ? styles.dgMarkLight : '',
  ]
    .filter(Boolean)
    .join(' ');
}

function crossClass(
  style: 'crosshair' | 'tick' | 'micro_dot',
  tone: MarkTone,
  small: boolean,
): string {
  return [
    styles.dgCross,
    small ? styles.dgCrossSmall : '',
    style === 'tick' ? styles.dgCrossTick : style === 'micro_dot' ? styles.dgCrossDot : '',
    tone === 'dark_gray' ? styles.dgCrossDark : tone === 'light_gray' ? styles.dgCrossLight : '',
  ]
    .filter(Boolean)
    .join(' ');
}

/**
 * Printed mark strokes at the core's positions. Each stroke takes the mark tone and, when the PDF
 * styles it, the `markDash` pattern of the chosen line style.
 */
function MarkLines({
  lines,
  g,
  tone,
  lineStyle,
}: {
  lines: readonly DrawnMarkLine[];
  g: SheetDiagramGeo;
  tone: MarkTone;
  lineStyle: MarkLineStyle;
}) {
  const dash = markDash(lineStyle);
  const pct = (v: number, of: number) => `${Math.round((v / of) * 100000) / 1000}%`;
  const cls = [
    styles.markStroke,
    tone === 'dark_gray' ? styles.markStrokeDark : tone === 'light_gray' ? styles.markStrokeLight : '',
  ]
    .filter(Boolean)
    .join(' ');
  return (
    <svg className={styles.guideSvg} aria-hidden="true">
      {lines.map((l, i) => (
        <line
          key={i}
          className={cls}
          x1={pct(l.x1, g.W)}
          y1={pct(l.y1, g.H)}
          x2={pct(l.x2, g.W)}
          y2={pct(l.y2, g.H)}
          strokeDasharray={l.styled ? dash : undefined}
        />
      ))}
    </svg>
  );
}

function SewingStationMark({
  x,
  y,
  styleKind,
  tone,
  small,
}: {
  x: number;
  y: number;
  styleKind: 'crosshair' | 'tick' | 'micro_dot';
  tone: MarkTone;
  small: boolean;
}) {
  const style: CssVars = {
    '--x-l': Math.round(x * 100) / 100,
    '--x-t': Math.round(y * 100) / 100,
  };
  return (
    <i className={crossClass(styleKind, tone, small)} style={style} aria-hidden="true">
      <i />
    </i>
  );
}

/** Hit areas of one kind of printed mark. The first carries the kind's test id. */
function MarkParts({
  part,
  testId,
  rects,
  ctx,
}: {
  part: ImposePreviewLink;
  testId: string;
  rects: readonly SheetRect[];
  ctx: ImposePreviewRenderInput['ctx'];
}) {
  return (
    <>
      {rects.map((r, i) => (
        <DiagramPart
          key={`${part}-${i}`}
          part={part}
          l={r.l}
          t={r.t}
          w={r.w}
          h={r.h}
          linked={ctx.isLinked(part)}
          testId={i === 0 ? testId : undefined}
          onClick={() => ctx.onPartClick(part)}
        />
      ))}
    </>
  );
}

function SheetCell({
  cell,
  pz,
}: {
  cell: SheetDiagramCell;
  pz: number;
}) {
  const { rect, label, angle, quarterTurn } = cell;
  const k = rect.h / 210;
  const smallPx = Math.min(rect.w, rect.h) * pz;
  const turned = angle === 180;
  const rotClass =
    turned
      ? styles.dgCellTurned
      : quarterTurn === 1
        ? styles.dgCellCw
        : quarterTurn === -1
          ? styles.dgCellCcw
          : '';
  const sizeClass =
    smallPx < 44 ? styles.dgCellSmall : smallPx < 72 ? styles.dgCellMedium : '';
  const cls = [
    styles.dgCell,
    rotClass,
    sizeClass,
    label === 1 ? styles.dgCellOne : '',
  ]
    .filter(Boolean)
    .join(' ');

  return (
    <div
      className={cls}
      style={boxVars(rect.l, rect.t, rect.w, rect.h)}
      data-testid="impose-preview-page-block"
      data-turn={angle}
    >
      <span className={styles.dgCellIn}>
        <DiagramBar l={rect.w * 0.3} t={rect.h * 0.07} w={rect.w * 0.4} h={2.6 * k + 0.8} />
        {[0.17, 0.23, 0.29, 0.7, 0.76, 0.82].map((f) => (
          <DiagramBar
            key={f}
            l={rect.w * 0.14}
            t={rect.h * f}
            w={rect.w * 0.72}
            h={3.4 * k + 0.6}
          />
        ))}
        <span className={styles.dgCellNo}>
          <b data-testid={label === 1 ? 'impose-preview-page-one' : undefined} data-page-label={label}>
            {label}
            {(turned || quarterTurn !== 0) && (
              <i
                className={styles.dgCellBaseline}
                data-testid="impose-preview-turned-baseline"
              />
            )}
          </b>
        </span>
      </span>
    </div>
  );
}

function DiagramLegend({
  mode,
  showTurned,
  t,
}: {
  mode: 'sheet' | 'duplex' | 'creep';
  showTurned: boolean;
  t: I18nContextValue['t'];
}) {
  return (
    <div className={styles.legendRow} data-testid="impose-preview-legend">
      {mode === 'sheet' && (
        <span className={styles.legendItem}>
          <svg className={styles.legendFold} aria-hidden="true">
            <line
              className={`${styles.guideLine} ${styles.guideBench}`}
              x1="0"
              y1="50%"
              x2="100%"
              y2="50%"
            />
          </svg>
          {t('impose.preview.legendFoldGuide')}
        </span>
      )}
      {mode === 'duplex' && (
        <>
          <span className={styles.legendItem}>
            <i className={`${styles.legendLine} ${styles.legendLineDotted}`} aria-hidden="true" />
            {t('impose.preview.legendFront')}
          </span>
          <span className={styles.legendItem}>
            <i className={styles.legendLine} aria-hidden="true" />
            {t('impose.preview.legendBack')}
          </span>
          <span className={styles.legendItem}>
            <i className={`${styles.legendLine} ${styles.legendLineAccent}`} aria-hidden="true" />
            {t('impose.preview.legendTurnEdge')}
          </span>
        </>
      )}
      {mode === 'creep' && (
        <>
          <span className={styles.legendItem}>
            <i className={`${styles.legendLine} ${styles.legendLineDotted}`} aria-hidden="true" />
            {t('impose.preview.legendOuter')}
          </span>
          <span className={styles.legendItem}>
            <i className={styles.legendLine} aria-hidden="true" />
            {t('impose.preview.legendInner')}
          </span>
        </>
      )}
      {mode !== 'creep' && (
        <span className={styles.legendItem}>
          <b className={styles.legendOne} aria-hidden="true">
            1
          </b>
          {t('impose.preview.legendPageOne')}
        </span>
      )}
      {showTurned && (
        <span className={styles.legendItem}>
          <span className={styles.legendTurned} aria-hidden="true">
            6
            <i className={styles.dgCellBaseline} />
          </span>
          {t('impose.preview.legendTurned')}
        </span>
      )}
    </div>
  );
}

/**
 * A view's own preview controls. They stand in the stage's control row (beside the figure on a
 * phone), never over the drawing.
 */
function ToolRow({ children }: { children: ReactNode }) {
  return (
    <span className={styles.toolRow} data-testid="impose-preview-corner">
      {children}
    </span>
  );
}

/**
 * The Signatures figure. The part under the pointer takes the accent, as a field's parts do while
 * the field is hovered or focused, and a click on it takes the user to its field.
 */
function SignaturesFigure({
  activePart,
  onPartClick,
  children,
}: {
  activePart: ImposePreviewLink | null;
  onPartClick: (link: ImposePreviewLink) => void;
  children: (linked: ImposePreviewLink | null) => ReactNode;
}) {
  const [hovered, setHovered] = useState<ImposePreviewLink | null>(null);
  return (
    <div
      className={styles.sig3dWrap}
      data-tab="signatures"
      onPointerOver={(e) => setHovered(linkOf(e.target))}
      onPointerLeave={() => setHovered(null)}
      onClick={(e) => {
        const link = linkOf(e.target);
        if (link) onPartClick(link);
      }}
    >
      {children(hovered ?? activePart)}
    </div>
  );
}

export interface ImposePreviewRenderInput {
  ctx: OptionsPreviewRenderContext<ImposeOptionsFormValues, ImposePreviewLink, ImposePreviewTab>;
  imp: ImpositionSpec;
  bounds: ContractBounds['imposition'];
  preview: ImpositionPreviewResult | null;
  previewError: string | null;
  summary: ImpositionSummary | null;
  sheetsPerSig: number[];
  caliperMm: number;
  side: ImposePreviewSide;
  onSideChange: (side: ImposePreviewSide) => void;
  innerSheet: boolean;
  rotated: boolean;
  onToggleRotated: () => void;
  showGuides: boolean;
  onToggleGuides: () => void;
  creepView: CreepView;
  onCreepViewChange: (view: CreepView) => void;
  t: I18nContextValue['t'];
  formatNumber: I18nContextValue['formatNumber'];
}

/**
 * Pure renderer passed to `QOptionsDialog`'s `preview.render` for Impose & Sewing Options:
 * keeps `SignatureDiagram3D` completely untouched on `signatures` and draws `sheet`, `duplex`,
 * and `creep` on `web/src/ui/diagram/` with schematic scale and Linked-part true-value dimensions.
 */
export function renderImposeOptionsPreview({
  ctx,
  imp,
  bounds,
  preview,
  previewError,
  summary,
  sheetsPerSig,
  caliperMm,
  side,
  onSideChange,
  innerSheet,
  rotated,
  onToggleRotated,
  showGuides,
  onToggleGuides,
  creepView,
  onCreepViewChange,
  t,
  formatNumber,
}: ImposePreviewRenderInput): OptionsPreviewRenderResult {
  const format = imp.format ?? 'folio';
  const formatLabel = t(FORMAT_LABEL_KEY[format]);
  const model = preview?.sheet ?? null;
  const effectiveSummary = preview?.summary ?? summary;
  const specs = buildImposeScaleSpecs(bounds);
  const mmUnit = t('unit.mm');

  const guidesTool = (
    <QButton
      variant="ghost"
      size="xs"
      icon={<Ruler size={14} />}
      ariaLabel={t('impose.preview.guides')}
      title={t('impose.preview.guidesHint')}
      pressed={showGuides}
      active={showGuides}
      testId="toggle-print-guides-dialog"
      onClick={onToggleGuides}
    />
  );

  const backTool = (
    <QButton
      variant="ghost"
      size="xs"
      icon={<FlipSide size={14} />}
      ariaLabel={t('impose.preview.back')}
      title={t('impose.preview.back')}
      pressed={side === 'back'}
      active={side === 'back'}
      testId="impose-preview-side"
      onClick={() => onSideChange(side === 'back' ? 'front' : 'back')}
    >
      {t('impose.preview.back')}
    </QButton>
  );

  const rotateTool = (
    <QButton
      variant="ghost"
      size="xs"
      icon={<RotateSheet size={14} />}
      ariaLabel={t('impose.preview.rotateView')}
      title={t('impose.preview.rotateViewHint')}
      pressed={rotated}
      active={rotated}
      testId="btn-rotate-preview"
      onClick={onToggleRotated}
    />
  );

  const creepViewControl = (
    <QSegmentedControl<CreepView>
      ariaLabel={t('impose.preview.creepViewLabel')}
      value={creepView}
      testId="impose-preview-creep-view"
      labels="hide"
      onChange={onCreepViewChange}
      options={[
        {
          value: 'sheet',
          label: t('impose.preview.creepViewSheet'),
          icon: <SheetFold size={14} />,
          testId: 'impose-preview-creep-view-sheet',
        },
        {
          value: 'stacked',
          label: t('impose.preview.creepViewStacked'),
          icon: <StackedPages size={14} />,
          testId: 'impose-preview-creep-view-stacked',
        },
        {
          value: 'edge',
          label: t('impose.preview.creepViewEdge'),
          icon: <Creep size={14} />,
          testId: 'impose-preview-creep-view-edge',
        },
      ]}
    />
  );

  /* ---- Signatures: untouched SignatureDiagram3D (owner rule) --------------------------------- */
  if (ctx.view === 'signatures') {
    const numSigs = Math.max(1, sheetsPerSig.length);
    const firstSigSheets = Math.max(1, sheetsPerSig[0] ?? imp.sheets_per_signature);
    const totalSheets = sheetsPerSig.reduce((a, b) => a + b, 0) || firstSigSheets;
    const sewing = imp.sewing_marks;
    const sewingOn = Boolean(sewing && sewing.mode !== 'none');
    const gatheringMode = imp.custom_signatures?.length
      ? 'custom'
      : imp.uniform_signatures
        ? 'uniform'
        : (imp.balance_signatures ?? true)
          ? 'balanced'
          : 'fixed';

    return {
      figure: (
        <SignaturesFigure activePart={ctx.activePart} onPartClick={ctx.onPartClick}>
          {(linked) => (
            <SignatureDiagram3D
              sigCount={numSigs}
              sheetsPerSig={imp.sheets_per_signature}
              sheetsPerSigList={sheetsPerSig}
              totalSheets={totalSheets}
              format={format}
              pagesPerSheet={effectiveSummary?.pages_per_sheet ?? 4}
              spineFoldLayers={effectiveSummary?.spine_fold_layers ?? 1}
              maxSewingStations={effectiveSummary?.max_sewing_stations ?? bounds.sewing_stations.max}
              gatheringMode={gatheringMode}
              sewingEnabled={sewingOn}
              sewingStations={sewing?.stations}
              sewingMarginMm={sewing?.margin_mm}
              sewingTapeWidthMm={sewing?.tape_width_mm}
              spineHeightMm={model?.cells.find((c) => c.h > 0)?.h}
              collationMarks={imp.collation_marks}
              collationInk={markInk(imp.mark_tone ?? 'black')}
              creepMm={effectiveSummary?.effective_creep_mm ?? 0}
              linked={linked}
              className={styles.sig3dSvg}
            />
          )}
        </SignaturesFigure>
      ),
      notToScale: true,
      notToScaleLabel: t('impose.preview.notToScale'),
      notToScaleTestId: 'impose-preview-not-to-scale',
    };
  }

  /* ---- Preview error fallback when engine failed before supplying any geometry --------------- */
  if (previewError && !model) {
    return {
      figure: (
        <div className={styles.previewError} role="alert" data-testid="impose-preview-error">
          {previewError}
        </div>
      ),
    };
  }

  /* ---- Creep: Sheet, Stacked, Edge on ui/diagram/ -------------------------------------------- */
  if (ctx.view === 'creep') {
    const creepResult = renderCreepDiagram({
      ctx,
      imp,
      model,
      summary: effectiveSummary,
      ladder: preview?.bifolium_creep_mm ?? [],
      caliperMm,
      creepView,
      rotated: creepView === 'sheet' && rotated,
      showGuides,
      specs,
      t,
      formatNumber,
    });
    const creepExcessive = Boolean(
      preview?.structured_warnings.some((w) => w.code === 'creep_excessive'),
    );
    const creepTools = (
      <ToolRow>
        {creepViewControl}
        {creepView === 'sheet' && guidesTool}
        {creepView === 'sheet' && rotateTool}
      </ToolRow>
    );
    const creepPhoneTools = (
      <ToolRow>
        {creepViewControl}
        {creepView === 'sheet' && rotateTool}
      </ToolRow>
    );

    return {
      figure: creepResult.figure,
      tools: creepTools,
      phoneTools: creepPhoneTools,
      caption: (
        <span data-testid="impose-preview-caption">{creepResult.caption}</span>
      ),
      note: creepExcessive ? (
        <span
          className={styles.previewNoteWarn}
          role="note"
          tabIndex={0}
          data-testid="impose-preview-creep-excessive"
          data-q-tip={t('impose.preview.creepExcessiveTip')}
        >
          {t('impose.preview.creepExcessive')}
        </span>
      ) : undefined,
      legend: creepResult.showLegend ? (
        <DiagramLegend
          mode="creep"
          showTurned={(model?.rows ?? 1) > 1 && creepView === 'sheet'}
          t={t}
        />
      ) : undefined,
      notToScale: creepResult.notToScale,
      notToScaleLabel: t('impose.preview.notToScale'),
      notToScaleTip: creepResult.notToScaleTip ?? undefined,
      notToScaleTestId: 'impose-preview-not-to-scale',
    };
  }

  /* ---- Duplex: light table on ui/diagram/ ---------------------------------------------------- */
  if (ctx.view === 'duplex') {
    const lightTable = preview?.light_table ?? null;
    // Until the light table arrives, the queried sheet stands in for the front only when it is
    // the front, and no back pages are drawn: the figure never shows numbers the engine did not
    // place there.
    const frontModel = lightTable?.front ?? (side === 'front' ? model : null);
    const duplexMode: DuplexMode = imp.duplex_mode ?? 'duplex';
    const showFronts = duplexMode !== 'backs_only';
    const showBacks = duplexMode !== 'fronts_only';
    const g = computeSheetDiagramGeo(imp, frontModel, ctx.box, specs, {
      rotated,
      applySheetRotate180: false,
    });
    const { scale } = g;
    const backCellsGeo = lightTable ? mapThroughCellsToDiagram(lightTable.back, g) : [];

    const minCellExtent = Math.min(g.cw, g.ch);
    const shift = computeSchematicDuplexShift(
      imp,
      lightTable,
      g.K,
      scale,
      specs,
      Math.max(scale.u(6), minCellExtent * 0.24),
    );
    const scaleNoteText = showBacks && shift.hasOffset ? formatScaleNote({ t, formatNumber }, shift.k) : null;
    const backNeeds180 = effectiveSummary?.back_needs_180 ?? (imp.flip_edge ?? 'short_edge') === 'long_edge';
    const flipLine = backNeeds180
      ? t('impose.preview.flipRotatedLine')
      : t('impose.preview.flipUprightLine');
    const edgeTop = backNeeds180;
    const edgeThick = scale.u(5);

    const regCell = backCellsGeo[backCellsGeo.length - 1]?.rect ?? {
      l: g.mg,
      t: g.mg,
      w: g.cw,
      h: g.ch,
    };
    const regBlock: SheetRect = {
      l: regCell.l + regCell.w * 0.14,
      t: regCell.t + regCell.h * 0.12,
      w: regCell.w * 0.72,
      h: regCell.h * 0.76,
    };
    const offX = imp.back_offset_x_mm ?? 0;
    const offY = imp.back_offset_y_mm ?? 0;
    const regDim = `ΔX ${formatDimMm(offX, mmUnit, formatNumber, 2)} · ΔY ${formatDimMm(offY, mmUnit, formatNumber, 2)}`;

    const duplexContent = (
      <>
        <DiagramPaper l={0} t={0} w={g.W} h={g.H} testId="impose-preview-paper">
          {showGuides && (
            <svg className={styles.guideSvg} aria-hidden="true" data-testid="schematic-guides">
              {g.vFolds.map((fx) => (
                <line
                  key={`v-${fx}`}
                  className={styles.guideLine}
                  x1={`${(fx / g.W) * 100}%`}
                  y1="0%"
                  x2={`${(fx / g.W) * 100}%`}
                  y2="100%"
                />
              ))}
              {g.hFolds.map((fy) => (
                <line
                  key={`h-${fy}`}
                  className={styles.guideLine}
                  x1="0%"
                  y1={`${(fy / g.H) * 100}%`}
                  x2="100%"
                  y2={`${(fy / g.H) * 100}%`}
                />
              ))}
            </svg>
          )}
        </DiagramPaper>

        {showFronts && (
          <div className={styles.dgLayer} data-testid="impose-preview-front-blocks">
            {g.cells.map((c) => {
              const blk: SheetRect = {
                l: c.rect.l + c.rect.w * 0.14,
                t: c.rect.t + c.rect.h * 0.12,
                w: c.rect.w * 0.72,
                h: c.rect.h * 0.76,
              };
              const small = Math.min(blk.w, blk.h) * scale.pz < 44;
              const turned = c.angle === 180;
              return (
                <div key={`f-${c.key}`} style={{ display: 'contents' }}>
                  <DiagramBox
                    variant={showBacks ? 'outlineDotted' : 'outline'}
                    l={blk.l}
                    t={blk.t}
                    w={blk.w}
                    h={blk.h}
                  />
                  <div
                    className={[
                      styles.dgBlockLabel,
                      showBacks ? styles.dgBlockLabelFront : '',
                      small ? styles.dgBlockLabelSmall : '',
                      turned ? styles.dgBlockLabelTurned : '',
                    ]
                      .filter(Boolean)
                      .join(' ')}
                    style={boxVars(blk.l, blk.t, blk.w, blk.h)}
                  >
                    <span data-page-label={c.label}>
                      {c.label}
                      {turned && (
                        <i className={styles.dgCellBaseline} data-testid="impose-preview-turned-baseline" />
                      )}
                    </span>
                  </div>
                </div>
              );
            })}
          </div>
        )}

        {showBacks && (
          <>
            <div
              className={`${styles.dgLayer} ${styles.previewGlide}`}
              style={{
                transform: `translate(${(shift.dx * scale.pz).toFixed(2)}px, ${(shift.dy * scale.pz).toFixed(2)}px)`,
              }}
              data-testid="impose-preview-back-blocks"
              data-linked={ctx.isLinked('registration') ? '' : undefined}
            >
              {backCellsGeo.map((c, idx) => {
                const blk: SheetRect = {
                  l: c.rect.l + c.rect.w * 0.14,
                  t: c.rect.t + c.rect.h * 0.12,
                  w: c.rect.w * 0.72,
                  h: c.rect.h * 0.76,
                };
                const small = Math.min(blk.w, blk.h) * scale.pz < 44;
                const turned = c.angle === 180;
                return (
                  <div key={`b-${idx}`} style={{ display: 'contents' }}>
                    <DiagramBox variant="outline" l={blk.l} t={blk.t} w={blk.w} h={blk.h} />
                    <div
                      className={[
                        styles.dgBlockLabel,
                        showFronts ? styles.dgBlockLabelBack : '',
                        small ? styles.dgBlockLabelSmall : '',
                        turned ? styles.dgBlockLabelTurned : '',
                      ]
                        .filter(Boolean)
                        .join(' ')}
                      style={boxVars(blk.l, blk.t, blk.w, blk.h)}
                    >
                      <span data-page-label={c.label}>
                        {c.label}
                        {turned && (
                          <i className={styles.dgCellBaseline} data-testid="impose-preview-turned-baseline" />
                        )}
                      </span>
                    </div>
                  </div>
                );
              })}
            </div>

            <div
              className={`${styles.dgMark} ${styles.dgMarkAccent}`}
              style={
                edgeTop
                  ? boxVars(0, 0, g.W, edgeThick)
                  : boxVars(0, 0, edgeThick, g.H)
              }
              aria-hidden="true"
            />
            <DiagramTag
              text={t('impose.preview.legendTurnEdge')}
              l={edgeTop ? scale.u(6) : edgeThick + scale.u(4)}
              t={edgeTop ? edgeThick + scale.u(3) : g.H - scale.u(22)}
              w={scale.u(90)}
              h={scale.u(16)}
              align="start"
              onPaperLabel
              strong
            />
            <DiagramPart
              part="flip printer"
              l={0}
              t={0}
              w={edgeTop ? g.W : edgeThick + scale.u(8)}
              h={edgeTop ? edgeThick + scale.u(8) : g.H}
              linked={ctx.isLinked(['flip', 'printer'])}
              testId="impose-preview-turn-edge"
              dataAttrs={{
                'data-edge': edgeTop ? 'top' : 'left',
                'data-q-tip': flipLine,
                'data-q-tip-place': 'pointer',
              }}
              onClick={() => ctx.onPartClick('flip')}
            />
            <DiagramPart
              part="registration"
              l={regBlock.l + Math.min(0, shift.dx) - scale.u(4)}
              t={regBlock.t + Math.min(0, shift.dy) - scale.u(4)}
              w={regBlock.w + Math.abs(shift.dx) + scale.u(8)}
              h={regBlock.h + Math.abs(shift.dy) + scale.u(8)}
              linked={ctx.isLinked('registration')}
              dim="h"
              dimPlacement="in"
              dimAnchor="end"
              dimValue={regDim}
              onClick={() => ctx.onPartClick('registration')}
            />
          </>
        )}

        {!showBacks && (
          <DiagramPart
            part="printer"
            l={g.mg}
            t={g.mg}
            w={g.W - 2 * g.mg}
            h={g.H - 2 * g.mg}
            linked={ctx.isLinked('printer')}
            onClick={() => ctx.onPartClick('printer')}
          />
        )}
      </>
    );

    const duplexTools = (
      <ToolRow>
        {guidesTool}
        {rotateTool}
      </ToolRow>
    );

    return {
      figure: (
        <ImposeSheetFigure
          tab="duplex"
          testId="impose-preview-light-table"
          g={g}
          rotated={rotated}
          ariaLabel={[t('impose.preview.duplexAria'), scaleNoteText, showBacks ? flipLine : null]
            .filter(Boolean)
            .join(' · ')}
          data={{ 'data-shift-drawn': shift.k.toFixed(2), 'data-duplex-mode': duplexMode }}
        >
          {duplexContent}
        </ImposeSheetFigure>
      ),
      tools: duplexTools,
      phoneTools: duplexTools,
      caption: (
        <span data-testid="impose-preview-caption">
          {showBacks ? `${t('impose.preview.captionDuplex')} · ${flipLine}` : t('impose.preview.captionDuplex')}
        </span>
      ),
      legend: (
        <DiagramLegend
          mode="duplex"
          showTurned={g.rows > 1 || Boolean(showBacks && backNeeds180)}
          t={t}
        />
      ),
      notToScale: Boolean(scaleNoteText) || (imp.sheet_margin_mm ?? 0) > 0,
      notToScaleLabel: t('impose.preview.notToScale'),
      notToScaleTip: scaleNoteText ?? undefined,
      notToScaleTestId: 'impose-preview-not-to-scale',
    };
  }

  /* ---- Front / Back: imposed sheet on ui/diagram/ -------------------------------------------- */
  // Every printed mark sits where the core prints it (`model.marks`); only stroke width, glyph
  // size, and the tape floor are schematic.
  const g = computeSheetDiagramGeo(imp, model, ctx.box, specs, { rotated });
  const { scale } = g;
  const markTone: MarkTone = imp.mark_tone ?? 'black';
  const markLineStyle: MarkLineStyle = imp.mark_line_style ?? 'solid';
  const sewing = { ...buildDefaultSewing(bounds), ...imp.sewing_marks };
  const marks = model?.marks;
  const minStroke = scale.u(6);
  const hitPad = scale.u(8);
  const foldLines = marks ? mapMarkLines(marks.fold, g, minStroke) : [];
  const trimLines = marks ? mapMarkLines(marks.trim, g, minStroke) : [];
  const spineLines = marks ? mapMarkLines(marks.spine_bounds, g, minStroke) : [];
  const collationBoxes = marks ? mapMarkBoxes(marks.collation, g, scale.u(3), scale.u(6)) : [];
  const sewingLayout =
    marks && (marks.sewing_lines.length > 0 || marks.sewing_dots.length > 0)
      ? computeSchematicSewingStations(marks, sewing, g, specs)
      : null;

  const firstCell = g.cells[g.cells.length - 1]?.rect ?? {
    l: g.mg,
    t: g.mg,
    w: g.cw,
    h: g.ch,
  };

  const sheetDim = `${formatNumber(g.realW, g.realW % 1 ? 1 : 0)} × ${formatDimMm(g.realH, mmUnit, formatNumber)}`;
  const sideLabel = side === 'back' ? t('impose.preview.back') : t('impose.preview.front');
  const hasTurnedCells = g.cells.some((c) => c.angle !== 0);

  const sheetContent = (
    <>
      <DiagramPaper l={0} t={0} w={g.W} h={g.H} testId="impose-preview-paper" />

      {g.cells.map((c) => (
        <SheetCell key={c.key} cell={c} pz={scale.pz} />
      ))}

      {showGuides && (
        <svg className={styles.guideSvg} aria-hidden="true" data-testid="schematic-guides">
          {g.vFolds.map((fx) => (
            <line
              key={`v-${fx}`}
              className={styles.guideLine}
              x1={`${(fx / g.W) * 100}%`}
              y1="0%"
              x2={`${(fx / g.W) * 100}%`}
              y2="100%"
            />
          ))}
          {g.hFolds.map((fy) => (
            <line
              key={`h-${fy}`}
              className={styles.guideLine}
              x1="0%"
              y1={`${(fy / g.H) * 100}%`}
              x2="100%"
              y2={`${(fy / g.H) * 100}%`}
            />
          ))}
        </svg>
      )}

      {g.mg > 0 && (
        <>
          <DiagramBox
            variant="outlineDotted"
            l={g.mg}
            t={g.mg}
            w={g.W - 2 * g.mg}
            h={g.H - 2 * g.mg}
          />
          <DiagramPart
            part="sheetMargin"
            l={0}
            t={g.H * 0.62}
            w={g.mg}
            h={scale.u(36)}
            linked={ctx.isLinked('sheetMargin')}
            dim="h"
            dimAnchor="start"
            dimValue={formatDimMm(g.realMargin, mmUnit, formatNumber)}
            onClick={() => ctx.onPartClick('sheetMargin')}
          />
        </>
      )}

      <MarkLines
        lines={[...foldLines, ...trimLines, ...spineLines]}
        g={g}
        tone={markTone}
        lineStyle={markLineStyle}
      />
      {collationBoxes.map((r, i) => (
        <div
          key={`col-${i}`}
          className={markClass(markTone)}
          style={boxVars(r.l, r.t, r.w, r.h)}
          aria-hidden="true"
        />
      ))}
      {sewingLayout?.stations.map((st, i) => (
        <SewingStationMark
          key={`sew-${i}`}
          x={st.x}
          y={st.y}
          styleKind={sewing.style}
          tone={markTone}
          small={sewingLayout.small}
        />
      ))}

      <MarkParts
        part="foldMarks"
        testId="schematic-printed-fold-marks"
        rects={markHitRects(foldLines.map(lineRect), hitPad)}
        ctx={ctx}
      />
      <MarkParts
        part="trimMarks"
        testId="schematic-trim-marks"
        rects={markHitRects(trimLines.map(lineRect), hitPad)}
        ctx={ctx}
      />
      <MarkParts
        part="spineTicks"
        testId="schematic-spine-ticks"
        rects={markHitRects(spineLines.map(lineRect), hitPad)}
        ctx={ctx}
      />
      <MarkParts
        part="collation"
        testId="schematic-collation-mark"
        rects={markHitRects(collationBoxes, hitPad)}
        ctx={ctx}
      />
      <MarkParts
        part="sewing"
        testId="schematic-sewing-marks"
        rects={markHitRects(sewingLayout?.spans ?? [], scale.u(11))}
        ctx={ctx}
      />

      <DiagramPart
        part="sheet"
        l={0}
        t={0}
        w={g.W}
        h={g.H}
        linked={ctx.isLinked('sheet')}
        dim="h"
        dimPlacement="under"
        dimValue={sheetDim}
        onClick={() => ctx.onPartClick('sheet')}
      />
      <DiagramPart
        part="format"
        l={g.midX - scale.u(6)}
        t={scale.u(26)}
        w={scale.u(12)}
        h={Math.max(scale.u(20), g.H - scale.u(52))}
        linked={ctx.isLinked('format')}
        onClick={() => ctx.onPartClick('format')}
      />
      <DiagramPart
        part="cells"
        l={firstCell.l}
        t={firstCell.t}
        w={firstCell.w}
        h={firstCell.h}
        linked={ctx.isLinked('cells')}
        onClick={() => ctx.onPartClick('cells')}
      />
    </>
  );

  const sheetTools = (
    <ToolRow>
      {guidesTool}
      {backTool}
      {rotateTool}
    </ToolRow>
  );

  const sheetCaption = (
    <span data-testid={innerSheet ? 'impose-preview-inner-caption' : 'impose-preview-caption'}>
      {t(side === 'back' ? 'impose.preview.captionSheetBack' : 'impose.preview.captionSheetFront')}
      {innerSheet ? ` · ${t('impose.preview.innerSheet')}` : ''}
    </span>
  );

  const notToScaleSheet = g.mg > 0 || Boolean(sewingLayout?.tapeFloored);

  return {
    figure: (
      <ImposeSheetFigure
        tab="sheet"
        testId="impose-preview-sheet-face"
        g={g}
        rotated={rotated}
        ariaLabel={t('impose.preview.sheetAria', { format: formatLabel, side: sideLabel })}
        data={{ 'data-side': side }}
      >
        {sheetContent}
      </ImposeSheetFigure>
    ),
    tools: sheetTools,
    phoneTools: sheetTools,
    caption: sheetCaption,
    legend: <DiagramLegend mode="sheet" showTurned={hasTurnedCells} t={t} />,
    notToScale: notToScaleSheet,
    notToScaleLabel: t('impose.preview.notToScale'),
    notToScaleTestId: 'impose-preview-not-to-scale',
  };
}
