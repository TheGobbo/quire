import {
  ChevronDown,
  ChevronUp,
  Creep,
  FlipSide,
  Layers,
  Printer,
  RotateSheet,
  Ruler,
  SheetFold,
  StackedPages,
} from '@/ui/icons';
import { type ReactNode, type RefObject, useId, useLayoutEffect, useRef, useState } from 'react';
import type {
  DuplexMode,
  ImpositionFormat,
  ImpositionPreviewResult,
  ImpositionSpec,
  ImpositionSummary,
  LightTableGeometry,
  MarkBox,
  MarkLine,
  MarkLineStyle,
  MarkTone,
  SheetGeometry,
} from '@/client/types';
import { type I18nContextValue, useI18n } from '@/i18n';
import { matchesMedia, QButton, QPreviewStage, QSegmentedControl, useMediaQuery } from '@/ui';
import studioStyles from '@/components/studio.module.css';
import styles from '@/features/ribbon/OptionsDialog.module.css';
import { drawnBackShift } from './exaggeration';
import {
  CreepEdge,
  CreepSheet,
  CreepStacked,
  creepSheetLayout,
  stackedSpread,
} from './ImposeCreepFigures';
import {
  DottedBlock,
  HitArea,
  type ImposePreviewLink,
  type ImposePreviewSide,
  type ImposePreviewTab,
  PAGE_INK,
  PAGE_INK_2,
  PAPER_ACCENT,
  PageLabel,
  PaperStage,
  type ScaleText,
  SheetFigureLegend,
  type SheetFrame,
  SheetGuides,
  SolidBlock,
  blockRoom,
  cellAngle,
  glide,
  labelSizeFor,
  layoutKey,
  linkOf,
  minOf,
  pageBlock,
} from './imposePreviewStage';
import { SignatureDiagram3D } from './SignatureDiagram3D';

export {
  linkOf,
  type ImposePreviewLink,
  type ImposePreviewSide,
  type ImposePreviewTab,
};

type CreepView = 'sheet' | 'stacked' | 'edge';

// mirrors crates/quire-core/src/model/imposition.rs (MarkTone)
export function markInk(tone: MarkTone): string {
  const gray = tone === 'light_gray' ? 0.62 : tone === 'dark_gray' ? 0.35 : 0;
  const v = Math.round(gray * 255);
  return `rgb(${v}, ${v}, ${v})`;
}

// SVG preview dash patterns for each MarkLineStyle variant (enlarged vs PDF pt dashes for preview legibility).
export function markDash(style: MarkLineStyle): string | undefined {
  return style === 'dashed' ? '3.1 2.5' : style === 'dotted' ? '1 2.1' : undefined;
}

const FORMAT_LABEL_KEY = {
  folio: 'impose.preview.formatFolio',
  quarto: 'impose.preview.formatQuarto',
  octavo: 'impose.preview.formatOctavo',
  sextodecimo: 'impose.preview.formatSextodecimo',
} as const satisfies Record<ImpositionFormat, string>;

export interface ImposePreviewProps {
  imp: ImpositionSpec;
  preview: ImpositionPreviewResult | null;
  previewError?: string | null;
  previewFresh?: boolean;
  summary: ImpositionSummary | null;
  tab: ImposePreviewTab;
  onTabChange: (tab: ImposePreviewTab) => void;
  /** Side shown on the Front / Back tab. */
  side: ImposePreviewSide;
  onSideChange: (side: ImposePreviewSide) => void;
  /** Front / Back shows the innermost sheet of signature 1 instead of the outer one. */
  innerSheet: boolean;
  /** Sheets per signature, as the engine plans them for the current settings. */
  sheetsPerSig: number[];
  caliperMm: number;
  showGuides: boolean;
  onShowGuidesChange: (show: boolean) => void;
  /** The link the form or the figure is hovering or focusing; its figure parts are accented. */
  linked: ImposePreviewLink | null;
  onLinkHover: (link: ImposePreviewLink | null) => void;
  /** A click or tap on a linked figure part. */
  onLinkActivate: (link: ImposePreviewLink) => void;
}

