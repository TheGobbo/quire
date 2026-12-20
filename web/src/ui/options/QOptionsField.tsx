import { createContext, type MouseEvent, type ReactNode, useContext } from 'react';
import { useUiLabels } from '../labels';
import { QButton } from '../QButton';
import { QInput } from '../QInput';
import { QNumberInput } from '../QNumberInput';
import type { QDialogActions } from '../QOverlays';
import { useHeldDuringPress } from './QOptionsFieldNote';
import { QSelect, type QSelectOption } from '../QSelect';
import {
  QSegmentedControl,
  type QSegmentedOption,
  QSlider,
  QSwitch,
  QToggleChip,
} from '../QToggles';
import {
  getOptionsBound,
  normalizeLinkParts,
  normalizeNotes,
  type OptionsBoundsMap,
  type OptionsFieldDef,
  type OptionsLinkAttrs,
  type OptionsLinkResolver,
  type OptionsNote,
  type OptionsViewResolver,
  resolveOffState,
} from './optionsTypes';
import inputStyles from '../inputs.module.css';
import styles from './options.module.css';

/** Outside an options dialog there is no guard: every action runs at once. */
export const UNGUARDED_DIALOG_ACTIONS: QDialogActions = {
  requestClose: () => {},
  requestCloseAnd: (afterClose) => afterClose(),
  requestGuard: (action) => action(),
};

/** The options dialog's actions, for field actions that leave it (see `onAction`). */
export const OptionsDialogActionsContext = createContext<QDialogActions>(UNGUARDED_DIALOG_ACTIONS);

/**
 * The actions of the options dialog around a control, for a control the dialog does not draw
 * itself (a preview figure's button): an action that leaves the dialog goes through its guard.
 */
export function useOptionsDialogActions(): QDialogActions {
  return useContext(OptionsDialogActionsContext);
}

/** Id of the field a preview part click led to, shown linked until focus or a press lands outside its row. */
export const OptionsLinkedFieldContext = createContext<string | null>(null);

let pointerSeen = false;

/**
 * True for a pointer move that links a row's part to the preview. Scrolling or a layout shift can
 * send a move under a still pointer, and that must not replace the keyboard's link, so a move
 * counts only when the pointer travelled (a page's first move reports no distance, so it counts). A
 * focused control does not block it: after a choice the control keeps focus while the change has
 * cleared the link, and moving over the row must show the link again.
 */
function deliberatePointerMove(event: MouseEvent): boolean {
  const travelled = event.movementX !== 0 || event.movementY !== 0 || !pointerSeen;
  pointerSeen = true;
  return travelled && !event.buttons;
}

export interface QOptionsNoteProps {
  note: OptionsNote;
  under?: boolean;
}

