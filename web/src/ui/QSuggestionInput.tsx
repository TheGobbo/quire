import {
  Combobox, ComboboxContent, ComboboxInput, ComboboxItem, ComboboxList, ComboboxTrigger,
} from '@ui-sdk/react/combobox';
import { useState } from 'react';
import { ChevronDown, ChevronUp } from './icons';
import { QInput } from './QInput';
import styles from './inputs.module.css';

interface SuggestionInputProps {
  value: string;
  onChange: (value: string) => void;
  suggestions: readonly string[];
  label: string;
  listLabel: string;
  showLabel: string;
  hideLabel: string;
  disabled?: boolean;
  testId?: string;
  optionTestId?: string;
}

/** Suggestions are optional drafts. Closing the popup must never restore a previous choice. */
export function QSuggestionInput({
  value, onChange, suggestions, label, listLabel, showLabel, hideLabel, disabled, testId, optionTestId,
}: SuggestionInputProps) {
  const [open, setOpen] = useState(false);
  if (!suggestions.length) return (
    <QInput value={value} onChange={onChange} ariaLabel={label} placeholder={label} disabled={disabled} testId={testId} />
  );
  return (
    <Combobox<string>
      query={value}
      value={null}
      disabled={disabled}
      filter={false}
      allowCustomValue
      open={open}
      onOpenChange={(next, { reason }) => setOpen(next && reason !== 'input-change')}
      onQueryChange={(text, { reason }) => {
        if (reason === 'input-change') setOpen(false);
        if (reason === 'input-change' || reason === 'item-press') onChange(text);
      }}
      announcement={() => null}
    >
      <div className={styles.suggestionField}>
        <ComboboxInput className={styles.input} aria-label={label} placeholder={label}
          autoComplete="off" spellCheck={false} data-testid={testId} />
        <ComboboxTrigger aria-label={open ? hideLabel : showLabel} className={styles.suggestionTrigger}>
          {open ? <ChevronUp size={14} /> : <ChevronDown size={14} />}
        </ComboboxTrigger>
      </div>
      <ComboboxContent className={styles.selectContent}>
        <ComboboxList aria-label={listLabel}>
          {suggestions.map((suggestion) => (
            <ComboboxItem key={suggestion} value={suggestion} label={suggestion}
              className={styles.selectItem} data-testid={optionTestId}>
              <bdi>{suggestion}</bdi>
            </ComboboxItem>
          ))}
        </ComboboxList>
      </ComboboxContent>
    </Combobox>
  );
}