export function ImposePreview(props: ImposePreviewProps) {
  const { t, formatNumber } = useI18n();
  const { imp, preview, summary, tab, onTabChange, side, sheetsPerSig, linked } = props;
  const format = imp.format ?? 'folio';
  const numSigs = Math.max(1, sheetsPerSig.length);
  const firstSigSheets = Math.max(1, sheetsPerSig[0] ?? imp.sheets_per_signature);
  const totalSheets = sheetsPerSig.reduce((a, b) => a + b, 0) || firstSigSheets;

  const model = preview?.sheet ?? null;
  const effectiveSummary = preview?.summary ?? summary;
  const formatLabel = t(FORMAT_LABEL_KEY[format]);
  const sideLabel = side === 'back' ? t('impose.preview.back') : t('impose.preview.front');
  const creepExcessive =
    tab === 'creep' && Boolean(preview?.structured_warnings.some((w) => w.code === 'creep_excessive'));

  const sewing = imp.sewing_marks;
  const sewingOn = Boolean(sewing && sewing.mode !== 'none');
  const gatheringMode = imp.custom_signatures?.length
    ? 'custom'
    : imp.uniform_signatures
      ? 'uniform'
      : (imp.balance_signatures ?? true)
        ? 'balanced'
        : 'fixed';

  const narrowPreview = useMediaQuery('(max-width: 900px)');
  const [collapsed, setCollapsed] = useState(() => matchesMedia('(max-height: 500px)'));
  const isCollapsed = narrowPreview && collapsed;
  const stale = tab !== 'signatures' && props.previewFresh === false;

  // View-only state: never stored. A fold change returns the Creep tab to that fold's default.
  const [rotateView, setRotateView] = useState(false);
  const [creepPick, setCreepPick] = useState<{ format: ImpositionFormat; view: CreepView } | null>(null);
  const defaultCreepView: CreepView = format === 'folio' ? 'stacked' : 'sheet';
  const creepView = creepPick && creepPick.format === format ? creepPick.view : defaultCreepView;
  const rotateDisabled =
    tab === 'signatures' || (tab === 'creep' && creepView !== 'sheet') || isCollapsed;
  const rotated = rotateView && !rotateDisabled;

  /** The figure's own warning that shifts are drawn enlarged (>= 2×) or compressed (<= 0.95×). */
  const scaleNote = (k: number) => {
    if (k > 0 && k <= 0.95) return t('impose.preview.offsetCompressed');
    const whole = Math.round(k);
    return whole >= 2 ? t('impose.preview.offsetScale', { k: formatNumber(whole, 0, 0) }) : null;
  };
  const withScale = (aria: string, k: number) => [aria, scaleNote(k)].filter(Boolean).join(' · ');
  const creepAria = t('impose.preview.creepAria', { format: formatLabel });
  const ladder = preview?.bifolium_creep_mm ?? [];
  const notToScale = notToScaleTip(
    { t, formatNumber },
    tab === 'duplex'
      ? lightTableLayout(imp, preview?.light_table ?? null).k
      : tab === 'creep' && creepView === 'edge'
        ? null
        : tab !== 'creep' || !((effectiveSummary?.effective_creep_mm ?? 0) > 0)
          ? 1
          : creepView === 'sheet'
            ? creepSheetLayout(model).k
            : stackedSpread(model, ladder).k,
  );
  const toolsRef = useRef<HTMLDivElement | null>(null);
  const chipFitsRow = useRowRoomFor(toolsRef, Boolean(notToScale) && !narrowPreview, t('impose.preview.notToScale'));
  // Desktop: in the control row's spare width, else in the figure's corner. Narrow: in the corner
  // column beside the figure, under the view switch.
  const chipSpot = !notToScale ? null : !narrowPreview && chipFitsRow ? 'row' : 'corner';
  // The figure's aria label already says it is drawn larger, so the chip is for the eye only.
  const chip = notToScale && (
    <span
      className={styles.notToScale}
      aria-hidden="true"
      data-q-tip={notToScale}
      data-spot={chipSpot ?? undefined}
      data-testid="impose-preview-not-to-scale"
    >
      {t('impose.preview.notToScale')}
    </span>
  );

  const showSheetCaption = tab === 'sheet';
  const showDuplexCaption = tab === 'duplex';
  const showCreepCaption = tab === 'creep' && creepView !== 'edge';
  const showLegend = tab === 'sheet' || tab === 'duplex' || (tab === 'creep' && creepView !== 'edge');
  const hasFooter = showSheetCaption || showDuplexCaption || showCreepCaption || showLegend || creepExcessive;

  return (
    <QPreviewStage<ImposePreviewTab>
      className={styles.bookOptPreviewPane}
      stageClassName={styles.bookOptPreviewStage}
      testId="impose-options-preview"
      stageTestId="impose-preview-stage"
      pending={stale}
      pendingLabel={t('status.updating')}
      spinnerCorner="bottom-end"
      collapsed={isCollapsed}
      viewSwitch={{
        value: tab,
        onChange: onTabChange,
        ariaLabel: t('impose.preview.tabsLabel'),
        testId: 'impose-preview-mode',
        options: [
          {
            value: 'signatures',
            label: t('impose.preview.tabSignatures'),
            icon: <Layers size={15} />,
            testId: 'impose-preview-folding',
          },
          {
            value: 'sheet',
            label: t('impose.preview.tabSheet'),
            icon: <SheetFold size={15} />,
            testId: 'impose-preview-sheet',
          },
          {
            value: 'duplex',
            label: t('impose.preview.tabDuplex'),
            icon: <Printer size={15} />,
            testId: 'impose-preview-duplex',
          },
          {
            value: 'creep',
            label: t('impose.preview.tabCreep'),
            icon: <Creep size={15} />,
            testId: 'impose-preview-creep-tab',
          },
        ],
      }}
      headerEnd={
        <div className={styles.imposePreviewTools} ref={toolsRef}>
          {chipSpot === 'row' && chip}
          <QButton
            variant="ghost"
            size="xs"
            icon={<Ruler size={14} />}
            ariaLabel={t('impose.preview.guides')}
            title={t('impose.preview.guidesHint')}
            pressed={props.showGuides}
            active={props.showGuides}
            disabled={tab === 'signatures' || isCollapsed}
            testId="toggle-print-guides-dialog"
            onClick={() => props.onShowGuidesChange(!props.showGuides)}
          />
          <QButton
            variant="ghost"
            size="xs"
            icon={<RotateSheet size={14} />}
            ariaLabel={t('impose.preview.rotateView')}
            title={t('impose.preview.rotateViewHint')}
            pressed={rotated}
            active={rotated}
            disabled={rotateDisabled}
            testId="btn-rotate-preview"
            onClick={() => setRotateView((v) => !v)}
          />
          {narrowPreview && (
            <QButton
              variant="ghost"
              size="xs"
              icon={isCollapsed ? <ChevronDown size={14} /> : <ChevronUp size={14} />}
              ariaLabel={isCollapsed ? t('bookOpt.showPreview') : t('bookOpt.hidePreview')}
              title={isCollapsed ? t('bookOpt.showPreview') : t('bookOpt.hidePreview')}
              pressed={!isCollapsed}
              testId="btn-toggle-options-preview"
              className={styles.bookOptPreviewToggle}
              onClick={() => setCollapsed((v) => !v)}
            />
          )}
        </div>
      }
      stageProps={{
        'data-tab': tab,
        'data-view': tab === 'creep' ? creepView : undefined,
        onPointerOver: (e) => props.onLinkHover(linkOf(e.target)),
        onPointerLeave: () => props.onLinkHover(null),
        onClick: (e) => {
          const link = linkOf(e.target);
          if (link) props.onLinkActivate(link);
        },
      } as React.HTMLAttributes<HTMLDivElement>}
      reasonSlot={
        hasFooter ? (
          <div className={styles.imposePreviewFoot}>
            {showSheetCaption && (
              <div
                className={styles.bookOptCaption}
                data-testid={props.innerSheet ? 'impose-preview-inner-caption' : 'impose-preview-caption'}
              >
                {t(side === 'back' ? 'impose.preview.captionSheetBack' : 'impose.preview.captionSheetFront')}
                {props.innerSheet ? ` · ${t('impose.preview.innerSheet')}` : ''}
              </div>
            )}
            {showDuplexCaption && (
              <div className={styles.bookOptCaption} data-testid="impose-preview-caption">
                {t('impose.preview.captionDuplex')}
              </div>
            )}
            {showCreepCaption && (
              <div className={styles.bookOptCaption} data-testid="impose-preview-caption">
                {t('impose.preview.captionCreep')}
              </div>
            )}
            {showLegend && (
              <SheetFigureLegend
                mode={tab}
                showTurned={
                  (model?.rows ?? 1) > 1 ||
                  Boolean(tab === 'duplex' && effectiveSummary?.back_needs_180)
                }
              />
            )}
            {creepExcessive && (
              <span
                className={styles.bookOptNote}
                role="note"
                data-testid="impose-preview-creep-excessive"
                data-q-tip={t('impose.preview.creepExcessiveTip')}
              >
                {t('impose.preview.creepExcessive')}
              </span>
            )}
          </div>
        ) : undefined
      }
    >
      {props.previewError && !model && tab !== 'signatures' ? (
        <div
          className={`${studioStyles.optHint} ${studioStyles.optHintError}`}
          role="alert"
          data-testid="impose-preview-error"
        >
          {props.previewError}
        </div>
      ) : (
        <>
          {tab === 'sheet' && (
            <SheetFace
              imp={imp}
              model={model}
              side={side}
              rotated={rotated}
              showGuides={props.showGuides}
              linked={linked}
              ariaLabel={t('impose.preview.sheetAria', { format: formatLabel, side: sideLabel })}
            />
          )}
          {tab === 'duplex' && (
            <LightTable
              imp={imp}
              lightTable={preview?.light_table ?? null}
              backNeeds180={effectiveSummary?.back_needs_180 ?? false}
              rotated={rotated}
              showGuides={props.showGuides}
              linked={linked}
              ariaLabel={t('impose.preview.duplexAria')}
              withScale={withScale}
              scaleNote={scaleNote}
            />
          )}
          {tab === 'creep' && creepView === 'sheet' && (
            <CreepSheet
              imp={imp}
              model={model}
              rotated={rotated}
              showGuides={props.showGuides}
              linked={linked}
              ariaLabel={creepAria}
              withScale={withScale}
              scaleNote={scaleNote}
            />
          )}
          {tab === 'creep' && creepView === 'stacked' && (
            <CreepStacked
              model={model}
              ladder={ladder}
              showGuides={props.showGuides}
              linked={linked}
              ariaLabel={creepAria}
              withScale={withScale}
              scaleNote={scaleNote}
            />
          )}
          {tab === 'creep' && creepView === 'edge' && (
            <CreepEdge
              ladder={ladder}
              spineFoldLayers={effectiveSummary?.spine_fold_layers ?? 1}
              creepMm={effectiveSummary?.effective_creep_mm ?? 0}
              stepMm={effectiveSummary?.creep_step_mm ?? 0}
              suggestedCreepMm={effectiveSummary?.suggested_creep_mm ?? null}
              caliperMm={props.caliperMm}
              showGuides={props.showGuides}
              linked={linked}
              ariaLabel={creepAria}
            />
          )}
        </>
      )}
      {tab === 'signatures' && (
        <SignatureDiagram3D
          sigCount={numSigs}
          sheetsPerSig={imp.sheets_per_signature}
          sheetsPerSigList={sheetsPerSig}
          totalSheets={totalSheets}
          format={format}
          pagesPerSheet={effectiveSummary?.pages_per_sheet ?? 4}
          spineFoldLayers={effectiveSummary?.spine_fold_layers ?? 1}
          maxSewingStations={effectiveSummary?.max_sewing_stations ?? 12}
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
          className={styles.bookOptSvgPlain}
        />
      )}
      {tab === 'sheet' && (
        <div className={styles.previewCorner} data-testid="impose-preview-corner">
          <QButton
            variant="ghost"
            size="xs"
            icon={<FlipSide size={14} />}
            ariaLabel={t('impose.preview.back')}
            title={t('impose.preview.back')}
            pressed={side === 'back'}
            active={side === 'back'}
            testId="impose-preview-side"
            onClick={() => props.onSideChange(side === 'back' ? 'front' : 'back')}
          />
        </div>
      )}
      {/* Narrow, Duplex keeps the corner column the other sheet tabs have, so the chip never moves the figure. */}
      {tab === 'duplex' && (narrowPreview || chipSpot === 'corner') && (
        <div className={styles.previewCorner} data-testid="impose-preview-corner">
          {chipSpot === 'corner' && chip}
        </div>
      )}
      {tab === 'creep' && (
        <div className={styles.previewCorner} data-testid="impose-preview-corner">
          {chipSpot === 'corner' && chip}
          <QSegmentedControl<CreepView>
            ariaLabel={t('impose.preview.creepViewLabel')}
            value={creepView}
            testId="impose-preview-creep-view"
            labels="hide"
            onChange={(view) => setCreepPick({ format, view })}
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
        </div>
      )}
    </QPreviewStage>
  );
}

