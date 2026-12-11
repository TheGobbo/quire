import { QButton } from '../QButton';
import { QInput } from '../QInput';
import { QNumberInput } from '../QNumberInput';
import { QSubGroup } from '../QPrimitives';
import { QSelect, type QSelectOption } from '../QSelect';
import { QSegmentedControl, type QSegmentedOption, QSlider, QSwitch, QToggleChip } from '../QToggles';
import {
  normalizeNotes,
  type OptionsBoundsMap,
  type OptionsFieldDef,
  type OptionsLinkAttrs,
  type OptionsLinkResolver,
  type OptionsNote,
  resolveOffState,
} from './optionsTypes';
import styles from './sheet.module.css';

export interface QOptionsNoteProps {
  note: OptionsNote;
}

/** Short muted or warning reason beside or under a control; hover/focus reveals its tip. */
export function QOptionsNote({ note }: QOptionsNoteProps) {
  return (
    <span
      className={`${styles.fieldReason} ${note.tip ? '' : styles.fieldReasonNoTip}`}
      role="note"
      tabIndex={note.tip ? 0 : undefined}
      data-q-tip={note.tip}
      data-tone={note.tone === 'warn' ? 'warn' : undefined}
      data-testid={note.testId}
    >
      {note.text}
    </span>
  );
}

export interface QOptionsFieldProps<V extends object> {
  field: OptionsFieldDef<V>;
  values: V;
  bounds?: OptionsBoundsMap<V>;
  onChange: (patch: Partial<V>) => void;
  /** Inherited disabled state from an enclosing off group or off parent field. */
  parentDisabled?: boolean;
  /** Suppresses redundant per-child off reasons when an off parent already states why. */
  suppressOffNote?: boolean;
  linkProps?: OptionsLinkResolver;
}

function mergeLinkClass(base: string, link?: OptionsLinkAttrs): OptionsLinkAttrs {
  if (!link) return { className: base };
  const merged = link.className ? `${base} ${link.className}` : base;
  return { ...link, className: merged };
}

/**
 * Pattern-agnostic options field renderer. Picks the shared `Q*` primitive for `field.control`,
 * wires bounds, preview links, disabled state, inline reasons, and nested `sub` settings.
 */
