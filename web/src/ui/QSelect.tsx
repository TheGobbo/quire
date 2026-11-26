import {
  Select,
  SelectContent,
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
}: QSelectProps<T>) {
  const items = options.map((opt) => ({
    value: opt.value,
    label: opt.label,
    disabled: opt.disabled,
  }));

  return (
    <div className={styles.field} data-q-slot="select" data-q-tip={title ?? undefined}>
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
          <SelectValue placeholder={placeholder} className={styles.selectValue} />
          <ChevronDown size={13} aria-hidden="true" />
        </SelectTrigger>
        <SelectContent className={styles.selectContent} sideOffset={4}>
          {options.map((opt) => (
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
          ))}
        </SelectContent>
      </Select>
    </div>
  );
}
