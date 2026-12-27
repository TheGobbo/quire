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
import { printMm } from '@/features/printSummary';
import type { I18nContextValue } from '@/i18n';
import {
  type OptionsPreviewRenderContext,
  type OptionsPreviewRenderResult,
  QButton,
  QPreviewError,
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
  blockNumberFits,
  buildImposeScaleSpecs,
  computeSchematicDuplexShift,
  computeSchematicSewingStations,
  computeSheetDiagramGeo,
  type DrawnMarkLine,
  formatDimMm,
  formatScaleNote,
  leadPageCell,
  lineRect,
  mapMarkBoxes,
  mapMarkLines,
  mapThroughCellsToDiagram,
  markHitRects,
  NO_SHIFT,
  pageNumbers,
  pageTextBlock,
  type SchematicFaceShift,
  sheetDimension,
  shiftedBox,
  type SheetDiagramCell,
  type SheetDiagramGeo,
  type SheetRect,
  unionRect,
} from './imposeDiagramGeometry';
import { type CreepView, renderCreepDiagram } from './ImposeCreepFigures';
import { ImposeSheetFigure, SheetGuides, SheetNumber } from './ImposeFigure';
import { faceForImposeLink, gatheringMode, type ImposeFigureValues } from './imposeFigureModel';
import {
  type ImposePreviewLink,
  type ImposePreviewSide,
  type ImposePreviewTab,
  linkOf,
} from './imposePreviewStage';
import {
  SignatureDiagram3D,
  type SignatureDiagram3DProps,
  SignatureDiagramHead,
  signatureWordsTooSmall,
} from './SignatureDiagram3D';
import styles from './ImposeFigures.module.css';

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

/**
 * Printed mark strokes at the core's positions. Each stroke takes the mark tone and, when the PDF
 * styles it, the `markDash` pattern of the chosen line style.
 */
function MarkLines({
  lines,
  g,
  lineStyle,
}: {
  lines: readonly DrawnMarkLine[];
  g: SheetDiagramGeo;
  lineStyle: MarkLineStyle;
}) {
  const dash = markDash(lineStyle);
  const pct = (v: number, of: number) => `${Math.round((v / of) * 100000) / 1000}%`;
  return (
    <svg className={styles.guideSvg} aria-hidden="true">
      {lines.map((l, i) => (
        <line
          key={i}
          className={styles.markStroke}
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
          onClick={ctx.partClick(part)}
        />
      ))}
    </>
  );
}

// Keep the printed page at its measured size. Only its number and hit area use
// the full fold slot when the page is too small to contain a legible label.
function pageLabelFrame(rect: SheetRect, g: SheetDiagramGeo): SheetRect {
  if (Math.min(rect.w, rect.h) * g.scale.pz >= 36) return rect;
  const column = Math.floor((rect.l + rect.w / 2 - g.mg) / g.cw);
  const row = Math.floor((rect.t + rect.h / 2 - g.mg) / g.ch);
  return { l: g.mg + column * g.cw, t: g.mg + row * g.ch, w: g.cw, h: g.ch };
}

