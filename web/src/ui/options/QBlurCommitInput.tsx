import { QInput } from '../QInput';
import type { TextCommitField } from './useBlurCommitField';

export interface QBlurCommitInputProps {
  field: TextCommitField;
  committedValue: string;
  ariaLabel: string;
  title?: string;
  placeholder?: string;
  disabled?: boolean;
  testId: string;
  errorTestId: string;
  /** Hears every keystroke, such as a dialog that checks the draft before it is committed. */
  onDraftChange?: (next: string) => void;
}

/**
 * Single-line text input backed by `useBlurCommitField`: commits on blur and Enter, and keeps
 * refused text with its reason inline.
 */
export function QBlurCommitInput({
  field,
  committedValue,
  ariaLabel,
  title,
  placeholder,
  disabled = false,
  testId,
  errorTestId,
  onDraftChange,
}: QBlurCommitInputProps) {
  return (
    <QInput
      ariaLabel={ariaLabel}
      title={title}
      placeholder={placeholder}
      value={field.draft ?? committedValue}
      disabled={disabled}
      inputRef={field.inputRef}
      error={{ text: field.error, testId: errorTestId }}
      testId={testId}
      onChange={(val) => {
        field.setDraft(val);
        onDraftChange?.(val);
      }}
      onBlur={() => void field.commit()}
      onEnter={() => void field.commit()}
    />
  );
}
