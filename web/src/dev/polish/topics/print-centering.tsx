import { useState, type ReactNode } from 'react';
import {
  QOptionsSheet,
  QSectionHeading,
  type OptionsFieldDef,
  type OptionsSectionDef,
} from '@/ui';
import type { PolishCandidate, PolishTopic } from '../topic';
import './print-centering.css';

/*
 * The calibration sheet front, drawn in mm on A4 landscape (297 x 210) at true proportions.
 * Geometry follows `build_calibration_side_ops` in crates/quire-core/src/impose/calibration.rs.
 * Text is set larger than the PDF so the schematic stays readable; the rulers are 6 mm long on
 * paper, so each one also has a magnified callout.
 */

const SHEET_W = 297;
const SHEET_H = 210;
const MID_X = SHEET_W / 2;
const MID_Y = SHEET_H / 2;
const FRAME = { l: 15, t: 15, r: 282, b: 195 };
const SHIFT_LIMIT = 5;
const MAG = 8;

const INK = 'var(--q-paper-ink)';
const MUTED = 'var(--q-paper-ink-muted)';
const ACCENT = 'var(--q-figure-accent)';
const PAPER = 'var(--q-bg-paper)';

type FlipEdge = 'short_edge' | 'long_edge';

interface DuplexValues {
  flip_edge: FlipEdge;
  center_x_mm: number;
  center_y_mm: number;
  back_offset_x_mm: number;
  back_offset_y_mm: number;
}

const START: DuplexValues = {
  flip_edge: 'short_edge',
  center_x_mm: 0,
  center_y_mm: 0,
  back_offset_x_mm: 0,
  back_offset_y_mm: 0,
};

const clampShift = (mm: number) => Math.max(-SHIFT_LIMIT, Math.min(SHIFT_LIMIT, mm));
const minus = (n: number) => (n < 0 ? `−${-n}` : String(n));
/** Rough width of bold UI text, enough to size a callout box. */
const textW = (text: string, size: number) => text.length * size * 0.56;

function Line(props: {
  x1: number;
  y1: number;
  x2: number;
  y2: number;
  stroke?: string;
  w?: number;
  dash?: string;
}) {
  const { stroke = INK, w = 1, dash, ...xy } = props;
  return (
    <line
      {...xy}
      stroke={stroke}
      strokeWidth={w}
      strokeDasharray={dash}
      vectorEffect="non-scaling-stroke"
    />
  );
}

function Label(props: {
  x: number;
  y: number;
  size: number;
  children: ReactNode;
  anchor?: 'start' | 'middle' | 'end';
  fill?: string;
  weight?: number;
}) {
  const { x, y, size, children, anchor = 'start', fill = INK, weight = 700 } = props;
  return (
    <text x={x} y={y} fontSize={size} textAnchor={anchor} fill={fill} fontWeight={weight}>
      {children}
    </text>
  );
}

function Target({ x, y, arm, box }: { x: number; y: number; arm: number; box?: boolean }) {
  return (
    <g>
      <Line x1={x - arm} y1={y} x2={x + arm} y2={y} />
      <Line x1={x} y1={y - arm} x2={x} y2={y + arm} />
      {box && (
        <rect
          x={x - 2}
          y={y - 2}
          width={4}
          height={4}
          fill="none"
          stroke={INK}
          strokeWidth={1.4}
          vectorEffect="non-scaling-stroke"
        />
      )}
    </g>
  );
}

const STEPS = [-6, -5, -4, -3, -2, -1, 0, 1, 2, 3, 4, 5, 6];

/** The 6 mm fold ruler at its true size. `along` is 'x' for a ruler across the vertical fold. */
function TinyRuler({ x, y, along }: { x: number; y: number; along: 'x' | 'y' }) {
  return (
    <g>
      {along === 'x' ? (
        <Line x1={x - 3} y1={y} x2={x + 3} y2={y} stroke={ACCENT} />
      ) : (
        <Line x1={x} y1={y - 3} x2={x} y2={y + 3} stroke={ACCENT} />
      )}
      {STEPS.map((s) => {
        const len = s === 0 ? 2.4 : s % 2 === 0 ? 1.6 : 0.9;
        const d = s * 0.5;
        return along === 'x' ? (
          <Line key={s} x1={x + d} y1={y} x2={x + d} y2={y - len} stroke={ACCENT} />
        ) : (
          <Line key={s} x1={x} y1={y - d} x2={x + len} y2={y - d} stroke={ACCENT} />
        );
      })}
    </g>
  );
}

