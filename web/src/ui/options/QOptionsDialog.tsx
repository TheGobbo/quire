import { useCallback, useEffect, useId, useLayoutEffect, useRef, useState } from 'react';
import { isUsableFocusTarget } from '../dialogFocus';
import { ChevronDown, ChevronUp } from '../icons';
import { useUiLabels } from '../labels';
import { QButton } from '../QButton';
import { flushFocusedNumberInput, QDialog, QScrollCue } from '../QOverlays';
import { QPendingSpinner } from '../QPreviewStage';
import { QBadge } from '../QPrimitives';
import { QSegmentedControl } from '../QToggles';
import { scrollElementIntoContainer } from '../scroll';
import { useHorizontalScrollEdges } from '../useHorizontalScrollEdges';
import { useMediaQuery, usePhoneLayout } from '../useMediaQuery';
import { useVerticalScrollEdges } from '../useVerticalScrollEdges';
import {
  type OptionsDialogConfig,
  type OptionsFieldDef,
  type OptionsPreviewPartAttrs,
  type OptionsSubjectItem,
} from './optionsTypes';
import { createPressTracker, type PressTracker } from './QOptionsFieldNote';
import { OptionsDialogActionsContext, OptionsLinkedFieldContext } from './QOptionsField';
import { QOptionsSheet } from './QOptionsSheet';
import { findPartOwner, useOptionsState } from './useOptionsState';
import navStyles from '../navigation.module.css';
import styles from './options.module.css';

const NARROW_RAIL_QUERY = '(max-width: 1024px)';

export interface RovingKeyEvent {
  key: string;
  altKey?: boolean;
  ctrlKey?: boolean;
  metaKey?: boolean;
  shiftKey?: boolean;
  target: EventTarget | null;
  currentTarget: Pick<HTMLElement, 'querySelector'>;
  preventDefault: () => void;
}

