import { Input } from '@ui-sdk/react/input';
import { Textarea } from '@ui-sdk/react/textarea';
import { useId } from 'react';
import styles from './ui.module.css';

export interface QInputProps {
  /** Id for the input, for a `<label htmlFor>` the caller renders itself. */
  id?: string;
  label?: string;
  value: string;
  onChange: (value: string) => void;
  /** Called when the input loses focus. */
  onBlur?: () => void;
  /** Called when Enter is pressed in the field, outside IME composition. */
  onEnter?: () => void;
  placeholder?: string;
  disabled?: boolean;
  /** Marks the input invalid (`aria-invalid="true"`) when a commit is refused. */
  invalid?: boolean;
  type?: 'text' | 'search' | 'url';
  ariaLabel?: string;
  title?: string;
  testId?: string;
  className?: string;
}

export function QInput({
  id: idProp,
  label,
  value,
  onChange,
  onBlur,
  onEnter,
  placeholder,
  disabled = false,
  invalid = false,
  type = 'text',
  ariaLabel,
  title,
  testId,
  className,
}: QInputProps) {
  const generatedId = useId();
  const id = idProp ?? generatedId;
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
        aria-invalid={invalid ? true : undefined}
        placeholder={placeholder}
        aria-label={ariaLabel ?? label}
        data-testid={testId}
        className={styles.input}
        onValueChange={(next) => onChange(next)}
        onBlur={onBlur ? () => onBlur() : undefined}
        onKeyDown={
          onEnter
            ? (e) => {
                if (e.key !== 'Enter' || e.nativeEvent.isComposing) return;
                e.preventDefault();
                onEnter();
              }
            : undefined
        }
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
  invalid?: boolean;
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
  invalid = false,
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
        aria-invalid={invalid ? true : undefined}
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
