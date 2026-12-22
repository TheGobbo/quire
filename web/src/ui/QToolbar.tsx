import { Toolbar, ToolbarGroup, ToolbarSeparator } from '@ui-sdk/react/toolbar';
import React, { createContext, useCallback, useContext, useLayoutEffect, useRef, useState } from 'react';
import { ChevronLeft, ChevronRight } from './icons';
import { QButton } from './QButton';
import { QScrollCue } from './QOverlays';
import { QSectionHeading } from './QPrimitives';
import { FOCUSABLE_QUERY } from './dialogFocus';
import { scrollElementIntoContainer } from './scroll';
import { useVerticalScrollEdges } from './useVerticalScrollEdges';
import styles from './buttons.module.css';
import overlayStyles from './overlays.module.css';

/** Share of the visible track one scroll button click moves when no control edge can guide it. */
const SCROLL_STEP = 0.7;

/** The controls a scroll step lines up: each group's items and the controls inside them. */
const STEP_TARGETS =
  '[data-q-slot="ribbon-group-body"] > *, [data-q-slot="ribbon-group-body"] :is([data-q-slot="button"], [data-q-slot="select"], [data-q-slot="number-input"], [data-q-slot="switch"], [data-q-slot="segmented-control"])';

export type QToolbarVariant = 'ribbon' | 'sheet';

interface ToolbarContextValue {
  variant: QToolbarVariant;
  onSheetAction?: () => void;
}

const ToolbarContext = createContext<ToolbarContextValue>({ variant: 'ribbon' });

/** Context provider allowing ribbon tabs to mount inside a phone `QSheet` with zero duplication. */
export function QToolbarVariantProvider({
  variant,
  onSheetAction,
  children,
}: {
  variant: QToolbarVariant;
  onSheetAction?: () => void;
  children: React.ReactNode;
}) {
  return (
    <ToolbarContext.Provider value={{ variant, onSheetAction }}>
      {children}
    </ToolbarContext.Provider>
  );
}

export function useToolbarContext(): ToolbarContextValue {
  return useContext(ToolbarContext);
}

/**
 * Shared ribbon toolbar; layout invariants are enforced by `e2e/13-ribbon-layout.spec.ts`.
 * The groups scroll inside a track, and a trailing pinned group (with the separator before it)
 * sits outside the track so it never covers the commands it follows.
 *
 * When rendered with `variant="sheet"` (or inside `QToolbarVariantProvider variant="sheet"`),
 * groups render as ruled sections, commands in a 2-column 44px touch grid (or at the end of the
 * heading when the group also holds fields), inputs/selects with visible labels, and trailing output
 * commands in a pinned 56px sheet footer.
 */
export function QToolbar({
  children,
  ariaLabel,
  testId,
  scrollLeftLabel,
  scrollRightLabel,
  variant,
  onSheetAction,
}: {
  children: React.ReactNode;
  ariaLabel: string;
  testId?: string;
  scrollLeftLabel?: string;
  scrollRightLabel?: string;
  variant?: QToolbarVariant;
  onSheetAction?: () => void;
}) {
  const ctx = useToolbarContext();
  const resolvedVariant = variant ?? ctx.variant;
  const resolvedSheetAction = onSheetAction ?? ctx.onSheetAction;

  if (resolvedVariant === 'sheet') {
    return (
      <QSheetToolbar
        ariaLabel={ariaLabel}
        testId={testId}
        onSheetAction={resolvedSheetAction}
      >
        {children}
      </QSheetToolbar>
    );
  }

  return (
    <QRibbonToolbar
      ariaLabel={ariaLabel}
      testId={testId}
      scrollLeftLabel={scrollLeftLabel}
      scrollRightLabel={scrollRightLabel}
    >
      {children}
    </QRibbonToolbar>
  );
}

