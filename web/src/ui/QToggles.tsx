import { Checkbox, CheckboxIndicator, createCheckboxController } from '@ui-sdk/react/checkbox';
import { SegmentedControl, SegmentedControlItem } from '@ui-sdk/react/segmented-control';
import {
  Slider,
  SliderControl,
  SliderIndicator,
  SliderThumb,
  SliderTrack,
} from '@ui-sdk/react/slider';
import { Switch, SwitchThumb } from '@ui-sdk/react/switch';
import { Toggle } from '@ui-sdk/react/toggle';
import { Check, Minus } from './icons';
import React, { useCallback, useLayoutEffect, useRef, useState } from 'react';
import { scrollElementIntoContainer } from './scroll';
import { useMediaQuery } from './useMediaQuery';
import styles from './inputs.module.css';

export interface QSwitchProps {
  label: string;
  checked: boolean;
  onChange: (checked: boolean) => void;
  disabled?: boolean;
  title?: string;
  ariaDescribedBy?: string;
  testId?: string;
  tutorialTarget?: string;
  /** Mark the row with a warn bar (the tip says why); takes no layout space. */
  warn?: boolean;
  /** Keep the label for assistive tech and agents but do not draw it beside the track. */
  hideLabel?: boolean;
}

export function QSwitch({
  label,
  checked,
  onChange,
  disabled = false,
  title,
  ariaDescribedBy,
  testId,
  tutorialTarget,
  warn = false,
  hideLabel = false,
}: QSwitchProps) {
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
        aria-describedby={ariaDescribedBy}
        data-testid={testId}
        data-tutorial-target={tutorialTarget}
        className={styles.switchRoot}
        onCheckedChange={(next) => onChange(Boolean(next))}
      >
        <SwitchThumb className={styles.switchThumb} />
      </Switch>
      <span className={hideLabel ? 'q-sr-only' : undefined}>{label}</span>
    </label>
  );
}

export interface CheckboxMeta { shiftKey: boolean }

export interface QCheckboxProps {
  label: string;
  checked: boolean;
  /** Mixed / partial selection state (renders minus bar and `aria-checked="mixed"`). */
  indeterminate?: boolean;
  onChange: (checked: boolean, meta?: CheckboxMeta) => void;
  disabled?: boolean;
  title?: string;
  testId?: string;
  /** Keep the label for assistive tech and agents but do not draw it. */
  hideLabel?: boolean;
}