function SheetCell({ cell, g, showNumbers }: { cell: SheetDiagramCell; g: SheetDiagramGeo; showNumbers: boolean }) {
  const { label, angle, rect } = cell;
  const frame = pageLabelFrame(rect, g);
  const compact = Math.min(rect.w, rect.h) * g.scale.pz < 48;
  const sideways = angle === 90 || angle === 270;
  const w = sideways ? frame.h : frame.w;
  const h = sideways ? frame.w : frame.h;
  const k = h / 210;
  const smallPx = Math.min(frame.w, frame.h) * g.scale.pz;
  const sizeClass =
    smallPx < 44 ? styles.dgCellSmall : smallPx < 72 ? styles.dgCellMedium : '';
  const cls = [
    styles.dgCell,
    sizeClass,
    label === 1 ? styles.dgCellOne : '',
  ].filter(Boolean).join(' ');
  const inset = boxVars(frame.l - rect.l + (frame.w - w) / 2, frame.t - rect.t + (frame.h - h) / 2, w, h);

  return (
    <div
      className={cls}
      style={boxVars(rect.l, rect.t, rect.w, rect.h)}
      data-testid="impose-preview-page-block"
      data-compact={compact && label !== null ? '' : undefined}
      data-blank={label === null ? '' : undefined}
      data-dense={smallPx < 24 ? '' : undefined}
      data-turn={angle}
    >
      {label !== null && (
        <span className={styles.dgCellIn} style={{ ...inset, transform: `rotate(${angle}deg)` }}>
          {!compact && (
            <>
              <DiagramBar l={w * 0.3} t={h * 0.07} w={w * 0.4} h={2.6 * k + 0.8} />
              {[0.17, 0.23, 0.29, 0.7, 0.76, 0.82].map((f) => (
                <DiagramBar key={f} l={w * 0.14} t={h * f} w={w * 0.72} h={3.4 * k + 0.6} />
              ))}
            </>
          )}
          {showNumbers && (
            <span className={styles.dgCellNo}>
              <b data-testid={label === 1 ? 'impose-preview-page-one' : undefined} data-page-label={label}>
                {label}
                {angle !== 0 && (
                  <i className={styles.dgCellBaseline} data-testid="impose-preview-turned-baseline" />
                )}
              </b>
            </span>
          )}
        </span>
      )}
    </div>
  );
}

