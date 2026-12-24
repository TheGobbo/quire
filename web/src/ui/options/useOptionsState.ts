import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { useMediaQuery } from '../useMediaQuery';
import {
  isOptionsGroup,
  normalizeLinkParts,
  type OptionsFieldDef,
  type OptionsPreviewConfig,
  type OptionsPreviewViewChangeReason,
  type OptionsSectionDef,
  type OptionsViewResolver,
} from './optionsTypes';

const LANDSCAPE_PHONE_QUERY = '(max-width: 900px) and (max-height: 500px)';

export interface FieldWalkEntry<V, TPart extends string, TView extends string> {
  field: OptionsFieldDef<V, TPart, TView>;
  section: OptionsSectionDef<V, TPart, TView>;
  parent: OptionsFieldDef<V, TPart, TView> | null;
}

/** Walks every field (including grouped and `sub` fields) across `sections` in document order. */
export function walkSectionFields<V, TPart extends string, TView extends string>(
  sections: readonly OptionsSectionDef<V, TPart, TView>[],
  visit: (entry: FieldWalkEntry<V, TPart, TView>) => void,
): void {
  const walkList = (
    list: readonly OptionsFieldDef<V, TPart, TView>[],
    section: OptionsSectionDef<V, TPart, TView>,
    parent: OptionsFieldDef<V, TPart, TView> | null,
  ) => {
    for (const field of list) {
      visit({ field, section, parent });
      if (field.sub) walkList(field.sub, section, field);
    }
  };

  for (const section of sections) {
    for (const item of section.items) {
      if (isOptionsGroup(item)) {
        walkList(item.fields, section, null);
      } else {
        walkList([item], section, null);
      }
    }
  }
}

/** Returns the first field matching `predicate` together with its owning section. */
export function findFieldOwner<V, TPart extends string, TView extends string>(
  sections: readonly OptionsSectionDef<V, TPart, TView>[],
  predicate: (entry: FieldWalkEntry<V, TPart, TView>) => boolean,
): FieldWalkEntry<V, TPart, TView> | null {
  let hit: FieldWalkEntry<V, TPart, TView> | null = null;
  walkSectionFields(sections, (entry) => {
    if (!hit && predicate(entry)) hit = entry;
  });
  return hit;
}

export interface ShownFieldWalkEntry<V, TPart extends string, TView extends string>
  extends FieldWalkEntry<V, TPart, TView> {
  /** True when the sheet renders this field: its section, group, every ancestor and itself show. */
  shown: boolean;
  /** The nearest ancestor field the sheet renders, or `null` at the top of a section or group. */
  shownAncestor: FieldWalkEntry<V, TPart, TView> | null;
}

/**
 * Walks every field like `walkSectionFields`, telling for each one whether the sheet renders it
 * for `values`. A field inside a hidden section, group, or parent field is not shown, whatever its
 * own `show` says, because the sheet never reaches it.
 */
export function walkShownFields<V, TPart extends string, TView extends string>(
  sections: readonly OptionsSectionDef<V, TPart, TView>[],
  values: V,
  visit: (entry: ShownFieldWalkEntry<V, TPart, TView>) => void,
): void {
  const isShown = (item: { show?: (values: V) => boolean }) => !item.show || item.show(values);
  const walkList = (
    list: readonly OptionsFieldDef<V, TPart, TView>[],
    section: OptionsSectionDef<V, TPart, TView>,
    parent: OptionsFieldDef<V, TPart, TView> | null,
    parentShown: boolean,
    shownAncestor: FieldWalkEntry<V, TPart, TView> | null,
  ) => {
    for (const field of list) {
      const entry = { field, section, parent };
      const shown = parentShown && isShown(field);
      visit({ ...entry, shown, shownAncestor });
      if (field.sub) walkList(field.sub, section, field, shown, shown ? entry : shownAncestor);
    }
  };

  for (const section of sections) {
    const sectionShown = isShown(section);
    for (const item of section.items) {
      if (isOptionsGroup(item)) {
        walkList(item.fields, section, null, sectionShown && isShown(item), null);
      } else {
        walkList([item], section, null, sectionShown, null);
      }
    }
  }
}

/** True when `field` or one of its chips is linked to preview part `part`. */
function fieldOwnsPart<V, TPart extends string, TView extends string>(
  field: OptionsFieldDef<V, TPart, TView>,
  values: V,
  part: TPart,
): boolean {
  if (normalizeLinkParts(field.part).includes(part)) return true;
  if (!field.chips) return false;
  const chips = typeof field.chips === 'function' ? field.chips(values) : field.chips;
  return chips.some((c) => c.part === part);
}