export function QCheckbox({
  label,
  checked,
  indeterminate = false,
  onChange,
  disabled = false,
  title,
  testId,
  hideLabel = false,
}: QCheckboxProps) {
  const [controller] = useState(createCheckboxController);
  return (
    <label
      className={styles.checkboxRow}
      data-q-slot="checkbox"
      onMouseDown={(event) => {
        if (!event.shiftKey || disabled) return;
        event.preventDefault();
        event.currentTarget.control?.focus({ preventScroll: true });
      }}
      onClick={(event) => {
        // Firefox does not forward a Shift-click on the label to its button.
        if (!event.shiftKey || disabled || event.currentTarget.control?.contains(event.target as Node)) return;
        event.preventDefault();
        controller.toggle({ reason: 'press', event: event.nativeEvent });
      }}
      data-disabled={disabled ? '' : undefined}
      data-q-tip={title ?? undefined}
    >
      <Checkbox
        controller={controller}
        checked={indeterminate ? 'indeterminate' : checked}
        disabled={disabled}
        aria-label={label}
        data-testid={testId}
        data-indeterminate={indeterminate ? '' : undefined}
        className={styles.checkboxRoot}
        onCheckedChange={(next, { event }) => onChange(next === true, {
          shiftKey: (event instanceof MouseEvent || event instanceof KeyboardEvent) && event.shiftKey,
        })}
        onKeyDown={(event) => {
          // A native Space click can lose the modifier before keyup.
          if (event.key !== ' ' || !event.shiftKey || disabled) return;
          if (event.altKey || event.ctrlKey || event.metaKey || event.nativeEvent.isComposing) return;
          event.preventDefault();
          if (!event.repeat) controller.toggle({ reason: 'press', event: event.nativeEvent });
        }}
      >
        <CheckboxIndicator className={styles.checkboxIndicator}>
          {indeterminate ? (
            <Minus size={12} aria-hidden="true" />
          ) : (
            <Check size={12} aria-hidden="true" />
          )}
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
  /** Hide the stacked label above the track when an outer property-sheet row owns the label. */
  hideLabel?: boolean;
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
  hideLabel = false,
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
      className={`${styles.sliderRoot} ${hideLabel ? styles.sliderInline : ''}`}
      data-q-slot="slider"
      data-q-tip={title ?? undefined}
    >
      {!hideLabel && (
        <div className={styles.sliderHeader}>
          <span>{label}</span>
          <span className="q-mono">{displayValue ?? String(value)}</span>
        </div>
      )}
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
      {hideLabel && (
        <span className={`${styles.sliderValue} q-mono`}>{displayValue ?? String(value)}</span>
      )}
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

/**
 * How an option shows its label:
 * - `show`: icon and text.
 * - `collapse`: icon only below 1366px wide.
 * - `fit`: text while the whole control fits its row; otherwise unselected options with an icon
 *   show the icon only and the control scrolls if it still does not fit.
 * - `hide`: icon only.
 * In every mode but `show` the label stays the accessible name. Hover tips show only while an
 * option's label is hidden (`hide`, `collapse` below 1366px, or unselected icons in `fit` when
 * compact), so a tip does not repeat a visible label.
 */
export type QSegmentedLabels = 'show' | 'collapse' | 'fit' | 'hide';

export interface QSegmentedControlProps<T extends string = string> {
  value: T;
  onChange: (value: T) => void;
  options: readonly QSegmentedOption<T>[];
  ariaLabel: string;
  /** Optional visible field label rendered above the segmented control. */
  label?: string;
  /** Optional hover/focus tip on the field wrapper (used when `label` is set). */
  title?: string;
  /** Option value highlighted with the dashed off-view preview-link outline. */
  linkedValue?: T | null;
  disabled?: boolean;
  /** Prevent changes during a write without removing the focused option from the tab order. */
  held?: boolean;
  testId?: string;
  labels?: QSegmentedLabels;
}

export function QSegmentedControl<T extends string = string>({
  value,
  onChange,
  options,
  ariaLabel,
  label,
  title,
  linkedValue,
  disabled = false,
  held = false,
  testId,
  labels = 'show',
}: QSegmentedControlProps<T>) {
  const fit = labels === 'fit';
  const collapse = labels === 'collapse';
  const collapsed = useMediaQuery('(max-width: 1365px)');
  const nameFromLabel = labels !== 'show';
  const wrapperRef = useRef<HTMLSpanElement | null>(null);
  // Both are tied to the labels they were measured with, so new labels (a locale change) start
  // again from the full text.
  const labelsKey = options.map((o) => o.label).join('\u0000');
  const fullWidth = useRef<{ key: string; width: number } | null>(null);
  const [compactFor, setCompactFor] = useState<string | null>(null);
  const compact = fit && compactFor === labelsKey;

  const measure = useCallback(() => {
    const wrapper = wrapperRef.current;
    const root = wrapper?.firstElementChild as HTMLElement | null | undefined;
    if (!wrapper || !root) return;
    const available = wrapper.clientWidth;
    if (available === 0) return;
    if (!root.hasAttribute('data-q-compact')) {
      fullWidth.current = {
        key: labelsKey,
        width: root.scrollWidth + (root.offsetWidth - root.clientWidth),
      };
    }
    if (fullWidth.current?.key !== labelsKey) return;
    const next = fullWidth.current.width > available ? labelsKey : null;
    setCompactFor((prev) => (prev === next ? prev : next));
  }, [labelsKey]);

  useLayoutEffect(() => {
    if (fit) measure();
  }, [fit, compact, measure]);

  useLayoutEffect(() => {
    if (!fit || typeof ResizeObserver === 'undefined') return;
    const wrapper = wrapperRef.current;
    const root = wrapper?.firstElementChild;
    if (!wrapper || !root) return;
    const observer = new ResizeObserver(measure);
    observer.observe(wrapper);
    observer.observe(root);
    return () => observer.disconnect();
  }, [fit, measure]);

  useLayoutEffect(() => {
    if (!fit) return;
    const root = wrapperRef.current?.firstElementChild as HTMLElement | null | undefined;
    const selected = root?.querySelector<HTMLElement>('[data-checked], [aria-checked="true"]');
    if (root && selected) {
      scrollElementIntoContainer(selected, { inline: 'nearest', behavior: 'auto', container: root });
    }
  }, [fit, value, compact]);

  const control = (
    <SegmentedControl<T>
      value={value}
      disabled={disabled}
      readOnly={held}
      aria-busy={held || undefined}
      aria-label={ariaLabel}
      data-testid={testId}
      data-q-slot="segmented-control"
      data-q-labels={labels}
      data-q-compact={compact ? '' : undefined}
      className={styles.segRoot}
      onValueChange={(next) => {
        if (!held && next && next !== value) {
          onChange(next);
        }
      }}
    >
      {options.map((opt) => {
        const textHidden = fit
          ? compact && Boolean(opt.icon) && opt.value !== value
          : collapse
            ? collapsed
            : nameFromLabel;
        const tip = collapse
          ? textHidden
            ? (opt.title ?? opt.label)
            : undefined
          : (opt.title ?? (textHidden ? opt.label : undefined));
        return (
          <SegmentedControlItem
            key={opt.value}
            value={opt.value}
            disabled={disabled || opt.disabled}
            aria-disabled={held || undefined}
            data-testid={opt.testId}
            data-q-slot="segmented-item"
            data-has-icon={opt.icon ? '' : undefined}
            data-linked-offview={linkedValue === opt.value ? '' : undefined}
            aria-label={nameFromLabel ? opt.label : undefined}
            data-q-tip={tip}
            className={styles.segItem}
          >
            {opt.icon && (
              <span data-q-slot="segmented-icon" aria-hidden="true">
                {opt.icon}
              </span>
            )}
            <span
              data-q-slot="segmented-label"
              data-label={opt.label}
              className={labels === 'collapse' ? styles.collapsibleLabel : undefined}
            >
              {opt.label}
            </span>
          </SegmentedControlItem>
        );
      })}
    </SegmentedControl>
  );

  const body = fit ? (
    <span ref={wrapperRef} className={styles.segFit}>
      {control}
    </span>
  ) : (
    control
  );

  if (!label) return body;
  return (
    <div className={styles.field} data-q-slot="segmented-field" data-q-tip={title || undefined}>
      <span className={styles.fieldLabel}>{label}</span>
      {body}
    </div>
  );
}

export interface QToggleChipProps {
  /** Accessible name; also the visible text unless `glyph` is set. */
  label: string;
  pressed: boolean;
  onChange: (pressed: boolean) => void;
  /** Compact visible content in place of the label (the label stays the accessible name). */
  glyph?: React.ReactNode;
  /** CSS color of the dot shown while pressed, e.g. the ink the chip applies. */
  swatch?: string | null;
  disabled?: boolean;
  title?: string;
  testId?: string;
}

/** A compact pressed-state toggle with a visible focus ring; stays focusable while disabled. */
export function QToggleChip({
  label,
  pressed,
  onChange,
  glyph,
  swatch,
  disabled = false,
  title,
  testId,
}: QToggleChipProps) {
  return (
    <Toggle
      pressed={pressed}
      onPressedChange={(next) => onChange(Boolean(next))}
      disabled={disabled}
      focusableWhenDisabled
      aria-label={glyph ? label : undefined}
      data-q-slot="toggle-chip"
      data-q-tip={title || undefined}
      data-glyph={glyph ? '' : undefined}
      data-testid={testId}
      className={styles.toggleChip}
      style={swatch ? ({ '--q-chip-swatch': swatch } as React.CSSProperties) : undefined}
    >
      {glyph ?? (
        <>
          <span className={styles.toggleChipDot} aria-hidden="true" />
          <span className={styles.toggleChipLabel}>{label}</span>
        </>
      )}
    </Toggle>
  );
}

/** Letter case of printed text: as written, all capitals, or small capitals. */
export type QTextCase = 'as_written' | 'uppercase' | 'small_caps';

export interface QCaseSegmentedProps<T extends QTextCase = QTextCase> {
  value: T;
  onChange: (value: T) => void;
  /** Visible field label above the control. */
  label: string;
  /** Accessible group name, e.g. "Chapter title case". */
  ariaLabel: string;
  /** Localized names of the three cases; each is its option's accessible name and hover tip. */
  caseLabels: { asWritten: string; uppercase: string; smallCaps: string };
  disabled?: boolean;
  testId?: string;
}

/**
 * `Aa / AA / Aᴀ` case picker. The glyphs show the case; the localized names are the accessible
 * names and hover tips.
 */
export function QCaseSegmented<T extends QTextCase = QTextCase>({
  value,
  onChange,
  label,
  ariaLabel,
  caseLabels,
  disabled = false,
  testId,
}: QCaseSegmentedProps<T>) {
  const glyph = (text: string) => <span className={styles.caseGlyph}>{text}</span>;
  const options = [
    { value: 'as_written', label: caseLabels.asWritten, icon: glyph('Aa') },
    { value: 'uppercase', label: caseLabels.uppercase, icon: glyph('AA') },
    { value: 'small_caps', label: caseLabels.smallCaps, icon: glyph('Aᴀ') },
  ].map((o) => ({ ...o, value: o.value as T, testId: testId ? `${testId}-${o.value}` : undefined }));
  return (
    <div
      className={`${styles.field} ${styles.caseField}`}
      data-q-slot="case-field"
      data-disabled={disabled ? '' : undefined}
    >
      <span className={styles.fieldLabel}>{label}</span>
      <QSegmentedControl<T>
        value={value}
        onChange={onChange}
        options={options}
        ariaLabel={ariaLabel}
        disabled={disabled}
        testId={testId}
        labels="hide"
      />
    </div>
  );
}
