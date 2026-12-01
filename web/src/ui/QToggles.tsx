import { Checkbox, CheckboxIndicator } from '@ui-sdk/react/checkbox';
import { SegmentedControl, SegmentedControlItem } from '@ui-sdk/react/segmented-control';
import {
  Slider,
  SliderControl,
  SliderIndicator,
  SliderThumb,
  SliderTrack,
} from '@ui-sdk/react/slider';
import { Switch, SwitchThumb } from '@ui-sdk/react/switch';
import { Check } from './icons';
import React from 'react';
import styles from './ui.module.css';

export interface QSwitchProps {
  label: string;
  checked: boolean;
  onChange: (checked: boolean) => void;
  disabled?: boolean;
  title?: string;
  testId?: string;
  /** Mark the row with a warn bar (the tip says why); takes no layout space. */
  warn?: boolean;
}

export function QSwitch({ label, checked, onChange, disabled = false, title, testId, warn = false }: QSwitchProps) {
  return (
    <label
      className={styles.switchRow}
      data-q-slot="switch"
      data-disabled={disabled ? '' : undefined}
      data-warn={warn ? '' : undefined}
      data-q-tip={title ?? undefined}
    >
      <Switch
        checked={checked}
        disabled={disabled}
        aria-label={label}
        data-testid={testId}
        className={styles.switchRoot}
        onCheckedChange={(next) => onChange(Boolean(next))}
      >
        <SwitchThumb className={styles.switchThumb} />
      </Switch>
      <span>{label}</span>
    </label>
  );
}

export interface QCheckboxProps {
  label: string;
  checked: boolean;
  onChange: (checked: boolean) => void;
  disabled?: boolean;
  title?: string;
  testId?: string;
  /** Keep the label for assistive tech and agents but do not draw it. */
  hideLabel?: boolean;
}

export function QCheckbox({
  label,
  checked,
  onChange,
  disabled = false,
  title,
  testId,
  hideLabel = false,
}: QCheckboxProps) {
  return (
    <label
      className={styles.checkboxRow}
      data-q-slot="checkbox"
      data-disabled={disabled ? '' : undefined}
      data-q-tip={title ?? undefined}
    >
      <Checkbox
        checked={checked}
        disabled={disabled}
        aria-label={label}
        data-testid={testId}
        className={styles.checkboxRoot}
        onCheckedChange={(next) => onChange(next === true)}
      >
        <CheckboxIndicator>
          <Check size={11} strokeWidth={3} aria-hidden="true" />
        </CheckboxIndicator>
      </Checkbox>
      <span className={hideLabel ? 'q-sr-only' : undefined}>{label}</span>
    </label>
  );
}

export interface QSliderProps {
  label: string;
  value: number;
  onChange: (value: number) => void;
  min: number;
  max: number;
  step?: number;
  displayValue?: string;
  disabled?: boolean;
  title?: string;
  testId?: string;
}

export function QSlider({
  label,
  value,
  onChange,
  min,
  max,
  step = 1,
  displayValue,
  disabled = false,
  title,
  testId,
}: QSliderProps) {
  return (
    <Slider
      value={value}
      min={min}
      max={max}
      step={step}
      disabled={disabled}
      onValueChange={(next) => {
        const num = Array.isArray(next) ? next[0] : next;
        if (typeof num === 'number' && Number.isFinite(num)) {
          onChange(num);
        }
      }}
      className={styles.sliderRoot}
      data-q-slot="slider"
      data-q-tip={title ?? undefined}
    >
      <div className={styles.sliderHeader}>
        <span>{label}</span>
        <span className="q-mono">{displayValue ?? String(value)}</span>
      </div>
      <SliderControl className={styles.sliderControl}>
        <SliderTrack className={styles.sliderTrack}>
          <SliderIndicator className={styles.sliderIndicator} />
          <SliderThumb
            index={0}
            aria-label={label}
            data-testid={testId}
            className={styles.sliderThumb}
          />
        </SliderTrack>
      </SliderControl>
    </Slider>
  );
}

export interface QSegmentedOption<T extends string = string> {
  value: T;
  label: string;
  icon?: React.ReactNode;
  disabled?: boolean;
  title?: string;
  testId?: string;
}

export interface QSegmentedControlProps<T extends string = string> {
  value: T;
  onChange: (value: T) => void;
  options: readonly QSegmentedOption<T>[];
  ariaLabel: string;
  disabled?: boolean;
  testId?: string;
  /** Show icons only below 1366px wide; each option keeps its label as the accessible name. */
  collapseLabels?: boolean;
}

export function QSegmentedControl<T extends string = string>({
  value,
  onChange,
  options,
  ariaLabel,
  disabled = false,
  testId,
  collapseLabels = false,
}: QSegmentedControlProps<T>) {
  return (
    <SegmentedControl<T>
      value={value}
      disabled={disabled}
      aria-label={ariaLabel}
      data-testid={testId}
      data-q-slot="segmented-control"
      className={styles.segRoot}
      onValueChange={(next) => {
        if (next && next !== value) {
          onChange(next);
        }
      }}
    >
      {options.map((opt) => (
        <SegmentedControlItem
          key={opt.value}
          value={opt.value}
          disabled={disabled || opt.disabled}
          data-testid={opt.testId}
          data-q-slot="segmented-item"
          aria-label={collapseLabels ? opt.label : undefined}
          data-q-tip={opt.title ?? (collapseLabels ? opt.label : undefined)}
          className={styles.segItem}
        >
          {opt.icon}
          <span className={collapseLabels ? styles.collapsibleLabel : undefined}>{opt.label}</span>
        </SegmentedControlItem>
      ))}
    </SegmentedControl>
  );
}