interface CalloutProps {
  /** Where the tiny ruler sits on the sheet, for the leader line. */
  from: { x: number; y: number };
  /** Zero of the magnified ruler. */
  x: number;
  y: number;
  along: 'x' | 'y';
  caption: readonly string[];
  /** Where the paper's real middle sits from the printed fold line, in mm along the drawing's x or y. */
  crease: number;
  font: number;
  /** Magnification of the callout. */
  mag?: number;
}

/** The fold ruler magnified, with its printed caption and the crease as it would fall. */
function RulerCallout({ from, x, y, along, caption, crease, font, mag = MAG }: CalloutProps) {
  const half = 3 * mag;
  const minor = 0.5 * mag;
  const major = 0.85 * mag;
  const zero = 1.15 * mag;
  const capW = Math.max(...caption.map((c) => textW(c, font)));
  const lead = font * 1.25;
  const numFont = Math.min(font, mag * 0.55);
  const creaseOn = Math.abs(crease) <= 3;

  if (along === 'x') {
    const numY = y - zero - 1.2;
    const capY = y + font * 1.45;
    const boxW = Math.max(2 * half + 8, capW + 6);
    const box = {
      x: x - boxW / 2,
      y: numY - numFont - 2,
      w: boxW,
      h: capY + (caption.length - 1) * lead - (numY - numFont - 2) + 2.5,
    };
    const creaseX = x + crease * mag;
    return (
      <g>
        <Line x1={from.x + 3.5} y1={from.y} x2={box.x} y2={from.y} stroke={ACCENT} dash="1.5 1" />
        <rect {...rectProps(box)} />
        <Line x1={x} y1={numY + 1.2} x2={x} y2={y + 2} dash="2 1.4" />
        <Line x1={x - half} y1={y} x2={x + half} y2={y} stroke={ACCENT} w={1.4} />
        {STEPS.map((s) => {
          const tx = x + s * minor;
          const len = s === 0 ? zero : s % 2 === 0 ? major : minor;
          return <Line key={s} x1={tx} y1={y} x2={tx} y2={y - len} stroke={ACCENT} w={1.2} />;
        })}
        {STEPS.filter((s) => s % 2 === 0).map((s) => (
          <Label key={s} x={x + s * minor} y={numY} size={numFont} anchor="middle" fill={ACCENT}>
            {minus(s / 2)}
          </Label>
        ))}
        {creaseOn && (
          <Line x1={creaseX} y1={numY + 1.2} x2={creaseX} y2={y + 3} stroke={MUTED} w={2.5} />
        )}
        {caption.map((c, i) => (
          <Label key={c} x={x} y={capY + i * lead} size={font} anchor="middle" fill={ACCENT}>
            {c}
          </Label>
        ))}
        <Label x={box.x + box.w - 1.5} y={box.y + numFont * 0.9} size={numFont * 0.8} anchor="end" fill={MUTED} weight={400}>
          {`×${mag}`}
        </Label>
      </g>
    );
  }

  const numX = x + zero + 1.2;
  const capX = numX + textW('−3', numFont) + 3;
  const capTop = y - ((caption.length - 1) * lead) / 2 + font * 0.35;
  const box = {
    x: x - 4,
    y: y - half - 4,
    w: capX - x + capW + 6,
    h: 2 * half + 8,
  };
  const creaseY = y + crease * mag;
  return (
    <g>
      <Line x1={from.x + 3} y1={from.y} x2={box.x} y2={from.y} stroke={ACCENT} dash="1.5 1" />
      <rect {...rectProps(box)} />
      <Line x1={box.x + 1} y1={y} x2={x + zero + 0.5} y2={y} stroke={ACCENT} dash="2 1.4" />
      <Line x1={x} y1={y - half} x2={x} y2={y + half} stroke={ACCENT} w={1.4} />
      {STEPS.map((s) => {
        const ty = y - s * minor;
        const len = s === 0 ? zero : s % 2 === 0 ? major : minor;
        return <Line key={s} x1={x} y1={ty} x2={x + len} y2={ty} stroke={ACCENT} w={1.2} />;
      })}
      {STEPS.filter((s) => s % 2 === 0).map((s) => (
        <Label key={s} x={numX} y={y - s * minor + numFont * 0.35} size={numFont} fill={ACCENT}>
          {minus(s / 2)}
        </Label>
      ))}
      {Math.abs(crease) <= 3 && (
        <Line x1={x - 3} y1={creaseY} x2={x + zero + 0.8} y2={creaseY} stroke={MUTED} w={2.5} />
      )}
      {caption.map((c, i) => (
        <Label key={c} x={capX} y={capTop + i * lead} size={font} fill={ACCENT}>
          {c}
        </Label>
      ))}
      <Label x={box.x + box.w - 1.5} y={box.y + numFont * 0.9} size={numFont * 0.8} anchor="end" fill={MUTED} weight={400}>
        {`×${mag}`}
      </Label>
    </g>
  );
}