/**
 * Whether the preview row's tabs leave room for the "Not to scale" chip at their full labels, so
 * the chip can sit there without ever making the tabs fall back to icons. Re-measured when the row
 * or the tabs change size and when the chip's text (`label`) changes.
 */
function useRowRoomFor(toolsRef: RefObject<HTMLDivElement | null>, active: boolean, label: string): boolean {
  const [fits, setFits] = useState(true);
  useLayoutEffect(() => {
    const row = toolsRef.current?.closest<HTMLElement>('[data-q-slot="preview-row"]');
    const tabs = row?.querySelector<HTMLElement>('[data-testid="impose-preview-mode"]');
    const wrapper = tabs?.parentElement;
    if (!active || !row || !tabs || !wrapper) return;
    const measure = () => {
      const chip = row.closest('[data-testid="impose-options-preview"]')?.querySelector<HTMLElement>(
        '[data-testid="impose-preview-not-to-scale"]',
      );
      const chipW = chip ? chip.getBoundingClientRect().width + CHIP_GAP_PX : 0;
      const spare = wrapper.clientWidth - tabs.scrollWidth;
      // When the chip is already in the row, its width has already been taken out of `wrapper`.
      const inRow = chip?.dataset.spot === 'row';
      setFits(inRow ? spare >= 0 : spare >= chipW);
    };
    measure();
    if (typeof ResizeObserver === 'undefined') return;
    const observer = new ResizeObserver(measure);
    observer.observe(wrapper);
    observer.observe(tabs);
    return () => observer.disconnect();
  }, [toolsRef, active, label]);
  return fits;
}

