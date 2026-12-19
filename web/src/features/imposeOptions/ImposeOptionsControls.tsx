import type { ContractBounds } from '@/client/types';
import { printMmPrecision } from '@/features/printSummary';
import { QNumberInput } from '@/ui';
import { QFieldNote } from '@/ui/options/QOptionsFieldNote';
import {
  STACK_HEIGHT_MAX_MM,
  STACK_HEIGHT_MIN_MM,
  STACK_SHEETS_MAX,
  STACK_SHEETS_MIN,
} from './caliperStack';
import styles from './ImposeOptions.module.css';

export interface StackSheetsInputProps {
  value: number;
  ariaLabel: string;
  title: string;
  onChange: (sheets: number) => void;
}

/** Ruler helper: number of sheets in a measured stack (sub-setting under Paper caliper). */
export function StackSheetsInput({ value, ariaLabel, title, onChange }: StackSheetsInputProps) {
  return (
    <QNumberInput
      ariaLabel={ariaLabel}
      title={title}
      value={value}
      min={STACK_SHEETS_MIN}
      max={STACK_SHEETS_MAX}
      step={10}
      integer
      testId="input-caliper-stack-sheets"
      onChange={(next) => onChange(Math.max(1, Math.round(next)))}
    />
  );
}

export interface StackHeightInputProps {
  value: number;
  ariaLabel: string;
  title: string;
  unit: string;
  note: { text: string; error: boolean } | null;
  onChange: (mm: number) => void;
}

/** Ruler helper: measured height of a stack in mm (sub-setting under Paper caliper). */
export function StackHeightInput({
  value,
  ariaLabel,
  title,
  unit,
  note,
  onChange,
}: StackHeightInputProps) {
  return (
    <div className={styles.stackHeightWrap}>
      <QNumberInput
        ariaLabel={ariaLabel}
        title={title}
        value={value}
        min={STACK_HEIGHT_MIN_MM}
        max={STACK_HEIGHT_MAX_MM}
        step={0.5}
        unit={unit}
        testId="input-caliper-stack-mm"
        onChange={onChange}
      />
      <QFieldNote
        text={note?.text ?? null}
        className={note?.error ? styles.fieldError : styles.fieldHint}
        testId="caliper-stack-note"
      />
    </div>
  );
}

export interface CreepMmInputProps {
  value: number;
  autoCreep: boolean;
  bounds: ContractBounds['imposition'];
  ariaLabel: string;
  title: string;
  unit: string;
  onChange: (creepMm: number) => void;
}

/**
 * Total creep input: editable in Manual mode and focusable `readOnly` showing the core's computed
 * total in Auto mode (retaining the stored manual value without triggering disabled-parity drift).
 */
export function CreepMmInput({
  value,
  autoCreep,
  bounds,
  ariaLabel,
  title,
  unit,
  onChange,
}: CreepMmInputProps) {
  return (
    <QNumberInput
      ariaLabel={ariaLabel}
      title={title}
      value={value}
      min={bounds.creep_mm.min}
      max={bounds.creep_mm.max}
      step={0.05}
      precision={printMmPrecision(value)}
      unit={unit}
      readOnly={autoCreep}
      testId="input-creep-mm"
      onChange={onChange}
    />
  );
}
