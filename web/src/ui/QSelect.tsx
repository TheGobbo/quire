import {
  createSelectController,
  type ListData,
  Select,
  SelectContent,
  SelectGroup,
  SelectGroupLabel,
  SelectItem,
  SelectItemIndicator,
  SelectItemText,
  SelectLabel,
  SelectTrigger,
  SelectValue,
} from '@ui-sdk/react/select';
import { useId, useState } from 'react';
import { Check, ChevronDown } from './icons';
import { useToolbarContext } from './QToolbar';
import { useCtrlWheelStep } from './scroll';
import styles from './inputs.module.css';

export interface QSelectOption<T extends string = string> {
  value: T;
  label: string;
  disabled?: boolean;
  group?: string;
  /**
   * A short note on what this option gives, drawn as a quiet second line in the open list and
   * read as the option's description. Only for an option whose label and preview leave it unclear.
   */
  hint?: string;
}

interface QSelectSection<T extends string> {
  group?: string;
  options: QSelectOption<T>[];
}

function sectionsOf<T extends string>(options: readonly QSelectOption<T>[]): QSelectSection<T>[] {
  const sections: QSelectSection<T>[] = [];
  for (const opt of options) {
    const last = sections[sections.length - 1];
    if (last && last.group === opt.group) last.options.push(opt);
    else sections.push({ group: opt.group, options: [opt] });
  }
  return sections;
}

/**
 * Steps one enabled option in `direction` (`-1` previous, `1` next) without wrapping around.
 * Returns `null` when already at the boundary or when no enabled option exists.
 */
export function stepSelectOption<T extends string>(
  options: readonly QSelectOption<T>[],
  currentValue: T,
  direction: -1 | 1,
): T | null {
  const curIdx = options.findIndex((opt) => opt.value === currentValue);
  if (curIdx === -1) {
    if (direction > 0) {
      return options.find((opt) => !opt.disabled)?.value ?? null;
    }
    for (let i = options.length - 1; i >= 0; i -= 1) {
      if (!options[i].disabled) return options[i].value;
    }
    return null;
  }
  for (let i = curIdx + direction; i >= 0 && i < options.length; i += direction) {
    if (!options[i].disabled) return options[i].value;
  }
  return null;
}

export interface QSelectProps<T extends string = string> {
  label?: string;
  value: T;
  onChange: (value: T) => void;
  options: readonly QSelectOption<T>[];
  placeholder?: string;
  disabled?: boolean;
  compact?: boolean;
  ariaLabel?: string;
  title?: string;
  testId?: string;
  minWidth?: number;
  /** Reserve the widest option's width, so picking a different option never reflows the row. */
  fitOptions?: boolean;
  /** Marks values the user or book supplied (font, volume, asset): wraps when room permits and carries a full-value tip. */
  userText?: boolean;
}

export function QSelect<T extends string = string>({
  label,
  value,
  onChange,
  options,
  placeholder,
  disabled = false,
  compact = false,
  ariaLabel,
  title,
  testId,
  minWidth,
  fitOptions = false,
  userText = false,
}: QSelectProps<T>) {
  const [controller] = useState(() => createSelectController<T>());
  const hintIdBase = useId();
  const [triggerEl, setTriggerEl] = useState<HTMLButtonElement | null>(null);
  const { variant: toolbarVariant } = useToolbarContext();
  const inSheet = toolbarVariant === 'sheet';
  const visibleLabel = label ?? (inSheet ? ariaLabel : undefined);
  const effectiveCompact = inSheet ? false : compact;
  const effectiveMinWidth = inSheet ? undefined : minWidth;
  const selectedLabel = options.find((opt) => opt.value === value)?.label;
  const tip =
    userText && selectedLabel
      ? title
        ? `${title} · ${selectedLabel}`
        : selectedLabel
      : title;

  // Ctrl + wheel steps one enabled option per notch (up = previous, down = next) without wrap-around,
  // only while the pointer is on the trigger and the select is enabled.
  useCtrlWheelStep(triggerEl, !disabled, (dir) => {
    const next = stepSelectOption(options, value, dir);
    if (next !== null && next !== value) {
      controller.setValue(next, { reason: 'list-navigation' });
    }
  });
  const sections = sectionsOf(options);
  const toItem = (opt: QSelectOption<T>) => ({
    value: opt.value,
    label: opt.label,
    disabled: opt.disabled,
  });
  const items: ListData<T> = sections.flatMap<ListData<T>[number]>((section) =>
    section.group === undefined
      ? section.options.map(toItem)
      : [{ type: 'group' as const, label: section.group, items: section.options.map(toItem) }],
  );
  const renderItem = (opt: QSelectOption<T>) => {
    // The hint describes the option and stays out of its name, which remains the label.
    const hintId = opt.hint ? `${hintIdBase}-hint-${options.indexOf(opt)}` : undefined;
    return (
      <SelectItem
        key={opt.value}
        value={opt.value}
        disabled={opt.disabled}
        className={styles.selectItem}
        aria-label={hintId ? opt.label : undefined}
        aria-describedby={hintId}
      >
        {hintId ? (
          <span className={styles.selectItemBody}>
            <SelectItemText>{opt.label}</SelectItemText>
            <span id={hintId} className={styles.selectItemHint}>
              {opt.hint}
            </span>
          </span>
        ) : (
          <SelectItemText>{opt.label}</SelectItemText>
        )}
        <SelectItemIndicator>
          <Check size={13} aria-hidden="true" />
        </SelectItemIndicator>
      </SelectItem>
    );
  };

  return (
    <div
      className={styles.field}
      data-q-slot="select"
      data-disabled={disabled ? '' : undefined}
      data-q-tip={tip ?? undefined}
    >
      <Select<T>
        value={value}
        items={items}
        disabled={disabled}
        controller={controller}
        onValueChange={(next) => {
          if (next !== null && next !== value) {
            onChange(next);
          }
        }}
      >
        {visibleLabel && <SelectLabel className={styles.fieldLabel}>{visibleLabel}</SelectLabel>}
        <SelectTrigger
          ref={setTriggerEl}
          aria-label={ariaLabel ?? label}
          data-testid={testId}
          data-q-user-text={userText ? '' : undefined}
          className={`${styles.selectTrigger} ${effectiveCompact ? styles.selectTriggerSm : ''}`}
          style={effectiveMinWidth ? { minWidth: effectiveMinWidth } : undefined}
        >
          {fitOptions ? (
            <span className={styles.selectSizer}>
              <SelectValue placeholder={placeholder} className={styles.selectValue} />
              {/* Drawn from an attribute, so the reserved labels stay out of the trigger's text. */}
              {options.map((opt) => (
                <span key={opt.value} className={styles.selectSizerItem} data-label={opt.label} aria-hidden="true" />
              ))}
            </span>
          ) : (
            <SelectValue placeholder={placeholder} className={styles.selectValue} />
          )}
          <ChevronDown size={13} aria-hidden="true" />
        </SelectTrigger>
        <SelectContent
          className={styles.selectContent}
          data-q-slot="select-content"
          data-q-hinted={options.some((opt) => opt.hint) ? '' : undefined}
          sideOffset={4}
        >
          {sections.map((section, i) =>
            section.group === undefined ? (
              section.options.map(renderItem)
            ) : (
              <SelectGroup key={`group-${i}`} className={styles.selectGroup}>
                <SelectGroupLabel className={styles.selectGroupLabel}>
                  {section.group}
                </SelectGroupLabel>
                {section.options.map(renderItem)}
              </SelectGroup>
            ),
          )}
        </SelectContent>
      </Select>
    </div>
  );
}