/**
 * The shown field a click on preview part `part` leads to: the first shown `partTarget` owner,
 * else the first shown owner, else the nearest shown ancestor of a hidden owner. `null` only when
 * no owner and no ancestor of one is shown, so a part with a field always reaches a rendered row.
 */
export function findPartOwner<V, TPart extends string, TView extends string>(
  sections: readonly OptionsSectionDef<V, TPart, TView>[],
  values: V,
  part: TPart,
): FieldWalkEntry<V, TPart, TView> | null {
  let target: FieldWalkEntry<V, TPart, TView> | null = null;
  let owner: FieldWalkEntry<V, TPart, TView> | null = null;
  let ancestor: FieldWalkEntry<V, TPart, TView> | null = null;
  walkShownFields(sections, values, ({ shown, shownAncestor, ...entry }) => {
    if (!fieldOwnsPart(entry.field, values, part)) return;
    if (shown && entry.field.partTarget) target ??= entry;
    else if (shown) owner ??= entry;
    else ancestor ??= shownAncestor;
  });
  return target ?? owner ?? ancestor;
}

/** Extracts a `data-testid` value from a simple attribute selector such as `[data-testid="foo"]`. */
export function extractTestIdFromSelector(selector: string | null | undefined): string | null {
  if (!selector) return null;
  const m = /\[data-testid=['"]?([^'"\]]+)['"]?\]/.exec(selector);
  return m ? m[1] : null;
}

export interface SelectorOwnerMatch<V, TPart extends string, TView extends string> {
  section: OptionsSectionDef<V, TPart, TView>;
  field: OptionsFieldDef<V, TPart, TView>;
  chipView?: OptionsViewResolver<V, TView>;
}

/** Finds the visible section and field (or chip) matching `selector`. */
export function findOwnerForSelector<V, TPart extends string, TView extends string>(
  sections: readonly OptionsSectionDef<V, TPart, TView>[],
  values: V,
  selector: string | null | undefined,
): SelectorOwnerMatch<V, TPart, TView> | null {
  const testId = extractTestIdFromSelector(selector);
  const fieldId = selector?.match(/\[data-field="([^"]+)"\]/)?.[1];
  if (!testId && !fieldId) return null;
  // `chipView` is `undefined` for a matching field and the chip's view for a matching chip.
  const match = (
    field: OptionsFieldDef<V, TPart, TView>,
  ): { chipView?: OptionsViewResolver<V, TView> } | null => {
    if (!testId) return field.id === fieldId ? {} : null;
    if (field.testId === testId || field.rowTestId === testId || field.subTestId === testId) {
      return {};
    }
    if (field.control === 'case' && field.testId && testId.startsWith(`${field.testId}-`)) {
      return {};
    }
    if (field.chips) {
      const chips = typeof field.chips === 'function' ? field.chips(values) : field.chips;
      const chip = chips.find((c) => c.testId === testId);
      if (chip) return { chipView: chip.view };
    }
    if (field.options) {
      const opts = typeof field.options === 'function' ? field.options(values) : field.options;
      if (opts.some((o) => 'testId' in o && o.testId === testId)) return {};
    }
    return null;
  };
  // A hidden match still names its section (a spotlight opens the section that holds the setting),
  // through its nearest shown ancestor when it has one.
  let shownHit: SelectorOwnerMatch<V, TPart, TView> | null = null;
  let hiddenHit: SelectorOwnerMatch<V, TPart, TView> | null = null;
  walkShownFields(sections, values, ({ field, section, shown, shownAncestor }) => {
    if (shownHit) return;
    const m = match(field);
    if (!m) return;
    if (shown) shownHit = { section, field, chipView: m.chipView };
    else if (!hiddenHit && section.show?.(values) !== false) {
      hiddenHit = shownAncestor
        ? { section, field: shownAncestor.field }
        : { section, field, chipView: m.chipView };
    }
  });
  return shownHit ?? hiddenHit;
}

/** Finds the visible section that contains a field or chip matching `selector`. */
export function findSectionForSelector<V, TPart extends string, TView extends string>(
  sections: readonly OptionsSectionDef<V, TPart, TView>[],
  values: V,
  selector: string | null | undefined,
): OptionsSectionDef<V, TPart, TView> | null {
  return findOwnerForSelector(sections, values, selector)?.section ?? null;
}