function QSheetToolbar({
  children,
  ariaLabel,
  testId,
  onSheetAction,
}: {
  children: React.ReactNode;
  ariaLabel: string;
  testId?: string;
  onSheetAction?: () => void;
}) {
  const [bodyEl, setBodyEl] = useState<HTMLDivElement | null>(null);
  const bodyScroll = useVerticalScrollEdges(bodyEl, true);

  const bodyNodes: React.ReactNode[] = [];
  const footerNodes: React.ReactNode[] = [];

  for (const child of React.Children.toArray(children)) {
    if (!React.isValidElement(child)) {
      bodyNodes.push(child);
      continue;
    }
    if (child.type === QToolbarSeparator) continue;
    if (child.type === QToolbarGroup) {
      const props = child.props as QToolbarGroupProps;
      const groupChildren = React.Children.toArray(props.children);
      if (props.sheetFooterOnly) {
        footerNodes.push(...groupChildren);
        continue;
      }
      const kept: React.ReactNode[] = [];
      for (const item of groupChildren) {
        if (
          React.isValidElement<{ sheetFooter?: boolean }>(item) &&
          item.props.sheetFooter
        ) {
          footerNodes.push(item);
        } else {
          kept.push(item);
        }
      }
      if (kept.length > 0) {
        bodyNodes.push(React.cloneElement(child, {}, kept));
      }
      continue;
    }
    bodyNodes.push(child);
  }

  return (
    <ToolbarContext.Provider value={{ variant: 'sheet', onSheetAction }}>
      <div
        role="group"
        aria-label={ariaLabel}
        data-testid={testId}
        data-q-slot="sheet-toolbar"
        className={styles.sheetToolbar}
      >
        <div className={overlayStyles.dialogBodyWrap}>
          <div ref={setBodyEl} className={styles.sheetToolbarBody}>
            {bodyNodes}
          </div>
          <QScrollCue visible={bodyScroll.canScrollBottom} />
        </div>
        {footerNodes.length > 0 && (
          <div
            className={`${overlayStyles.sheetFooter} ${
              footerNodes.length === 1 ? overlayStyles.sheetFooterSingle : overlayStyles.sheetFooterSplit
            }`}
            data-q-dialog-footer=""
            data-q-sheet-footer-actions=""
          >
            {footerNodes}
          </div>
        )}
      </div>
    </ToolbarContext.Provider>
  );
}

/** Let the browser choose word breaks. Only labels needing a third line grow
 * beyond the standard slot. Read the whole row between each set of writes. */
function fitRibbonLabels(toolbar: HTMLElement) {
  const labels = Array.from(toolbar.querySelectorAll<HTMLElement>('[data-q-slot="ribbon-label"]'));
  const overflows = (label: HTMLElement) =>
    label.scrollHeight > 2 * parseFloat(getComputedStyle(label).lineHeight) + 1 ||
    label.scrollWidth > label.clientWidth + 1;

  for (const label of labels) label.parentElement?.removeAttribute('data-ribbon-wide');
  const wide = labels.filter(overflows);
  for (const label of wide) label.parentElement?.setAttribute('data-ribbon-wide', '');
  const longer = wide.filter(overflows);
  for (const label of longer) label.parentElement?.setAttribute('data-ribbon-wide', 'natural');
}

/** Measure the same controls on both sides of a move. The track itself changes
 * size when output moves into it or an arrow appears. */
function canPinOutput(toolbar: HTMLElement, output: HTMLElement) {
  const style = getComputedStyle(toolbar);
  const room = toolbar.clientWidth - parseFloat(style.paddingInlineStart) - parseFloat(style.paddingInlineEnd);
  const arrows = 2 * parseFloat(style.getPropertyValue('--q-ribbon-scroll-w'));
  const separator = output.previousElementSibling;
  const gap = separator?.matches('[data-q-slot="ribbon-separator"]')
    ? separator.getBoundingClientRect().width + 2 * parseFloat(style.getPropertyValue('--q-ribbon-sep-space'))
    : 0;
  const controls = toolbar.querySelectorAll(
    '[data-q-slot="ribbon-group"]:not([data-q-pinned]) > [data-q-slot="ribbon-group-body"] > *',
  );
  const widest = Math.max(0, ...Array.from(controls, (el) => el.getBoundingClientRect().width));
  return output.getBoundingClientRect().width + gap + widest + arrows <= room;
}

