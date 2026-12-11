import type { ReactNode } from 'react';
import type { QSelectOption } from '../QSelect';
import type { QSegmentedOption } from '../QToggles';

/** Structural numeric/integer contract bound (compatible with core `NumericBound` and `IntBound`). */
export interface OptionsBound {
  min: number;
  max: number;
  default: number;
}
export type OptionsBoundsMap<V> = Partial<Record<keyof V, OptionsBound>>;

export type OptionsControlKind =
  | 'select'
  | 'number'
  | 'text'
  | 'segment'
  | 'switch'
  | 'chips'
  | 'slider'
  | 'button'
  | 'custom';

export interface OptionsNote {
  text: string;
  tip?: string;
  tone?: 'muted' | 'warn';
  testId?: string;
}

export type OptionsOffResult = string | OptionsNote | boolean;

export interface OptionsLinkAttrs {
  className?: string;
  'data-link'?: string;
  'data-link-target'?: '' | undefined;
}

export type OptionsLinkResolver = (part: string, target?: boolean) => OptionsLinkAttrs;

export interface OptionsChipItem<V> {
  id: string;
  label: string;
  title?: string | ((values: V, disabled: boolean) => string | undefined);
  pressed: (values: V) => boolean;
  swatch?: string | null | ((values: V) => string | null | undefined);
  onToggle: (pressed: boolean, values: V) => void;
  part?: string;
  partTarget?: boolean;
  testId?: string;
}

export interface OptionsCustomRenderContext<V> {
  values: V;
  disabled: boolean;
  onChange: (patch: Partial<V>) => void;
  linkAttrs: (part?: string, target?: boolean) => OptionsLinkAttrs;
}

export interface OptionsFieldDef<V, K extends keyof V & string = keyof V & string> {
  id: K;
  label?: string;
  ariaLabel?: string;
  title?: string | ((values: V, disabled: boolean) => string | undefined);
  control: OptionsControlKind;
  /** Select or segmented options (static or derived from current values). */
  options?:
    | readonly QSelectOption[]
    | readonly QSegmentedOption[]
    | ((values: V) => readonly QSelectOption[] | readonly QSegmentedOption[]);
  /** Toggle chips for `control: 'chips'`. */
  chips?: readonly OptionsChipItem<V>[] | ((values: V) => readonly OptionsChipItem<V>[]);
  /** Accessible `id` placed on the field label for `aria-labelledby` groups. */
  labelId?: string;
  /** Numeric or slider UI step (`min` and `max` always come from `bounds[id]`). */
  step?: number;
  integer?: boolean;
  unit?: string;
  placeholder?: string;
  maxLength?: number;
  displayValue?: (value: number, values: V) => string;
  /** For `control: 'select'`, maps `null` / `undefined` spec values to this sentinel option value. */
  nullOptionValue?: string;
  /** For `control: 'button'`, button action handler. */
  onAction?: (values: V) => void;
  /** For `control: 'custom'`, custom renderer inside the field wrapper. */
  render?: (ctx: OptionsCustomRenderContext<V>) => ReactNode;
  /** Preview link key tied to this field. */
  part?: string;
  /** True when clicking the linked preview part focuses/scrolls to this field. */
  partTarget?: boolean;
  /** Dynamic visibility predicate. */
  show?: (values: V) => boolean;
  /** Disabled predicate: returns a reason string / `OptionsNote`, `true`, or `false`. */
  off?: (values: V) => OptionsOffResult;
  /** Inline note(s) shown beside or under the field (e.g. "Not in preview", warnings). */
  note?: (values: V) => OptionsNote | readonly OptionsNote[] | null;
  /** Placement of field notes: `'beside'` (adjacent grid cell) or `'below'` (under the control). */
  notePlacement?: 'beside' | 'below';
  /** Keeps the note slot height reserved even while empty so layout never jumps. */
  reserveNoteSlot?: boolean;
  /** Spans all columns in a multi-column grid section. */
  wide?: boolean;
  /** Sub-settings rendered inside a `QSubGroup` beneath this parent control. */
  sub?: readonly OptionsFieldDef<V>[];
  /** Heading label for the `sub` group. */
  subLabel?: string;
  /** Test id for the `sub` group. */
  subTestId?: string;
  /** Disables the entire `sub` group and states the reason once. */
  subOff?: (values: V) => OptionsOffResult;
  /** Primary control `data-testid`. */
  testId?: string;
}

export interface OptionsGroupDef<V> {
  kind: 'group';
  id: string;
  label: string;
  testId?: string;
  show?: (values: V) => boolean;
  /** Disables every field in the group and states the reason once. */
  off?: (values: V) => OptionsOffResult;
  fields: readonly OptionsFieldDef<V>[];
}

export type OptionsSheetItem<V> = OptionsFieldDef<V> | OptionsGroupDef<V>;

export interface OptionsSectionDef<V> {
  id: string;
  label: string;
  icon?: ReactNode;
  testId?: string;
  /** Layout for top-level fields in this section (`'grid'` 2-col or `'stack'` full-width). */
  layout?: 'grid' | 'stack';
  items: readonly OptionsSheetItem<V>[];
}

export function isOptionsGroup<V>(item: OptionsSheetItem<V>): item is OptionsGroupDef<V> {
  return 'kind' in item && item.kind === 'group';
}

export function resolveOffState(result: OptionsOffResult | undefined): {
  disabled: boolean;
  note: OptionsNote | null;
} {
  if (!result) return { disabled: false, note: null };
  if (result === true) return { disabled: true, note: null };
  if (typeof result === 'string') return { disabled: true, note: { text: result } };
  return { disabled: true, note: result };
}

export function normalizeNotes(
  raw: OptionsNote | readonly OptionsNote[] | null | undefined,
): readonly OptionsNote[] {
  if (!raw) return [];
  return Array.isArray(raw) ? raw : [raw as OptionsNote];
}
