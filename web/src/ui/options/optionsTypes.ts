import type { ReactNode } from 'react';
import type { QDialogActions, QDialogDirtyGuard, QDialogSize } from '../QOverlays';
import type { QSelectOption } from '../QSelect';
import type { QSegmentedOption } from '../QToggles';

/** Structural numeric/integer contract bound (compatible with core `NumericBound` and `IntBound`). */
export interface OptionsBound {
  min: number;
  max: number;
  default: number;
}

export function isOptionsBound(value: unknown): value is OptionsBound {
  return (
    typeof value === 'object' &&
    value !== null &&
    typeof (value as OptionsBound).min === 'number' &&
    typeof (value as OptionsBound).max === 'number' &&
    typeof (value as OptionsBound).default === 'number'
  );
}

/**
 * Map of contract bounds accepted by `QOptionsDialog` / `QOptionsSheet`.
 * Accepts both plain `Partial<Record<string, OptionsBound>>` and core `ContractBounds[slice]`
 * objects (which may also carry non-range scalars like `chapter_label_max_chars: number`).
 */
export type OptionsBoundsMap<B = Record<string, unknown>> = {
  readonly [K in keyof B]?: OptionsBound | B[K];
} & Record<string, unknown>;

export function getOptionsBound(
  bounds: OptionsBoundsMap | undefined,
  key: string,
): OptionsBound | undefined {
  if (!bounds) return undefined;
  const candidate = bounds[key];
  return isOptionsBound(candidate) ? candidate : undefined;
}

export type OptionsControlKind =
  | 'select'
  | 'number'
  | 'text'
  | 'segment'
  | 'case'
  | 'switch'
  | 'chips'
  | 'slider'
  | 'button'
  /** A neutral note across the whole row, its `label` the text. It holds no setting. */
  | 'info'
  | 'custom';

export interface OptionsNote {
  text: string;
  tip?: string;
  tone?: 'muted' | 'warn';
  testId?: string;
}

export type OptionsOffResult = string | OptionsNote | boolean;

export type OptionsLinkPart<TPart extends string = string> = TPart | readonly TPart[];

export function normalizeLinkParts<TPart extends string>(
  part: OptionsLinkPart<TPart> | undefined,
): readonly TPart[] {
  if (!part) return [];
  return Array.isArray(part) ? (part as readonly TPart[]) : [part as TPart];
}

export type OptionsViewResolver<V, TView extends string = string> =
  | TView
  | ((values: V, currentView: TView) => TView | null);

export interface OptionsLinkAttrs {
  className?: string;
  'data-link'?: string;
  'data-link-target'?: '' | undefined;
}

export type OptionsLinkResolver<TPart extends string = string> = (
  part: TPart,
  target?: boolean,
) => OptionsLinkAttrs;

export interface OptionsChipItem<
  V,
  TPart extends string = string,
  TView extends string = string,
> {
  id: string;
  label: string;
  title?: string | ((values: V, disabled: boolean) => string | undefined);
  pressed: (values: V) => boolean;
  swatch?: string | null | ((values: V) => string | null | undefined);
  onToggle: (pressed: boolean, values: V) => Partial<V> | void;
  part?: TPart;
  partTarget?: boolean;
  view?: OptionsViewResolver<V, TView>;
  testId?: string;
}

export interface OptionsCustomRenderContext<V, TPart extends string = string> {
  values: V;
  disabled: boolean;
  onChange: (patch: Partial<V>) => void;
  linkAttrs: (part?: TPart, target?: boolean) => OptionsLinkAttrs;
  onPartHover?: (part: TPart | null) => void;
}

export interface OptionsCaseLabels {
  asWritten: string;
  uppercase: string;
  smallCaps: string;
}

export interface OptionsFieldDef<
  V,
  TPart extends string = string,
  TView extends string = string,
