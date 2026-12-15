import type { ContractBounds } from '@/client/types';
import { QInput, QNumberInput, type TextCommitField } from '@/ui';
import { QFieldNote } from '@/ui/options/QOptionsFieldNote';
import {
  STACK_HEIGHT_MAX_MM,
  STACK_HEIGHT_MIN_MM,
  STACK_SHEETS_MAX,
  STACK_SHEETS_MIN,
} from './caliperStack';
import { printMmPrecision } from './imposeOptionsModel';
import styles from './ImposeOptions.module.css';

export interface ImposeBlurCommitInputProps {
  field: TextCommitField;
  committedValue: string;
  ariaLabel: string;
  title?: string;
  placeholder?: string;
  disabled?: boolean;
  testId: string;
  errorTestId: string;
  onDraftChange?: (next: string) => void;
}

/**
 * Single-line text input backed by `useBlurCommitField` (commits on blur and Enter, keeps rejected
 * text with an inline alert). Retires manual Apply / Clear buttons.
 */
export function ImposeBlurCommitInput({
  field,
  committedValue,
  ariaLabel,
  title,
  placeholder,
  disabled = false,
  testId,
  errorTestId,
  onDraftChange,
}: ImposeBlurCommitInputProps) {
  return (
    <div className={styles.textCommitWrap}>
      <QInput
        ariaLabel={ariaLabel}
        title={title}
        placeholder={placeholder}
        value={field.draft ?? committedValue}
        disabled={disabled}
        invalid={Boolean(field.error)}
        testId={testId}
        onChange={(val) => {
          field.setDraft(val);
          onDraftChange?.(val);
        }}
        onBlur={() => void field.commit()}
        onEnter={() => void field.commit()}
      />
      <QFieldNote text={field.error} className={styles.fieldError} testId={errorTestId} />
    </div>
  );
}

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
  rangeError: string | null;
  onChange: (mm: number) => void;
}

/** Ruler helper: measured height of a stack in mm (sub-setting under Paper caliper). */
export function StackHeightInput({
  value,
  ariaLabel,
  title,
  unit,
  rangeError,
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
      <QFieldNote text={rangeError} className={styles.fieldError} testId="caliper-stack-error" />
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