function rectProps(box: { x: number; y: number; w: number; h: number }) {
  return {
    x: box.x,
    y: box.y,
    width: box.w,
    height: box.h,
    rx: 2,
    fill: PAPER,
    stroke: ACCENT,
    strokeWidth: 1,
    vectorEffect: 'non-scaling-stroke' as const,
  };
}

/** The paper itself, which never moves, with grey ticks at its real middle. */
function Paper({ ticks, children }: { ticks: boolean; children: ReactNode }) {
  return (
    <>
      <rect
        x={0}
        y={0}
        width={SHEET_W}
        height={SHEET_H}
        fill={PAPER}
        stroke="var(--q-paper-border)"
        strokeWidth={1}
        vectorEffect="non-scaling-stroke"
      />
      {children}
      {ticks && (
        <g>
          <Line x1={MID_X} y1={0} x2={MID_X} y2={6} stroke={MUTED} w={1.5} />
          <Line x1={MID_X} y1={SHEET_H - 6} x2={MID_X} y2={SHEET_H} stroke={MUTED} w={1.5} />
          <Line x1={0} y1={MID_Y} x2={6} y2={MID_Y} stroke={MUTED} w={1.5} />
          <Line x1={SHEET_W - 6} y1={MID_Y} x2={SHEET_W} y2={MID_Y} stroke={MUTED} w={1.5} />
          <Label x={MID_X + 2} y={5.5} size={4.5} fill={MUTED} weight={400}>
            paper middle
          </Label>
        </g>
      )}
    </>
  );
}

interface Shift {
  x: number;
  y: number;
}

function SheetSvg({ label, children }: { label: string; children: ReactNode }) {
  return (
    <svg
      className="pc-sheet"
      viewBox={`-2 -2 ${SHEET_W + 4} ${SHEET_H + 4}`}
      role="img"
      aria-label={label}
      fontFamily="var(--q-font-ui)"
    >
      {children}
    </svg>
  );
}

const NOW_HINTS = [
  'Print both sides at 100% (actual size).',
  'Turn the sheet like a book page.',
  'If the back is upside down, change flip edge.',
];

const RULER_HINTS = [
  '1 Fold both ways, read the creases: Center ΔX, ΔY.',
  '2 Hold to light: Back ΔX, ΔY.',
  'Add each reading to the value you have.',
];

/** The calibration sheet front as the core prints it, with the fold rulers when `rulers`. */
function CalibrationFront({ flip, rulers, shift }: { flip: FlipEdge; rulers: boolean; shift: Shift | null }) {
  const dx = clampShift(shift?.x ?? 0);
  const dy = clampShift(shift?.y ?? 0);
  const hints = rulers ? RULER_HINTS : NOW_HINTS;
  const hintFont = 5.2;
  const title = `QUIRE CALIBRATION  |  ${flip === 'short_edge' ? 'SHORT' : 'LONG'}-EDGE DUPLEX`;
  const r1 = { x: MID_X, y: 60 };
  const r2 = { x: 30, y: MID_Y };
  return (
    <SheetSvg label="Calibration sheet, front">
      <Paper ticks={shift !== null}>
        {/* Positive Center ΔY moves the print up, as Back ΔY does in PDF space. */}
        <g transform={`translate(${dx} ${-dy})`}>
          <rect
            x={FRAME.l}
            y={FRAME.t}
            width={FRAME.r - FRAME.l}
            height={FRAME.b - FRAME.t}
            fill="none"
            stroke={INK}
            strokeWidth={1.2}
            vectorEffect="non-scaling-stroke"
          />
          <Line x1={MID_X} y1={35} x2={MID_X} y2={167} dash="5 4" />
          <Line x1={MID_X} y1={196} x2={MID_X} y2={204.5} dash="5 4" />
          <polygon points="18,18 26,18 18,26" fill={INK} />
          <Label x={29} y={22.8} size={4.6}>
            FRONT TOP-LEFT
          </Label>
          <Label x={MID_X} y={31} size={6.4} anchor="middle">
            {title}
          </Label>
          <Target x={MID_X} y={MID_Y} arm={20} box />
          {[
            [33, 41],
            [264, 41],
            [33, 173],
            [264, 173],
          ].map(([x, y]) => (
            <Target key={`${x}-${y}`} x={x} y={y} arm={10} box />
          ))}
          {hints.map((h, i) => (
            <Label key={h} x={MID_X} y={176 + i * hintFont * 1.3} size={hintFont} anchor="middle" weight={500}>
              {h}
            </Label>
          ))}
          {rulers && (
            <g>
              <TinyRuler x={r1.x} y={r1.y} along="x" />
              <RulerCallout
                from={r1}
                x={196}
                y={r1.y}
                along="x"
                caption={['Fold short edges together,', 'read the crease']}
                crease={-dx}
                font={5}
              />
              <Line x1={r2.x - 7} y1={r2.y} x2={r2.x + 5} y2={r2.y} stroke={ACCENT} dash="2 1.4" />
              <TinyRuler x={r2.x} y={r2.y} along="y" />
              <RulerCallout
                from={r2}
                x={42}
                y={r2.y}
                along="y"
                caption={['Fold long edges', 'together, read', 'the crease']}
                crease={dy}
                font={5}
              />
            </g>
          )}
        </g>
      </Paper>
    </SheetSvg>
  );
}