/**
 * How far one arrow click moves the track: the nearest control cut off at the edge the track
 * moves toward comes to rest at the opposite edge, so every control narrower than the track is
 * wholly in view after some click. A fixed share of the track would step over a wide control
 * that starts inside one view and ends past the next.
 */
function scrollStep(track: HTMLElement, rightward: boolean): number {
  const view = track.getBoundingClientRect();
  // Leaving the far end brings the end arrow back, and it takes its width from the track's right
  // edge: aim that much short of the edge so the control still ends wholly in view.
  const atEnd = track.scrollLeft + track.clientWidth >= track.scrollWidth - 1;
  const endArrow = !rightward && atEnd
    ? parseFloat(getComputedStyle(track).getPropertyValue('--q-ribbon-scroll-w')) || 0
    : 0;
  const right = view.right - endArrow;
  let step = Infinity;
  for (const el of track.querySelectorAll(STEP_TARGETS)) {
    const box = el.getBoundingClientRect();
    if (!box.width) continue;
    // Rightward, the control's left edge moves to the view's left edge; leftward, its right edge
    // to the view's right edge. A cut control already past that edge is wider than the view, so
    // the controls inside it guide the step.
    const cut = rightward ? box.right > view.right + 1 : box.left < view.left - 1;
    const distance = rightward ? box.left - view.left : right - box.right;
    if (cut && distance > 1) step = Math.min(step, distance);
  }
  return Math.min(step, track.clientWidth * (step === Infinity ? SCROLL_STEP : 1));
}