function escapeAttrValue(value: string): string {
  if (typeof CSS !== 'undefined' && typeof CSS.escape === 'function') {
    return CSS.escape(value);
  }
  return value.replace(/["\\]/g, '\\$&');
}

/**
 * Roving arrow / `Home` / `End` keyboard navigation for `QOptionsDialog` rails and side tabs.
 * Ignores modified chords (`Alt+ArrowLeft`, etc.), indexes from the currently focused item
 * (falling back to `activeId`), and never hijacks keys inside inline custom rail rows.
 */
export function handleRovingKeyDown(
  ev: RovingKeyEvent,
  ids: readonly string[],
  activeId: string | null,
  orientation: 'horizontal' | 'vertical',
  onSelect: (id: string) => void,
  selectorAttr: string,
): string | null {
  if (ids.length < 2) return null;
  if (ev.altKey || ev.ctrlKey || ev.metaKey || ev.shiftKey) return null;

  const targetEl = ev.target as {
    closest?: (sel: string) => { getAttribute?: (attr: string) => string | null } | null;
  } | null;
  const focusedItem = targetEl?.closest?.(`[${selectorAttr}]`) ?? null;
  if (!focusedItem && ev.target && (ev.target as unknown) !== (ev.currentTarget as unknown)) {
    return null;
  }

  const focusedId = focusedItem?.getAttribute?.(selectorAttr) ?? null;
  const anchorId = focusedId && ids.includes(focusedId) ? focusedId : activeId;
  const prevKey = orientation === 'horizontal' ? 'ArrowLeft' : 'ArrowUp';
  const nextKey = orientation === 'horizontal' ? 'ArrowRight' : 'ArrowDown';
  const foundIdx = anchorId ? ids.indexOf(anchorId) : 0;
  const currentIdx = foundIdx >= 0 ? foundIdx : 0;

  let nextIdx = -1;
  if (ev.key === nextKey) nextIdx = (currentIdx + 1) % ids.length;
  else if (ev.key === prevKey) nextIdx = (currentIdx - 1 + ids.length) % ids.length;
  else if (ev.key === 'Home') nextIdx = 0;
  else if (ev.key === 'End') nextIdx = ids.length - 1;
  if (nextIdx < 0) return null;

  ev.preventDefault();
  const targetId = ids[nextIdx];
  onSelect(targetId);
  const btn = ev.currentTarget.querySelector<HTMLElement>(
    `[${selectorAttr}="${escapeAttrValue(targetId)}"]`,
  );
  btn?.focus();
  return targetId;
}

export type QOptionsDialogProps<
  V extends object,
  TPart extends string = string,
  TView extends string = string,
> = OptionsDialogConfig<V, TPart, TView>;

/**
 * A press on a drawn part leads to its field, so it must not first move focus away from that
 * field: to the dialog, or to a focusable figure around the part. Then a second press on the same
 * part changes nothing. A part that takes focus itself (a crop frame) keeps its press.
 */
function keepFocusOnPartPress(ev: React.MouseEvent<HTMLElement>) {
  const target = ev.target instanceof Element ? ev.target : null;
  const part = target?.closest('[data-link]');
  if (!part || !ev.currentTarget.contains(part)) return;
  const focusable = target?.closest('a[href], button, input, select, textarea, [tabindex]');
  if (!focusable || !part.contains(focusable)) ev.preventDefault();
}

/**
 * Shared options dialog shell (`Sections` pattern, `In the row, cut` long values).
 * Left 168px section/subject rail (collapsing to a horizontal strip at <= 1024px / phone),
 * middle preview stage with measured box and `Linked part` dimensions, and right 344px
 * property-sheet column showing one section at a time.
 */
export function QOptionsDialog<
  V extends object,
  TPart extends string = string,
  TView extends string = string,
>({
  open,
  onOpenChange,
  suspended = false,
  title,
  description,
  size = 'xl',
  fixedSize,
  testId,
  sections,
  values,
  bounds,
  onChange,
  preview,
  subjects,
  footer,
  labels,
  dismissDisabled,
  dirtyGuard,
  float,
  sideNotice,
  stageAfter,
  workspaceTestId,
  ariaBusy,
  initialSectionId,
  initialView,
  sectionId: controlledSectionId,
  onSectionChange,
  revealSelector,
  onFlushDrafts,
}: QOptionsDialogProps<V, TPart, TView>) {
  const phone = usePhoneLayout();
  const narrowRail = useMediaQuery(NARROW_RAIL_QUERY);
  const uiLabels = useUiLabels();
  const railUid = useId();

  // Section, view, and fold state live across a suspension; only the visible parts remount.
  const alive = open || suspended;
  const state = useOptionsState({
    open: alive,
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
  });

  const railRef = useRef<HTMLDivElement | null>(null);
  const sideTabsRef = useRef<HTMLDivElement | null>(null);
  const scrollRef = useRef<HTMLDivElement | null>(null);
  const [scrollEl, setScrollEl] = useState<HTMLDivElement | null>(null);
  const setScrollNode = useCallback((node: HTMLDivElement | null) => {
    scrollRef.current = node;
    setScrollEl(node);
  }, []);
  const [figureEl, setFigureEl] = useState<HTMLDivElement | null>(null);
  const [figureScrollEl, setFigureScrollEl] = useState<HTMLDivElement | null>(null);
  const [box, setBox] = useState<{ w: number; h: number }>(() =>
    phone ? { w: 330, h: 138 } : { w: 560, h: 420 },
  );

  const [focusRequest, setFocusRequest] = useState<{ fieldId: string; seq: number } | null>(null);
  // The row a preview part click led to stays linked until focus leaves a row, a press or focus
  // lands outside it, the user takes up the field itself, the section changes or the dialog
  // closes, so the user sees where the click landed even on a control that draws no focus ring for
  // a pointer, or on a row whose controls are all off and so never take focus.
  const [jump, setJump] = useState<{ fieldId: string; sectionId: string } | null>(null);
  if (!open && jump) setJump(null);
  /** Holds from a press on a preview part until its click has run: focus leaving a row then keeps the mark. */
  const partPressRef = useRef<PressTracker | null>(null);
  const handledFocusSeqRef = useRef(0);
  /** True while a part click moves focus to its field: the field left behind keeps the new mark. */
  const jumpingRef = useRef(false);
  const closeButtonRef = useRef<HTMLDivElement | null>(null);
  const resetBtnWrapRef = useRef<HTMLSpanElement | null>(null);
  /** The section whose reset was just pressed, until its focus hand-off runs or lapses. */
  const resetClickedRef = useRef<string | null>(null);
  const sectionReset = state.activeSection.reset;

  const tabsKey = `${open}:${narrowRail}:${phone}:${state.visibleSections.length}:${state.sectionId}`;
  const railScroll = useHorizontalScrollEdges(
    railRef,
    `${tabsKey}:${subjects?.activeId ?? ''}`,
    '[aria-selected="true"]',
  );
  const sideTabsScroll = useHorizontalScrollEdges(sideTabsRef, tabsKey, '[aria-selected="true"]');
  const sideScroll = useVerticalScrollEdges(scrollEl, open);
  const figureScroll = useVerticalScrollEdges(figureScrollEl, open);

  // A taller preview or the keyboard can shrink the settings viewport. On short
  // phones the whole body scrolls and a field note only resizes its contents.
  useLayoutEffect(() => {
    if (!open || !scrollEl || typeof ResizeObserver === 'undefined') return;
    const body = scrollEl.closest('[data-q-slot="options-dialog-body"]');
    const observer = new ResizeObserver((entries) => {
      const field = document.activeElement;
      if (!(field instanceof HTMLElement) || field === scrollEl || !scrollEl.contains(field)) return;
      if (!isUsableFocusTarget(field)) return;
      const viewport = getComputedStyle(scrollEl).overflowY === 'visible' ? body : scrollEl;
      if (entries.some(({ target }) => target === viewport)) scrollElementIntoContainer(field);
    });
    observer.observe(scrollEl);
    if (body) observer.observe(body);
    return () => observer.disconnect();
  }, [open, scrollEl]);

  // Measure the preview stage content box so schematic diagrams size floors cleanly in px.
  useLayoutEffect(() => {
    if (!open || !figureEl) return;
    const measure = () => {
      const cs = getComputedStyle(figureEl);
      const w = figureEl.clientWidth - (parseFloat(cs.paddingLeft) || 0) - (parseFloat(cs.paddingRight) || 0);
      const h = figureEl.clientHeight - (parseFloat(cs.paddingTop) || 0) - (parseFloat(cs.paddingBottom) || 0);
      if (w < 40 || h < 40) return;
      setBox((prev) =>
        Math.abs(prev.w - w) > 1 || Math.abs(prev.h - h) > 1 ? { w, h } : prev,
      );
    };
    measure();
    if (typeof ResizeObserver === 'undefined') return;
    const observer = new ResizeObserver(measure);
    observer.observe(figureEl);
    return () => observer.disconnect();
  }, [open, figureEl, state.folded, state.activeView]);

  // Reset vertical scroll position on section switch, or scroll & focus the field jumped to from a part click.
  useEffect(() => {
    const scroller = scrollRef.current;
    if (!alive || !scroller) return;
    if (focusRequest && focusRequest.seq !== handledFocusSeqRef.current) {
      handledFocusSeqRef.current = focusRequest.seq;
      const row = scroller.querySelector<HTMLElement>(
        `[data-field="${CSS.escape(focusRequest.fieldId)}"]`,
      );
      if (row) {
        scrollElementIntoContainer(row, { block: 'center', inline: 'nearest' });
        const focusable = row.querySelector<HTMLElement>(
          'button:not(:disabled), input:not(:disabled), select:not(:disabled), textarea:not(:disabled), [tabindex]:not([tabindex="-1"])',
        );
        jumpingRef.current = true;
        try {
          // A field a pointer focused shows no ring, and focusing it again would not add one.
          if (focusable && focusable === document.activeElement && !focusable.matches(':focus-visible')) {
            focusable.blur();
          }
          focusable?.focus({ preventScroll: true, focusVisible: true } as FocusOptions);
        } finally {
          jumpingRef.current = false;
        }
        return;
      }
    }
    scroller.scrollTo({ top: 0 });
    // Not on return from a suspension: QDialog puts the remounted scroller back where it was.
  }, [alive, state.sectionId, focusRequest]);

  // When a section's reset becomes disabled right after clicking it, hand focus to Close only if
  // focus is still on the reset control or fell to document.body (never hijack mid-edit). Another
  // section's reset button is another control, so a section switch drops the hand-off.
  useEffect(() => {
    if (resetClickedRef.current === null) return;
    if (resetClickedRef.current !== state.sectionId) {
      resetClickedRef.current = null;
      return;
    }
    if (sectionReset?.atDefaults) {
      resetClickedRef.current = null;
      const active = document.activeElement;
      const onResetOrBody =
        !active ||
        active === document.body ||
        Boolean(resetBtnWrapRef.current?.contains(active));
      if (onResetOrBody) {
        closeButtonRef.current
          ?.querySelector<HTMLElement>('button:not(:disabled)')
          ?.focus({ preventScroll: true });
      }
    }
  }, [sectionReset?.atDefaults, state.sectionId]);

  const handleOpenChange = useCallback(
    (next: boolean) => {
      if (!next && onFlushDrafts) {
        const result = onFlushDrafts();
        if (result instanceof Promise) {
          void result.then((ok) => {
            if (ok !== false) onOpenChange(false);
          });
          return;
        }
        if (result === false) return;
      }
      onOpenChange(next);
    },
    [onFlushDrafts, onOpenChange],
  );

  const handlePartClick = useCallback(
    (part: TPart) => {
      // A number field commits typed text on blur, and a part that leads to another section
      // unmounts it with no blur. Commit it first unless the part leads back to its own row, so a
      // repeated press still leaves the field as it is.
      const focusedRow = document.activeElement?.closest('[data-field]') ?? null;
      const target = findPartOwner(state.visibleSections, values, part);
      if (focusedRow && focusedRow.getAttribute('data-field') !== target?.field.id) {
        flushFocusedNumberInput(scrollEl?.contains(focusedRow) ? focusedRow : null);
      }
      const owner = state.locatePartOwner(part);
      if (!owner) return;
      setFocusRequest((prev) => ({ fieldId: owner.fieldId, seq: (prev?.seq ?? 0) + 1 }));
      setJump({ fieldId: owner.fieldId, sectionId: owner.sectionId });
    },
    [state, values, scrollEl],
  );

  const isLinked = useCallback(
    (part: TPart | readonly TPart[]) => {
      if (state.activePart === null) return false;
      return Array.isArray(part)
        ? (part as readonly TPart[]).includes(state.activePart)
        : state.activePart === part;
    },
    [state.activePart],
  );

  const linkPartProps = useCallback(
    (part: TPart): OptionsPreviewPartAttrs<TPart> => ({
      'data-part': part,
      'data-link': part,
      'data-linked': state.activePart === part ? '' : undefined,
      onClick: () => handlePartClick(part),
    }),
    [state.activePart, handlePartClick],
  );

  const handleRailKeyDown = (ev: React.KeyboardEvent<HTMLDivElement>) => {
    handleRovingKeyDown(
      ev,
      state.visibleSections.map((s) => s.id),
      state.sectionId,
      narrowRail ? 'horizontal' : 'vertical',
      state.selectSection,
      'data-section-tab',
    );
  };

  const linkedFieldId = jump && jump.sectionId === state.sectionId ? jump.fieldId : null;
  const { setFocusedPart } = state;

  // A row with every control off never takes focus, so no blur ends its mark: the next press or
  // focus outside the row does. A press on a preview part keeps it (its click moves the mark to the
  // part's row, so the row does not blink), and so does a scroll: a press on the scroller itself
  // (its scrollbar) or a touch the browser turns into a scroll, which ends in `pointercancel`.
  // A press in the row, or focus moving into its open list, means the user has reached the field:
  // the mark gives way to the field's own focus cue, and its part stays linked while it has focus.
  useEffect(() => {
    if (!linkedFieldId) return;
    const endJump = () => {
      setJump(null);
      setFocusedPart(null);
    };
    const reached = () => setJump(null);
    const outsideRow = (target: EventTarget | null) => {
      const row = scrollRef.current?.querySelector(`[data-field="${CSS.escape(linkedFieldId)}"]`);
      return !(row && target instanceof Node && row.contains(target));
    };
    const onPart = (target: EventTarget | null) =>
      outsideRow(target) &&
      target !== scrollRef.current &&
      target instanceof Element &&
      Boolean(target.closest('[data-link]'));
    // Ends once the click this press makes has led the mark to the part's row, or at once when no
    // click follows (a context menu, a key, the window losing focus).
    const partPress = createPressTracker(window, { startsHold: (ev) => onPart(ev.target) });
    partPressRef.current = partPress;
    // What a touch press ends, once it lifts as a tap rather than turning into a scroll.
    let touchPress: (() => void) | null = null;
    const onPointerDown = (ev: PointerEvent) => {
      if (ev.target === scrollRef.current || onPart(ev.target)) return;
      const end = outsideRow(ev.target) ? endJump : reached;
      if (ev.pointerType === 'touch') {
        touchPress = end;
      } else {
        end();
      }
    };
    const onPointerUp = () => {
      touchPress?.();
      touchPress = null;
    };
    const onPointerCancel = () => {
      touchPress = null;
    };
    const onFocusIn = (ev: FocusEvent) => {
      if (!outsideRow(ev.target)) {
        if (ev.target instanceof Element && ev.target.closest('[role="listbox"]')) reached();
      } else if (!partPress.isPressing()) {
        endJump();
      }
    };
    document.addEventListener('pointerdown', onPointerDown, true);
    document.addEventListener('pointerup', onPointerUp, true);
    document.addEventListener('pointercancel', onPointerCancel, true);
    document.addEventListener('focusin', onFocusIn, true);
    return () => {
      partPress.dispose();
      partPressRef.current = null;
      document.removeEventListener('pointerdown', onPointerDown, true);
      document.removeEventListener('pointerup', onPointerUp, true);
      document.removeEventListener('pointercancel', onPointerCancel, true);
      document.removeEventListener('focusin', onFocusIn, true);
    };
  }, [linkedFieldId, setFocusedPart]);

  const hasSectionRail = !subjects && state.visibleSections.length > 1;
  const hasRail = Boolean(subjects) || hasSectionRail;
  const railClassName = narrowRail ? `${styles.optRail} ${navStyles.tabsFade}` : styles.optRail;

  const previewResult = preview
    ? preview.render({
        view: state.activeView,
        sectionId: state.sectionId,
        values,
        box,
        phone,
        activePart: state.activePart,
        isLinked,
        onPartClick: handlePartClick,
        partClick: (part: TPart) => () => handlePartClick(part),
        linkPartProps,
      })
    : null;

  const scaleBadge = previewResult?.notToScale ? (
    <QBadge
      tone="neutral"
      focusable={Boolean(previewResult.notToScaleTip)}
      title={previewResult.notToScaleTip}
      testId={previewResult.notToScaleTestId}
      className={styles.optStageFootBadge}
    >
      {previewResult.notToScaleLabel ?? uiLabels.notToScale}
    </QBadge>
  ) : null;

  // A new footer row on the first offset step would move the stepper out from under the finger.
  const scaleInTools = phone && !state.landscapePhone && Boolean(previewResult?.phoneTools);
  const scaleInFoot = !scaleInTools && Boolean(phone || previewResult?.tools);
  const toggleLabel = state.folded
    ? (labels?.showPreview ?? uiLabels.showPreview)
    : (labels?.hidePreview ?? uiLabels.hidePreview);

  const bodyClassName = [
    styles.optBody,
    hasRail ? styles.optHasRail : '',
    !preview ? styles.optPlain : '',
    size !== 'xl' && !fixedSize ? styles.optFitContent : '',
    fixedSize === 'compact' ? styles.optFixedCompact : '',
  ]
    .filter(Boolean)
    .join(' ');

  const renderRail = () => {
    if (subjects) {
      if (phone && subjects.phoneRail) {
        return (
          <div className={styles.optPhoneRail} data-q-slot="options-phone-rail">
            {subjects.phoneRail}
          </div>
        );
      }

      const items = subjects.items(values);
      const selectableIds = items
        .filter((it) => !it.customRow && Boolean(it.id))
        .map((it) => it.id as string);
      const tabbableId =
        subjects.activeId && selectableIds.includes(subjects.activeId)
          ? subjects.activeId
          : (selectableIds[0] ?? null);

      const hasInlineNonOptions = items.some((it) => Boolean(it.customRow || it.afterRow));
      type RailSegment =
        | { kind: 'custom'; key: string; node: React.ReactNode }
        | {
            kind: 'group';
            key: string;
            domId: string;
            label: string;
            options: Array<{ item: OptionsSubjectItem; domId: string }>;
          }
        | { kind: 'option'; key: string; domId: string; item: OptionsSubjectItem };

      const segments: RailSegment[] = [];
      const ownedIds: string[] = [];
      let optSeq = 0;
      let grpSeq = 0;
      let customSeq = 0;

      for (const item of items) {
        if (item.customRow) {
          segments.push({
            kind: 'custom',
            key: item.id ?? `custom-${customSeq++}`,
            node: item.customRow,
          });
          continue;
        }
        const optDomId = `${railUid}-opt-${optSeq++}`;
        if (item.group) {
          const prev = segments[segments.length - 1];
          if (prev && prev.kind === 'group' && prev.label === item.group) {
            prev.options.push({ item, domId: optDomId });
          } else {
            const grpDomId = `${railUid}-grp-${grpSeq++}`;
            ownedIds.push(grpDomId);
            segments.push({
              kind: 'group',
              key: `grp-${item.group}-${grpSeq}`,
              domId: grpDomId,
              label: item.group,
              options: [{ item, domId: optDomId }],
            });
          }
        } else {
          ownedIds.push(optDomId);
          segments.push({
            kind: 'option',
            key: item.id ?? optDomId,
            domId: optDomId,
            item,
          });
        }
      }

      const renderOption = (item: OptionsSubjectItem, domId: string) => {
        const selected = item.id !== undefined && item.id === subjects.activeId;
        const tabbable = item.id !== undefined && item.id === tabbableId;
        const optionCls = [
          styles.optRailItem,
          item.off ? styles.optRailItemOff : '',
          item.indented ? styles.optRailItemIndented : '',
        ]
          .filter(Boolean)
          .join(' ');
        const btn = (
          <button
            key={domId}
            id={domId}
            type="button"
            role="option"
            aria-selected={selected}
            aria-label={item.ariaLabel}
            tabIndex={tabbable ? 0 : -1}
            data-subject-option={item.id}
            data-testid={item.testId}
            data-q-tip={item.tip}
            className={optionCls}
            onClick={() => item.id && subjects.onSelect(item.id)}
          >
            <span className={styles.optRailText}>{item.label}</span>
            {item.meta && <span className={styles.optRailMeta}>{item.meta}</span>}
          </button>
        );
        if (!item.afterRow) return btn;
        return (
          <div key={`${domId}-wrap`} className={styles.optRailItemStack} role="none">
            {btn}
            {item.afterRow}
          </div>
        );
      };

      const orientation = narrowRail ? 'horizontal' : 'vertical';
      const onListKeyDown = (ev: React.KeyboardEvent<HTMLDivElement>) => {
        handleRovingKeyDown(
          ev,
          selectableIds,
          tabbableId,
          orientation,
          subjects.onSelect,
          'data-subject-option',
        );
      };

      return (
        <div
          ref={railRef}
          className={railClassName}
          data-q-slot="options-subject-rail"
          data-scroll-start={railScroll.canScrollStart ? '' : undefined}
          data-scroll-end={railScroll.canScrollEnd ? '' : undefined}
        >
          {subjects.top && <div className={styles.optRailTop}>{subjects.top}</div>}
          <div
            className={styles.optRailList}
            role={hasInlineNonOptions ? undefined : 'listbox'}
            aria-label={hasInlineNonOptions ? undefined : subjects.label}
            aria-orientation={hasInlineNonOptions ? undefined : orientation}
            data-testid={subjects.listTestId}
            onKeyDown={onListKeyDown}
          >
            {hasInlineNonOptions && (
              <div
                role="listbox"
                aria-label={subjects.label}
                aria-orientation={orientation}
                aria-owns={ownedIds.length > 0 ? ownedIds.join(' ') : undefined}
                className="q-sr-only"
              />
            )}
            {segments.map((seg) => {
              if (seg.kind === 'custom') {
                return (
                  <div key={seg.key} className={styles.optRailCustomRow}>
                    {seg.node}
                  </div>
                );
              }
              if (seg.kind === 'group') {
                return (
                  <div
                    key={seg.key}
                    id={seg.domId}
                    className={styles.optRailGroup}
                    role="group"
                    aria-label={seg.label}
                  >
                    <p className={styles.optRailLabel} aria-hidden="true">
                      {seg.label}
                    </p>
                    {seg.options.map((opt) => renderOption(opt.item, opt.domId))}
                  </div>
                );
              }
              return renderOption(seg.item, seg.domId);
            })}
          </div>
          {subjects.bottom && <div className={styles.optRailBottom}>{subjects.bottom}</div>}
        </div>
      );
    }

    if (!hasSectionRail) return null;

    return (
      <div
        ref={railRef}
        className={railClassName}
        role="tablist"
        aria-orientation={narrowRail ? 'horizontal' : 'vertical'}
        aria-label={title}
        data-q-slot="options-section-rail"
        data-scroll-start={railScroll.canScrollStart ? '' : undefined}
        data-scroll-end={railScroll.canScrollEnd ? '' : undefined}
        onKeyDown={handleRailKeyDown}
      >
        {state.visibleSections.map((sec) => {
          const selected = sec.id === state.sectionId;
          return (
            <button
              key={sec.id}
              type="button"
              role="tab"
              aria-selected={selected}
              tabIndex={selected ? 0 : -1}
              data-section-tab={sec.id}
              data-testid={sec.railTestId ?? `options-section-${sec.id}`}
              className={styles.optRailItem}
              onClick={() => state.selectSection(sec.id)}
            >
              <span className={narrowRail ? navStyles.tabsTabLabel : styles.optRailText} data-label={sec.label}>
                {sec.label}
              </span>
            </button>
          );
        })}
      </div>
    );
  };

  const offViewTab =
    preview?.offViewForPart && state.hoveredPart
      ? preview.offViewForPart(state.hoveredPart, state.activeView, values)
      : null;

  const renderStage = () => {
    if (!preview || !previewResult) return null;
    // Phones can fold the stage, and the fold toggle lives in the bar.
    const hasBar = Boolean(
      phone ||
        state.landscapePhone ||
        state.availableViews.length > 1 ||
        previewResult.tools ||
        (!scaleInFoot && scaleBadge),
    );
    const hasFoot = Boolean(
      previewResult.caption ||
        previewResult.note ||
        previewResult.legend ||
        (scaleInFoot && scaleBadge),
    );
    return (
      <div
        className={styles.optStage}
        role="group"
        aria-label={preview.ariaLabel}
        data-view={state.activeView}
        data-collapsed={state.folded ? 'true' : undefined}
        data-low-stage={preview.low ? '' : undefined}
        data-testid={preview.testId}
        data-q-slot="options-stage"
      >
        {hasBar && (
          <div
            className={styles.optStageBar}
            data-q-slot="preview-row"
            data-view-count={state.availableViews.length}
          >
            {state.availableViews.length > 1 && (
              <QSegmentedControl<TView>
                value={state.activeView}
                onChange={state.setActiveView}
                ariaLabel={preview.viewSwitchAriaLabel ?? preview.ariaLabel}
                testId={preview.viewSwitchTestId}
                linkedValue={offViewTab}
                options={state.availableViews.map((v) => ({
                  value: v.id,
                  label: v.label,
                  icon: v.icon,
                  testId: v.testId,
                }))}
              />
            )}
            <span className={styles.optStageTools}>
              {!phone && previewResult.tools}
              {!scaleInFoot && !scaleInTools && scaleBadge}
              <QButton
                variant="ghost"
                size="xs"
                className={styles.optFoldBtn}
                icon={
                  state.folded ? (
                    <ChevronDown size={14} aria-hidden="true" />
                  ) : (
                    <ChevronUp size={14} aria-hidden="true" />
                  )
                }
                ariaLabel={toggleLabel}
                title={toggleLabel}
                ariaExpanded={!state.folded}
                testId={labels?.previewToggleTestId ?? 'btn-toggle-options-preview'}
                onClick={state.toggleFolded}
              />
            </span>
          </div>
        )}

        {phone && previewResult.phoneTools && !state.folded && (
          <div className={styles.optPhoneTools}>
            {previewResult.phoneTools}
            {scaleInTools && scaleBadge}
          </div>
        )}

        <div
          ref={setFigureEl}
          className={styles.optFigure}
          data-agent-watch=""
          data-testid={preview.stageTestId}
          data-active-link={state.activePart ?? undefined}
          data-scroll={previewResult.scroll ? '' : undefined}
          aria-busy={preview.pending ? true : undefined}
          onMouseDown={keepFocusOnPartPress}
        >
          {previewResult.scroll ? (
            <>
              {previewResult.head && <div className={styles.optFigureHead}>{previewResult.head}</div>}
              <div
                ref={setFigureScrollEl}
                className={styles.optFigureScroll}
                data-q-slot="options-figure-scroll"
              >
                {previewResult.figure}
              </div>
              <QScrollCue visible={figureScroll.canScrollBottom} surface="bench" />
            </>
          ) : (
            previewResult.figure
          )}
          {preview.pending !== undefined && (
            <span className={styles.optStagePending}>
              <QPendingSpinner
                pending={preview.pending}
                label={preview.pendingLabel}
                testId="preview-pending-spinner"
              />
            </span>
          )}
        </div>

        {hasFoot && (
          <div className={styles.optStageFoot}>
            {previewResult.caption && (
              <p className={styles.optCaption}>{previewResult.caption}</p>
            )}
            {previewResult.note && (
              <div className={styles.optCaptionNote}>{previewResult.note}</div>
            )}
            {previewResult.legend && (
              <div className={styles.optLegend}>{previewResult.legend}</div>
            )}
            {scaleInFoot && scaleBadge}
          </div>
        )}

        {previewResult.below && <div className={styles.optBelow}>{previewResult.below}</div>}
        {stageAfter && <div className={styles.optStageAfter}>{stageAfter}</div>}
      </div>
    );
  };

  const hasTabs = hasSectionRail || Boolean(subjects && state.visibleSections.length > 1);

  const renderSide = () => (
    <div className={styles.optSide}>
      {subjects?.head && <div className={styles.optSideHead}>{subjects.head}</div>}
      {subjects && state.visibleSections.length > 1 && (
        <div
          ref={sideTabsRef}
          className={`${styles.optSideTabs} ${navStyles.tabsFade}`}
          data-scroll-start={sideTabsScroll.canScrollStart ? '' : undefined}
          data-scroll-end={sideTabsScroll.canScrollEnd ? '' : undefined}
          role="tablist"
          aria-orientation="horizontal"
          aria-label={subjects.tabsLabel ?? title}
          onKeyDown={(ev) =>
            handleRovingKeyDown(
              ev,
              state.visibleSections.map((s) => s.id),
              state.sectionId,
              'horizontal',
              state.selectSection,
              'data-side-tab',
            )
          }
        >
          {state.visibleSections.map((sec) => {
            const selected = sec.id === state.sectionId;
            return (
              <button
                key={sec.id}
                type="button"
                role="tab"
                aria-selected={selected}
                tabIndex={selected ? 0 : -1}
                data-side-tab={sec.id}
                data-testid={sec.railTestId ?? `options-section-${sec.id}`}
                className={styles.optSideTab}
                onClick={() => state.selectSection(sec.id)}
              >
                <span className={navStyles.tabsTabLabel} data-label={sec.label}>
                  {sec.label}
                </span>
              </button>
            );
          })}
        </div>
      )}
      <div className={styles.optScrollWrap}>
        <div
          ref={setScrollNode}
          className={styles.optScroll}
          data-q-keep-scroll="options"
          role={hasTabs ? 'tabpanel' : undefined}
          aria-label={hasTabs ? state.activeSection.label : undefined}
          data-q-slot="options-scroll"
          onInput={(event) => {
            // Wait for the control to read its draft before a render can restore its old value.
            // A select's hidden input also fires here on a choice; only the field being typed in counts.
            const el = event.target;
            const typed = el instanceof HTMLTextAreaElement || (el instanceof HTMLInputElement && el.type === 'text');
            if (typed && el === document.activeElement) {
              state.setHoveredPart(null);
              state.setFocusedPart(null);
            }
          }}
        >
          <QOptionsSheet<V, TPart, TView>
            section={state.activeSection}
            values={values}
            bounds={bounds}
            hideHeading={phone || Boolean(subjects) || state.visibleSections.length < 2}
            onChange={(patch, field?: OptionsFieldDef<V, TPart, TView>) => {
              resetClickedRef.current = null;
              if (field) state.handleFieldChange(patch, field, state.activeSection);
              else onChange(patch);
            }}
            onPartHover={state.setHoveredPart}
            onFieldFocus={(field, partOverride, viewOverride) =>
              state.handleFieldFocus(field, state.activeSection, partOverride, viewOverride)
            }
            onFieldBlur={() => {
              if (jumpingRef.current) return;
              state.setFocusedPart(null);
              if (!partPressRef.current?.isPressing()) setJump(null);
            }}
          />
        </div>
        <QScrollCue visible={sideScroll.canScrollBottom} />
      </div>
      {sideNotice}
    </div>
  );

  return (
    <QDialog
      open={open}
      suspended={suspended}
      onOpenChange={handleOpenChange}
      title={title}
      description={description}
      size={size}
      bodyLayout="fill"
      testId={testId}
      dismissDisabled={dismissDisabled}
      dirtyGuard={dirtyGuard}
      footer={
        footer
          ? (actions) => (
              <div className={styles.optFooter}>
                <span className={styles.optFooterStart}>
                  {footer.start}
                  {/* Close sits at the far end, so it keeps its place whether or not this section resets. */}
                  <span ref={resetBtnWrapRef}>
                    {footer.reset && sectionReset && (() => {
                      const label = footer.reset.label(state.activeSection.label);
                      const compact = phone && footer.reset.compactLabel;
                      return (
                        <QButton
                          variant="ghost"
                          size="sm"
                          icon={footer.reset.icon}
                          disabled={sectionReset.atDefaults}
                          title={footer.reset.title ?? (compact ? label : undefined)}
                          ariaLabel={compact ? label : undefined}
                          testId={footer.reset.testId}
                          onClick={() => {
                            resetClickedRef.current = state.sectionId;
                            void sectionReset.onReset();
                          }}
                        >
                          {compact || label}
                        </QButton>
                      );
                    })()}
                  </span>
                </span>
                <span ref={closeButtonRef} className={styles.optFooterEnd}>
                  {footer.end ? (
                    footer.end(actions)
                  ) : (
                    <QButton
                      variant="secondary"
                      size="sm"
                      dialogDismiss
                      ariaLabel={footer.closeAriaLabel}
                      testId={footer.closeTestId}
                      onClick={actions.requestClose}
                    >
                      {footer.closeLabel ?? uiLabels.close}
                    </QButton>
                  )}
                </span>
              </div>
            )
          : undefined
      }
    >
      {(actions) => (
        <OptionsDialogActionsContext.Provider value={actions}>
          <OptionsLinkedFieldContext.Provider value={linkedFieldId}>
            <div
              className={bodyClassName}
              data-q-slot="options-dialog-body"
              data-testid={workspaceTestId}
              aria-busy={ariaBusy ? true : undefined}
            >
              {float}
              {renderRail()}
              {renderStage()}
              {renderSide()}
            </div>
          </OptionsLinkedFieldContext.Provider>
        </OptionsDialogActionsContext.Provider>
      )}
    </QDialog>
  );
}