> {
  id: string;
  label?: string | ((values: V) => string);
  ariaLabel?: string;
  title?: string | ((values: V, disabled: boolean) => string | undefined);
  control: OptionsControlKind;
  /** Key in `bounds` for numeric/slider controls (defaults to `id`). */
  boundKey?: string;
  /** Custom value getter for nested DTO fields (defaults to `values[id]`). */
  get?: (values: V) => unknown;
  /** Custom patch builder for nested DTO fields (defaults to `{ [id]: next }`). */
  set?: (next: unknown, values: V) => Partial<V>;
  /** Select or segmented options (static or derived from current values). */
  options?:
    | readonly QSelectOption[]
    | readonly QSegmentedOption[]
    | ((values: V) => readonly QSelectOption[] | readonly QSegmentedOption[]);
  /** Localized labels for `control: 'case'` (`Aa / AA / Aᴀ`). */
  caseLabels?: OptionsCaseLabels;
  /** Toggle chips for `control: 'chips'`. */
  chips?:
    | readonly OptionsChipItem<V, TPart, TView>[]
    | ((values: V) => readonly OptionsChipItem<V, TPart, TView>[]);
  /** Accessible `id` placed on the field label for `aria-labelledby` groups. */
  labelId?: string;
  /** Numeric or slider UI step (`min` and `max` always come from `bounds[boundKey ?? id]`). */
  step?: number;
  /** Fraction digits for the current number, independent of the arrow step. */
  precision?: (value: number) => number;
  integer?: boolean;
  unit?: string;
  placeholder?: string;
  displayValue?: (value: number, values: V) => string;
  /** For `control: 'select'`, maps `null` / `undefined` spec values to this sentinel option value. */
  nullOptionValue?: string;
  /** For `control: 'select'`, reserve the widest option's width, so a pick never resizes the field. */
  fitOptions?: boolean;
  /** For `control: 'button'`, visible text inside the button (defaults to `label ?? id`). */
  buttonLabel?: string;
  /** For `control: 'button'`, optional leading icon. */
  buttonIcon?: ReactNode;
  /** For `control: 'button'`, true while the row's own long command runs: the button shows a spinner. */
  buttonBusy?: (values: V) => boolean;
  /** For `control: 'button'`, true while another mutation runs: unavailable, at full contrast. */
  buttonHeld?: (values: V) => boolean;
  /**
   * For `control: 'button'`, button action handler. `dialog` is the options dialog's own actions:
   * an action that leaves the dialog goes through `dialog.requestGuard` (or `requestCloseAnd`), so
   * it asks before discarding unsaved edits the same way Close does.
   */
  onAction?: (values: V, dialog: QDialogActions) => void;
  /** For `control: 'custom'`, custom renderer inside the control cell. */
  render?: (ctx: OptionsCustomRenderContext<V, TPart>) => ReactNode;
  /** Optional inline accessory placed immediately after the control (e.g. DPI badge or shortcut). */
  after?: (ctx: OptionsCustomRenderContext<V, TPart>) => ReactNode;
  /** Preview link part(s) tied to this field. */
  part?: OptionsLinkPart<TPart>;
  /** True when clicking the linked preview part focuses/scrolls to this field first. */
  partTarget?: boolean;
  /** Preview view to show when this field is focused or changed (overrides section view). */
  view?: OptionsViewResolver<V, TView>;
  /** Dynamic visibility predicate. */
  show?: (values: V) => boolean;
  /** Disabled predicate: returns a reason string / `OptionsNote`, `true`, or `false`. */
  off?: (values: V) => OptionsOffResult;
  /** Inline note(s) shown beside or under the field (e.g. "Not in preview", warnings). */
  note?: (values: V) => OptionsNote | readonly OptionsNote[] | null;
  /** Placement of field notes: `'beside'` (adjacent to narrow control) or `'below'` (under control). */
  notePlacement?: 'beside' | 'below';
  /** Keeps the note slot height reserved even while empty so layout never jumps. */
  reserveNoteSlot?: boolean;
  /** Stacks the label above the control for multi-row controls (chips, swatches). */
  wide?: boolean;
  /** Sub-settings rendered on an indented thread beneath this parent control. */
  sub?: readonly OptionsFieldDef<V, TPart, TView>[];
  /** Heading label for the `sub` group (`aria-label`). */
  subLabel?: string;
  /** Test id for the `sub` group. */
  subTestId?: string;
  /** Disables the entire `sub` group and states the reason once (or `true` for silent dim). */
  subOff?: (values: V) => OptionsOffResult;
  /** Primary control `data-testid`. */
  testId?: string;
  /** Optional `data-testid` on the outer row wrapper. */
  rowTestId?: string;
}

export interface OptionsGroupDef<
  V,
  TPart extends string = string,
  TView extends string = string,
> {
  kind: 'group';
  id: string;
  label: string;
  testId?: string;
  show?: (values: V) => boolean;
  /** Disables every field in the group and states the reason once (or `true` for silent dim). */
  off?: (values: V) => OptionsOffResult;
  fields: readonly OptionsFieldDef<V, TPart, TView>[];
}

export type OptionsSheetItem<
  V,
  TPart extends string = string,
  TView extends string = string,
