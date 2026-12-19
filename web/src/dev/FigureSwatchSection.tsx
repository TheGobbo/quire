import { useEffect, useMemo, useRef, useState } from 'react';
import type { ImpositionFormat, PlacedCellGeometry, SheetGeometry } from '@/client/types';
import { drawnShift, exaggerationFactor, offsetShift } from '@/features/imposeFigures/exaggeration';
import {
  DottedBlock,
  HitArea,
  PAGE_INK,
  PAGE_INK_2,
  PAPER_ACCENT,
  PageLabel,
  PaperStage,
  SheetFigureLegend,
  SheetGuides,
  SolidBlock,
  blockRoom,
  cellAngle,
  glide,
  labelSizeFor,
  layoutKey,
  pageBlock,
} from '@/features/imposeFigures/imposePreviewStage';
import optStyles from '@/ui/options/options.module.css';
import { useI18n } from '@/i18n';
import {
  QBadge,
  QButton,
  QNumberInput,
  QSectionHeading,
  QSegmentedControl,
  QSwitch,
  usePreviewLinks,
} from '@/ui';
import { Creep, Printer, Ruler, SheetFold } from '@/ui/icons';
import styles from './KitchenSink.module.css';

type FigureView = 'duplex' | 'sheet' | 'creep';
type FigureLink = 'format' | 'registration' | 'flip' | 'creep' | 'foldMarks';
const FIGURE_LINKS: readonly FigureLink[] = ['format', 'registration', 'flip', 'creep', 'foldMarks'];

function buildSheetFixture(format: 'folio' | 'quarto'): {
  front: SheetGeometry;
  back: PlacedCellGeometry[];
} {
  const sheetW = 297;
  const sheetH = 210;
  const margin = 8;
  const cols = 2;
  const rows = format === 'quarto' ? 2 : 1;
  const cw = sheetW / cols;
  const ch = sheetH / rows;

  const makeCell = (
    col: number,
    row: number,
    label: number,
    rotate180: boolean,
    creepSign: number,
  ): PlacedCellGeometry => ({
    col,
    row,
    rotate_180: rotate180,
    quarter_turn: 0,
    label,
    source_page: label,
    x: col * cw,
    y: row * ch,
    w: cw,
    h: ch,
    page_x: col * cw,
    page_w: cw,
    creep_dx_mm: creepSign * 1.2,
    bifolium: 3,
  });

  // PDF y-axis grows upward: row 1 is the top row on screen (rotated 180 in Quarto).
  const frontCells: PlacedCellGeometry[] =
    format === 'quarto'
      ? [
          makeCell(0, 1, 6, true, 1),
          makeCell(1, 1, 3, true, -1),
          makeCell(0, 0, 8, false, 1),
          makeCell(1, 0, 1, false, -1),
        ]
      : [makeCell(0, 0, 4, false, 1), makeCell(1, 0, 1, false, -1)];

  const backCells: PlacedCellGeometry[] =
    format === 'quarto'
      ? [
          makeCell(0, 1, 5, true, 1),
          makeCell(1, 1, 4, true, -1),
          makeCell(0, 0, 7, false, 1),
          makeCell(1, 0, 2, false, -1),
        ]
      : [makeCell(0, 0, 3, false, 1), makeCell(1, 0, 2, false, -1)];

  const front: SheetGeometry = {
    sheet_w: sheetW,
    sheet_h: sheetH,
    cols,
    rows,
    margin,
    cells: frontCells,
    rotate_180: false,
    off_x: 0,
    off_y: 0,
    vertical_folds: [sheetW / 2],
    horizontal_folds: format === 'quarto' ? [sheetH / 2] : [],
    marks: {
      fold: [
        { x1: sheetW / 2, y1: 0, x2: sheetW / 2, y2: 7, width_pt: 0.4, styled: false },
        { x1: sheetW / 2, y1: sheetH - 7, x2: sheetW / 2, y2: sheetH, width_pt: 0.4, styled: false },
        ...(format === 'quarto'
          ? [
              { x1: 0, y1: sheetH / 2, x2: 7, y2: sheetH / 2, width_pt: 0.4, styled: false },
              {
                x1: sheetW - 7,
                y1: sheetH / 2,
                x2: sheetW,
                y2: sheetH / 2,
                width_pt: 0.4,
                styled: false,
              },
            ]
          : []),
      ],
      trim: [],
      spine_bounds: [],
      collation: [],
      sewing_lines: [],
      sewing_dots: [],
    },
  };

  return { front, back: backCells };
}