/** Resolves the preview view requested by a field or section, clamped to available views. */
export function resolveTargetView<V, TPart extends string, TView extends string>(
  values: V,
  currentView: TView | null,
  section: OptionsSectionDef<V, TPart, TView> | undefined,
  field: OptionsFieldDef<V, TPart, TView> | null | undefined,
  availableViews: readonly TView[],
): TView | null {
  const resolve = (resolver: OptionsViewResolver<V, TView> | undefined, from: TView) => {
    const view = typeof resolver === 'function' ? resolver(values, from) : resolver;
    return view && availableViews.includes(view) ? view : null;
  };
  const first = availableViews[0];
  if (!first) return null;
  if (currentView !== null) return resolve(field?.view ?? section?.view, currentView);
  // A new spotlight has no chosen view to preserve. Start on the section's own drawing.
  const initial = resolve(section?.view, first) ?? first;
  return resolve(field?.view, initial) ?? initial;
}

export interface UseOptionsStateOptions<V, TPart extends string, TView extends string> {
  open: boolean;
  sections: readonly OptionsSectionDef<V, TPart, TView>[];
  values: V;
  preview?: OptionsPreviewConfig<V, TPart, TView>;
  initialSectionId?: string;
  initialView?: TView;
  controlledSectionId?: string;
  onSectionChange?: (id: string) => void;
  revealSelector?: string | null;
  onChange: (patch: Partial<V>) => void;
  onFlushDrafts?: () => void | boolean | Promise<void | boolean>;
}

export interface OptionsState<V, TPart extends string, TView extends string> {
  visibleSections: readonly OptionsSectionDef<V, TPart, TView>[];
  activeSection: OptionsSectionDef<V, TPart, TView>;
  sectionId: string;
  selectSection: (id: string) => void;
  availableViews: readonly { id: TView; label: string; icon?: React.ReactNode; testId?: string }[];
  activeView: TView;
  setActiveView: (view: TView) => void;
  activePart: TPart | null;
  hoveredPart: TPart | null;
  focusedPart: TPart | null;
  setHoveredPart: (part: TPart | null) => void;
  setFocusedPart: (part: TPart | null) => void;
  handleFieldFocus: (
    field: OptionsFieldDef<V, TPart, TView>,
    section: OptionsSectionDef<V, TPart, TView>,
    partOverride?: TPart,
    viewOverride?: OptionsViewResolver<V, TView>,
  ) => void;
  handleFieldChange: (
    patch: Partial<V>,
    field: OptionsFieldDef<V, TPart, TView>,
    section: OptionsSectionDef<V, TPart, TView>,
  ) => void;
  /** Switches to the section owning `part` and returns a target field id to scroll/focus. */
  locatePartOwner: (part: TPart) => { sectionId: string; fieldId: string } | null;
  /** True on a landscape phone, where the stage starts folded and its bar must render. */
  landscapePhone: boolean;
  folded: boolean;
  toggleFolded: () => void;
}

/**
 * Shared state controller for `QOptionsDialog`: active section, view following (section switch,
 * focus, and change move the preview; hover never does), linked preview part (`Linked part`
 * dimensions), reveal-by-selector (Command Palette spotlight), and phone preview folding.
 */