/** Space kept between the tabs and the chip in the row; matches `.notToScale[data-spot='row']`. */
const CHIP_GAP_PX = 8;

/**
 * The "Not to scale" chip's tip for a figure that draws its shifts `k` times larger (or smaller)
 * than life, or `null` when it draws them at about true scale. `k === null` is the Edge view,
 * whose paper thickness is always drawn larger.
 */
function notToScaleTip({ t, formatNumber }: Pick<I18nContextValue, 't' | 'formatNumber'>, k: number | null) {
  if (k === null) return t('impose.preview.creepExaggerated');
  if (k > 0 && k <= 0.95) return t('impose.preview.offsetCompressed');
  if (!(k >= 1.05)) return null;
  const digits = k < 2 ? 1 : 0;
  return t('impose.preview.offsetScale', { k: formatNumber(k < 2 ? k : Math.round(k), digits, digits) });
}

/* ─────────────────────────────── Front / Back ─────────────────────────────── */

function SheetFace({
  imp,
  model,
  side,
  rotated,
  showGuides,
  linked,
  ariaLabel,
}: {
  imp: ImpositionSpec;
  model: SheetGeometry | null;
  side: ImposePreviewSide;
  rotated: boolean;
  showGuides: boolean;
  linked: ImposePreviewLink | null;
  ariaLabel: string;
}) {
  const clipId = `${useId().replace(/[^a-zA-Z0-9_-]/g, '')}-sheet`;
  return (
    <PaperStage
      model={model}
      fallback={{ w: imp.sheet_width_mm, h: imp.sheet_height_mm }}
      rotated={rotated}
      contentKey={layoutKey(model, rotated, `${side}|${model?.rotate_180}`)}
      ariaLabel={ariaLabel}
      testId="impose-preview-sheet-face"
      accent={linked === 'format'}
      data={{ side }}
    >
      {(frame, m) => (
        <SheetFaceContent
          imp={imp}
          model={m}
          frame={frame}
          showGuides={showGuides}
          linked={linked}
          clipId={clipId}
        />
      )}
    </PaperStage>
  );
}

