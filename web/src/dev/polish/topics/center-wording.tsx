import { useState } from 'react';
import { QOptionsSheet, QSectionHeading, type OptionsFieldDef, type OptionsSectionDef } from '@/ui';
import type { PolishCandidate, PolishTopic } from '../topic';
import './center-wording.css';

/*
 * The live candidates come from `features/imposeOptions/centerWordingPolish.ts`, which the
 * Impose Options labels read. The specimen repeats the Printer & duplex rows with each label.
 */

type FlipEdge = 'short_edge' | 'long_edge';

interface DuplexValues {
  flip_edge: FlipEdge;
  print_offset_x_mm: number;
  print_offset_y_mm: number;
  back_offset_x_mm: number;
  back_offset_y_mm: number;
}

const START: DuplexValues = {
  flip_edge: 'short_edge',
  print_offset_x_mm: 0,
  print_offset_y_mm: 0,
  back_offset_x_mm: 0,
  back_offset_y_mm: 0,
};

const BOUNDS = {
  print_offset_x_mm: { min: -20, max: 20, default: 0 },
  print_offset_y_mm: { min: -20, max: 20, default: 0 },
  back_offset_x_mm: { min: -25, max: 25, default: 0 },
  back_offset_y_mm: { min: -25, max: 25, default: 0 },
};

// polish candidate copy, the same strings as `centerWordingPolish.ts`.
const LABELS: Record<string, [string, string]> = {
  a: ['Center ΔX', 'Center ΔY'],
  b: ['Whole print ←→', 'Whole print ↑↓'],
  c: ['Move print across', 'Move print up/down'],
  d: ['Paper middle ΔX', 'Paper middle ΔY'],
};

const BACK_NOTE = 'Back ΔX/ΔY stay as they are for now; one rule across both pairs comes after the pick.';
const CENTER_TIP =
  'Moves the whole print, front and back together, so the middle of the print lands on the middle of the paper. Printer drivers call this image shift or print position.';

type Field = OptionsFieldDef<DuplexValues>;
const mm = { control: 'number', step: 0.25, unit: 'mm', precision: () => 2 } as const;

function fields(candidate: string): Field[] {
  const [x, y] = LABELS[candidate];
  return [
    {
      id: 'flip_edge',
      label: 'Duplex flip',
      title: 'Double-sided printer flip axis',
      control: 'segment',
      options: [
        { value: 'short_edge', label: 'Short edge' },
        { value: 'long_edge', label: 'Long edge' },
      ],
    },
    { id: 'print_offset_x_mm', label: x, title: CENTER_TIP, ...mm },
    { id: 'print_offset_y_mm', label: y, title: CENTER_TIP, ...mm },
    { id: 'back_offset_x_mm', label: 'Back ΔX', title: 'Horizontal back-side printer alignment', ...mm },
    { id: 'back_offset_y_mm', label: 'Back ΔY', title: 'Vertical back-side printer alignment', ...mm },
  ];
}

function Specimen({ candidate }: { candidate: PolishCandidate }) {
  const [values, setValues] = useState(START);
  const section: OptionsSectionDef<DuplexValues> = {
    id: `center-wording-${candidate.id}`,
    label: 'Printer & duplex',
    items: fields(candidate.id),
  };
  return (
    <div className="cw-specimen">
      <div className="cw-settings">
        <QSectionHeading ruled>Printer &amp; duplex</QSectionHeading>
        <QOptionsSheet
          section={section}
          values={values}
          bounds={BOUNDS}
          onChange={(patch) => setValues((v) => ({ ...v, ...patch }))}
          hideHeading
        />
      </div>
      <p className="cw-caption">{BACK_NOTE} Judge it in Live app: Impose ribbon, Impose Options, Printer &amp; duplex.</p>
    </div>
  );
}

const topic: PolishTopic = {
  id: 'center-wording',
  owner: 'Polish · Print position',
  title: 'Name for the whole-print correction',
  finding:
    'Center ΔX / ΔY is a trade-style label; the owner prefers plain hobby words, with trade terms in help and Ctrl+K.',
  candidates: [
    { id: 'a', label: 'Now: Center ΔX / ΔY', note: `The label as it is. ${BACK_NOTE}` },
    { id: 'b', label: 'Whole print ←→ / ↑↓', note: `Arrows say the direction. ${BACK_NOTE}` },
    { id: 'c', label: 'Move print across / up/down', note: `Plain verbs, longest. ${BACK_NOTE}` },
    { id: 'd', label: 'Paper middle ΔX / ΔY', note: `Names the target, keeps Δ. ${BACK_NOTE}` },
  ],
  judgeIn: 'app',
  appPath: '/studio?tutorial=1&runtime=wasm',
  render: (candidate) => <Specimen candidate={candidate} />,
};
export default topic;
