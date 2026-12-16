import {
  createNumberInputController,
  NumberInput,
  NumberInputControl,
  NumberInputDecrement,
  NumberInputGroup,
  NumberInputIncrement,
} from '@ui-sdk/react/number-input';
import { useEffect, useId, useRef, useState } from 'react';
import { ChevronDown, ChevronUp } from './icons';
import { useUiLabels } from './labels';
import { useToolbarContext } from './QToolbar';
import { useCtrlWheelStep, useRestingWheelStep } from './scroll';
import styles from './inputs.module.css';

const formatCache = new Map<number, Intl.NumberFormatOptions>();

function formatForFractionDigits(maxFractionDigits: number): Intl.NumberFormatOptions {
  let cached = formatCache.get(maxFractionDigits);
  if (!cached) {
    // Disable thousands grouping inside editable inputs so Backspace on values >= 1000 never leaves
    // an ambiguous separator (`1,19` / `1.19`) that parses as a decimal and clamps to `min`.
    cached = { maximumFractionDigits: maxFractionDigits, useGrouping: false };
    formatCache.set(maxFractionDigits, cached);
  }
  return cached;
}

/** Counts decimal places needed to represent `step` (matches `@ui-sdk/core` `decimalsOf`). */
export function decimalsOfStep(step: number): number {
  if (!Number.isFinite(step) || Number.isInteger(step)) return 0;
  const [mantissa, exponent] = String(step).toLowerCase().split('e');
  const decimals = (mantissa.split('.')[1] ?? '').length;
  return Math.max(0, decimals - Number(exponent ?? 0));
}

/** True when `max` lands on `@ui-sdk/core`'s `min + k * step` grid (so native `End` reaches exact `max`). */
export function isMaxOnStepGrid(min: number | undefined, max: number, step: number): boolean {
  if (!(step > 0) || !Number.isFinite(max)) return true;
  const base = min !== undefined && Number.isFinite(min) ? min : 0;
  const steps = Number(((max - base) / step).toPrecision(15));
  const precision = Math.max(decimalsOfStep(step), decimalsOfStep(base));
  const snapped = Number((base + Math.floor(steps) * step).toFixed(Math.min(precision, 100)));
  return Object.is(snapped, max) || snapped === max;
}

/** Display precision shared by `@ui-sdk/core` formatting and typed-number parsing. */
export function displayMaxFractionDigits(step: number, integer: boolean, precision = 3): number {
  return integer ? 0 : Math.max(precision, decimalsOfStep(step));
}