function QRibbonToolbar({
  children,
  ariaLabel,
  testId,
  scrollLeftLabel,
  scrollRightLabel,
}: {
  children: React.ReactNode;
  ariaLabel: string;
  testId?: string;
  scrollLeftLabel?: string;
  scrollRightLabel?: string;
}) {
  const trackRef = useRef<HTMLDivElement>(null);
  const [unpinTrailing, setUnpinTrailing] = useState(false);
  const restoreFocus = useRef(-1);

  const items = React.Children.toArray(children);
  const last = items.at(-1);
  let pinned: React.ReactNode[] = [];
  if (
    !unpinTrailing &&
    React.isValidElement<{ pinned?: boolean }>(last) &&
    last.type === QToolbarGroup &&
    last.props.pinned
  ) {
    const before = items.at(-2);
    const cut = React.isValidElement(before) && before.type === QToolbarSeparator ? 2 : 1;
    pinned = items.splice(items.length - cut, cut);
  }

  const [canScrollStart, setCanScrollStart] = useState(false);
  const [canScrollEnd, setCanScrollEnd] = useState(false);

  const measure = useCallback(() => {
    const track = trackRef.current;
    if (!track?.parentElement) return;
    // The arrows consume track width. Once the commands fit without them, release both gutters.
    if (track.scrollWidth <= track.parentElement.clientWidth + 1) {
      setCanScrollStart(false);
      setCanScrollEnd(false);
      return;
    }
    // RTL scroll offsets run from 0 toward negative values, so the distance from the start is absolute.
    const offset = Math.abs(track.scrollLeft);
    // When the start arrow appears it takes a gutter. Release the opposite
    // gutter as soon as doing so exposes the last control.
    const arrow = track.previousElementSibling ?? track.nextElementSibling;
    const max = track.scrollWidth - track.parentElement.clientWidth + (arrow?.clientWidth ?? 0);
    setCanScrollStart(offset > 1);
    setCanScrollEnd(offset < max - 1);
  }, []);

  useLayoutEffect(() => {
    const track = trackRef.current;
    if (!track) return;
    const toolbar = track.closest<HTMLElement>('[data-q-slot="ribbon-toolbar"]');
    if (!toolbar) return;
    // A tap can make text fields :focus-visible. Ignore its synthetic mouse press,
    // but never keep a target from a click that did not move focus.
    let pressed: EventTarget | null = null;
    const recordPress = (event: MouseEvent) => {
      pressed = event.target;
      requestAnimationFrame(() => { pressed = null; });
    };
    const revealFocus = () => {
      const active = document.activeElement;
      if (active === pressed || !active?.matches(':focus-visible') || !track.contains(active)) return;
      const control = active.closest('[data-q-slot="ribbon-group-body"] > *');
      const target = control && control.clientWidth <= track.clientWidth ? control : active;
      const box = target.getBoundingClientRect();
      const visible = track.getBoundingClientRect();
      if (box.left < visible.left || box.right > visible.right) {
        scrollElementIntoContainer(target, { container: track, inline: 'center' });
      }
    };
    const syncWidth = () => {
      if (!toolbar.clientWidth) return;
      fitRibbonLabels(toolbar);
      const output = toolbar.querySelector<HTMLElement>('[data-q-pinned]');
      const unpin = output !== null && !canPinOutput(toolbar, output);
      if (unpin !== unpinTrailing) {
        if (output && document.activeElement) {
          restoreFocus.current = Array.from(output.querySelectorAll(FOCUSABLE_QUERY)).indexOf(document.activeElement);
        }
        setUnpinTrailing(unpin);
        return;
      }
      if (restoreFocus.current >= 0) {
        output?.querySelectorAll<HTMLElement>(FOCUSABLE_QUERY)[restoreFocus.current]?.focus();
        restoreFocus.current = -1;
      }
      revealFocus();
      measure();
    };
    syncWidth();
    // Deferring the writes keeps a growing label from resizing its observer in the same frame.
    let frame = 0;
    const schedule = () => {
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(syncWidth);
    };
    const observer = new ResizeObserver(schedule);
    observer.observe(toolbar);
    for (const child of track.children) observer.observe(child);
    // Scroll buttons change the track width. Re-fitting labels mid-scroll
    // would momentarily shorten the row and reset its scroll position.
    const text = new MutationObserver((records) => {
      if (records.some(({ target }) => target !== track.parentElement)) schedule();
    });
    text.observe(toolbar, { childList: true, subtree: true, characterData: true });
    document.fonts?.addEventListener('loadingdone', schedule);
    // Changing gutters mid-gesture can interrupt smooth scrolling.
    const scrollEvent = 'onscrollend' in track ? 'scrollend' : 'scroll';
    track.addEventListener('mousedown', recordPress, true);
    track.addEventListener('focusin', revealFocus);
    track.addEventListener(scrollEvent, measure, { passive: true });
    return () => {
      observer.disconnect();
      text.disconnect();
      cancelAnimationFrame(frame);
      document.fonts?.removeEventListener('loadingdone', schedule);
      track.removeEventListener('mousedown', recordPress, true);
      track.removeEventListener('focusin', revealFocus);
      track.removeEventListener(scrollEvent, measure);
    };
  }, [measure, unpinTrailing]);

  const scrollTrack = (towardEnd: boolean) => {
    const track = trackRef.current;
    if (!track) return;
    const rtl = getComputedStyle(track).direction === 'rtl';
    const rightward = towardEnd !== rtl;
    track.scrollBy({ left: (rightward ? 1 : -1) * scrollStep(track, rightward), behavior: 'smooth' });
  };

  return (
    <Toolbar
      orientation="horizontal"
      aria-label={ariaLabel}
      data-testid={testId}
      data-q-slot="ribbon-toolbar"
      className={styles.toolbar}
    >
      <div
        className={styles.toolbarTrackWrap}
        data-q-slot="ribbon-track-wrap"
        data-scroll-start={canScrollStart ? '' : undefined}
        data-scroll-end={canScrollEnd ? '' : undefined}
      >
        {/* Pointer affordances only: non-focusable, no tooltip per §2.3 (a tip needs a focusable owner). */}
        {canScrollStart && (
          <button
            type="button"
            tabIndex={-1}
            className={styles.toolbarScroll}
            data-q-slot="ribbon-scroll-prev"
            aria-label={scrollLeftLabel}
            onClick={() => scrollTrack(false)}
          >
            <ChevronLeft size={14} aria-hidden="true" />
          </button>
        )}
        <div ref={trackRef} className={styles.toolbarTrack} data-q-slot="ribbon-track">
          {items}
        </div>
        {canScrollEnd && (
          <button
            type="button"
            tabIndex={-1}
            className={styles.toolbarScroll}
            data-q-slot="ribbon-scroll-next"
            aria-label={scrollRightLabel}
            onClick={() => scrollTrack(true)}
          >
            <ChevronRight size={14} aria-hidden="true" />
          </button>
        )}
      </div>
      {pinned}
    </Toolbar>
  );
}