> = OptionsFieldDef<V, TPart, TView> | OptionsGroupDef<V, TPart, TView>;

export interface OptionsSectionDef<
  V,
  TPart extends string = string,
  TView extends string = string,
> {
  id: string;
  label: string;
  icon?: ReactNode;
  testId?: string;
  /** Test id for this section's rail button (defaults to `options-section-${id}`). */
  railTestId?: string;
  /** Preview view to activate when this section is selected or a field inside it changes. */
  view?: OptionsViewResolver<V, TView>;
  /** Dynamic visibility predicate for the whole section. */
  show?: (values: V) => boolean;
  items: readonly OptionsSheetItem<V, TPart, TView>[];
  /** Optional content rendered at the bottom of the section sheet. */
  after?: (values: V) => ReactNode;
  /** Puts this section's settings back to their defaults from the footer's reset button. */
  reset?: OptionsSectionReset;
}

/** One section's reset: the footer shows it while the section is active. */
export interface OptionsSectionReset {
  /** Disabled while every setting of the section is at its default (owner decision: no per-row changed dots). */
  atDefaults: boolean;
  onReset: () => void | Promise<void>;
}

export interface OptionsPreviewViewDef<TView extends string = string> {
  id: TView;
  label: string;
  icon?: ReactNode;
  testId?: string;
}

export interface OptionsPreviewPartAttrs<TPart extends string = string> {
  'data-part': TPart;
  /** Absent when the dialog has no field for the part: it is drawn, but leads nowhere. */
  'data-link'?: TPart;
  'data-linked'?: '';
  onClick?: () => void;
}

export interface OptionsPreviewRenderContext<
  V,
  TPart extends string = string,
  TView extends string = string,
> {
  view: TView;
  /** The settings section in view, independent of the selected drawing. */
  sectionId: string;
  values: V;
  /** Measured content box of the preview figure in CSS pixels. */
  box: { w: number; h: number };
  phone: boolean;
  activePart: TPart | null;
  isLinked: (part: TPart | readonly TPart[]) => boolean;
  onPartClick: (part: TPart) => void;
  /**
   * The click for a part that leads to a field in this dialog, or undefined when none does. A
   * drawing shared between dialogs passes it as the part's `onClick`, so a part only looks
   * clickable where clicking it goes somewhere.
   */
  partClick: (part: TPart) => (() => void) | undefined;
  linkPartProps: (part: TPart) => OptionsPreviewPartAttrs<TPart>;
}

export interface OptionsPreviewRenderResult {
  figure: ReactNode;
  tools?: ReactNode;
  phoneTools?: ReactNode;
  caption?: ReactNode;
  /** Active note(s) true only for the current settings; stays visible on phone. */
  note?: ReactNode;
  legend?: ReactNode;
  notToScale?: boolean;
  notToScaleLabel?: string;
  notToScaleTip?: string;
  notToScaleTestId?: string;
  below?: ReactNode;
  /**
   * The figure is a list longer than the stage, such as one row per signature: the stage scrolls
   * it under a scroll cue, and a portrait phone gives it a taller stage.
   */
  scroll?: boolean;
  /** With `scroll`, what stays above the list as it scrolls, such as the key to its rows. */
  head?: ReactNode;
}

export type OptionsPreviewViewChangeReason = 'manual' | 'follow';

export interface OptionsPreviewConfig<
  V,
  TPart extends string = string,
  TView extends string = string,
> {
  ariaLabel: string;
  views:
    | readonly OptionsPreviewViewDef<TView>[]
    | ((values: V) => readonly OptionsPreviewViewDef<TView>[]);
  viewSwitchAriaLabel?: string;
  viewSwitchTestId?: string;
  testId?: string;
  stageTestId?: string;
  /** True while an async preview or typography reply is in flight (400ms delayed corner spinner). */
  pending?: boolean;
  pendingLabel?: string;
  /** Optional resolver returning another view id to outline when a hovered part prints elsewhere. */
  offViewForPart?: (part: TPart, currentView: TView, values: V) => TView | null;
  /** Lets the preview stage take its natural content height on phone (e.g. Split volume bar). */
  low?: boolean;
  /** Controlled active view id (optional; defaults to internal `useOptionsState`). */
  view?: TView;
  /** Called whenever the active view changes (`'manual'` on user tab click, `'follow'` on section/field focus or change). */
  onViewChange?: (view: TView, reason: OptionsPreviewViewChangeReason) => void;
  /** Optional external active link part merged ahead of sheet hover/focus (e.g. pinned footer controls). */
  activePartOverride?: TPart | null;
  render: (
    ctx: OptionsPreviewRenderContext<V, TPart, TView>,
  ) => OptionsPreviewRenderResult;
}