export function useOptionsState<V, TPart extends string = string, TView extends string = string>({
  open,
  sections,
  values,
  preview,
  initialSectionId,
  initialView,
  controlledSectionId,
  onSectionChange,
  revealSelector,
  onChange,
  onFlushDrafts,
}: UseOptionsStateOptions<V, TPart, TView>): OptionsState<V, TPart, TView> {
  const landscapePhone = useMediaQuery(LANDSCAPE_PHONE_QUERY);
  const visibleSections = useMemo(
    () => sections.filter((s) => !s.show || s.show(values)),
    [sections, values],
  );
  const fallbackSection = visibleSections[0] ?? sections[0];

  const availableViews = useMemo(() => {
    if (!preview) return [] as const;
    return typeof preview.views === 'function' ? preview.views(values) : preview.views;
  }, [preview, values]);
  const availableViewIds = useMemo(() => availableViews.map((v) => v.id), [availableViews]);

  const computeInitialSectionId = useCallback((): string => {
    const revealed = findSectionForSelector(sections, values, revealSelector);
    if (revealed) return revealed.id;
    if (initialSectionId && visibleSections.some((s) => s.id === initialSectionId)) {
      return initialSectionId;
    }
    return fallbackSection.id;
  }, [sections, values, revealSelector, initialSectionId, visibleSections, fallbackSection.id]);

  const [sectionIdState, setSectionIdState] = useState<string>(computeInitialSectionId);
  const effectiveSectionId = controlledSectionId ?? sectionIdState;
  const activeSection =
    visibleSections.find((s) => s.id === effectiveSectionId) ?? fallbackSection;
  const sectionId = activeSection.id;

  const updateSectionId = useCallback(
    (nextId: string) => {
      if (controlledSectionId === undefined) setSectionIdState(nextId);
      onSectionChange?.(nextId);
    },
    [controlledSectionId, onSectionChange],
  );

  const computeInitialView = useCallback(
    (sec: OptionsSectionDef<V, TPart, TView>): TView => {
      const first = availableViewIds[0] ?? ('' as TView);
      const revealed = findOwnerForSelector(sections, values, revealSelector);
      const revealField =
        revealed && revealed.section.id === sec.id
          ? revealed.chipView !== undefined
            ? { ...revealed.field, view: revealed.chipView }
            : revealed.field
          : null;
      if (!revealField && initialView !== undefined && availableViewIds.includes(initialView)) {
        return initialView;
      }
      return resolveTargetView(values, null, sec, revealField, availableViewIds) ?? first;
    },
    [availableViewIds, sections, values, revealSelector, initialView],
  );

  const [viewState, setViewState] = useState<TView>(() => computeInitialView(activeSection));
  const controlledView = preview?.view;
  const onPreviewViewChange = preview?.onViewChange;
  const rawActiveView = controlledView ?? viewState;
  const activeView = availableViewIds.includes(rawActiveView)
    ? rawActiveView
    : (availableViewIds[0] ?? rawActiveView);

  const updateView = useCallback(
    (nextView: TView, reason: OptionsPreviewViewChangeReason = 'manual') => {
      if (controlledView === undefined) setViewState(nextView);
      onPreviewViewChange?.(nextView, reason);
    },
    [controlledView, onPreviewViewChange],
  );

  const setActiveView = useCallback(
    (nextView: TView) => {
      updateView(nextView, 'manual');
    },
    [updateView],
  );

  const [hoveredPart, setHoveredPart] = useState<TPart | null>(null);
  const [focusedPart, setFocusedPart] = useState<TPart | null>(null);
  // The last press: a mouse press and where it landed, or a key, touch or pen, which have no hover.
  const lastPress = useRef<{ mouse: boolean; target: EventTarget | null }>({ mouse: false, target: null });
  useEffect(() => {
    if (!open) return;
    const onPointerDown = (ev: PointerEvent) => {
      lastPress.current = { mouse: ev.pointerType === 'mouse', target: ev.target };
    };
    const onKeyDown = () => {
      lastPress.current = { mouse: false, target: null };
    };
    // On the window (capture), so a click in a list that opens outside the dialog counts too.
    window.addEventListener('pointerdown', onPointerDown, true);
    window.addEventListener('keydown', onKeyDown, true);
    return () => {
      window.removeEventListener('pointerdown', onPointerDown, true);
      window.removeEventListener('keydown', onKeyDown, true);
    };
  }, [open]);
  /**
   * True when the last press was a mouse press that landed outside this field's row. A select's
   * open list sits inside the row in the DOM but floats away from it, so a press there counts
   * as outside.
   */
  const pressedOutside = useCallback((fieldId: string) => {
    const { mouse, target } = lastPress.current;
    if (!mouse) return false;
    if (!(target instanceof Element) || target.closest('[role="listbox"]')) return true;
    return target.closest('[data-field]')?.getAttribute('data-field') !== fieldId;
  }, []);
  const [foldedOverride, setFoldedOverride] = useState<boolean | null>(null);
  const [prevOpen, setPrevOpen] = useState(open);
  const [prevReveal, setPrevReveal] = useState(revealSelector);

  const openedNow = open && !prevOpen;
  const revealChanged = open && Boolean(revealSelector) && revealSelector !== prevReveal;
  if (open !== prevOpen) setPrevOpen(open);
  if (revealSelector !== prevReveal) setPrevReveal(revealSelector);

  if (openedNow || revealChanged) {
    const revealed = findOwnerForSelector(sections, values, revealSelector);
    const targetSecId = revealed ? revealed.section.id : computeInitialSectionId();
    const targetSec = visibleSections.find((s) => s.id === targetSecId) ?? fallbackSection;
    if (controlledSectionId === undefined && targetSec.id !== sectionIdState) {
      setSectionIdState(targetSec.id);
    }
    if (controlledView === undefined && availableViewIds.length > 0) {
      const nextView = computeInitialView(targetSec);
      if (nextView !== viewState) setViewState(nextView);
    }
    if (hoveredPart !== null) setHoveredPart(null);
    if (focusedPart !== null) setFocusedPart(null);
    if (openedNow && foldedOverride !== null) setFoldedOverride(null);
  }

  const selectSection = useCallback(
    (id: string) => {
      if (id === sectionId) return;
      void onFlushDrafts?.();
      const target = visibleSections.find((s) => s.id === id);
      if (!target) return;
      updateSectionId(target.id);
      setHoveredPart(null);
      setFocusedPart(null);
      const nextView = resolveTargetView(values, activeView, target, null, availableViewIds);
      if (nextView && nextView !== activeView) updateView(nextView, 'follow');
    },
    [sectionId, onFlushDrafts, visibleSections, updateSectionId, values, activeView, availableViewIds, updateView],
  );

  const followFieldView = useCallback(
    (
      field: OptionsFieldDef<V, TPart, TView>,
      section: OptionsSectionDef<V, TPart, TView>,
    ) => {
      const nextView = resolveTargetView(values, activeView, section, field, availableViewIds);
      if (nextView && nextView !== activeView) updateView(nextView, 'follow');
    },
    [values, activeView, availableViewIds, updateView],
  );

  const handleFieldFocus = useCallback(
    (
      field: OptionsFieldDef<V, TPart, TView>,
      section: OptionsSectionDef<V, TPart, TView>,
      partOverride?: TPart,
      viewOverride?: OptionsViewResolver<V, TView>,
    ) => {
      const parts = normalizeLinkParts(field.part);
      // A mouse links a part by hover alone, so the mark ends when the pointer leaves. Focus
      // that follows a mouse press links nothing, nor ends a link a preview part's press made.
      if (!lastPress.current.mouse) {
        setHoveredPart(null);
        setFocusedPart((prev) => {
          if (partOverride !== undefined) return partOverride;
          if (prev && parts.includes(prev)) return prev;
          return parts[0] ?? null;
        });
      }
      if (viewOverride !== undefined) {
        followFieldView({ ...field, view: viewOverride }, section);
      } else {
        followFieldView(field, section);
      }
    },
    [followFieldView],
  );

  const handleFieldChange = useCallback(
    (
      patch: Partial<V>,
      field: OptionsFieldDef<V, TPart, TView>,
      section: OptionsSectionDef<V, TPart, TView>,
    ) => {
      // After a mouse change the part stays linked only while the pointer is over the row, so a
      // newly enabled fold mark is still easy to find and leaving the row unlinks it. A choice made
      // in a list that opens outside the row leaves the pointer elsewhere.
      const press = lastPress.current;
      if (press.mouse) {
        // The link stays with hover, on the part under the pointer (a chip carries its own), and
        // a link left by focus or a preview part's press ends.
        const pressed = press.target instanceof Element ? press.target : null;
        const chipPart = pressed?.closest('[data-part]')?.getAttribute('data-part') as TPart | undefined;
        setHoveredPart(pressedOutside(field.id) ? null : chipPart ?? normalizeLinkParts(field.part)[0] ?? null);
        setFocusedPart(null);
      } else if (field.control !== 'switch' && field.control !== 'chips' && field.control !== 'button') {
        // Keys and touch have no hover. Switches, chips and buttons keep their link with focus;
        // steppers and discrete choices can commit without a native input event, so drop it here.
        setHoveredPart(null);
        setFocusedPart(null);
      }
      onChange(patch);
      const nextValues = { ...values, ...patch };
      const nextView = resolveTargetView(nextValues, activeView, section, field, availableViewIds);
      if (nextView && nextView !== activeView) updateView(nextView, 'follow');
    },
    [onChange, values, activeView, availableViewIds, updateView, pressedOutside],
  );

  const locatePartOwner = useCallback(
    (part: TPart): { sectionId: string; fieldId: string } | null => {
      const preferred = findPartOwner(visibleSections, values, part);
      if (!preferred) return null;
      if (preferred.section.id !== sectionId) {
        void onFlushDrafts?.();
        updateSectionId(preferred.section.id);
      }
      setFocusedPart(part);
      return { sectionId: preferred.section.id, fieldId: preferred.field.id };
    },
    [visibleSections, values, sectionId, onFlushDrafts, updateSectionId],
  );

  const folded = foldedOverride ?? landscapePhone;
  const toggleFolded = useCallback(() => {
    setFoldedOverride((prev) => !(prev ?? landscapePhone));
  }, [landscapePhone]);

  const activePart = preview?.activePartOverride ?? hoveredPart ?? focusedPart;

  return {
    landscapePhone,
    visibleSections,
    activeSection,
    sectionId,
    selectSection,
    availableViews,
    activeView,
    setActiveView,
    activePart,
    hoveredPart,
    focusedPart,
    setHoveredPart,
    setFocusedPart,
    handleFieldFocus,
    handleFieldChange,
    locatePartOwner,
    folded,
    toggleFolded,
  };
}