/** Hit band, in CSS px at any stage size, around a printed mark: marks are a few px long. */
const MARK_HIT_PX = 16;

function SheetFaceContent({
  imp,
  model,
  frame,
  showGuides,
  linked,
  clipId,
}: {
  imp: ImpositionSpec;
  model: SheetGeometry;
  frame: SheetFrame;
  showGuides: boolean;
  linked: ImposePreviewLink | null;
  clipId: string;
}) {
  const { W, H, s, px, py, cx, cy, box } = frame;
  const baseInk = markInk(imp.mark_tone ?? 'black');
  const dash = markDash(imp.mark_line_style ?? 'solid');
  const strokeOf = (l: MarkLine) => Math.max(0.9, l.width_pt * 3);
  const ends = (l: MarkLine) => ({ x1: px(cx(l.x1)), y1: py(cy(l.y1)), x2: px(cx(l.x2)), y2: py(cy(l.y2)) });
  const lines = (list: MarkLine[], ink: string, lift: number) =>
    list.map((l, i) => (
      <line
        key={i}
        {...ends(l)}
        stroke={ink}
        strokeWidth={strokeOf(l) + lift}
        strokeDasharray={l.styled ? dash : undefined}
      />
    ));
  // Dots stay true to position; size is lifted to a visible minimum.
  const dots = (list: MarkBox[], min: number, ink: string) =>
    list.map((d, i) => {
      const r = box(d);
      const w = Math.max(min, r.w);
      const h = Math.max(min, r.h);
      return <rect key={i} x={r.x + r.w / 2 - w / 2} y={r.y + r.h / 2 - h / 2} width={w} height={h} fill={ink} />;
    });
  /** Invisible bands that catch the pointer around each mark, outside the paper clip. */
  const lineHits = (list: MarkLine[]) =>
    list.map((l, i) => (
      <line
        key={`h${i}`}
        {...ends(l)}
        stroke="transparent"
        strokeWidth={MARK_HIT_PX}
        strokeLinecap="round"
        vectorEffect="non-scaling-stroke"
        pointerEvents="stroke"
      />
    ));
  const boxHits = (list: MarkBox[]) => list.map((b, i) => <HitArea key={`h${i}`} r={box(b)} band={MARK_HIT_PX} inside />);

  const { marks } = model;
  const labelSize = labelSizeFor(model);
  const clip = `url(#${clipId})`;
  /** One kind of printed mark: its ink (the paper accent while its link is active) and its hits. */
  const markGroup = (link: ImposePreviewLink, testId: string, draw: (ink: string, lift: number) => ReactNode, hits: ReactNode) => {
    const on = linked === link;
    return (
      <g data-testid={testId} data-link={link} data-linked={on ? '' : undefined}>
        <g clipPath={clip}>{draw(on ? PAPER_ACCENT : baseInk, on ? 0.5 : 0)}</g>
        {hits}
      </g>
    );
  };

  return (
    <>
      <defs>
        <clipPath id={clipId}>
          <rect x={px(0)} y={py(H)} width={W * s} height={H * s} />
        </clipPath>
      </defs>
      <g clipPath={clip}>
        {model.cells.map((c) => {
          if (c.w <= 0 || c.h <= 0) return null;
          const r = box(c);
          const block = pageBlock(0, 0, r.w, r.h);
          const pageLabelSize = Math.max(6, Math.min(labelSize, block.h * 0.48, block.w * 0.55));
          return (
            <g
              key={`${c.col}-${c.row}`}
              data-link="format"
              className={styles.previewGlide}
              style={glide(r.x, r.y)}
            >
              <SolidBlock r={block} linked={linked === 'format'} testId="impose-preview-page-block" />
              <HitArea r={block} band={10} inside />
              <PageLabel
                cx={r.w / 2}
                cy={r.h / 2}
                label={c.label}
                angle={cellAngle(c, model)}
                size={pageLabelSize}
                fill={linked === 'format' ? PAPER_ACCENT : PAGE_INK}
              />
            </g>
          );
        })}
      </g>

      {/* Non-printing guides go under the printed marks, so a mark on a fold stays in sight. */}
      {showGuides && <SheetGuides model={model} frame={frame} />}

      {marks.fold.length > 0 &&
        markGroup('foldMarks', 'schematic-printed-fold-marks', (ink, lift) => lines(marks.fold, ink, lift), lineHits(marks.fold))}
      {marks.spine_bounds.length > 0 &&
        markGroup(
          'spineTicks',
          'schematic-spine-ticks',
          (ink, lift) => lines(marks.spine_bounds, ink, lift),
          lineHits(marks.spine_bounds),
        )}
      {marks.trim.length > 0 &&
        markGroup('trimMarks', 'schematic-trim-marks', (ink, lift) => lines(marks.trim, ink, lift), lineHits(marks.trim))}
      {marks.collation.length > 0 &&
        markGroup(
          'collation',
          'schematic-collation-mark',
          (ink) =>
            marks.collation.map((b, i) => {
              const r = box(b);
              return <rect key={i} x={r.x} y={r.y} width={Math.max(1.4, r.w)} height={Math.max(1.2, r.h)} fill={ink} />;
            }),
          boxHits(marks.collation),
        )}
      {(marks.sewing_lines.length > 0 || marks.sewing_dots.length > 0) &&
        markGroup(
          'sewing',
          'schematic-sewing-marks',
          (ink, lift) => (
            <>
              {lines(marks.sewing_lines, ink, lift)}
              {dots(marks.sewing_dots, 2, ink)}
            </>
          ),
          <>
            {lineHits(marks.sewing_lines)}
            {boxHits(marks.sewing_dots)}
          </>,
        )}
    </>
  );
}