export interface OptionsSubjectItem {
  id?: string;
  label?: ReactNode;
  tip?: string;
  ariaLabel?: string;
  meta?: ReactNode;
  group?: string;
  off?: boolean;
  indented?: boolean;
  testId?: string;
  /** Non-selectable custom row rendered inline in physical order (outside ARIA listbox ownership). */
  customRow?: ReactNode;
  /** Optional decorative sibling rendered immediately after this option (e.g. chapter gap, insert mark). */
  afterRow?: ReactNode;
}

export interface OptionsSubjectsConfig<V> {
  label: string;
  items: (values: V) => readonly OptionsSubjectItem[];
  activeId: string | null;
  onSelect: (id: string) => void;
  top?: ReactNode;
  bottom?: ReactNode;
  head?: ReactNode;
  tabsLabel?: string;
  listTestId?: string;
  /** Optional phone-only rail replacement (e.g. picker bar + modal QSheet for long subject lists). */
  phoneRail?: ReactNode;
}

/** How the footer shows the active section's reset; the section owns what it resets. */
export interface OptionsResetConfig {
  /** The button label for the active section's label. */
  label: (sectionLabel: string) => string;
  /**
   * The label on a phone, where the section name already heads the sheet and the full label
   * would wrap the footer. The full label stays the button's accessible name.
   */
  compactLabel?: string;
  icon?: ReactNode;
  testId?: string;
  title?: string;
}

export interface OptionsFooterConfig {
  reset?: OptionsResetConfig;
  closeLabel?: string;
  closeAriaLabel?: string;
  closeTestId?: string;
  start?: ReactNode;
  end?: (actions: QDialogActions) => ReactNode;
}

export interface OptionsDialogLabels {
  showPreview: string;
  hidePreview: string;
  previewToggleTestId?: string;
}

export interface OptionsDialogConfig<
  V,
  TPart extends string = string,
  TView extends string = string,
> {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  /** Hidden while a dialog it handed off to is open; keeps its section, view, and scroll. */
  suspended?: boolean;
  title: string;
  description?: string;
  size?: QDialogSize;
  /**
   * `compact`: one size whatever section is open (800 x 560, smaller only when the window is);
   * a long section scrolls inside. Without it a dialog below `xl` takes its content's height.
   */
  fixedSize?: 'compact';
  testId?: string;
  sections: readonly OptionsSectionDef<V, TPart, TView>[];
  values: V;
  bounds?: OptionsBoundsMap;
  onChange: (patch: Partial<V>) => void;
  preview?: OptionsPreviewConfig<V, TPart, TView>;
  subjects?: OptionsSubjectsConfig<V>;
  footer?: OptionsFooterConfig;
  labels?: OptionsDialogLabels;
  dismissDisabled?: boolean;
  dirtyGuard?: QDialogDirtyGuard;
  /** Optional floating content anchored inside the dialog body (e.g. Book Pages Add popover). */
  float?: ReactNode;
  /** Keep live notices below the scroller so they cannot push a field out from under the pointer. */
  sideNotice?: ReactNode;
  /** Optional content rendered immediately after the preview stage (e.g. phone readout strip). */
  stageAfter?: ReactNode;
  /** Optional `data-testid` placed on the dialog body wrapper. */
  workspaceTestId?: string;
  /** Marks the dialog workspace `aria-busy` while an async batch mutation runs. */
  ariaBusy?: boolean;
  /** Initial section id when opening the dialog. */
  initialSectionId?: string;
  /**
   * The view an opening shows in place of its section's own, unless the revealed field asks for
   * its own view.
   */
  initialView?: TView;
  /** Controlled active section id (optional; defaults to internal `useOptionsState`). */
  sectionId?: string;
  /** Called whenever the active section changes. */
  onSectionChange?: (id: string) => void;
  /** Optional CSS selector (e.g. from Command Palette spotlight) whose owning section should open. */
  revealSelector?: string | null;
  /**
   * Called right before switching sections or closing so callers can flush buffered text drafts.
   * Returning `false` (or a Promise resolving to `false`) aborts closing so drafts are not dropped.
   */
  onFlushDrafts?: () => void | boolean | Promise<void | boolean>;
}

export function isOptionsGroup<V, TPart extends string = string, TView extends string = string>(
  item: OptionsSheetItem<V, TPart, TView>,
): item is OptionsGroupDef<V, TPart, TView> {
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
