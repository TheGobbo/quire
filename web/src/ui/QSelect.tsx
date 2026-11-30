import {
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
import { Check, ChevronDown } from './icons';
import styles from './ui.module.css';

export interface QSelectOption<T extends string = string> {
  value: T;
  label: string;
  disabled?: boolean;
  group?: string;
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
}: QSelectProps<T>) {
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
  const renderItem = (opt: QSelectOption<T>) => (
    <SelectItem
      key={opt.value}
      value={opt.value}
      disabled={opt.disabled}
      className={styles.selectItem}
    >
      <SelectItemText>{opt.label}</SelectItemText>
      <SelectItemIndicator>
        <Check size={13} aria-hidden="true" />
      </SelectItemIndicator>
    </SelectItem>
  );

  return (
    <div
      className={styles.field}
      data-q-slot="select"
      data-disabled={disabled ? '' : undefined}
      data-q-tip={title ?? undefined}
    >
      <Select<T>
        value={value}
        items={items}
        disabled={disabled}
        onValueChange={(next) => {
          if (next !== null && next !== value) {
            onChange(next);
          }
        }}
      >
        {label && <SelectLabel className={styles.fieldLabel}>{label}</SelectLabel>}
        <SelectTrigger
          aria-label={ariaLabel ?? label}
          data-testid={testId}
          className={`${styles.selectTrigger} ${compact ? styles.selectTriggerSm : ''}`}
          style={minWidth ? { minWidth } : undefined}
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
        <SelectContent className={styles.selectContent} sideOffset={4}>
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