/* ─────────────────────────────── Duplex: light table ─────────────────────────────── */

/** What the Duplex figure draws: the sides Printer mode prints, and the back layer's drawn shift. */
function lightTableLayout(imp: ImpositionSpec, lightTable: LightTableGeometry | null) {
  const mode: DuplexMode = imp.duplex_mode ?? 'duplex';
  const showBacks = mode !== 'fronts_only';
  const offset = { x: imp.back_offset_x_mm ?? 0, y: imp.back_offset_y_mm ?? 0 };
  const perOffset = { x: lightTable?.shift_per_offset_x ?? 0, y: lightTable?.shift_per_offset_y ?? 0 };
  const frontCells = (lightTable?.front.cells ?? []).filter((c) => c.w > 0 && c.h > 0);
  const backCells = (lightTable?.back ?? []).filter((c) => c.w > 0 && c.h > 0);
  // One room for both axes, from the page sizes only: equal offsets draw equal distances.
  const room = minOf([...frontCells, ...backCells].map((c) => Math.min(blockRoom(c.w), 0.15 * c.h)));
  const shift = drawnBackShift(offset, perOffset, room);
  // Pick the axis furthest from true 1:1 scale (whether enlarged or compressed).
  const ratios = [
    [offset.x * perOffset.x, shift.x],
    [offset.y * perOffset.y, shift.y],
  ]
    .filter(([real]) => real !== 0)
    .map(([real, drawn]) => Math.abs(drawn / real));
  const k =
    showBacks && ratios.length > 0
      ? ratios.reduce((best, r) => (Math.max(r, 1 / r) > Math.max(best, 1 / best) ? r : best))
      : 1;
  return { mode, showFronts: mode !== 'backs_only', showBacks, frontCells, backCells, shift, k };
}

