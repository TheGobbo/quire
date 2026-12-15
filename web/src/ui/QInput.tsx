import { Input } from '@ui-sdk/react/input';
import { Textarea } from '@ui-sdk/react/textarea';
import { useId } from 'react';
import styles from './inputs.module.css';

export interface QInputProps {
  /** Id for the input, for a `<label htmlFor>` the caller renders itself. */
  id?: string;
  /** Optional ref forwarded to the underlying `<input>` element. */
  inputRef?: React.Ref<HTMLInputElement>;
  label?: string;
  value: string;
  onChange: (value: string) => void;
  /** Called when the input loses focus. */
  onBlur?: () => void;
  /** Called when Enter is pressed in the field, outside IME composition. */
  onEnter?: () => void;
  placeholder?: string;
  /** Longest text the field accepts, such as a core `ContractBounds` character limit. */
  maxLength?: number;
  readOnly?: boolean;
  disabled?: boolean;
  /** Marks the input invalid (`aria-invalid="true"`) when a commit is refused. */
  invalid?: boolean;
  type?: 'text' | 'search' | 'url';
  ariaLabel?: string;
  ariaDescribedBy?: string;
  title?: string;
  testId?: string;
  className?: string;
  onKeyDown?: React.KeyboardEventHandler<HTMLInputElement>;
}

export function QInput({
  id: idProp,
  inputRef,
  label,
  value,
  onChange,
  onBlur,
  onEnter,
  placeholder,
  maxLength,
  readOnly,
  disabled = false,
  invalid = false,
  type = 'text',
  ariaLabel,
  ariaDescribedBy,
  title,
  testId,
  className,
  onKeyDown,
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
        ref={inputRef}
        id={id}
        type={type}
        value={value}
        readOnly={readOnly}
        disabled={disabled}
        aria-invalid={invalid ? true : undefined}
        aria-describedby={ariaDescribedBy}
        placeholder={placeholder}
        maxLength={maxLength}
        aria-label={ariaLabel ?? label}
        data-testid={testId}
        className={styles.input}
        onValueChange={readOnly ? undefined : (next) => onChange(next)}
        onBlur={onBlur ? () => onBlur() : undefined}
        onKeyDown={
          onEnter || onKeyDown
            ? (e) => {
                onKeyDown?.(e);
                if (e.defaultPrevented || !onEnter) return;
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

export type QTextareaProps = {
  inputRef?: React.Ref<HTMLTextAreaElement>;
  label?: string;
  value: string;
  onBlur?: () => void;
  onKeyDown?: React.KeyboardEventHandler<HTMLTextAreaElement>;
  placeholder?: string;
  disabled?: boolean;
  invalid?: boolean;
  rows?: number;
  ariaLabel?: string;
  ariaDescribedBy?: string;
  title?: string;
  testId?: string;
  className?: string;
  dir?: 'ltr' | 'rtl' | 'auto';
} & (
  | { readOnly: true; onChange?: never }
  | { readOnly?: false; onChange: (value: string) => void }
);

export function QTextarea({
  inputRef,
  label,
  value,
  readOnly,
  onChange,
  onBlur,
  onKeyDown,
  placeholder,
  disabled = false,
  invalid = false,
  rows = 3,
  ariaLabel,
  ariaDescribedBy,
  title,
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
      data-q-tip={title ?? undefined}
    >
      {label && (
        <label htmlFor={id} className={styles.fieldLabel}>
          {label}
        </label>
      )}
      <Textarea
        ref={inputRef}
        id={id}
        value={value}
        readOnly={readOnly}
        disabled={disabled}
        aria-invalid={invalid ? true : undefined}
        aria-describedby={ariaDescribedBy}
        placeholder={placeholder}
        rows={rows}
        dir={dir}
        aria-label={ariaLabel ?? label}
        data-testid={testId}
        className={styles.textarea}
        onValueChange={onChange}
        onBlur={onBlur ? () => onBlur() : undefined}
        onKeyDown={onKeyDown}
      />
    </div>
  );
}