/** Short muted or warning reason beside or under a control; hover/focus reveals its tip. */
export function QOptionsNote({ note, under = false }: QOptionsNoteProps) {
  return (
    <span
      className={`${styles.optWhy} ${note.tip ? '' : styles.optWhyNoTip} ${under ? styles.optWhyUnder : ''}`}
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

interface HeldNotesProps {
  notes: readonly OptionsNote[];
  children: (notes: readonly OptionsNote[]) => ReactNode;
}

/** A field's notes as they stood when the current press began; changes show after its click. */
function HeldNotes({ notes, children }: HeldNotesProps) {
  const key = notes.map((n) => `${n.tone ?? ''}\u0000${n.text}\u0000${n.tip ?? ''}`).join('\u0001');
  return children(useHeldDuringPress(notes, key));
}

export interface QOptionsFieldProps<
  V extends object,
  TPart extends string = string,
  TView extends string = string,
> {
  field: OptionsFieldDef<V, TPart, TView>;
  values: V;
  bounds?: OptionsBoundsMap;
  onChange: (patch: Partial<V>, field: OptionsFieldDef<V, TPart, TView>) => void;
  /** Inherited disabled state from an enclosing off group or off parent field. */
  parentDisabled?: boolean;
  /** Suppresses redundant per-child off reasons when an off parent already states why. */
  suppressOffNote?: boolean;
  linkProps?: OptionsLinkResolver<TPart>;
  onPartHover?: (part: TPart | null) => void;
  onFieldFocus?: (
    field: OptionsFieldDef<V, TPart, TView>,
    partOverride?: TPart,
    viewOverride?: OptionsViewResolver<V, TView>,
  ) => void;
  onFieldBlur?: () => void;
}

/**
 * Property-sheet options field renderer. Aligns every label on one column (`--x-label`) and every
 * control on one left edge (`In the row, cut`), wires core `ContractBounds`, typed preview links,
 * single-dim off propagation, inline reasons, and nested `sub` settings on a vertical thread.
 */
export function QOptionsField<
  V extends object,
  TPart extends string = string,
  TView extends string = string,
>({
  field,
  values,
  bounds,
  onChange,
  parentDisabled = false,
  suppressOffNote = false,
  linkProps,
  onPartHover,
  onFieldFocus,
  onFieldBlur,
}: QOptionsFieldProps<V, TPart, TView>) {
  const uiLabels = useUiLabels();
  const dialog = useContext(OptionsDialogActionsContext);
  const linkedFieldId = useContext(OptionsLinkedFieldContext);
  if (field.show && !field.show(values)) return null;

  const ownOff = resolveOffState(field.off?.(values));
  const disabled = parentDisabled || ownOff.disabled;
  const offNote = !suppressOffNote && ownOff.note ? ownOff.note : null;
  const extraNotes = !suppressOffNote ? normalizeNotes(field.note?.(values)) : [];
  const allNotes: OptionsNote[] = offNote ? [offNote, ...extraNotes] : [...extraNotes];

  const resolveLink = (part?: TPart, target?: boolean): OptionsLinkAttrs =>
    part && linkProps ? linkProps(part, target) : {};

  const labelText =
    typeof field.label === 'function' ? field.label(values) : field.label;
  const ariaLabel = field.ariaLabel ?? labelText ?? field.id;
  const title =
    typeof field.title === 'function' ? field.title(values, disabled) : field.title;

  const rawValue = field.get
    ? field.get(values)
    : (values as Record<string, unknown>)[field.id];
  const bound = getOptionsBound(bounds, field.boundKey ?? field.id);

  const commitValue = (next: unknown) => {
    const patch = field.set
      ? field.set(next, values)
      : ({ [field.id]: next } as Partial<V>);
    onChange(patch, field);
  };
  const commitPatch = (patch: Partial<V>) => onChange(patch, field);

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
            ariaLabel={ariaLabel}
            title={title}
            value={current}
            options={opts}
            disabled={disabled}
            testId={field.testId}
            fitOptions={field.fitOptions}
            onChange={(next) => {
              const mapped = sentinel !== undefined && next === sentinel ? null : next;
              commitValue(mapped);
            }}
          />
        );
      }

      case 'number': {
        const numeric = typeof rawValue === 'number' ? rawValue : (bound?.default ?? 0);
        return (
          <QNumberInput
            ariaLabel={ariaLabel}
            title={title}
            value={numeric}
            min={bound?.min}
            max={bound?.max}
            step={field.step}
            precision={field.precision?.(numeric)}
            integer={field.integer}
            unit={field.unit}
            disabled={disabled}
            testId={field.testId}
            onChange={(next) => commitValue(next)}
          />
        );
      }

      case 'text': {
        const text = rawValue === null || rawValue === undefined ? '' : String(rawValue);
        return (
          <QInput
            ariaLabel={ariaLabel}
            title={title}
            placeholder={field.placeholder}
            value={text}
            disabled={disabled}
            testId={field.testId}
            onChange={(next) => commitValue(next)}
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
            ariaLabel={ariaLabel}
            title={title}
            value={current}
            options={opts}
            disabled={disabled}
            testId={field.testId}
            onChange={(next) => commitValue(next)}
          />
        );
      }

      case 'case': {
        const caseLabels = field.caseLabels ?? uiLabels.caseLabels;
        const glyph = (text: string) => <span className={inputStyles.caseGlyph}>{text}</span>;
        const opts: QSegmentedOption[] = [
          {
            value: 'as_written',
            label: caseLabels.asWritten,
            icon: glyph('Aa'),
            testId: field.testId ? `${field.testId}-as_written` : undefined,
          },
          {
            value: 'uppercase',
            label: caseLabels.uppercase,
            icon: glyph('AA'),
            testId: field.testId ? `${field.testId}-uppercase` : undefined,
          },
          {
            value: 'small_caps',
            label: caseLabels.smallCaps,
            icon: glyph('Aᴀ'),
            testId: field.testId ? `${field.testId}-small_caps` : undefined,
          },
        ];
        const current = rawValue === null || rawValue === undefined ? 'as_written' : String(rawValue);
        return (
          <QSegmentedControl
            ariaLabel={ariaLabel}
            title={title}
            value={current}
            options={opts}
            labels="hide"
            disabled={disabled}
            testId={field.testId}
            onChange={(next) => commitValue(next)}
          />
        );
      }

      case 'switch': {
        return (
          <QSwitch
            label={ariaLabel}
            hideLabel
            title={title}
            checked={Boolean(rawValue)}
            disabled={disabled}
            testId={field.testId}
            onChange={(next) => commitValue(next)}
          />
        );
      }

      case 'slider': {
        const numeric = typeof rawValue === 'number' ? rawValue : (bound?.default ?? 0);
        return (
          <QSlider
            label={ariaLabel}
            hideLabel
            title={title}
            value={numeric}
            min={bound?.min ?? 0}
            max={bound?.max ?? 100}
            step={field.step}
            displayValue={field.displayValue ? field.displayValue(numeric, values) : undefined}
            disabled={disabled}
            testId={field.testId}
            onChange={(next) => commitValue(next)}
          />
        );
      }

      case 'info':
        return (
          <p className={styles.optInfo} data-testid={field.testId}>
            {labelText}
          </p>
        );

      case 'button': {
        return (
          <QButton
            variant="secondary"
            size="sm"
            icon={field.buttonIcon}
            title={title}
            disabled={disabled}
            busy={field.buttonBusy?.(values) ?? false}
            held={field.buttonHeld?.(values) ?? false}
            testId={field.testId}
            onClick={() => field.onAction?.(values, dialog)}
          >
            {field.buttonLabel ?? labelText ?? field.id}
          </QButton>
        );
      }

      case 'chips': {
        const chips =
          typeof field.chips === 'function' ? field.chips(values) : (field.chips ?? []);
        return (
          <div
            className={styles.optChips}
            role="group"
            aria-labelledby={field.labelId}
            aria-label={field.labelId ? undefined : ariaLabel}
            data-q-slot="options-chips-field"
          >
            {chips.map((chip) => {
              const chipTitle =
                typeof chip.title === 'function' ? chip.title(values, disabled) : chip.title;
              const chipSwatch =
                typeof chip.swatch === 'function' ? chip.swatch(values) : chip.swatch;
              const chipLink = chip.part ? resolveLink(chip.part, chip.partTarget) : {};
              return (
                <div
                  key={chip.id}
                  {...chipLink}
                  className={
                    chipLink.className
                      ? `${styles.optChipWrap} ${chipLink.className}`
                      : styles.optChipWrap
                  }
                  data-part={chip.part}
                  onMouseMove={chip.part && onPartHover ? (event) => {
                    if (deliberatePointerMove(event)) onPartHover(chip.part!);
                  } : undefined}
                  onMouseLeave={chip.part && onPartHover ? () => onPartHover(null) : undefined}
                  onFocus={
                    onFieldFocus
                      ? (ev) => {
                          ev.stopPropagation();
                          onFieldFocus(field, chip.part, chip.view);
                        }
                      : undefined
                  }
                >
                  <QToggleChip
                    label={chip.label}
                    title={chipTitle}
                    pressed={!disabled && chip.pressed(values)}
                    swatch={chipSwatch}
                    disabled={disabled}
                    testId={chip.testId}
                    onChange={(on) => {
                      const patch = chip.onToggle(on, values);
                      if (patch) {
                        const targetField =
                          chip.view !== undefined ? { ...field, view: chip.view } : field;
                        onChange(patch, targetField);
                      }
                    }}
                  />
                </div>
              );
            })}
          </div>
        );
      }

      case 'custom': {
        return (
          field.render?.({
            values,
            disabled,
            onChange: commitPatch,
            linkAttrs: resolveLink,
            onPartHover,
          }) ?? null
        );
      }
    }
  };

  const parts = normalizeLinkParts(field.part);
  const primaryPart = parts[0];
  const rowLink = primaryPart ? resolveLink(primaryPart, field.partTarget) : {};

  const afterNode = field.after
    ? field.after({
        values,
        disabled,
        onChange: commitPatch,
        linkAttrs: resolveLink,
        onPartHover,
      })
    : null;

  const isNarrowControl =
    field.control === 'number' || field.control === 'switch' || field.control === 'button';
  const renderNotes = (notes: readonly OptionsNote[]) => {
    const placeBeside =
      field.notePlacement === 'beside' ||
      (field.notePlacement === undefined &&
        isNarrowControl &&
        notes.length === 1 &&
        !field.reserveNoteSlot);
    return field.reserveNoteSlot ? (
      <div className={styles.optReasonSlot}>
        {notes.map((n, idx) => (
          <QOptionsNote key={n.testId ?? idx} note={n} under />
        ))}
      </div>
    ) : notes.length > 0 ? (
      <>
        {notes.map((n, idx) => (
          <QOptionsNote key={n.testId ?? idx} note={n} under={!placeBeside} />
        ))}
      </>
    ) : null;
  };
  const notesNode = <HeldNotes notes={allNotes}>{renderNotes}</HeldNotes>;

  const info = field.control === 'info';
  const wide = Boolean(field.wide) || !labelText || info;
  const rowClassName = [
    styles.optRow,
    wide ? styles.optRowWide : '',
    rowLink.className ?? '',
  ]
    .filter(Boolean)
    .join(' ');

  const rowEl = (
    <div
      {...rowLink}
      className={rowClassName}
      data-field={field.id}
      data-part={parts.length > 0 ? parts.join(' ') : undefined}
      data-off={ownOff.disabled && !parentDisabled ? '' : undefined}
      data-linked={linkedFieldId === field.id ? '' : undefined}
      data-testid={field.rowTestId}
      onMouseMove={
        primaryPart && onPartHover && field.control !== 'chips'
          ? (event) => {
              if (deliberatePointerMove(event)) onPartHover(primaryPart);
            }
          : undefined
      }
      onMouseLeave={
        primaryPart && onPartHover ? () => onPartHover(null) : undefined
      }
      onFocus={
        onFieldFocus
          ? (ev) => {
              // Focus that moves inside the row, as back from a select's open list, does not
              // arrive at the field again.
              if (!ev.currentTarget.contains(ev.relatedTarget as Node | null)) onFieldFocus(field);
            }
          : undefined
      }
      onBlur={
        onFieldBlur
          ? (ev) => {
              if (!ev.currentTarget.contains(ev.relatedTarget as Node | null)) {
                onFieldBlur();
              }
            }
          : undefined
      }
    >
      {labelText && !info && (
        <span
          className={styles.optLabel}
          id={field.labelId}
          data-disabled={disabled ? '' : undefined}
        >
          {labelText}
        </span>
      )}
      <div className={styles.optControl}>
        {renderControl()}
        {afterNode}
        {notesNode}
      </div>
    </div>
  );

  const subFields = field.sub?.filter((sub) => !sub.show || sub.show(values)) ?? [];
  if (subFields.length === 0) return rowEl;

  const subOff = resolveOffState(field.subOff?.(values));
  const subDisabled = disabled || subOff.disabled;
  const groupName = field.subLabel ?? labelText ?? field.id;

  return (
    <div
      className={styles.optGroup}
      role="group"
      aria-label={groupName}
      data-group={field.id}
      data-off={subDisabled ? '' : undefined}
      data-testid={field.subTestId}
    >
      {rowEl}
      <div className={styles.optSubs} data-disabled={subDisabled ? '' : undefined}>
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
            onPartHover={onPartHover}
            onFieldFocus={onFieldFocus}
            onFieldBlur={onFieldBlur}
          />
        ))}
      </div>
      {!disabled && subOff.note && (
        <p className={styles.optGroupWhy}>
          <QOptionsNote note={subOff.note} />
        </p>
      )}
    </div>
  );
}