const CENTERING_STEPS = [
  '1 Print this side at 100%.',
  '2 Fold short edges together, read the crease: Center ΔX.',
  '3 Fold long edges together, read the crease: Center ΔY.',
];

/** Candidate C's one-sided sheet: only the fold lines and the two rulers. */
function CenteringSheet({ shift }: { shift: Shift }) {
  const dx = clampShift(shift.x);
  const dy = clampShift(shift.y);
  const font = 7;
  const r1 = { x: MID_X, y: 62 };
  const r2 = { x: 40, y: MID_Y };
  return (
    <SheetSvg label="Centering sheet">
      <Paper ticks>
        <g transform={`translate(${dx} ${-dy})`}>
          <Line x1={MID_X} y1={38} x2={MID_X} y2={158} dash="5 4" />
          <Line x1={8} y1={MID_Y} x2={SHEET_W - 8} y2={MID_Y} dash="5 4" />
          <Label x={MID_X} y={30} size={8.5} anchor="middle">
            QUIRE CENTERING  |  ONE SIDE
          </Label>
          {CENTERING_STEPS.map((s, i) => (
            <Label key={s} x={MID_X} y={170 + i * font * 1.35} size={font} anchor="middle" weight={500}>
              {s}
            </Label>
          ))}
          <TinyRuler x={r1.x} y={r1.y} along="x" />
          <RulerCallout
            from={r1}
            x={215}
            y={r1.y}
            along="x"
            caption={['Fold short edges together,', 'read the crease']}
            crease={-dx}
            font={7.5}
            mag={12}
          />
          <TinyRuler x={r2.x} y={r2.y} along="y" />
          <RulerCallout
            from={r2}
            x={52}
            y={r2.y}
            along="y"
            caption={['Fold long edges', 'together, read', 'the crease']}
            crease={dy}
            font={7.5}
            mag={12}
          />
        </g>
      </Paper>
    </SheetSvg>
  );
}

/* Settings rows: the real options sheet, fed by local state. */

const mm = { control: 'number', step: 0.25, unit: 'mm', precision: () => 2 } as const;
const CENTER_TIP =
  'Moves the whole print, front and back together, so the middle of the print lands on the middle of the paper. Printer drivers call this image shift or print position.';

type Field = OptionsFieldDef<DuplexValues>;

const flipField: Field = {
  id: 'flip_edge',
  label: 'Duplex flip',
  title: 'Double-sided printer flip axis',
  control: 'segment',
  options: [
    { value: 'short_edge', label: 'Short edge' },
    { value: 'long_edge', label: 'Long edge' },
  ],
};
const centerFields: Field[] = [
  { id: 'center_x_mm', label: 'Center ΔX', title: CENTER_TIP, ...mm },
  { id: 'center_y_mm', label: 'Center ΔY', title: CENTER_TIP, ...mm },
];
const backFields: Field[] = [
  { id: 'back_offset_x_mm', label: 'Back ΔX', title: 'Horizontal back-side printer alignment', ...mm },
  { id: 'back_offset_y_mm', label: 'Back ΔY', title: 'Vertical back-side printer alignment', ...mm },
];
const sheetButton = (id: string, label: string, title: string, note?: string): Field => ({
  id,
  control: 'button',
  buttonLabel: label,
  title,
  note: note ? () => ({ text: note }) : undefined,
  notePlacement: 'below',
  onAction: () => {},
});