export function QOptionsField<V extends object>({
  field,
  values,
  bounds,
  onChange,
  parentDisabled = false,
  suppressOffNote = false,
  linkProps,
}: QOptionsFieldProps<V>) {
  if (field.show && !field.show(values)) return null;

  const ownOff = resolveOffState(field.off?.(values));
  const disabled = parentDisabled || ownOff.disabled;
  const offNote = !suppressOffNote && ownOff.note ? ownOff.note : null;
  const extraNotes = normalizeNotes(field.note?.(values));
  const allNotes: OptionsNote[] = offNote ? [offNote, ...extraNotes] : [...extraNotes];

  const resolveLink = (part?: string, target?: boolean): OptionsLinkAttrs =>
    part && linkProps ? linkProps(part, target) : {};

  const title =
    typeof field.title === 'function' ? field.title(values, disabled) : field.title;
  const rawValue = values[field.id];
  const bound = bounds?.[field.id];

  const renderControl = () => {
    switch (field.control) {
      case 'select': {
        const opts = (
          typeof field.options === 'function' ? field.options(values) : (field.options ?? [])
        ) as readonly QSelectOption[];
        const sentinel = field.nullOptionValue;
        const current =
          rawValue === null || rawValue === undefined
            ? (sentinel ?? '')
            : String(rawValue);
        return (
          <QSelect
            label={field.label}
            ariaLabel={field.ariaLabel ?? field.label}
            title={title}
            value={current}
            options={opts}
            disabled={disabled}
            testId={field.testId}
            onChange={(next) => {
              const mapped = sentinel !== undefined && next === sentinel ? null : next;
              onChange({ [field.id]: mapped } as Partial<V>);
            }}
          />
        );
      }

      case 'number': {
        const numeric = typeof rawValue === 'number' ? rawValue : (bound?.default ?? 0);
        return (
          <QNumberInput
            label={field.label}
            ariaLabel={field.ariaLabel ?? field.label}
            title={title}
            value={numeric}
            min={bound?.min}
            max={bound?.max}
            step={field.step}
            integer={field.integer}
            unit={field.unit}
            disabled={disabled}
            testId={field.testId}
            onChange={(next) => onChange({ [field.id]: next } as Partial<V>)}
          />
        );
      }

      case 'text': {
        const text = rawValue === null || rawValue === undefined ? '' : String(rawValue);
        return (
          <QInput
            label={field.label}
            ariaLabel={field.ariaLabel ?? field.label}
            title={title}
            placeholder={field.placeholder}
            maxLength={field.maxLength}
            value={text}
            disabled={disabled}
            testId={field.testId}
            onChange={(next) => onChange({ [field.id]: next } as Partial<V>)}
          />
        );
      }

      case 'segment': {
        const opts = (
          typeof field.options === 'function' ? field.options(values) : (field.options ?? [])
        ) as readonly QSegmentedOption[];
        const current = rawValue === null || rawValue === undefined ? '' : String(rawValue);
        return (
          <QSegmentedControl
            label={field.label}
            ariaLabel={field.ariaLabel ?? field.label ?? field.id}
            title={title}
            value={current}
            options={opts}
            disabled={disabled}
            testId={field.testId}
            onChange={(next) => onChange({ [field.id]: next } as Partial<V>)}
          />
        );
      }

      case 'switch': {
        return (
          <QSwitch
            label={field.label ?? field.id}
            title={title}
            checked={Boolean(rawValue)}
            disabled={disabled}
            testId={field.testId}
            onChange={(next) => onChange({ [field.id]: next } as Partial<V>)}
          />
        );
      }

      case 'slider': {
        const numeric = typeof rawValue === 'number' ? rawValue : (bound?.default ?? 0);
        return (
          <QSlider
            label={field.label ?? field.id}
            title={title}
            value={numeric}
            min={bound?.min ?? 0}
            max={bound?.max ?? 100}
            step={field.step}
            displayValue={field.displayValue ? field.displayValue(numeric, values) : undefined}
            disabled={disabled}
            testId={field.testId}
            onChange={(next) => onChange({ [field.id]: next } as Partial<V>)}
          />
        );
      }

      case 'button': {
        return (
          <QButton
            variant="secondary"
            size="xs"
            title={title}
            disabled={disabled}
            testId={field.testId}
            onClick={() => field.onAction?.(values)}
          >
            {field.label ?? field.id}
          </QButton>
        );
      }

      case 'chips': {
        const chips =
          typeof field.chips === 'function' ? field.chips(values) : (field.chips ?? []);
        return (
          <div className={styles.chipsField} data-q-slot="options-chips-field">
            {field.label && (
              <span className={styles.fieldLabel} id={field.labelId}>
                {field.label}
              </span>
            )}
            <div
              className={styles.chipGrid}
              role="group"
              aria-labelledby={field.labelId}
              aria-label={field.labelId ? undefined : (field.ariaLabel ?? field.label)}
            >
              {chips.map((chip) => {
                const chipTitle =
                  typeof chip.title === 'function' ? chip.title(values, disabled) : chip.title;
                const chipSwatch =
                  typeof chip.swatch === 'function' ? chip.swatch(values) : chip.swatch;
                const chipEl = (
                  <QToggleChip
                    label={chip.label}
                    title={chipTitle}
                    pressed={!disabled && chip.pressed(values)}
                    swatch={chipSwatch}
                    disabled={disabled}
                    testId={chip.testId}
                    onChange={(on) => chip.onToggle(on, values)}
                  />
                );
                if (!chip.part) return <div key={chip.id}>{chipEl}</div>;
                return (
                  <div key={chip.id} {...resolveLink(chip.part, chip.partTarget)}>
                    {chipEl}
                  </div>
                );
              })}
            </div>
            {(field.reserveNoteSlot || allNotes.length > 0) &&
              field.notePlacement !== 'beside' && (
                <div className={styles.reasonSlot}>
                  {allNotes.length === 1 ? (
                    <QOptionsNote note={allNotes[0]} />
                  ) : allNotes.length > 1 ? (
                    <div className={styles.reasonStack}>
                      {allNotes.map((n, idx) => (
                        <QOptionsNote key={n.testId ?? idx} note={n} />
                      ))}
                    </div>
                  ) : null}
                </div>
              )}
          </div>
        );
      }

      case 'custom': {
        return (
          field.render?.({
            values,
            disabled,
            onChange,
            linkAttrs: resolveLink,
          }) ?? null
        );
      }
    }
  };

  const renderBelowNotes = () => {
    if (field.control === 'chips' || field.notePlacement === 'beside') return null;
    if (!field.reserveNoteSlot && allNotes.length === 0) return null;
    return (
      <div className={field.reserveNoteSlot ? styles.reasonSlot : styles.reasonStack}>
        {allNotes.map((n, idx) => (
          <QOptionsNote key={n.testId ?? idx} note={n} />
        ))}
      </div>
    );
  };

  const controlNode = renderControl();
  const fieldLink = field.part ? resolveLink(field.part, field.partTarget) : undefined;
  const wrappedControl =
    field.control === 'chips' && !field.part ? (
      controlNode
    ) : (
      <div
        {...mergeLinkClass(
          field.wide ? `${styles.sheetLinkField} ${styles.sheetWide}` : styles.sheetLinkField,
          fieldLink,
        )}
      >
        {controlNode}
        {renderBelowNotes()}
      </div>
    );

  const besideNotes =
    field.notePlacement === 'beside' && allNotes.length > 0 ? (
      <div className={styles.noteCellBottom}>
        {allNotes.map((n, idx) => (
          <QOptionsNote key={n.testId ?? idx} note={n} />
        ))}
      </div>
    ) : null;

  const subFields = field.sub?.filter((sub) => !sub.show || sub.show(values)) ?? [];
  const subOff = resolveOffState(field.subOff?.(values));
  const subDisabled = disabled || subOff.disabled;

  if (subFields.length === 0) {
    return (
      <>
        {wrappedControl}
        {besideNotes}
      </>
    );
  }

  return (
    <>
      {wrappedControl}
      {besideNotes}
      <div className={styles.sheetWide}>
        <QSubGroup
          label={field.subLabel ?? field.label ?? field.id}
          off={subDisabled}
          testId={field.subTestId}
        >
          <div className={styles.subGroupBody}>
            {!disabled && subOff.note && (
              <div className={styles.subGroupReason}>
                <QOptionsNote note={subOff.note} />
              </div>
            )}
            <div className={styles.sheetGrid} data-q-options-grid="">
              {subFields.map((sub) => (
                <QOptionsField
                  key={sub.id}
                  field={sub}
                  values={values}
                  bounds={bounds}
                  onChange={onChange}
                  parentDisabled={subDisabled}
                  suppressOffNote={subDisabled}
                  linkProps={linkProps}
                />
              ))}
            </div>
          </div>
        </QSubGroup>
      </div>
    </>
  );
}