/**
 * The sheet held to the light, in the Creep figure's grammar: each front text block dotted (where
 * its back would land with no offset), the back's block solid where the back offsets put it. Each
 * number follows its outline: the back's bold and moving, the front's muted and still. The core
 * supplies the back rectangles seen through the paper and which way each offset moves them;
 * Printer mode chooses which sides are drawn, and Fronts only draws the fronts solid.
 */
function LightTable({
  imp,
  lightTable,
  backNeeds180,
  rotated,
  showGuides,
  linked,
  ariaLabel,
  withScale,
  scaleNote,
}: {
  imp: ImpositionSpec;
  lightTable: LightTableGeometry | null;
  backNeeds180: boolean;
  rotated: boolean;
  showGuides: boolean;
  linked: ImposePreviewLink | null;
  ariaLabel: string;
} & ScaleText) {
  const { t } = useI18n();
  const front = lightTable?.front ?? null;
  const { mode, showFronts, showBacks, frontCells, backCells, shift, k } = lightTableLayout(imp, lightTable);
  const printerLinked = linked === 'printer';
  const flipLine = backNeeds180 ? t('impose.preview.flipRotatedLine') : t('impose.preview.flipUprightLine');
  return (
    <PaperStage
      model={front}
      fallback={{ w: imp.sheet_width_mm, h: imp.sheet_height_mm }}
      rotated={rotated}
      contentKey={layoutKey(front, rotated)}
      // The turn edge's tip is hover-only, so a screen reader hears it here.
      ariaLabel={[withScale(ariaLabel, k), showBacks ? flipLine : null].filter(Boolean).join(' · ')}
      tip={scaleNote(k)}
      testId="impose-preview-light-table"
      data={{ 'shift-drawn': k.toFixed(2), 'duplex-mode': mode }}
    >
      {(frame, model) => {
        const { px, py, s, W, H } = frame;
        const size = labelSizeFor(model);
        const blockOf = (c: MarkBox) => frame.paperBox(pageBlock(c.x, c.y, c.w, c.h));
        const labelSize = (r: MarkBox) => Math.max(6, Math.min(size, r.h * 0.3, r.w * 0.4));
        const edgeTop = backNeeds180;
        const edge = edgeTop
          ? { x1: px(0), y1: py(H), x2: px(W), y2: py(H) }
          : { x1: px(0), y1: py(0), x2: px(0), y2: py(H) };
        return (
          <>
            {showFronts && (
              <g data-testid="impose-preview-front-blocks" data-link="printer">
                {frontCells.map((c) => {
                  const r = blockOf(c);
                  return (
                    <g key={`f-${c.col}-${c.row}`}>
                      {showBacks ? (
                        <DottedBlock r={r} stroke={printerLinked ? PAPER_ACCENT : PAGE_INK_2} />
                      ) : (
                        <SolidBlock r={r} linked={printerLinked} />
                      )}
                      <HitArea r={r} band={12} inside />
                      <PageLabel
                        cx={r.x + r.w / 2}
                        cy={r.y + r.h * 0.32}
                        label={c.label}
                        angle={cellAngle(c, model)}
                        size={labelSize(r)}
                        fill={showBacks ? PAGE_INK_2 : PAGE_INK}
                        weight={showBacks ? 500 : 700}
                      />
                    </g>
                  );
                })}
              </g>
            )}
            {showBacks && (
              <>
                <g
                  data-testid="impose-preview-back-blocks"
                  data-link="registration"
                  data-linked={linked === 'registration' ? '' : undefined}
                  className={styles.previewGlide}
                  style={glide(shift.x * s, -shift.y * s)}
                >
                  {backCells.map((c, i) => {
                    const r = blockOf(c);
                    return (
                      <g key={i}>
                        <SolidBlock r={r} linked={linked === 'registration' || printerLinked} />
                        {/* Over the front blocks, only a band along the outline: inside is the front's. */}
                        <HitArea r={r} band={12} inside={!showFronts} />
                        <PageLabel
                          cx={r.x + r.w / 2}
                          cy={r.y + r.h * 0.68}
                          label={c.label}
                          angle={(c.quarter_turn * 90 + (c.rotate_180 ? 180 : 0) + 360) % 360}
                          size={labelSize(r)}
                          fill={PAGE_INK}
                        />
                      </g>
                    );
                  })}
                </g>
                <g
                  data-link="flip"
                  data-testid="impose-preview-turn-edge"
                  data-edge={edgeTop ? 'top' : 'left'}
                  data-q-tip={flipLine}
                  data-q-tip-place="pointer"
                >
                  {/* The line alone is too thin to catch. The rect gives the part a box of its own; the
                      non-scaling band keeps it at least 18 px wide on the small phone stage. */}
                  <rect
                    x={Math.min(edge.x1, edge.x2) - 7}
                    y={Math.min(edge.y1, edge.y2) - 7}
                    width={Math.abs(edge.x2 - edge.x1) + 14}
                    height={Math.abs(edge.y2 - edge.y1) + 14}
                    fill="transparent"
                    pointerEvents="all"
                  />
                  <line
                    {...edge}
                    stroke="transparent"
                    strokeWidth={18}
                    strokeLinecap="square"
                    vectorEffect="non-scaling-stroke"
                    pointerEvents="stroke"
                  />
                  <line
                    {...edge}
                    stroke={PAPER_ACCENT}
                    strokeWidth={linked === 'flip' ? 5 : 3.5}
                    strokeLinecap="round"
                  />
                </g>
              </>
            )}
            {showGuides && <SheetGuides model={model} frame={frame} />}
          </>
        );
      }}
    </PaperStage>
  );
}