function DiagramLegend({
  mode,
  showTurned,
  showGuides,
  showPageOne = true,
  t,
}: {
  mode: 'sheet' | 'duplex' | 'creep';
  showTurned: boolean;
  showGuides?: boolean;
  showPageOne?: boolean;
  t: I18nContextValue['t'];
}) {
  return (
    <div className={styles.legendRow} data-testid="impose-preview-legend">
      {mode === 'sheet' && showGuides && (
        <span className={styles.legendItem}>
          <svg className={styles.legendFold} aria-hidden="true">
            <line
              className={styles.guideSample}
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
            {t('impose.preview.front')}
          </span>
          <span className={styles.legendItem}>
            <i className={styles.legendLine} aria-hidden="true" />
            {t('impose.preview.back')}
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
      {mode !== 'creep' && showPageOne && (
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
  links,
  onPartClick,
  children,
}: {
  activePart: ImposePreviewLink | null;
  links: readonly ImposePreviewLink[];
  onPartClick: (link: ImposePreviewLink) => void;
  children: (linked: ImposePreviewLink | null) => ReactNode;
}) {
  const [hovered, setHovered] = useState<ImposePreviewLink | null>(null);
  // A part with no field in this dialog is drawn, but leads nowhere.
  const owned = (target: EventTarget | null) => {
    const link = linkOf(target);
    return link && links.includes(link) ? link : null;
  };
  return (
    <div
      className={styles.sig3dWrap}
      data-tab="signatures"
      data-links={links.join(' ')}
      onPointerOver={(e) => setHovered(owned(e.target))}
      onPointerLeave={() => setHovered(null)}
      onClick={(e) => {
        const link = owned(e.target);
        if (link) onPartClick(link);
      }}
    >
      {children(hovered ?? activePart)}
    </div>
  );
}

export interface SignatureFoldingInput {
  box: { w: number; h: number };
  phone: boolean;
  activePart: ImposePreviewLink | null;
  /** The parts the dialog has a field for: only these light up under the pointer and take a click. */
  links: readonly ImposePreviewLink[];
  onPartClick: (link: ImposePreviewLink) => void;
  imp: ImpositionSpec;
  summary: ImpositionSummary | null;
  warnings?: ImpositionPreviewResult['structured_warnings'];
  sheetsPerSig: readonly number[];
  t: I18nContextValue['t'];
}

/** The 3D gathering and bookblock, shared by Impose Options and the Signatures dialog. */
export function renderSignatureFolding({
  box,
  phone,
  activePart,
  links,
  onPartClick,
  imp,
  summary,
  warnings,
  sheetsPerSig,
  t,
}: SignatureFoldingInput): OptionsPreviewRenderResult {
  const numSigs = Math.max(1, sheetsPerSig.length);
  const firstSigSheets = Math.max(1, sheetsPerSig[0] ?? imp.sheets_per_signature);
  const totalSheets = sheetsPerSig.reduce((a, b) => a + b, 0) || firstSigSheets;
  const obscured = warnings?.find((w) => w.code === 'collation_marks_obscured')?.detail;
  const diagram: SignatureDiagram3DProps = {
    pageDirection: imp.page_direction,
    sigCount: numSigs,
    sheetsPerSig: imp.sheets_per_signature,
    sheetsPerSigList: [...sheetsPerSig],
    totalSheets,
    format: imp.format ?? 'folio',
    pagesPerSheet: summary?.pages_per_sheet ?? 4,
    spineFoldLayers: summary?.spine_fold_layers ?? 1,
    gatheringMode: gatheringMode(imp),
    sewingLayout: summary?.sewing_layout,
    collationLayout: imp.collation_marks ? summary?.collation_layout : null,
    obscuredSignatures: obscured?.kind === 'collation_marks_obscured' ? obscured.signatures : undefined,
    collationInk: markInk(imp.mark_tone ?? 'black'),
    creepMm: summary?.effective_creep_mm ?? 0,
  };
  const fit = signatureWordsTooSmall(box);
  // On a phone the stage's foot always shows (for "Not to scale"), so the title there costs little height.
  const headOutside = fit && phone;

  return {
    figure: (
      <SignaturesFigure activePart={activePart} links={links} onPartClick={onPartClick}>
        {(linked) => (
          <SignatureDiagram3D
            {...diagram}
            linked={linked}
            className={styles.sig3dSvg}
            fit={fit}
            headOutside={headOutside}
          />
        )}
      </SignaturesFigure>
    ),
    note: headOutside ? <SignatureDiagramHead {...diagram} /> : undefined,
    notToScale: true,
    notToScaleLabel: t('impose.preview.notToScale'),
    notToScaleTestId: 'impose-preview-not-to-scale',
  };
}

export interface ImposePreviewRenderInput {
  ctx: OptionsPreviewRenderContext<ImposeFigureValues, ImposePreviewLink, ImposePreviewTab>;
  imp: ImpositionSpec;
  bounds: ContractBounds['imposition'];
  preview: ImpositionPreviewResult | null;
  previewError: string | null;
  onRetry: () => void;
  summary: ImpositionSummary | null;
  sheetsPerSig: number[];
  caliperMm: number;
  /** Stock the creep figure tries out in place of the saved caliper. */
  trialCaliper: { mm: number; tip: string } | null;
  side: ImposePreviewSide;
  onSideChange: (side: ImposePreviewSide) => void;
  innerSheet: boolean;
  /** Picks the sheet the Sheet figure shows when the previewed signature has more than one. */
  onInnerSheetChange: (inner: boolean) => void;
  rotated: boolean;
  onToggleRotated: () => void;
  showGuides: boolean;
  onToggleGuides: () => void;
  /** The sheet view's tools. A view of the outer front alone offers only the guides. */
  sheetTools?: 'all' | 'guides';
  creepView: CreepView;
  onCreepViewChange: (view: CreepView) => void;
  t: I18nContextValue['t'];
  formatNumber: I18nContextValue['formatNumber'];
}

/** The 3D gathering and the sheet schematic share the core's sewing layout. */
export function renderImposePreview({
  ctx,
  imp,
  bounds,
  preview,
  previewError,
  onRetry,
  summary,
  sheetsPerSig,
  caliperMm,
  trialCaliper,
  side,
  onSideChange,
  innerSheet,
  onInnerSheetChange,
  rotated,
  onToggleRotated,
  showGuides,
  onToggleGuides,
  sheetTools = 'all',
  creepView,
  onCreepViewChange,
  t,
  formatNumber,
}: ImposePreviewRenderInput): OptionsPreviewRenderResult {
  const format = imp.format ?? 'folio';
  const formatLabel = t(FORMAT_LABEL_KEY[format]);
  if (previewError) {
    return {
      figure: (
        <QPreviewError
          testId="impose-preview-error"
          message={previewError}
          retryLabel={t('common.refresh')}
          onRetry={onRetry}
        />
      ),
    };
  }

  const model = preview?.sheet ?? null;
  const effectiveSummary = preview?.summary ?? summary;
  const sewingLayout = effectiveSummary?.sewing_layout;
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

  // The face that shows the pointed setting's marks: its controls are outlined while another shows.
  const hasInnerSheet = (sheetsPerSig[0] ?? 1) > 1;
  const pointedFace = ctx.activePart
    ? faceForImposeLink(ctx.activePart, imp, effectiveSummary?.centerfold_is_back ?? false)
    : null;
  const sideOffFace = pointedFace !== null && pointedFace.side !== side;
  const sheetOffFace = pointedFace !== null && hasInnerSheet && pointedFace.inner !== innerSheet;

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
      className={sideOffFace ? styles.offFace : undefined}
      onClick={() => onSideChange(side === 'back' ? 'front' : 'back')}
    />
  );

  // Pressed, like Back, while the figure shows the face it names. Both stay short so the tools keep
  // one row beside the view tabs at 1024 px in every language; the tips give the full names.
  const sheetTool = hasInnerSheet ? (
    <QButton
      variant="ghost"
      size="xs"
      ariaLabel={t('impose.preview.legendInner')}
      title={t('impose.preview.legendInner')}
      pressed={innerSheet}
      active={innerSheet}
      testId="impose-preview-inner-sheet"
      className={sheetOffFace ? styles.offFace : undefined}
      onClick={() => onInnerSheetChange(!innerSheet)}
    >
      {t('impose.preview.sheetInner')}
    </QButton>
  ) : null;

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

  /* ---- Folding: 3D gathering and bookblock, read here for the marks and sewing on it ---------- */
  if (ctx.view === 'signatures') {
    return renderSignatureFolding({
      box: ctx.box,
      phone: ctx.phone,
      activePart: ctx.activePart,
      links: ['collation', 'sewing'],
      onPartClick: ctx.onPartClick,
      imp,
      summary: effectiveSummary,
      warnings: preview?.structured_warnings,
      sheetsPerSig,
      t,
    });
  }

  /* ---- Creep: Sheet, Stacked, Edge on ui/diagram/ -------------------------------------------- */
  if (ctx.view === 'creep') {
    const creepResult = renderCreepDiagram({
      ctx,
      imp,
      model,
      summary: effectiveSummary,
      ladder: preview?.bifolium_creep_mm ?? [],
      caliperMm: trialCaliper?.mm ?? caliperMm,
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
      note: trialCaliper || creepExcessive ? (
        <>
          {trialCaliper && (
            <span
              className={styles.previewNoteWarn}
              role="note"
              tabIndex={0}
              data-testid="impose-preview-trial-caliper"
              data-q-tip={trialCaliper.tip}
            >
              {t('impose.preview.trialCaliper', { mm: formatNumber(trialCaliper.mm, 3, 2) })}
            </span>
          )}
          {creepExcessive && (
            <span
              className={styles.previewNoteWarn}
              role="note"
              tabIndex={0}
              data-testid="impose-preview-creep-excessive"
              data-q-tip={t('impose.preview.creepExcessiveTip')}
            >
              {t('impose.preview.creepExcessive')}
            </span>
          )}
        </>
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
    // A face that does not print neither moves on the figure nor sets its scale.
    const shift = computeSchematicDuplexShift(
      showFronts ? frontModel : null,
      showBacks ? lightTable : null,
      g.K,
      scale,
      specs,
      Math.max(scale.u(6), minCellExtent * 0.24),
    );
    const scaleNoteText = shift.hasOffset ? formatScaleNote({ t, formatNumber }, shift.k) : null;
    // Only the core knows the turn. A summary is missing only while no book is loaded.
    const backNeeds180 = effectiveSummary?.back_needs_180 ?? false;
    const flipLine = backNeeds180
      ? t('impose.preview.flipRotatedLine')
      : t('impose.preview.flipUprightLine');
    const edgeTop = backNeeds180;
    const edgeThick = scale.u(5);

    // The turn edge may be on the left or at the top. Use a registration block away from both.
    const regCell = backCellsGeo.find(({ rect }) =>
      (g.cols === 1 || rect.l >= g.midX) && (g.rows === 1 || rect.t >= g.H / 2),
    )?.rect ?? backCellsGeo.at(-1)?.rect ?? {
      l: g.mg,
      t: g.mg,
      w: g.cw,
      h: g.ch,
    };
    const regBlock = pageTextBlock(regCell);
    // The whole print: every front page block, which the print correction moves together.
    const printBox = g.cells.length
      ? unionRect(g.cells.map(({ rect }) => pageTextBlock(rect)))
      : { l: g.mg, t: g.mg, w: g.W - 2 * g.mg, h: g.H - 2 * g.mg };
    const faceTransform = ({ dx, dy }: SchematicFaceShift) => ({
      transform: `translate(${(dx * scale.pz).toFixed(2)}px, ${(dy * scale.pz).toFixed(2)}px)`,
    });
    const offX = imp.back_offset_x_mm ?? 0;
    const offY = imp.back_offset_y_mm ?? 0;
    const centerX = imp.print_offset_x_mm ?? 0;
    const centerY = imp.print_offset_y_mm ?? 0;
    const centerDim = `ΔX ${formatDimMm(centerX, mmUnit, formatNumber, 2)} · ΔY ${formatDimMm(centerY, mmUnit, formatNumber, 2)}`;
    const regDim = `ΔX ${formatDimMm(offX, mmUnit, formatNumber, 2)} · ΔY ${formatDimMm(offY, mmUnit, formatNumber, 2)}`;
    // Keep labels out of the registration lines and page numbers on small or densely folded sheets.
    const showOffsets = regBlock.w * scale.pz >= 164 && regBlock.h * scale.pz >= 200;
    const showCenter = printBox.w * scale.pz >= 164;
    const faceShifts = [shift.front, ...(showBacks ? [shift.back] : [])];
    const edgeSpace = g.mg + g.ch * 0.12 + Math.min(0, ...faceShifts.map(({ dy }) => (edgeTop ? dy : -dy)));
    const showEdgeLabel = edgeSpace * scale.pz >= 28 && g.W * scale.pz >= 150;

    const paired = showFronts && showBacks;
    const faces = [...(showFronts ? g.cells : []), ...(showBacks ? backCellsGeo : [])];
    const showNumbers = faces.every((cell) => {
      const { w, h } = pageTextBlock(cell.rect);
      return blockNumberFits(cell, scale, w, paired ? h / 2 - Math.abs(shift.back.dy - shift.front.dy) : h);
    });
    const numberTip = showNumbers ? undefined : [
      showFronts && [t('impose.preview.front'), pageNumbers(g.cells)].join(' '),
      showBacks && [t('impose.preview.back'), pageNumbers(backCellsGeo)].join(' '),
    ].filter(Boolean).join(' · ');

    const blocks = (cells: readonly SheetDiagramCell[], face: ImposePreviewSide) =>
      cells.map(({ key, rect, label, angle }) => {
        const { l, t, w, h } = pageTextBlock(rect);
        const front = face === 'front';
        const small = Math.min(w, h) * scale.pz < 48;
        const height = paired ? h / 2 : h;
        return (
          <div key={key} style={{ display: 'contents' }}>
            <DiagramBox variant={front && paired ? 'outlineDotted' : 'outline'} l={l} t={t} w={w} h={h} />
            {showNumbers && (
              <div
                className={[
                  styles.dgBlockLabel,
                  front && paired ? styles.dgBlockLabelFront : '',
                  small ? styles.dgBlockLabelSmall : '',
                ].filter(Boolean).join(' ')}
                style={boxVars(l, t + (front ? 0 : h - height), w, height)}
              >
                <SheetNumber label={label} angle={angle} />
              </div>
            )}
          </div>
        );
      });

    const duplexContent = (
      <>
        <DiagramPaper l={0} t={0} w={g.W} h={g.H} testId="impose-preview-paper">
          {showGuides && <SheetGuides g={g} />}
        </DiagramPaper>

        {showFronts && (
          <div
            className={`${styles.dgLayer} ${styles.previewGlide}`}
            style={faceTransform(shift.front)}
            data-testid="impose-preview-front-blocks"
            data-linked={ctx.isLinked('center') ? '' : undefined}
          >
            {blocks(g.cells, 'front')}
          </div>
        )}

        {!showBacks && (
          <DiagramPart
            part="printer"
            l={g.mg}
            t={g.mg}
            w={g.W - 2 * g.mg}
            h={g.H - 2 * g.mg}
            linked={ctx.isLinked('printer')}
            onClick={ctx.partClick('printer')}
          />
        )}

        <DiagramPart
          part="center"
          {...shiftedBox(printBox, [NO_SHIFT, showFronts ? shift.front : shift.back], scale.u(4))}
          linked={ctx.isLinked('center')}
          testId="impose-preview-center"
          dim="h"
          dimPlacement="in"
          dimAnchor="start"
          dimValue={showCenter ? centerDim : undefined}
          onClick={ctx.partClick('center')}
        />

        {showBacks && (
          <>
            <div
              className={`${styles.dgLayer} ${styles.previewGlide}`}
              style={faceTransform(shift.back)}
              data-testid="impose-preview-back-blocks"
              data-linked={ctx.isLinked(showFronts ? 'registration' : ['registration', 'center']) ? '' : undefined}
            >
              {blocks(backCellsGeo, 'back')}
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
            {showEdgeLabel && (
              <DiagramTag
                text={t('impose.preview.legendTurnEdge')}
                l={edgeTop ? scale.u(6) : edgeThick + scale.u(4)}
                t={edgeTop ? edgeThick + scale.u(3) : g.H - scale.u(22)}
                w={scale.u(136)}
                h={scale.u(16)}
                align="start"
                onPaperLabel
                strong
              />
            )}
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
              onClick={ctx.partClick('flip')}
            />
            <DiagramPart
              part="registration"
              {...shiftedBox(regBlock, [shift.front, shift.back], scale.u(4))}
              linked={ctx.isLinked('registration')}
              dim="h"
              dimPlacement="in"
              dimAnchor="end"
              dimValue={showOffsets ? regDim : undefined}
              onClick={ctx.partClick('registration')}
            />
          </>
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
          tip={numberTip}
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
          showTurned={showNumbers && faces.some((c) => c.label !== null && c.angle === 180)}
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
  const markTone = imp.mark_tone ?? 'black';
  const markLineStyle: MarkLineStyle = imp.mark_line_style ?? 'solid';
  const sewingStyle = imp.sewing_marks?.style ?? bounds.default_sewing_style;
  const marks = model?.marks;
  // Short sheets leave little space between the first fold tick and the collation block.
  const minStroke = Math.max(scale.u(6), Math.min(scale.u(10), g.H * 0.05));
  const hitPad = scale.u(8);
  const foldLines = marks ? mapMarkLines(marks.fold, g, minStroke) : [];
  const trimLines = marks ? mapMarkLines(marks.trim, g, minStroke) : [];
  const spineLines = marks ? mapMarkLines(marks.spine_bounds, g, minStroke) : [];
  const foldBoxes = foldLines.map(lineRect);
  const drawnSewing =
    sewingLayout && marks && (marks.sewing_lines.length > 0 || marks.sewing_dots.length > 0)
      ? computeSchematicSewingStations(
          marks,
          { stations: sewingLayout.station_centres_mm.length, tape_width_mm: sewingLayout.tape_width_mm },
          g,
          specs,
        )
      : null;

  const stations = drawnSewing?.stations ?? [];
  const collationBoxes = marks
    ? mapMarkBoxes(marks.collation, g, Math.max(scale.u(4), minStroke * 0.6), minStroke * 1.2, stations)
    : [];
  const sewingPoints = stations.map(({ x, y }) => ({ l: x, t: y, w: 0, h: 0 }));
  const spineBoxes = spineLines.map(lineRect);
  const otherMarks = [...foldBoxes, ...spineBoxes, ...collationBoxes];

  const leadCell = pageLabelFrame(
    leadPageCell(g.cells)?.rect ?? { l: g.mg, t: g.mg, w: g.cw, h: g.ch },
    g,
  );

  const showNumbers = g.cells.every((cell) => {
    const { w, h } = pageLabelFrame(cell.rect, g);
    return blockNumberFits(cell, scale, w, h, true);
  });
  const sheetDim = `${printMm(formatNumber, g.realW)} × ${formatDimMm(g.realH, mmUnit, formatNumber)}`;
  const marginTop = g.rows === 1 ? g.H * 0.62 : g.H / 2 + scale.edge;
  const sideLabel = side === 'back' ? t('impose.preview.back') : t('impose.preview.front');
  const hasTurnedCells = g.cells.some((c) => c.label !== null && c.angle === 180);

  const sheetContent = (
    <>
      <DiagramPaper l={0} t={0} w={g.W} h={g.H} testId="impose-preview-paper" />

      {g.cells.map((c) => (
        <SheetCell key={c.key} cell={c} g={g} showNumbers={showNumbers} />
      ))}

      {showGuides && <SheetGuides g={g} />}

      {g.mg > 0 && (
        <>
          {showGuides && (
            <DiagramBox
              variant="outlineDotted"
              l={g.mg}
              t={g.mg}
              w={g.W - 2 * g.mg}
              h={g.H - 2 * g.mg}
            />
          )}
          <DiagramPart
            part="sheetMargin"
            l={0}
            t={marginTop}
            w={g.mg}
            h={scale.u(36)}
            linked={ctx.isLinked('sheetMargin')}
            dim="h"
            dimAnchor="start"
            {...sheetDimension(g, formatDimMm(g.realMargin, mmUnit, formatNumber), { top: marginTop })}
            onClick={ctx.partClick('sheetMargin')}
          />
        </>
      )}

      <div className={styles.dgLayer} style={{ color: markInk(markTone) }} data-testid="schematic-printed-ink">
        <MarkLines
          lines={[...foldLines, ...trimLines, ...spineLines]}
          g={g}
          lineStyle={markLineStyle}
        />
        {collationBoxes.map((r, i) => (
          <div
            key={`col-${i}`}
            className={styles.dgMark}
            style={boxVars(r.l, r.t, r.w, r.h)}
            aria-hidden="true"
          />
        ))}
        {drawnSewing?.stations.map((st, i) => (
          <i
            key={i}
            className={styles.station}
            style={{ '--x-l': st.x, '--x-t': st.y } as CssVars}
            data-compact={drawnSewing.small ? '' : undefined}
            data-dense={drawnSewing.dense ? '' : undefined}
            data-ring={sewingStyle === 'ring' ? '' : undefined}
            data-tick={marks?.sewing_lines.length ? '' : undefined}
            aria-hidden="true"
          >
            {marks?.sewing_dots.length ? <i /> : null}
          </i>
        ))}
      </div>

      <MarkParts
        part="foldMarks"
        testId="schematic-printed-fold-marks"
        rects={markHitRects(foldBoxes, hitPad, [...collationBoxes, ...sewingPoints])}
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
        rects={markHitRects(spineBoxes, hitPad, sewingPoints)}
        ctx={ctx}
      />
      <MarkParts
        part="collation"
        testId="schematic-collation-mark"
        rects={markHitRects(collationBoxes, hitPad, [...foldBoxes, ...sewingPoints])}
        ctx={ctx}
      />
      <MarkParts
        part="sewing"
        testId="schematic-sewing-marks"
        rects={markHitRects(sewingPoints, Math.min(scale.u(11), g.cw * 0.18), otherMarks)}
        ctx={ctx}
      />

      <div className={styles.sheetTargets}>
        <DiagramPart
          part="sheet"
          l={0}
          t={0}
          w={g.W}
          h={g.H}
          linked={ctx.isLinked('sheet')}
          dim="h"
          {...sheetDimension(g, sheetDim)}
          onClick={ctx.partClick('sheet')}
        />
        <DiagramPart
          part="format"
          l={g.midX - scale.u(6)}
          t={scale.u(26)}
          w={scale.u(12)}
          h={Math.max(scale.u(20), g.H - scale.u(52))}
          linked={ctx.isLinked('format')}
          onClick={ctx.partClick('format')}
        />
        <DiagramPart
          part="cells"
          l={leadCell.l}
          t={leadCell.t}
          w={leadCell.w}
          h={leadCell.h}
          linked={ctx.isLinked('cells')}
          onClick={ctx.partClick('cells')}
        />
      </div>
    </>
  );

  const sheetToolRow = (
    <ToolRow>
      {guidesTool}
      {sheetTools === 'all' && (
        <>
          {sheetTool}
          {backTool}
          {rotateTool}
        </>
      )}
    </ToolRow>
  );

  const showsInner = innerSheet && hasInnerSheet;
  const sheetCaption = (
    <span data-testid={showsInner ? 'impose-preview-inner-caption' : 'impose-preview-caption'}>
      {showGuides
        ? t(side === 'back' ? 'impose.preview.captionSheetBack' : 'impose.preview.captionSheetFront')
        : sideLabel}
      {/* With a sheet to pick, the caption always names the one shown: the Inner button alone does not. */}
      {hasInnerSheet ? ` · ${t(innerSheet ? 'impose.preview.legendInner' : 'impose.preview.legendOuter')}` : ''}
    </span>
  );

  const notToScaleSheet = g.mg > 0 || drawnSewing !== null;

  return {
    figure: (
      <ImposeSheetFigure
        tab="sheet"
        testId="impose-preview-sheet-face"
        g={g}
        rotated={rotated}
        ariaLabel={t('impose.preview.sheetAria', { format: formatLabel, side: sideLabel })}
        tip={showNumbers ? undefined : [sideLabel, pageNumbers(g.cells)].join(' ')}
        data={{ 'data-side': side }}
      >
        {sheetContent}
      </ImposeSheetFigure>
    ),
    tools: sheetToolRow,
    phoneTools: sheetToolRow,
    caption: sheetCaption,
    legend: (
      <DiagramLegend
        mode="sheet"
        showGuides={showGuides}
        showPageOne={showNumbers && g.cells.some((c) => c.label === 1)}
        showTurned={showNumbers && hasTurnedCells}
        t={t}
      />
    ),
    notToScale: notToScaleSheet,
    notToScaleLabel: t('impose.preview.notToScale'),
    notToScaleTestId: 'impose-preview-not-to-scale',
  };
}
