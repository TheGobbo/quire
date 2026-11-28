import { Input } from '@ui-sdk/react/input';
import { Textarea } from '@ui-sdk/react/textarea';
import { useId } from 'react';
import styles from './ui.module.css';

export interface QInputProps {
  label?: string;
  value: string;
  onChange: (value: string) => void;
  placeholder?: string;
  disabled?: boolean;
  type?: 'text' | 'search' | 'url' | 'password';
  ariaLabel?: string;
  title?: string;
  testId?: string;
  className?: string;
}

export function QInput({
  label,
  value,
  onChange,
  placeholder,
  disabled = false,
  type = 'text',
  ariaLabel,
  title,
  testId,
  className,
}: QInputProps) {
  const id = useId();
  return (
    <div
      className={`${styles.field} ${className ?? ''}`}
      data-q-slot="input-field"
      data-disabled={disabled ? '' : undefined}
      data-q-tip={title ?? undefined}
    >
      {label && (
        <label htmlFor={id} className={styles.fieldLabel}>
          {label}
        </label>
      )}
      <Input
        id={id}
        type={type}
        value={value}
        disabled={disabled}
        placeholder={placeholder}
        aria-label={ariaLabel ?? label}
        data-testid={testId}
        className={styles.input}
        onValueChange={(next) => onChange(next)}
      />
    </div>
  );
}

export interface QTextareaProps {
  label?: string;
  value: string;
  onChange: (value: string) => void;
  placeholder?: string;
  disabled?: boolean;
  rows?: number;
  ariaLabel?: string;
  testId?: string;
  className?: string;
  dir?: 'ltr' | 'rtl' | 'auto';
}

export function QTextarea({
  label,
  value,
  onChange,
  placeholder,
  disabled = false,
  rows = 3,
  ariaLabel,
  testId,
  className,
  dir,
}: QTextareaProps) {
  const id = useId();
  return (
    <div
      className={`${styles.field} ${className ?? ''}`}
      data-q-slot="textarea-field"
      data-disabled={disabled ? '' : undefined}
    >
      {label && (
        <label htmlFor={id} className={styles.fieldLabel}>
          {label}
        </label>
      )}
      <Textarea
        id={id}
        value={value}
        disabled={disabled}
        placeholder={placeholder}
        rows={rows}
        dir={dir}
        aria-label={ariaLabel ?? label}
        data-testid={testId}
        className={styles.textarea}
        onValueChange={(next) => onChange(next)}
      />
    </div>
  );
}