const BOUNDS = {
  center_x_mm: { min: -20, max: 20, default: 0 },
  center_y_mm: { min: -20, max: 20, default: 0 },
  back_offset_x_mm: { min: -25, max: 25, default: 0 },
  back_offset_y_mm: { min: -25, max: 25, default: 0 },
};

const CALIBRATION_TIP = 'Download a test sheet PDF to measure duplex shift';

const ITEMS: Record<string, Field[]> = {
  a: [
    flipField,
    ...backFields,
    sheetButton('calibration', 'Calibration', CALIBRATION_TIP, 'Print a test sheet, measure it, then type the shift above.'),
  ],
  b: [
    flipField,
    ...centerFields,
    ...backFields,
    sheetButton(
      'calibration',
      'Calibration',
      CALIBRATION_TIP,
      'Print the test sheet, fold it both ways and hold it to light, then type what you read.',
    ),
  ],
  c: [
    flipField,
    ...centerFields,
    sheetButton(
      'centering',
      'Centering sheet',
      'Download a one-sided sheet to measure where the print sits on the paper',
      'Print one side, fold it both ways, type what you read.',
    ),
    ...backFields,
    sheetButton('calibration', 'Calibration', CALIBRATION_TIP, 'Print both sides, hold to light, type what you read.'),
  ],
};

function Sheet({ id, items, values, onChange }: {
  id: string;
  items: readonly Field[];
  values: DuplexValues;
  onChange: (patch: Partial<DuplexValues>) => void;
}) {
  const section: OptionsSectionDef<DuplexValues> = { id, label: 'Printer & duplex', items };
  return <QOptionsSheet section={section} values={values} bounds={BOUNDS} onChange={onChange} hideHeading />;
}

function Settings({ candidate, values, onChange }: {
  candidate: string;
  values: DuplexValues;
  onChange: (patch: Partial<DuplexValues>) => void;
}) {
  return (
    <div className="pc-settings">
      <QSectionHeading ruled>Printer &amp; duplex</QSectionHeading>
      <Sheet id={`duplex-${candidate}`} items={ITEMS[candidate]} values={values} onChange={onChange} />
    </div>
  );
}

function Specimen({ candidate }: { candidate: PolishCandidate }) {
  const [values, setValues] = useState(START);
  const onChange = (patch: Partial<DuplexValues>) => setValues((v) => ({ ...v, ...patch }));
  const shift = { x: values.center_x_mm, y: values.center_y_mm };
  const flip = values.flip_edge;

  const drawing =
    candidate.id === 'c' ? (
      <div className="pc-pair">
        <figure className="pc-figure">
          <figcaption>1 Centering sheet</figcaption>
          <CenteringSheet shift={shift} />
        </figure>
        <figure className="pc-figure">
          <figcaption>2 Calibration sheet, front</figcaption>
          <CalibrationFront flip={flip} rulers={false} shift={null} />
        </figure>
      </div>
    ) : (
      <figure className="pc-figure">
        <figcaption>Calibration sheet, front</figcaption>
        <CalibrationFront flip={flip} rulers={candidate.id !== 'a'} shift={candidate.id === 'a' ? null : shift} />
      </figure>
    );

  return (
    <div className="pc-specimen">
      <div className="pc-body">
        <div className="pc-drawing">
          {drawing}
          <p className="pc-caption">A4 landscape, to scale. Text enlarged.</p>
        </div>
        <Settings candidate={candidate.id} values={values} onChange={onChange} />
      </div>
    </div>
  );
}

const topic: PolishTopic = {
  id: 'print-centering',
  owner: 'Polish · Print position',
  title: 'Print centering',
  finding:
    "Folded perfectly in half, the calibration sheet's centre line is not on the fold, and my sewing marks came out off centre.",
  candidates: [
    { id: 'a', label: 'Now' },
    { id: 'b', label: 'Same sheet', note: 'One print measures all four numbers' },
    { id: 'c', label: 'Own sheet', note: 'Each sheet answers one question' },
  ],
  layout: 'cells',
  cellMinWidth: 520,
  inApp: false,
  render: (candidate) => <Specimen candidate={candidate} />,
};

export default topic;
