import React from 'react';
import { Check, Palette, Pencil } from './icons';
import styles from './swatch.module.css';

export interface QSwatchOption {
  id: string;
  /** Accessible name and hover tip. */
  label: string;
  /** Fill colour. Omit for "no colour", drawn as a paper disc struck through. */
  color?: string;
  /** Hover tip when it says more than `label` (such as the hex value). */
  tip?: string;
  testId?: string;
}

export interface QSwatchCustom {
  /** The custom colour in use as `#rrggbb`, or null while a preset is checked. */
  value: string | null;
  /** The colour the picker opens on while no custom colour is in use. */
  seed: string;
  /** Accessible name and hover tip of the custom disc. */
  label: string;
  testId?: string;
  /** Every change while the system picker is open. Omit to hear only the final colour. */
  onInput?: (hex: string) => void;
  /** The colour the picker settled on. */
  onPick: (hex: string) => void;
}

export interface QSwatchPickerProps {
  ariaLabel?: string;
  ariaLabelledBy?: string;
  options: readonly QSwatchOption[];
  /** The checked option's id, or null while the custom colour (or nothing) is in use. */
  value: string | null;
  onSelect: (id: string) => void;
  /** A last disc that opens the system colour picker. */
  custom?: QSwatchCustom;
  /** Name of the colour in use, shown beside the discs. */
  name: string;
  /** Hex of the colour in use, shown after the name. */
  hex?: string | null;
  nameTestId?: string;
  /** Content after the name, such as a hex field. */
  after?: React.ReactNode;
  testId?: string;
}

/** The custom disc: a system colour input dressed as a swatch. */
function CustomDisc({ custom }: { custom: QSwatchCustom }) {
  const inputRef = React.useRef<HTMLInputElement | null>(null);
  const onPickRef = React.useRef(custom.onPick);
  React.useLayoutEffect(() => {
    onPickRef.current = custom.onPick;
  }, [custom.onPick]);
  // React's `onChange` fires on every `input`; the native `change` fires once the picker settles.
  React.useEffect(() => {
    const input = inputRef.current;
    if (!input) return;
    const onChange = () => onPickRef.current(input.value.toLowerCase());
    input.addEventListener('change', onChange);
    return () => input.removeEventListener('change', onChange);
  }, []);
  // The colour the picker shows while it is open. A controlled input would snap back to the
  // stored colour on every `input`, and `change` would then report that old colour.
  const [live, setLive] = React.useState<string | null>(null);
  const [stored, setStored] = React.useState(custom.value);
  if (stored !== custom.value) {
    setStored(custom.value);
    setLive(null);
  }
  const active = custom.value !== null;
  return (
    <label
      className={styles.swatch}
      data-custom=""
      data-checked={active ? '' : undefined}
      data-q-tip={custom.label}
      style={active ? ({ '--q-swatch': custom.value } as React.CSSProperties) : undefined}
    >
      <input
        ref={inputRef}
        type="color"
        className={styles.native}
        aria-label={custom.label}
        data-testid={custom.testId}
        value={(live ?? custom.value ?? custom.seed).toLowerCase()}
        onChange={(e) => {
          const hex = e.target.value.toLowerCase();
          setLive(hex);
          custom.onInput?.(hex);
        }}
      />
      {active ? (
        <Pencil size={12} className={styles.mark} aria-hidden="true" />
      ) : (
        <Palette size={14} aria-hidden="true" />
      )}
    </label>
  );
}

/**
 * One row of colour discs with the name of the colour in use beside it: Studio accent in
 * Settings and Accent ink in Book Options. The discs are a radio group with roving arrow keys
 * (an arrow picks, as native radios do); the custom disc is its own tab stop.
 */
export function QSwatchPicker({
  ariaLabel,
  ariaLabelledBy,
  options,
  value,
  onSelect,
  custom,
  name,
  hex,
  nameTestId,
  after,
  testId,
}: QSwatchPickerProps) {
  const checkedIndex = options.findIndex((o) => o.id === value);
  const tabStop = Math.max(0, checkedIndex);

  const onKeyDown = (index: number) => (e: React.KeyboardEvent<HTMLButtonElement>) => {
    const step =
      e.key === 'ArrowRight' || e.key === 'ArrowDown'
        ? 1
        : e.key === 'ArrowLeft' || e.key === 'ArrowUp'
          ? -1
          : 0;
    if (step === 0) return;
    e.preventDefault();
    const next = (index + step + options.length) % options.length;
    const radios = e.currentTarget.parentElement?.querySelectorAll<HTMLButtonElement>('[role="radio"]');
    radios?.[next]?.focus();
    onSelect(options[next].id);
  };

  return (
    <div className={styles.row} data-testid={testId}>
      <div className={styles.discs}>
        <div
          className={styles.discs}
          role="radiogroup"
          aria-label={ariaLabel}
          aria-labelledby={ariaLabelledBy}
        >
          {options.map((o, i) => {
            const checked = o.id === value;
            return (
              <button
                key={o.id}
                type="button"
                role="radio"
                aria-checked={checked}
                aria-label={o.label}
                data-q-tip={o.tip ?? o.label}
                data-off={o.color === undefined ? '' : undefined}
                data-testid={o.testId}
                tabIndex={i === tabStop ? 0 : -1}
                className={styles.swatch}
                style={o.color ? ({ '--q-swatch': o.color } as React.CSSProperties) : undefined}
                onClick={() => onSelect(o.id)}
                onKeyDown={onKeyDown(i)}
              >
                {checked && <Check size={14} className={styles.mark} aria-hidden="true" />}
              </button>
            );
          })}
        </div>
        {custom && <CustomDisc custom={custom} />}
      </div>
      <span className={styles.readout}>
        <span className={styles.name} data-testid={nameTestId}>
          {name}
        </span>
        {hex && <span className={styles.hex}>{hex.toUpperCase()}</span>}
      </span>
      {after}
    </div>
  );
}
