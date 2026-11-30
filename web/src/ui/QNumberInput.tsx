import {
  NumberInput,
  NumberInputControl,
  NumberInputDecrement,
  NumberInputGroup,
  NumberInputIncrement,
} from '@ui-sdk/react/number-input';
import { useId } from 'react';
import { ChevronDown, ChevronUp } from './icons';
import { useUiLabels } from './labels';
import styles from './ui.module.css';

export interface QNumberInputProps {
  label?: string;
  value: number;
  onChange: (value: number) => void;
  min?: number;
  max?: number;
  step?: number;
  unit?: string;
  disabled?: boolean;
  ariaLabel?: string;
  title?: string;
  testId?: string;
  width?: number;
  /** Reports whether typed text not yet committed (on blur or Enter) differs from `value`. */
  onPendingChange?: (pending: boolean) => void;
}

export function QNumberInput({
  label,
  value,
  onChange,
  min,
  max,
  step = 1,
  unit,
  disabled = false,
  ariaLabel,
  title,
  testId,
  width,
  onPendingChange,
}: QNumberInputProps) {
  const id = useId();
  const labels = useUiLabels();
  const fieldName = ariaLabel ?? label ?? labels.fallbackValueLabel;
  const tipText = title ?? undefined;
  return (
    <NumberInput
      value={value}
      min={min}
      max={max}
      step={step}
      disabled={disabled}
      onValueCommit={(next) => {
        onPendingChange?.(false);
        if (next !== null && Number.isFinite(next) && next !== value) {
          onChange(next);
        }
      }}
      onValueChange={(next, details) => {
        if (details.reason === 'input-change') onPendingChange?.(next !== value);
        if (
          next !== null &&
          Number.isFinite(next) &&
          next !== value &&
          (details.source === 'agent' ||
            details.reason === 'increment-press' ||
            details.reason === 'decrement-press' ||
            details.reason === 'imperative')
        ) {
          onChange(next);
        }
      }}
      className={styles.numRoot}
      data-q-slot="number-input"
      data-q-tip={tipText}
    >
      {label && (
        <label htmlFor={id} className={styles.fieldLabel}>
          {label}
        </label>
      )}
      <NumberInputGroup className={styles.numGroup}>
        <NumberInputControl
          id={id}
          aria-label={ariaLabel ?? label}
          data-testid={testId}
          className={styles.numControl}
          style={width ? { width } : undefined}
        />
        {unit && <span className={styles.numUnit}>{unit}</span>}
        <span className={styles.numSteppers}>
          <NumberInputIncrement
            aria-label={labels.increaseValue(fieldName)}
            className={styles.numStepBtn}
          >
            <ChevronUp size={11} strokeWidth={2.5} aria-hidden="true" />
          </NumberInputIncrement>
          <NumberInputDecrement
            aria-label={labels.decreaseValue(fieldName)}
            className={styles.numStepBtn}
          >
            <ChevronDown size={11} strokeWidth={2.5} aria-hidden="true" />
          </NumberInputDecrement>
        </span>
      </NumberInputGroup>
    </NumberInput>
  );
}