const FORMAT_CHARS = /[\u061C\u200E\u200F\u202A-\u202E\u2066-\u2069]/g;
const MINUS_SIGNS = /[\u2212\u2012\u2013\uFE63\uFF0D]/g;
const PLUS_SIGNS = /[\uFE62\uFF0B]/g;
const FULLWIDTH_NUM = /[\uFF10-\uFF19\uFF0C\uFF0E]/g;
const SPACE_CHARS = /[\s\u00A0\u202F]/g;
const APOSTROPHE_CHARS = /['\u2019]/g;
const COMMA_GROUPED = /^\d{1,3}(,\d{3})+$/;
const DOT_GROUPED = /^\d{1,3}(\.\d{3})+$/;
const SINGLE_THOUSANDS = /^[1-9]\d{0,2}[.,]\d{3}$/;

const commaDecimalCache = new Map<string, boolean>();

function usesCommaDecimal(locale?: string): boolean {
  if (!locale) return false;
  let cached = commaDecimalCache.get(locale);
  if (cached === undefined) {
    try {
      const decimal = new Intl.NumberFormat(locale)
        .formatToParts(1.5)
        .find((part) => part.type === 'decimal')?.value;
      cached = decimal === ',';
    } catch {
      cached = false;
    }
    commaDecimalCache.set(locale, cached);
  }
  return cached;
}

export interface ParseTypedNumberOptions {
  min?: number;
  max?: number;
  integer?: boolean;
  /** Maximum decimal places to keep (rounds typed precision to match the displayed value). */
  maxFractionDigits?: number;
  /** Re-entering the exact saved value must preserve any precision beyond the display. */
  currentValue?: number;
  locale?: string;
}

/**
 * Parses a user-typed numeric string without snapping to `step`.
 * Clamps to `[min, max]` and rounds new values to display precision.
 */
export function parseTypedNumber(
  raw: string,
  opts: ParseTypedNumberOptions = {},
): number | null {
  let text = raw
    .replace(FORMAT_CHARS, '')
    .replace(MINUS_SIGNS, '-')
    .replace(PLUS_SIGNS, '+')
    .replace(FULLWIDTH_NUM, (ch) => String.fromCharCode(ch.charCodeAt(0) - 65248))
    .trim();
  if (!text) return null;

  let sign = 1;
  if (text.startsWith('-')) {
    sign = -1;
    text = text.slice(1).trimStart();
  } else if (text.startsWith('+')) {
    text = text.slice(1).trimStart();
  }
  if (!text) return null;

  const body = text.replace(SPACE_CHARS, '').replace(APOSTROPHE_CHARS, '');
  if (!body || !/^[\d.,]+$/.test(body)) return null;

  const commaDecimal = usesCommaDecimal(opts.locale);
  const dotCount = (body.match(/\./g) ?? []).length;
  const commaCount = (body.match(/,/g) ?? []).length;
  const allowThousands = opts.integer === true || opts.max === undefined || opts.max >= 1000;

  let normalized: string;
  if (dotCount === 0 && commaCount === 0) {
    normalized = body;
  } else if (dotCount > 0 && commaCount > 0) {
    const lastDot = body.lastIndexOf('.');
    const lastComma = body.lastIndexOf(',');
    if (lastDot > lastComma) {
      if (dotCount > 1) return null;
      const intPart = body.slice(0, lastDot);
      const fracPart = body.slice(lastDot + 1);
      if (!COMMA_GROUPED.test(intPart) || !/^\d*$/.test(fracPart)) return null;
      normalized = `${intPart.replace(/,/g, '')}.${fracPart}`;
    } else {
      if (commaCount > 1) return null;
      const intPart = body.slice(0, lastComma);
      const fracPart = body.slice(lastComma + 1);
      if (!DOT_GROUPED.test(intPart) || !/^\d*$/.test(fracPart)) return null;
      normalized = `${intPart.replace(/\./g, '')}.${fracPart}`;
    }
  } else if (commaCount > 1) {
    if (!COMMA_GROUPED.test(body)) return null;
    normalized = body.replace(/,/g, '');
  } else if (dotCount > 1) {
    if (!DOT_GROUPED.test(body)) return null;
    normalized = body.replace(/\./g, '');
  } else {
    normalized = body.replace(',', '.');
    const alternateSeparator = commaDecimal ? dotCount === 1 : commaCount === 1;
    if (alternateSeparator && allowThousands && SINGLE_THOUSANDS.test(body)) {
      // Preserve locale grouping unless only the decimal reading fits the field.
      const grouped = normalized.replace('.', '');
      const inRange = (digits: string) => {
        const n = sign * Number(digits);
        return (opts.min === undefined || n >= opts.min) && (opts.max === undefined || n <= opts.max);
      };
      if (opts.integer || inRange(grouped) || !inRange(normalized)) normalized = grouped;
    }
  }

  if (!/^(\d+\.?\d*|\.\d+)$/.test(normalized)) return null;
  let num = sign * Number(normalized);
  if (!Number.isFinite(num)) return null;

  if (opts.integer) {
    num = Math.round(num);
  } else if (
    num !== opts.currentValue &&
    opts.maxFractionDigits !== undefined &&
    Number.isFinite(opts.maxFractionDigits)
  ) {
    const digits = Math.min(Math.max(0, Math.trunc(opts.maxFractionDigits)), 100);
    num = Number(num.toFixed(digits));
  }
  if (opts.min !== undefined && num < opts.min) num = opts.min;
  if (opts.max !== undefined && num > opts.max) num = opts.max;
  if (opts.integer) num = Math.round(num);
  return num === 0 ? 0 : num;
}

export interface QNumberInputProps {
  label?: string;
  value: number;
  onChange: (value: number) => void;
  min?: number;
  max?: number;
  step?: number;
  /** Keeps finer values from the engine editable without changing the arrow increment. */
  precision?: number;
  /** Restricts the field to whole numbers (rounds typed decimals and formats with 0 fraction digits). */
  integer?: boolean;
  unit?: string;
  disabled?: boolean;
  /** Shows the value and stays focusable and hoverable, but cannot be changed. */
  readOnly?: boolean;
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
  precision,
  integer = false,
  unit,
  disabled = false,
  readOnly = false,
  ariaLabel,
  title,
  testId,
  width,
  onPendingChange,
}: QNumberInputProps) {
  const id = useId();
  const labels = useUiLabels();
  const { variant: toolbarVariant } = useToolbarContext();
  const inSheet = toolbarVariant === 'sheet';
  const visibleLabel = label ?? (inSheet ? ariaLabel : undefined);
  const visibleUnit = inSheet && !label ? undefined : unit;
  const fieldName = ariaLabel ?? label ?? labels.fallbackValueLabel;
  const disallowNegative = min !== undefined && min >= 0;

  // Track raw typed text so blur/Enter commits exact in-range values (rounded only to display
  // precision, never snapped to `step`). `handledTypedCommitRef` prevents a paired `@ui-sdk`
  // `input-commit` callback from overwriting a commit already handled by `onBlur`/`onKeyDown`,
  // without dropping unfocused browser autofill / restored text (`takeTypedText`).
  const isTypingRef = useRef(false);
  const rawTextRef = useRef<string | null>(null);
  const handledTypedCommitRef = useRef(false);
  const prevValueRef = useRef(value);
  const inputRef = useRef<HTMLInputElement | null>(null);
  const [controller] = useState(() => createNumberInputController());
  const [groupEl, setGroupEl] = useState<HTMLDivElement | null>(null);
  const maxFractionDigits = displayMaxFractionDigits(step, integer, precision);
  const numberFormat = formatForFractionDigits(maxFractionDigits);
  const currentLocale = () =>
    typeof document !== 'undefined' ? document.documentElement.lang || undefined : undefined;
  // Opening a project can bring back more precision than this editor displays.
  const tipText = title && !integer && Number(value.toFixed(maxFractionDigits)) !== value
    ? `${title} · ${value.toLocaleString(currentLocale(), { maximumSignificantDigits: 17, useGrouping: false })}`
    : title;
  const parseDraft = (raw: string) =>
    parseTypedNumber(raw, { min, max, integer, maxFractionDigits, currentValue: value, locale: currentLocale() });

  // The SDK steps from the uncommitted text. Give it the same decimal reading as blur
  // without committing an intermediate value or losing the original draft while typing.
  const prepareStep = () => {
    const input = inputRef.current;
    if (!input || !isTypingRef.current || readOnly || disabled || integer) return;
    const locale = currentLocale();
    if (!input.value.includes(usesCommaDecimal(locale) ? '.' : ',')) return;
    const parsed = parseDraft(input.value);
    if (parsed === null) return;
    const formatted = new Intl.NumberFormat(locale, numberFormat).format(parsed);
    input.setRangeText(formatted, 0, input.value.length, 'end');
    input.dispatchEvent(new Event('input', { bubbles: true }));
  };

  // The wheel steps one `step` per notch (up = increment, down = decrement), clamped without
  // wrap-around, only while the pointer is on the field and the field is neither disabled nor
  // readOnly: Ctrl + wheel at once, a plain wheel once the pointer has rested on the field.
  const stepByWheel = (dir: -1 | 1, event: WheelEvent) => {
    prepareStep();
    if (dir < 0) {
      controller.increment({ reason: 'wheel', event });
    } else {
      controller.decrement({ reason: 'wheel', event });
    }
    // If a no-op step rewrote uncommitted typed text back to `value`, clear pending state at once.
    if (
      isTypingRef.current &&
      inputRef.current &&
      rawTextRef.current !== null &&
      inputRef.current.value !== rawTextRef.current
    ) {
      isTypingRef.current = false;
      rawTextRef.current = null;
      onPendingChange?.(false);
    }
  };
  useCtrlWheelStep(groupEl, !disabled && !readOnly, stepByWheel);
  useRestingWheelStep(groupEl, !disabled && !readOnly, stepByWheel);

  useEffect(() => {
    if (!Object.is(prevValueRef.current, value)) {
      prevValueRef.current = value;
      isTypingRef.current = false;
      rawTextRef.current = null;
      onPendingChange?.(false);
    }
  }, [value, onPendingChange]);

  const commitTyped = (fallbackRaw?: string, fromValueCommit = false) => {
    if (!isTypingRef.current) return;
    // Prefer the live DOM value when it diverges from `rawTextRef` (e.g. a no-op step back to the
    // committed value already rewrote the input text without firing `onValueChange`).
    const raw =
      fallbackRaw !== undefined && rawTextRef.current !== null && fallbackRaw !== rawTextRef.current
        ? fallbackRaw
        : (rawTextRef.current ?? fallbackRaw ?? null);
    isTypingRef.current = false;
    rawTextRef.current = null;
    if (!fromValueCommit) {
      handledTypedCommitRef.current = true;
      queueMicrotask(() => {
        handledTypedCommitRef.current = false;
      });
    }
    onPendingChange?.(false);
    if (raw === null || readOnly) return;
    const parsed = parseDraft(raw);
    if (parsed !== null && Number.isFinite(parsed) && parsed !== value) {
      onChange(parsed);
    }
  };

  return (
    <NumberInput
      value={value}
      min={min}
      max={max}
      step={step}
      format={numberFormat}
      disabled={disabled}
      readOnly={readOnly}
      controller={controller}
      onValueCommit={(next, details) => {
        if (readOnly) return;
        onPendingChange?.(false);
        if (isTypingRef.current && rawTextRef.current !== null) {
          commitTyped(undefined, true);
          return;
        }
        if (
          handledTypedCommitRef.current &&
          (details.reason === 'input-commit' || details.reason === 'input-change')
        ) {
          handledTypedCommitRef.current = false;
          return;
        }
        if (next !== null && Number.isFinite(next) && next !== value) {
          onChange(next);
        }
      }}
      onValueChange={(next, details) => {
        if (readOnly) return;
        if (details.reason === 'input-change' || details.reason === 'input-commit') {
          return;
        }
        isTypingRef.current = false;
        rawTextRef.current = null;
        onPendingChange?.(false);
        if (
          next !== null &&
          Number.isFinite(next) &&
          next !== value &&
          (details.source === 'agent' ||
            details.reason === 'increment-press' ||
            details.reason === 'decrement-press' ||
            details.reason === 'step-key' ||
            details.reason === 'wheel' ||
            details.reason === 'imperative')
        ) {
          onChange(next);
        }
      }}
      className={styles.numRoot}
      data-q-slot="number-input"
      data-readonly={readOnly ? '' : undefined}
      data-q-tip={tipText}
    >
      {visibleLabel && (
        <label htmlFor={id} className={styles.fieldLabel}>
          {visibleLabel}
        </label>
      )}
      <NumberInputGroup ref={setGroupEl} className={styles.numGroup}>
        <NumberInputControl
          ref={inputRef}
          id={id}
          aria-label={ariaLabel ?? label}
          data-testid={testId}
          className={styles.numControl}
          style={width ? { width } : undefined}
          onInput={(e) => {
            let raw = e.currentTarget.value;
            if (disallowNegative && /[-\u2212\u2012\u2013\uFE63\uFF0D]/.test(raw)) {
              raw = raw.replace(/[-\u2212\u2012\u2013\uFE63\uFF0D]/g, '');
              e.currentTarget.value = raw;
            }
            isTypingRef.current = true;
            rawTextRef.current = raw;
            handledTypedCommitRef.current = false;
            const parsed = parseDraft(raw);
            onPendingChange?.(parsed !== null && parsed !== value);
          }}
          onBlur={(e) => {
            commitTyped(e.currentTarget.value);
          }}
          onKeyDownCapture={(e) => {
            if (
              !e.ctrlKey &&
              !e.metaKey &&
              !e.nativeEvent.isComposing &&
              ['ArrowUp', 'ArrowDown', 'PageUp', 'PageDown'].includes(e.key)
            ) {
              prepareStep();
            }
            if (
              (e.key === 'Home' || e.key === 'End') &&
              !e.ctrlKey &&
              !e.metaKey &&
              !e.altKey &&
              !e.nativeEvent.isComposing
            ) {
              if (isTypingRef.current) {
                // Mid-edit Home/End moves the text caret instead of letting spinbutton wipe the draft.
                e.stopPropagation();
                return;
              }
              if (
                e.key === 'End' &&
                max !== undefined &&
                !disabled &&
                !readOnly &&
                !isMaxOnStepGrid(min, max, step)
              ) {
                // Reach exact `max` when it falls off `@ui-sdk`'s step grid (when on-grid, native
                // spinbutton End reaches exact `max` and reports through `subscribe()`).
                e.preventDefault();
                e.stopPropagation();
                isTypingRef.current = false;
                rawTextRef.current = null;
                handledTypedCommitRef.current = true;
                queueMicrotask(() => {
                  handledTypedCommitRef.current = false;
                });
                onPendingChange?.(false);
                // Always sync the visible input text back to formatted `max` even when `value === max`
                // so uncommitted typed text cannot survive until blur and overwrite `max`.
                e.currentTarget.value = new Intl.NumberFormat(currentLocale(), numberFormat).format(
                  max,
                );
                if (max !== value) onChange(max);
              }
            }
          }}
          onKeyDown={(e) => {
            if (
              disallowNegative &&
              !e.ctrlKey &&
              !e.metaKey &&
              !e.altKey &&
              /^[-\u2212\u2012\u2013\uFE63\uFF0D]$/.test(e.key)
            ) {
              e.preventDefault();
              return;
            }
            if (e.key === 'Enter' && !e.nativeEvent.isComposing) {
              commitTyped(e.currentTarget.value);
            }
          }}
        />
        {visibleUnit && <span className={styles.numUnit}>{visibleUnit}</span>}
        <span className={styles.numSteppers} onPointerDownCapture={prepareStep}>
          <NumberInputIncrement
            aria-label={labels.increaseValue(fieldName)}
            className={styles.numStepBtn}
          >
            <ChevronUp size={12} aria-hidden="true" />
          </NumberInputIncrement>
          <NumberInputDecrement
            aria-label={labels.decreaseValue(fieldName)}
            className={styles.numStepBtn}
          >
            <ChevronDown size={12} aria-hidden="true" />
          </NumberInputDecrement>
        </span>
      </NumberInputGroup>
    </NumberInput>
  );
}