export interface QToolbarGroupProps {
  label: string;
  children: React.ReactNode;
  disabled?: boolean;
  /** Keep this group visible after the scrolling track. Only a toolbar's last group can be pinned. */
  pinned?: boolean;
  /** In `sheet` variant, lift all children directly into the fixed sheet footer (omit section head). */
  sheetFooterOnly?: boolean;
  /**
   * Opens the dialog that holds the whole of what this group edits a part of. It sits in the group
   * label row, so it costs the track no width; on the phone sheet it ends the section heading.
   */
  launcher?: QToolbarGroupLauncher;
}

export interface QToolbarGroupLauncher {
  /** The dialog's name, read as the button's accessible name. */
  label: string;
  /** Tooltip; the label when omitted. */
  title?: string;
  icon: React.ReactNode;
  testId: string;
  onClick: () => void;
}

/** A full ribbon command, as opposed to a field or an icon button. */
function isRibbonCommand(child: React.ReactNode): boolean {
  return (
    React.isValidElement<{ variant?: string }>(child) &&
    typeof child.type === 'function' &&
    (child.type as { displayName?: string }).displayName === 'QButton' &&
    (child.props.variant === 'ribbon' || child.props.variant === 'ribbonPrimary')
  );
}

export function QToolbarGroup({
  label,
  children,
  disabled,
  pinned = false,
  launcher,
}: QToolbarGroupProps) {
  const { variant, onSheetAction } = useToolbarContext();
  const launcherButton = (sheet: boolean) =>
    launcher && (
      <QButton
        variant="ghost"
        size={sheet ? 'sm' : 'xs'}
        icon={launcher.icon}
        title={launcher.title ?? launcher.label}
        ariaLabel={launcher.label}
        disabled={disabled}
        testId={launcher.testId}
        className={sheet ? styles.sheetSectionLauncher : styles.toolbarGroupLauncher}
        onClick={() => {
          if (sheet) onSheetAction?.();
          launcher.onClick();
        }}
      />
    );

  if (variant === 'sheet') {
    const kids = React.Children.toArray(children);
    const commands = kids.filter(isRibbonCommand);
    const fields = kids.filter((child) => !isRibbonCommand(child));
    // A command among fields ends the heading, as a launcher does. In a row of its own it would push
    // the fields and every section after them down, out of the part of the sheet that shows first.
    const inHead = fields.length > 0 ? commands : [];
    return (
      <section
        className={styles.sheetSection}
        data-q-slot="sheet-group"
        data-disabled={disabled ? '' : undefined}
      >
        {launcher || inHead.length > 0 ? (
          <div className={styles.sheetSectionHead}>
            <QSectionHeading ruled as="h3">
              {label}
            </QSectionHeading>
            {inHead}
            {launcherButton(true)}
          </div>
        ) : (
          <QSectionHeading ruled as="h3">
            {label}
          </QSectionHeading>
        )}
        <div
          className={fields.length > 0 ? styles.sheetFieldStack : styles.sheetCmdGrid}
          data-q-slot="sheet-group-body"
        >
          {fields.length > 0 ? fields : commands}
        </div>
      </section>
    );
  }

  return (
    <ToolbarGroup
      disabled={disabled}
      data-q-slot="ribbon-group"
      data-q-pinned={pinned ? '' : undefined}
      className={styles.toolbarGroup}
    >
      <div className={styles.toolbarGroupBody} data-q-slot="ribbon-group-body">
        {children}
      </div>
      <div
        className={styles.toolbarGroupLabel}
        data-q-slot="ribbon-group-label"
        data-launcher={launcher ? '' : undefined}
      >
        {label}
        {launcherButton(false)}
      </div>
    </ToolbarGroup>
  );
}

export function QToolbarSeparator() {
  const { variant } = useToolbarContext();
  if (variant === 'sheet') return null;
  return <ToolbarSeparator data-q-slot="ribbon-separator" className={styles.toolbarSeparator} />;
}