export function FigureSwatchSection() {
  const { t, formatNumber } = useI18n();
  const [view, setView] = useState<FigureView>('duplex');
  const [format, setFormat] = useState<Extract<ImpositionFormat, 'folio' | 'quarto'>>('quarto');
  const [longEdge, setLongEdge] = useState(false);
  const [offsetX, setOffsetX] = useState(1.5);
  const [creepMm, setCreepMm] = useState(0.8);
  const [showMarks, setShowMarks] = useState(true);
  const [showGuides, setShowGuides] = useState(true);
  const [stale, setStale] = useState(false);
  const [controlsEl, setControlsEl] = useState<HTMLDivElement | null>(null);
  const stageRef = useRef<HTMLDivElement | null>(null);
  const motionStatusRef = useRef<HTMLSpanElement | null>(null);
  const replyTimerRef = useRef<number | null>(null);
  const rafRef = useRef<number>(0);

  const setMotionStatusText = (text: string) => {
    if (motionStatusRef.current) motionStatusRef.current.textContent = text;
  };

  useEffect(
    () => () => {
      if (replyTimerRef.current !== null) window.clearTimeout(replyTimerRef.current);
      if (rafRef.current !== 0) window.cancelAnimationFrame(rafRef.current);
    },
    [],
  );

  const { linked, linkAttrs, controlsHandlers, stageHandlers } = usePreviewLinks(
    FIGURE_LINKS,
    controlsEl,
  );

  const { front, back } = useMemo(() => buildSheetFixture(format), [format]);

  const roomMm = blockRoom(front.sheet_w / front.cols);
  const duplexShiftMm = offsetShift(offsetX, roomMm);
  const duplexK = Math.abs(offsetX) > 0.01 ? Math.abs(duplexShiftMm / offsetX) : 1;
  const creepShiftMm = drawnShift(creepMm, roomMm);
  const creepK = exaggerationFactor(creepMm, roomMm);

  const activeK = view === 'duplex' ? duplexK : view === 'creep' ? creepK : 1;
  const showNotToScale = (view === 'duplex' || view === 'creep') && activeK >= 1.05;
  const notToScaleTip = t('impose.preview.offsetScale', {
    k: formatNumber(activeK < 2 ? activeK : Math.round(activeK), activeK < 2 ? 1 : 0, activeK < 2 ? 1 : 0),
  });

  const duplexActive = view === 'duplex';
  const creepActive = view === 'creep';

  const runSimulatedReply = (ms: number) => {
    if (replyTimerRef.current !== null) window.clearTimeout(replyTimerRef.current);
    if (rafRef.current !== 0) window.cancelAnimationFrame(rafRef.current);
    const start = performance.now();
    let minOpacity = 1;
    setStale(true);

    const sampleOpacity = () => {
      const svg = stageRef.current?.querySelector('svg');
      const op = svg ? Number.parseFloat(getComputedStyle(svg).opacity) : 1;
      if (Number.isFinite(op)) minOpacity = Math.min(minOpacity, op);
      const elapsed = Math.round(performance.now() - start);
      setMotionStatusText(`Pending ${elapsed} / ${ms} ms · live opacity ${op.toFixed(2)}`);
      rafRef.current = window.requestAnimationFrame(sampleOpacity);
    };
    rafRef.current = window.requestAnimationFrame(sampleOpacity);

    replyTimerRef.current = window.setTimeout(() => {
      replyTimerRef.current = null;
      if (rafRef.current !== 0) {
        window.cancelAnimationFrame(rafRef.current);
        rafRef.current = 0;
      }
      const totalMs = Math.round(performance.now() - start);
      setStale(false);
      if (view === 'creep') {
        setCreepMm((prev) => (prev >= 2.5 ? 0.5 : Math.round((prev + 0.4) * 100) / 100));
      } else {
        setOffsetX((prev) => (prev >= 3 ? 0.75 : Math.round((prev + 0.5) * 100) / 100));
      }
      setMotionStatusText(
        `Settled in ${totalMs} ms · min opacity ${minOpacity.toFixed(2)} (400 ms delay + 150 ms fade)`,
      );
    }, ms);
  };

  return (
    <section id="figures" className={styles.card} data-testid="ks-figures-section">
      <div className={styles.sectionHeaderRow}>
        <div className={styles.sectionHeaderGrow}>
          <QSectionHeading ruled as="h2" icon={<SheetFold size={15} aria-hidden="true" />}>
            Bookbinding Figure Swatch &amp; Motion Rules
          </QSectionHeading>
        </div>
        <QBadge tone="neutral">Live PaperStage · usePreviewLinks</QBadge>
      </div>

      <div className={styles.figureStudio}>
        {/* Left: Linked form controls (each either drives the current view or explains why inactive) */}
        <div ref={setControlsEl} className={styles.figureControls} {...controlsHandlers}>
          <div className={styles.linkRow} {...linkAttrs('format', true)}>
            <span className={styles.fieldLabel}>{t('impose.format')}</span>
            <QSegmentedControl<'folio' | 'quarto'>
              ariaLabel={t('impose.format')}
              value={format}
              testId="ks-figure-format"
              onChange={(next) => {
                setFormat(next);
                setMotionStatusText(`Instant swap (0 ms remount via layoutKey) · ${next}`);
              }}
              options={[
                { value: 'folio', label: t('impose.preview.formatFolio') },
                { value: 'quarto', label: t('impose.preview.formatQuarto') },
              ]}
            />
          </div>

          <div className={styles.linkRow} {...linkAttrs('registration', true)}>
            <QNumberInput
              label={t('impose.offsetX')}
              ariaLabel={t('impose.offsetX')}
              value={offsetX}
              min={-5}
              max={5}
              step={0.25}
              unit={t('unit.mm')}
              disabled={!duplexActive}
              testId="ks-figure-offset-x"
              onChange={(v) => {
                setOffsetX(v);
                setMotionStatusText(`Glide 250 ms ease-out · offset ${formatNumber(v, 2, 2)} mm`);
              }}
            />
            {!duplexActive && (
              <span className={styles.inlineReason}>
                Shown in {t('impose.preview.tabDuplex')} view
              </span>
            )}
          </div>

          <div className={styles.linkRow} {...linkAttrs('flip', true)}>
            <span className={styles.fieldLabel}>{t('impose.flipEdge')}</span>
            <QSegmentedControl<'short' | 'long'>
              ariaLabel={t('impose.flipEdge')}
              value={longEdge ? 'long' : 'short'}
              disabled={!duplexActive}
              testId="ks-figure-flip"
              onChange={(next) => setLongEdge(next === 'long')}
              options={[
                { value: 'short', label: t('impose.flipShort') },
                { value: 'long', label: t('impose.flipLong') },
              ]}
            />
            {!duplexActive && (
              <span className={styles.inlineReason}>
                Shown in {t('impose.preview.tabDuplex')} view
              </span>
            )}
          </div>

          <div className={styles.linkRow} {...linkAttrs('creep', true)}>
            <QNumberInput
              label={t('impose.creep')}
              ariaLabel={t('impose.creep')}
              value={creepMm}
              min={0}
              max={5}
              step={0.1}
              unit={t('unit.mm')}
              disabled={!creepActive}
              testId="ks-figure-creep"
              onChange={(v) => {
                setCreepMm(v);
                setMotionStatusText(`Glide 250 ms ease-out · creep ${formatNumber(v, 2, 2)} mm`);
              }}
            />
            {!creepActive && (
              <span className={styles.inlineReason}>
                Shown in {t('impose.preview.tabCreep')} view
              </span>
            )}
          </div>

          <div className={styles.linkRow} {...linkAttrs('foldMarks', true)}>
            <QSwitch
              label={t('impose.foldMarks')}
              checked={showMarks}
              testId="ks-figure-fold-marks"
              onChange={setShowMarks}
            />
          </div>

          <div className={styles.figureLinkStatus} data-testid="ks-figure-link-status">
            data-link: {linked ?? 'none (hover form or click SVG to focus control)'}
          </div>
        </div>

        {/* Right: Genuine production PaperStage inside .bookOptPreviewPane */}
        <div className={optStyles.bookOptPreviewPane} data-agent-watch="">
          <div className={optStyles.imposePreviewRow}>
            <QSegmentedControl<FigureView>
              ariaLabel={t('impose.preview.tabsLabel')}
              value={view}
              labels="fit"
              testId="ks-figure-view"
              onChange={setView}
              options={[
                { value: 'duplex', label: t('impose.preview.tabDuplex'), icon: <Printer size={15} /> },
                { value: 'sheet', label: t('impose.preview.tabSheet'), icon: <SheetFold size={15} /> },
                { value: 'creep', label: t('impose.preview.tabCreep'), icon: <Creep size={15} /> },
              ]}
            />
            <div className={optStyles.imposePreviewTools}>
              {showNotToScale && (
                <span
                  className={optStyles.notToScale}
                  data-q-tip={notToScaleTip}
                  data-testid="ks-not-to-scale"
                >
                  {t('impose.preview.notToScale')}
                </span>
              )}
              <QButton
                variant="ghost"
                size="xs"
                icon={<Ruler size={14} />}
                ariaLabel={t('impose.preview.guides')}
                title={t('impose.preview.guidesHint')}
                pressed={showGuides}
                active={showGuides}
                testId="ks-figure-guides-toggle"
                onClick={() => setShowGuides((v) => !v)}
              />
            </div>
          </div>

          <div
            ref={stageRef}
            className={optStyles.bookOptPreviewStage}
            data-tab={view}
            aria-busy={stale ? true : undefined}
            data-testid="ks-figure-stage"
            {...stageHandlers}
          >
            <PaperStage
              model={front}
              fallback={{ w: 297, h: 210 }}
              rotated={false}
              contentKey={layoutKey(front, false, `${view}|${longEdge}`)}
              ariaLabel="Canonical bookbinding figure swatch"
              tip={showNotToScale ? notToScaleTip : null}
              testId="ks-paper-stage"
              accent={linked === 'format'}
            >
              {(frame, m) => {
                const { px, py, s, W, H } = frame;
                const size = labelSizeFor(m);
                const blockOf = (c: PlacedCellGeometry) =>
                  frame.paperBox(pageBlock(c.x, c.y, c.w, c.h));
                const edge = longEdge
                  ? { x1: px(0), y1: py(H), x2: px(W), y2: py(H) }
                  : { x1: px(0), y1: py(0), x2: px(0), y2: py(H) };
                const flipLine = longEdge
                  ? t('impose.preview.flipRotatedLine')
                  : t('impose.preview.flipUprightLine');
                return (
                  <>
                    {view === 'sheet' &&
                      m.cells.map((c) => {
                        const r = frame.paperBox(c);
                        const block = pageBlock(r.x, r.y, r.w, r.h);
                        return (
                          <g key={`${c.col}-${c.row}`} data-link="format">
                            <SolidBlock r={block} linked={linked === 'format'} />
                            <HitArea r={block} band={10} inside />
                            <PageLabel
                              cx={r.x + r.w / 2}
                              cy={r.y + r.h / 2}
                              label={c.label}
                              angle={c.rotate_180 ? 180 : 0}
                              size={size}
                              fill={linked === 'format' ? PAPER_ACCENT : PAGE_INK}
                            />
                          </g>
                        );
                      })}

                    {view === 'duplex' && (
                      <>
                        {m.cells.map((c) => {
                          const r = blockOf(c);
                          return (
                            <g key={`f-${c.col}-${c.row}`}>
                              <DottedBlock r={r} />
                              <PageLabel
                                cx={r.x + r.w / 2}
                                cy={r.y + r.h * 0.31}
                                label={c.label}
                                angle={c.rotate_180 ? 180 : 0}
                                size={Math.max(8, Math.min(size, r.h * 0.28))}
                                fill={PAGE_INK_2}
                                weight={500}
                              />
                            </g>
                          );
                        })}
                        <g
                          data-link="registration"
                          className={optStyles.previewGlide}
                          style={glide(duplexShiftMm * s)}
                        >
                          {back.map((c) => {
                            const r = blockOf(c);
                            return (
                              <g key={`b-${c.col}-${c.row}`}>
                                <SolidBlock r={r} linked={linked === 'registration'} />
                                <HitArea r={r} band={8} />
                                <PageLabel
                                  cx={r.x + r.w / 2}
                                  cy={r.y + r.h * 0.69}
                                  label={c.label}
                                  angle={((c.rotate_180 ? 180 : 0) + (longEdge ? 180 : 0)) % 360}
                                  size={Math.max(8, Math.min(size, r.h * 0.28))}
                                  fill={PAGE_INK}
                                />
                              </g>
                            );
                          })}
                        </g>
                        <g
                          data-link="flip"
                          data-q-tip={flipLine}
                          data-q-tip-place="pointer"
                        >
                          <line
                            {...edge}
                            stroke="transparent"
                            strokeWidth={14}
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

                    {view === 'creep' &&
                      m.cells.map((c) => {
                        const r = blockOf(c);
                        const dir = Math.sign(c.creep_dx_mm) || 1;
                        return (
                          <g key={`c-${c.col}-${c.row}`}>
                            <DottedBlock r={r} />
                            <g
                              data-link="creep"
                              className={optStyles.previewGlide}
                              style={glide(creepShiftMm * dir * s)}
                            >
                              <SolidBlock r={r} linked={linked === 'creep'} />
                              <HitArea r={r} band={8} inside />
                              <PageLabel
                                cx={r.x + r.w / 2}
                                cy={r.y + r.h / 2}
                                label={c.label}
                                angle={cellAngle(c, { ...m, rotate_180: false })}
                                size={Math.max(8, Math.min(size, r.h * 0.34))}
                                fill={PAGE_INK}
                              />
                            </g>
                          </g>
                        );
                      })}

                    {showGuides && <SheetGuides model={m} frame={frame} />}

                    {showMarks && (
                      <g data-link="foldMarks">
                        {m.marks.fold.map((l, idx) => (
                          <g key={idx}>
                            <line
                              x1={px(l.x1)}
                              y1={py(l.y1)}
                              x2={px(l.x2)}
                              y2={py(l.y2)}
                              stroke="transparent"
                              strokeWidth={14}
                              vectorEffect="non-scaling-stroke"
                              pointerEvents="stroke"
                            />
                            <line
                              x1={px(l.x1)}
                              y1={py(l.y1)}
                              x2={px(l.x2)}
                              y2={py(l.y2)}
                              stroke={linked === 'foldMarks' ? PAPER_ACCENT : PAGE_INK}
                              strokeWidth={linked === 'foldMarks' ? 1.8 : 1.2}
                            />
                          </g>
                        ))}
                      </g>
                    )}
                  </>
                );
              }}
            </PaperStage>
          </div>

          {/* Caption + shared production SheetFigureLegend (stays legible in both Light and Dark) */}
          <div className={optStyles.bookOptCaption}>
            {t(
              view === 'duplex'
                ? 'impose.preview.captionDuplex'
                : view === 'creep'
                  ? 'impose.preview.captionCreep'
                  : 'impose.preview.captionSheetFront',
            )}
          </div>
          <SheetFigureLegend mode={view} showTurned={format === 'quarto' || (view === 'duplex' && longEdge)} />
        </div>
      </div>

      {/* Motion Rules Sandbox: shared options.module.css timing (400 ms delay + 150 ms fade to 0.65) */}
      <div className={styles.motionBar}>
        <div className={styles.chipRow}>
          <QButton
            variant="secondary"
            size="xs"
            testId="ks-motion-glide"
            title="CSS translate glides smoothly over 250 ms ease-out"
            onClick={() => {
              if (view === 'sheet') setView('duplex');
              if (view === 'creep') {
                const next = creepMm >= 2.5 ? 0.4 : Math.round((creepMm + 0.5) * 100) / 100;
                setCreepMm(next);
                setMotionStatusText(`Glide 250 ms ease-out · creep ${formatNumber(next, 2, 2)} mm`);
              } else {
                const next = offsetX >= 3 ? -1.5 : Math.round((offsetX + 0.75) * 100) / 100;
                setOffsetX(next);
                setMotionStatusText(`Glide 250 ms ease-out · offset ${formatNumber(next, 2, 2)} mm`);
              }
            }}
          >
            Step Value (Glide 250ms)
          </QButton>
          <QButton
            variant="secondary"
            size="xs"
            testId="ks-motion-swap"
            title="Layout key remount swaps immediately with zero glide"
            onClick={() => {
              const next = format === 'folio' ? 'quarto' : 'folio';
              setFormat(next);
              setMotionStatusText(`Instant swap (0 ms remount) · ${next}`);
            }}
          >
            Swap Layout (0ms)
          </QButton>
          <QButton
            variant="secondary"
            size="xs"
            testId="ks-motion-fast"
            title="Fast engine reply (80 ms, well within 400 ms grace delay): opacity stays 1.00"
            onClick={() => runSimulatedReply(80)}
          >
            Fast Reply (80ms)
          </QButton>
          <QButton
            variant="secondary"
            size="xs"
            testId="ks-motion-slow"
            title="Slow engine reply (800 ms): waits 400 ms, fades 150 ms to 0.65, snaps back to 1.00"
            onClick={() => runSimulatedReply(800)}
          >
            Slow Reply (800ms)
          </QButton>
        </div>
        <span ref={motionStatusRef} className={styles.motionStatus} data-testid="ks-motion-status">
          Ready · opacity 1.00 (pending keeps full contrast, corner spinner after 400 ms)
        </span>
      </div>
    </section>
  );
}
