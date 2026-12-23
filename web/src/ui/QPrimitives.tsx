import { createPortal } from 'react-dom';
import { ChevronRight, X } from './icons';
import React, { useEffect, useEffectEvent, useLayoutEffect, useRef } from 'react';
import { firstDialogTabStop, isDialogPlaceholder, isUsableFocusTarget, MODAL_LAYER_QUERY, MODAL_QUERY } from './dialogFocus';
import { useUiLabels } from './labels';
import { useTopLayer } from './topLayer';
import btnStyles from './buttons.module.css';
import styles from './navigation.module.css';
import overlayStyles from './overlays.module.css';

export type QBadgeTone = 'neutral' | 'accent' | 'ok' | 'warn' | 'danger';
export type QBadgeVariant = 'pill' | 'plain';

export interface QBadgeProps {
  children: React.ReactNode;
  tone?: QBadgeTone;
  variant?: QBadgeVariant;
  className?: string;
  testId?: string;
  /** Hover/focus tip, shown by the global tip layer like `QButton`'s. */
  title?: string;
  /** Make tip-carrying badges keyboard focusable (`role="note"`, `tabIndex={0}`). */
  focusable?: boolean;
  /** `false` inside a grid or other composite whose arrow keys reach the badge instead of Tab. */
  tabStop?: boolean;
  ariaLabel?: string;
}

export function QBadge({
  children,
  tone = 'neutral',
  variant = 'pill',
  className,
  testId,
  title,
  focusable = false,
  tabStop = true,
  ariaLabel,
}: QBadgeProps) {
  return (
    <span
      data-testid={testId}
      data-q-slot="badge"
      data-q-variant={variant === 'plain' ? 'plain' : undefined}
      data-q-tip={title || undefined}
      role={focusable ? 'note' : undefined}
      tabIndex={focusable ? (tabStop ? 0 : -1) : undefined}
      aria-label={ariaLabel}
      className={`${styles.badge} ${styles[`badge-${tone}`]} ${variant === 'plain' ? styles.badgePlain : ''} ${focusable ? styles.badgeFocusable : ''} ${className ?? ''}`}
    >
      {children}
    </span>
  );
}

export function QSeparator() {
  return <div role="separator" className={styles.separator} data-q-slot="separator" />;
}

export interface QSectionHeadingProps {
  children?: React.ReactNode;
  /** Plain-text label alternative to `children` for uniform heading composition. */
  label?: React.ReactNode;
  icon?: React.ReactNode;
  /** Optional trailing badge or metadata pill placed at the end of the heading row. */
  badge?: React.ReactNode;
  /** S2 ruled dialog section header: draws a trailing hairline rule across the row. */
  ruled?: boolean;
  as?: 'h2' | 'h3' | 'h4';
  className?: string;
  testId?: string;
}

/**
 * Dialog and panel section heading: text with an optional trailing badge and hairline rule
 * (`ruled`). Leading glyphs are omitted by design; `icon` stays accepted for caller compatibility.
 */
export function QSectionHeading({
  children,
  label,
  badge,
  ruled = false,
  as = 'h3',
  className,
  testId,
}: QSectionHeadingProps) {
  const Tag = as;
  return (
    <Tag
      data-testid={testId}
      data-q-slot="section-heading"
      data-ruled={ruled ? '' : undefined}
      className={`${styles.sectionHeading} ${className ?? ''}`}
    >
      {label ?? children}
      {badge && <span className={styles.sectionHeadingBadge}>{badge}</span>}
    </Tag>
  );
}

export interface QCollapsibleSectionProps {
  id: string;
  title: string;
  open: boolean;
  onToggle: () => void;
  /** Disabled (`aria-disabled="true"`) section head (focusable for its reason tip, cannot expand). */
  disabled?: boolean;
  /** Optional hover/focus/long-press tip on the section head (e.g. why a section is disabled). */
  tip?: string;
  /** Accessible name on the toggle button (e.g. "Image DPI, 4"). Defaults to `title`. */
  ariaLabel?: string;
  /** Fixed right-aligned count slot content (a `QBadge` or empty). */
  countSlot?: React.ReactNode;
  headRef?: React.Ref<HTMLButtonElement>;
  headTestId?: string;
  tutorialTarget?: string;
  bodyTestId?: string;
  className?: string;
  children: React.ReactNode;
}

/**
 * Shared sticky collapsible panel section (`DA-10`), used by the Craft Inspector dock, phone
 * inspector sheet, and grouped right-hand panels.
 */
export function QCollapsibleSection({
  id,
  title,
  open,
  onToggle,
  disabled = false,
  tip,
  ariaLabel,
  countSlot,
  headRef,
  headTestId,
  tutorialTarget,
  bodyTestId,
  className,
  children,
}: QCollapsibleSectionProps) {
  const bodyId = `q-panel-section-${id}`;
  return (
    <section className={`${styles.panelSection} ${className ?? ''}`} data-q-slot="panel-section">
      <button
        ref={headRef}
        type="button"
        className={styles.panelSectionHead}
        aria-expanded={disabled ? false : open}
        aria-controls={bodyId}
        aria-disabled={disabled ? 'true' : undefined}
        aria-label={ariaLabel ?? title}
        data-q-tip={tip || undefined}
        data-testid={headTestId}
        data-tutorial-target={tutorialTarget}
        data-q-slot="panel-section-head"
        onClick={() => {
          if (!disabled) onToggle();
        }}
      >
        <ChevronRight
          size={13}
          aria-hidden="true"
          className={`${styles.panelSectionChevron} ${!disabled && open ? styles.panelSectionChevronOpen : ''}`}
        />
        <span className={styles.panelSectionTitle}>{title}</span>
        <span className={styles.panelSectionCount} aria-hidden="true">
          {countSlot}
        </span>
      </button>
      {!disabled && open && (
        <div
          id={bodyId}
          className={styles.panelSectionBody}
          data-testid={bodyTestId}
          data-q-slot="panel-section-body"
        >
          {children}
        </div>
      )}
    </section>
  );
}

export interface ToastNotice {
  id: number;
  tone: 'ok' | 'warn' | 'danger' | 'neutral';
  message: string;
  /** A short, complete outcome and its subject when the full message cannot fit beside the actions. */
  summary?: { label: string; subject: string };
  /** Optional follow-up, e.g. "Details" on an error that opens Diagnostics. */
  action?: { label: string; onClick: () => void };
  persistent?: boolean;
  /** Called only when explicitly dismissed by the user (close button or action), not on timer expiry. */
  onDismiss?: () => void;
}

interface Box {
  left: number;
  right: number;
  top: number;
  bottom: number;
}

const TOAST_DOCK_GAP_PX = 8;
const TOAST_DOCK_INSET_PX = 12;
/** Body height a notice over the body's lower edge always leaves uncovered. */
export const TOAST_DOCK_MIN_BODY_PX = 96;

function boxesOverlap(a: Box, b: Box): boolean {
  return a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom;
}

/**
 * Width cap for a toast stack inside a dialog or canvas `width` px wide. `restingMaxWidth` is the
 * stack's own cap (`--q-toast-w` in overlays.module.css).
 */
export function toastDockMaxWidth(width: number, restingMaxWidth: number): number {
  return Math.max(0, Math.min(restingMaxWidth, Math.floor(width - 2 * TOAST_DOCK_INSET_PX)));
}

/** Whether the stack at its usual bottom-centre place would cover part of the dialog. */
export function toastStackTouchesDialog(stack: Box, dialog: Box): boolean {
  return boxesOverlap(stack, dialog);
}

/**
 * Whether a stack `stackHeight` px tall, with a gap above and below, can sit over the lower edge of
 * a dialog body `bodyHeight` px tall and still leave `TOAST_DOCK_MIN_BODY_PX` of it uncovered.
 */
export function toastFitsOverBody(stackHeight: number, bodyHeight: number): boolean {
  return Math.ceil(stackHeight) + 2 * TOAST_DOCK_GAP_PX <= bodyHeight - TOAST_DOCK_MIN_BODY_PX;
}

/**
 * Stack offsets that centre it on a dialog, just above `edge` (the footer top, or the dialog's
 * inner bottom edge without a footer). The stack is centred between `leftPx` and `rightPx`, so it
 * reads the same in either writing direction.
 */
export function toastDockPlacement(
  dialog: Box,
  edge: number,
  viewport: { width: number; height: number },
): { leftPx: number; rightPx: number; insetBlockEndPx: number } {
  return {
    leftPx: Math.round(dialog.left + TOAST_DOCK_INSET_PX),
    rightPx: Math.round(viewport.width - dialog.right + TOAST_DOCK_INSET_PX),
    insetBlockEndPx: Math.ceil(viewport.height - edge + TOAST_DOCK_GAP_PX),
  };
}

/**
 * Distance from the viewport bottom that lifts the toast stack clear of any open bottom
 * `QSheet size="auto"`, or 0 when no bottom sheet is visible. Uses untransformed resting height
 * so entrance animations never under-lift, and clamps so tall sheets never push toasts off-screen.
 */
export function toastBottomSheetLift(
  sheets: readonly { top: number; height: number; bottomInset?: number }[],
  stackHeight: number,
  viewportHeight: number,
): number {
  let lift = 0;
  for (const s of sheets) {
    if (s.height <= 0) continue;
    const restingTop = Math.min(s.top, viewportHeight - (s.bottomInset ?? 0) - s.height);
    lift = Math.max(lift, viewportHeight - restingTop + TOAST_DOCK_GAP_PX);
  }
  if (lift <= 0) return 0;
  const maxLift = Math.max(
    TOAST_DOCK_GAP_PX,
    viewportHeight - stackHeight - TOAST_DOCK_GAP_PX,
  );
  return Math.min(lift, maxLift);
}

const TOAST_DOCK_ONE_ATTR = 'data-q-toast-dock-one';
const TOAST_LANE_ATTR = 'data-q-toast-lane';

function shownBox(el: Element): boolean {
  const r = el.getBoundingClientRect();
  return r.width > 0 && r.height > 0;
}

// A sheet behind the active dialog can come later in the DOM and still have a box.
function activeModalLayer(): HTMLElement | null {
  return Array.from(document.querySelectorAll<HTMLElement>(MODAL_LAYER_QUERY))
    .filter((node) => !node.closest('[inert]') && shownBox(node))
    .at(-1) ?? null;
}

/** Preferred minimum for the regular footer row before trying compact notices. */
export const TOAST_LANE_MIN_PX = 200;
/** Space a notice in a footer row keeps from the row's content on either side. */
const TOAST_LANE_GAP_PX = 12;

/**
 * The widest stretch between `inner.left` and `inner.right` (a footer row's content box) that the
 * row's content leaves free, keeping `TOAST_LANE_GAP_PX` from each span in `taken`, or null when
 * it is narrower than the requested minimum.
 */
export function toastFooterLane(
  inner: { left: number; right: number },
  taken: readonly (readonly [number, number])[],
  minimum = TOAST_LANE_MIN_PX,
): { left: number; right: number } | null {
  const spans = taken
    .map(([l, r]) => [l - TOAST_LANE_GAP_PX, r + TOAST_LANE_GAP_PX] as const)
    .sort((x, y) => x[0] - y[0]);
  let best = { left: 0, right: 0 };
  let cursor = inner.left;
  const consider = (left: number, right: number) => {
    if (right - left > best.right - best.left) best = { left, right };
  };
  for (const [l, r] of spans) {
    consider(cursor, Math.min(l, inner.right));
    cursor = Math.max(cursor, r);
  }
  consider(cursor, inner.right);
  return best.right > best.left && best.right - best.left >= minimum ? best : null;
}

/** The complete compact row must fit, including wrapped messages and the buttons beside them. */
export function toastFitsFooterRow(height: number, rowHeight: number, overflow: number): boolean {
  return height > 0 && height <= rowHeight - 4 && overflow <= 0;
}

type ToastSlot = Box & { position: 'footer' | 'below' | 'beside' | 'above'; compact?: boolean };

function toastViewport(el: HTMLElement): Box {
  const css = getComputedStyle(el);
  const inset = (edge: keyof Box) =>
    Number.parseFloat(css.getPropertyValue(`--q-toast-safe-${edge}`)) || 0;
  return {
    top: inset('top'),
    left: inset('left'),
    right: window.innerWidth - inset('right'),
    bottom: window.innerHeight - inset('bottom'),
  };
}

/**
 * Keep the row as wide as the dialog unless wrapping requires more room.
 * Equal margins keep a tutorial rail outside both the wider row and the side stack.
 */
export function toastOutsideSlots(dialog: Box, viewport: Box): ToastSlot[] {
  const slots: ToastSlot[] = [];
  const margin = Math.min(dialog.left - viewport.left, viewport.right - dialog.right);
  const gap = TOAST_DOCK_GAP_PX / 2;
  const top = dialog.bottom + gap;
  const bottom = viewport.bottom - gap;
  const inset = Math.max(0, -margin);
  const left = dialog.left + inset;
  const right = dialog.right - inset;
  if (bottom > top) {
    if (right > left) slots.push({ position: 'below', top, bottom, left, right });
    const extra = margin - TOAST_DOCK_INSET_PX;
    if (extra > 0) slots.push({ position: 'below', top, bottom, left: left - extra, right: right + extra });
  }
  if (margin > 2 * TOAST_DOCK_INSET_PX) {
    slots.push({
      position: 'beside',
      left: dialog.right,
      right: dialog.right + margin,
      top: Math.max(dialog.top, viewport.top + gap),
      bottom: Math.min(dialog.bottom, bottom),
    });
  }
  // A bottom-aligned dialog can have no footer or side margin but room above it.
  const upper = { left, right, top: viewport.top + gap, bottom: dialog.top - gap };
  if (right > left && upper.bottom - upper.top > Math.max(0, bottom - top)) {
    slots.push({ ...upper, position: 'above' });
  }
  return slots;
}

/** The free stretch of a footer row (see `toastFooterLane`): its controls, text and icons take room. */
function footerLane(footer: HTMLElement, minimum: number): { left: number; right: number } | null {
  const f = footer.getBoundingClientRect();
  const cs = getComputedStyle(footer);
  const taken: [number, number][] = [];
  for (const node of footer.querySelectorAll<Element>('*')) {
    const content =
      node.matches('button, a, input, select, textarea, [role], svg, img') ||
      Array.from(node.childNodes).some((n) => n.nodeType === Node.TEXT_NODE && n.textContent?.trim());
    if (!content || !shownBox(node)) continue;
    const r = node.getBoundingClientRect();
    taken.push([r.left, r.right]);
  }
  return toastFooterLane(
    {
      left: f.left + Number.parseFloat(cs.paddingLeft || '0'),
      right: f.right - Number.parseFloat(cs.paddingRight || '0'),
    },
    taken,
    minimum,
  );
}

/**
 * A notice never changes the dialog's layout. When the stack touches a modal, try its free
 * footer space first, then the margins of the dialog before covering the body.
 * A short body shows one notice when that keeps the rest of the form usable.
 */
function useToastPlacement(
  host: HTMLElement,
  ref: React.RefObject<HTMLElement | null>,
  toasts: ToastNotice[],
  onDismiss: (id: number) => void,
  releaseInteraction: () => void,
): void {
  const active = toasts.length > 0;
  const currentNotices = useEffectEvent(() => toasts);
  const dismiss = useEffectEvent(onDismiss);
  const updateRef = useRef<((force: boolean) => void) | null>(null);
  useLayoutEffect(() => {
    const el = ref.current;
    if (!active || !el) return;
    let frame = 0;
    // A bottom bar that comes, goes or changes height (the tutorial strip, a sheet) moves the stack
    // without changing anything in the dialog, so it forces the next update.
    let barsChanged = false;
    let lastBarsKey: string | null = null;
    // What the footer row holds (a button that appears, a label that grows) moves its free stretch
    // without moving the dialog, so a change inside the observed row forces the next update.
    let footerChanged = false;
    let observedFooter: HTMLElement | null = null;
    const footerObserver = new MutationObserver(() => {
      footerChanged = true;
      schedule();
    });
    const observeFooter = (footer: HTMLElement | null) => {
      if (footer === observedFooter) return;
      footerObserver.disconnect();
      observedFooter = footer;
      if (footer) {
        footerObserver.observe(footer, {
          childList: true,
          subtree: true,
          characterData: true,
          attributes: true,
          attributeFilter: ['class', 'style', 'hidden'],
        });
      }
    };
    // The portal joins each new modal's Tab cycle. Its notices still belong to the layer
    // where they appeared. An alert that outlives a closed modal must not retain its DOM.
    const origins = new WeakMap<ToastNotice, WeakRef<HTMLElement>>();
    const interacting = () => el.contains(document.activeElement) || !!el.querySelector(':hover, :focus-within');
    const retireWorkspaceSuccesses = (notices: ToastNotice[]) => {
      for (const notice of notices) {
        if (notice.tone === 'ok' && !notice.persistent && !notice.action && origins.get(notice)?.deref() === document.body) {
          dismiss(notice.id);
        }
      }
    };
    let lastDialog: HTMLElement | null = null;
    let lastKey = '';
    let observedBounds: Element[] = [];
    const boundsObserver =
      typeof ResizeObserver !== 'undefined'
        ? new ResizeObserver(() => {
            schedule();
          })
        : null;
    const syncObservedBounds = (next: Element[]) => {
      if (!boundsObserver) return;
      if (
        next.length === observedBounds.length &&
        next.every((node, i) => node === observedBounds[i])
      ) {
        return;
      }
      boundsObserver.disconnect();
      observedBounds = next;
      for (const node of next) boundsObserver.observe(node);
    };
    const resetStack = () => {
      if (el.getAttribute(TOAST_LANE_ATTR) === 'compact') {
        for (const card of el.children) card.removeAttribute('data-q-tip');
      }
      el.removeAttribute(TOAST_LANE_ATTR);
      el.removeAttribute('data-q-toast-docked');
      el.removeAttribute('data-q-toast-edge');
      el.removeAttribute('data-q-toast-deferred');
      el.removeAttribute(TOAST_DOCK_ONE_ATTR);
      el.style.removeProperty('--q-toast-lift');
      el.style.removeProperty('--q-toast-max-w');
      el.style.removeProperty('--q-toast-left');
      el.style.removeProperty('--q-toast-right');
    };
    const capStackWidth = (width: number) => {
      const cap = Number.parseFloat(getComputedStyle(el).getPropertyValue('--q-toast-w'));
      const maxWidth = toastDockMaxWidth(width, Number.isFinite(cap) ? cap : Infinity);
      el.style.setProperty('--q-toast-max-w', `${maxWidth}px`);
    };
    const liftAboveSheets = (sheets: HTMLElement[], floats: HTMLElement[] = []) => {
      if (sheets.length === 0 && floats.length === 0) return false;
      const stackRect = el.getBoundingClientRect();
      const sheetMetrics: { top: number; height: number; bottomInset?: number }[] = sheets.map((s) => {
        const r = s.getBoundingClientRect();
        const bottomRaw = Number.parseFloat(getComputedStyle(s).bottom);
        return {
          top: r.top,
          height: s.offsetHeight || r.height,
          bottomInset: Number.isFinite(bottomRaw) ? Math.max(0, bottomRaw) : 0,
        };
      });
      // A bar floating over the canvas (the canvas pill), alone or riding above the bottom bars:
      // the stack clears it wherever the two share columns.
      for (const f of floats) {
        const r = f.getBoundingClientRect();
        if (r.left < stackRect.right && r.right > stackRect.left) sheetMetrics.push({ top: r.top, height: r.height });
      }
      const lift = toastBottomSheetLift(sheetMetrics, stackRect.height, window.innerHeight);
      if (lift <= 0) return false;
      el.style.setProperty('--q-toast-lift', `${Math.ceil(lift)}px`);
      return stackRect.bottom > window.innerHeight - Math.ceil(lift);
    };
    const update = (force = false) => {
      frame = 0;
      const modal = activeModalLayer();
      // Persistent overlays accept clicks, but the SDK Tab cycle only includes modal descendants.
      // Moving the portal keeps the same notice nodes. Reattach a popover closed by the move.
      const owner = modal ?? document.body;
      const notices = currentNotices();
      for (const notice of notices) {
        if (!origins.has(notice)) origins.set(notice, new WeakRef(owner));
      }
      const moved = host.parentElement !== owner;
      if (moved) {
        // A retiring dialog can remove the focused node without firing blur or mouseleave.
        releaseInteraction();
        owner.append(host);
        if (el.hasAttribute('popover') && !el.matches(':popover-open')) el.showPopover();
      }
      const dialog = modal?.matches(MODAL_QUERY) ? modal : null;
      // Modal sheets are dialogs and hold the stack; non-modal bottom sheets and bottom bars that
      // mark themselves `data-q-toast-clear` (the tutorial strip and phone dock) lift the stack,
      // and so do bars marked `data-q-toast-float` (the canvas pill) the stack would cover.
      const visibleAutoSheets = Array.from(
        document.querySelectorAll<HTMLElement>(
          '[data-q-sheet="auto"]:not([data-q-slot="dialog"]), [data-q-toast-clear]',
        ),
      ).filter(shownBox);
      // The toolbar stays centred in the canvas as its side panels resize. Sheets and
      // dialogs keep their own placement even when the canvas remains visible behind them.
      const area = !dialog && visibleAutoSheets.length === 0
        ? document.querySelector<HTMLElement>('[data-q-toast-area]')
        : null;
      syncObservedBounds(area ? [area] : visibleAutoSheets);
      const barsKey = visibleAutoSheets.map((s) => s.offsetHeight).join(' ');
      if (lastBarsKey !== null && barsKey !== lastBarsKey) barsChanged = true;
      lastBarsKey = barsKey;

      if (!dialog) {
        lastDialog = null;
        lastKey = '';
        observeFooter(null);
        const rect = area?.getBoundingClientRect();
        resetStack();
        el.removeAttribute('data-q-dialog-open');
        el.toggleAttribute('data-q-toast-edge', !modal && !area && visibleAutoSheets.length === 0);
        el.toggleAttribute('data-q-sheet-open', visibleAutoSheets.length > 0);
        if (rect && rect.width > 0 && rect.height > 0) {
          capStackWidth(rect.width);
          el.style.setProperty('--q-toast-left', `${rect.left}px`);
          el.style.setProperty('--q-toast-right', `${window.innerWidth - rect.right}px`);
        }
        const lifted = liftAboveSheets(
          visibleAutoSheets,
          Array.from(document.querySelectorAll<HTMLElement>('[data-q-toast-float]')).filter(shownBox),
        );
        // A notice lifted clear of a canvas action can otherwise cover the ribbon.
        if (lifted && !modal && rect && rect.width > 0 && rect.height > 0 &&
            el.getBoundingClientRect().top < rect.top && !interacting()) {
          retireWorkspaceSuccesses(notices);
        }
        return;
      }

      // Reads only until the skip check, so an update that changes nothing forces no layout.
      const body = dialog.querySelector<HTMLElement>('[data-q-dialog-body]');
      // A body can pin its own action row. Only the lowest visible footer reserves space.
      let footer: HTMLElement | null = null;
      let footerTop: number | null = null;
      for (const node of dialog.querySelectorAll<HTMLElement>('[data-q-dialog-footer]')) {
        if (node.closest(MODAL_QUERY) !== dialog || !shownBox(node)) continue;
        const top = node.getBoundingClientRect().top;
        if (footerTop === null || top > footerTop) {
          footer = node;
          footerTop = top;
        }
      }
      observeFooter(footer);
      const rect = dialog.getBoundingClientRect();
      const bodyTop = body?.getBoundingClientRect().top ?? 0;
      // A loading placeholder has no controls yet. Wait for the real footer
      // before deciding whether a previous success must be dismissed.
      const loading = isDialogPlaceholder(body, footer);
      const viewport = toastViewport(el);
      const key = [
        viewport.left, viewport.right, viewport.top, viewport.bottom,
        loading,
        rect.left,
        rect.top,
        rect.width,
        rect.height,
        bodyTop,
        footerTop ?? -1,
        window.innerWidth,
        window.innerHeight,
        document.documentElement.dir,
        visibleAutoSheets.length,
      ].join(' ');
      if (!force && !barsChanged && !footerChanged && dialog === lastDialog && key === lastKey) return;
      lastDialog = dialog;
      lastKey = key;
      barsChanged = false;
      footerChanged = false;

      resetStack();
      el.setAttribute('data-q-dialog-open', '');
      el.toggleAttribute('data-q-sheet-open', visibleAutoSheets.length > 0);
      capStackWidth(rect.width);
      // A bar under the dialog can be taller than the stack, which then rests on the bar alone.
      // Lift it first: what counts is whether it touches the dialog where it would show.
      liftAboveSheets(visibleAutoSheets);
      // The stack is fixed in the top layer, so these measurements lay out the stack alone.
      const stackRect = el.getBoundingClientRect();
      const touchesDialog = toastStackTouchesDialog(stackRect, rect);
      // The stack's lower edge: just above the action row, else the dialog's inner bottom edge.
      const edge = footerTop ?? rect.bottom - Number.parseFloat(getComputedStyle(dialog).borderBottomWidth || '0');
      const fresh = notices.some((notice) => origins.get(notice)?.deref() === owner);
      if (touchesDialog) {
        const slots = loading || visibleAutoSheets.length
          ? []
          : toastOutsideSlots(rect, viewport);
        const lane = footer && footerLane(footer, fresh ? 0 : TOAST_LANE_MIN_PX);
        if (lane && footer) {
          const { top, bottom } = footer.getBoundingClientRect();
          const slot: ToastSlot = { ...lane, position: 'footer', top, bottom };
          if (lane.right - lane.left >= TOAST_LANE_MIN_PX) slots.unshift(slot);
          // Try every full-size slot first. New notices can also share a compact row
          // if the complete outcomes and all the buttons fit at their natural widths.
          if (fresh) slots.push({ ...slot, compact: true });
        }
        for (const slot of slots) {
          const width = slot.right - slot.left;
          const beside = slot.position === 'beside';
          el.setAttribute(TOAST_LANE_ATTR, slot.compact ? 'compact' : beside ? 'beside' : '');
          if (beside) capStackWidth(width);
          else el.style.setProperty('--q-toast-max-w', `${Math.floor(width)}px`);
          const { width: measured, height } = el.getBoundingClientRect();
          const overflow = Math.max(el.scrollWidth - el.clientWidth, measured - width);
          const room = slot.bottom - slot.top;
          const fits = slot.position === 'footer'
            ? toastFitsFooterRow(height, room, overflow)
            : height > 0 && height <= room && overflow <= 0;
          if (!fits) continue;

          if (slot.compact) {
            notices.forEach((notice, i) => {
              if (notice.summary) el.children[i]?.setAttribute('data-q-tip', notice.message);
            });
          }
          el.setAttribute('data-q-toast-docked', slot.position === 'footer' ? '' : slot.position);
          el.style.setProperty('--q-toast-left', `${Math.round(slot.left)}px`);
          el.style.setProperty('--q-toast-right', `${Math.round(window.innerWidth - slot.right)}px`);
          const lift = window.innerHeight - slot.bottom + (beside ? 0 : (room - height) / 2);
          el.style.setProperty('--q-toast-lift', `${Math.round(lift)}px`);
          return;
        }
        el.removeAttribute(TOAST_LANE_ATTR);
        capStackWidth(rect.width);
      }

      // Earlier notices may use a free margin or footer, never a new task's body.
      // Keep their timers and actions. Only a plain workspace success can retire early.
      if (touchesDialog && !loading && (moved || !interacting())) {
        retireWorkspaceSuccesses(notices);
        if (body && !fresh) {
          el.setAttribute('data-q-toast-deferred', '');
          return;
        }
      }

      // The body above that edge, which the stack partly covers.
      const room = edge - bodyTop;
      let fits = false;
      if (body && touchesDialog) {
        fits = toastFitsOverBody(stackRect.height, room);
        if (!fits && el.childElementCount > 1) {
          el.setAttribute(TOAST_DOCK_ONE_ATTR, '');
          fits = toastFitsOverBody(el.getBoundingClientRect().height, room);
        }
      }

      if (!fits) {
        // The stack misses the dialog, or the body is too short even for one notice: every notice
        // shows, and a stack that touches the dialog lifts clear of its footer, or of the whole
        // modal sheet when it has no footer, so the dialog's actions stay reachable.
        el.removeAttribute(TOAST_DOCK_ONE_ATTR);
        el.style.removeProperty('--q-toast-max-w');
        const clearOf =
          !touchesDialog ? [] : footer ? [footer] : dialog.matches('[data-q-sheet="auto"]') ? [dialog] : [];
        liftAboveSheets([...visibleAutoSheets, ...clearOf]);
        return;
      }

      // Over the body's lower edge, just above the footer; the dialog itself is never written to.
      const place = toastDockPlacement(rect, edge, { width: window.innerWidth, height: window.innerHeight });
      el.setAttribute('data-q-toast-docked', '');
      el.style.setProperty('--q-toast-left', `${place.leftPx}px`);
      el.style.setProperty('--q-toast-right', `${place.rightPx}px`);
      el.style.setProperty('--q-toast-lift', `${place.insetBlockEndPx}px`);

    };
    const schedule = () => {
      if (frame === 0) frame = window.requestAnimationFrame(() => update());
    };
    // A sheet sliding in is measured at a shifted place; measure again once it comes to rest.
    const onDialogMotionEnd = (e: Event) => {
      if (e.target instanceof Element && e.target.matches(MODAL_QUERY)) schedule();
    };
    updateRef.current = (force) => {
      if (frame !== 0) {
        window.cancelAnimationFrame(frame);
        frame = 0;
      }
      update(force);
    };
    update(true);
    // Dialogs and bottom sheets open, close, and change height while a notice is shown. Most of
    // these mutations change nothing the stack reads, and update() returns before any write.
    const observer = new MutationObserver(schedule);
    observer.observe(document.body, { childList: true, subtree: true, attributeFilter: ['inert'] });
    window.addEventListener('resize', schedule);
    document.addEventListener('animationend', onDialogMotionEnd, true);
    document.addEventListener('transitionend', onDialogMotionEnd, true);
    return () => {
      updateRef.current = null;
      if (frame !== 0) window.cancelAnimationFrame(frame);
      observer.disconnect();
      footerObserver.disconnect();
      boundsObserver?.disconnect();
      window.removeEventListener('resize', schedule);
      document.removeEventListener('animationend', onDialogMotionEnd, true);
      document.removeEventListener('transitionend', onDialogMotionEnd, true);
      el.removeAttribute('data-q-dialog-open');
      el.removeAttribute('data-q-sheet-open');
      resetStack();
    };
  }, [ref, active, host, releaseInteraction]);
  // A new or expired notice changes the stack height: place it before paint.
  useLayoutEffect(() => {
    updateRef.current?.(true);
  }, [toasts]);
}

// A portal's keyboard events bubble through its React parent, outside the modal's Tab handler.
// Only wrap at a boundary within the notices. The SDK handles entry from the rest of the dialog.
function wrapNoticeTab(event: React.KeyboardEvent<HTMLDivElement>) {
  if (event.key !== 'Tab' || event.defaultPrevented) return;
  const stack = event.currentTarget;
  const owner = stack.closest<HTMLElement>(MODAL_LAYER_QUERY);
  if (!owner || owner.closest('[inert]')) return;
  const last = Array.from(stack.querySelectorAll('button')).filter(shownBox).at(-1);
  if (!last || (!event.shiftKey && event.target !== last)) return;
  const first = firstDialogTabStop(owner);
  if (event.shiftKey && event.target !== first) return;
  event.preventDefault();
  (event.shiftKey ? last : first).focus({ preventScroll: true });
}

export function QToastStack({
  toasts,
  onDismiss,
  onPauseChange,
}: {
  toasts: ToastNotice[];
  onDismiss: (id: number) => void;
  onPauseChange?: (paused: boolean) => void;
}) {
  const labels = useUiLabels();
  const stackRef = useRef<HTMLDivElement | null>(null);
  const hoverRef = useRef(false);
  const focusRef = useRef(false);
  const lastFocus = useRef<HTMLElement | null>(null);
  const active = toasts.length > 0;
  const [host] = React.useState(() => {
    const node = document.createElement('div');
    node.style.display = 'contents';
    return node;
  });
  useLayoutEffect(() => {
    document.body.append(host);
    return () => host.remove();
  }, [host, active]);
  const releaseInteraction = React.useCallback(() => {
    lastFocus.current = null;
    hoverRef.current = false;
    focusRef.current = false;
    onPauseChange?.(false);
  }, [onPauseChange]);
  useTopLayer(stackRef, active, 4);
  useToastPlacement(host, stackRef, toasts, onDismiss, releaseInteraction);

  const syncPause = () => {
    onPauseChange?.(hoverRef.current || focusRef.current);
  };

  useEffect(() => {
    // An expired or superseded notice can leave the document without keyboard focus.
    const back = lastFocus.current;
    if (
      focusRef.current && document.activeElement === document.body &&
      isUsableFocusTarget(back) && back.closest(MODAL_LAYER_QUERY) === activeModalLayer()
    ) {
      back.focus({ preventScroll: true });
    }
    if (toasts.length === 0) {
      releaseInteraction();
    } else if (focusRef.current) {
      const stack = stackRef.current;
      const active = document.activeElement;
      if (!stack || !active || !stack.contains(active)) {
        focusRef.current = false;
        onPauseChange?.(hoverRef.current);
      }
    }
  }, [toasts, onPauseChange, releaseInteraction]);

  const dismissOne = (id: number) => {
    // Restore the opener before an action opens a new dialog and records its return target.
    const stack = stackRef.current;
    if (stack?.contains(document.activeElement)) {
      const back = lastFocus.current;
      const owner = stack.closest<HTMLElement>(MODAL_LAYER_QUERY);
      const target = isUsableFocusTarget(back) && (!owner || owner.contains(back))
        ? back
        : owner && firstDialogTabStop(owner, stack);
      target?.focus({ preventScroll: true });
    }
    // A toast sliding under a stationary pointer keeps its timer until the pointer moves.
    releaseInteraction();
    onDismiss(id);
  };

  // Mounted while empty (hidden by CSS) so dialogs that open first keep it persistent; see QOverlays.
  return createPortal(
    <div
      ref={stackRef}
      className={overlayStyles.toastStack}
      aria-live="polite"
      data-testid="toast-stack"
      onMouseEnter={() => {
        hoverRef.current = true;
        syncPause();
      }}
      onMouseMove={() => {
        if (hoverRef.current) return;
        hoverRef.current = true;
        syncPause();
      }}
      onMouseLeave={() => {
        hoverRef.current = false;
        syncPause();
      }}
      onKeyDown={wrapNoticeTab}
      onFocus={(event) => {
        if (!focusRef.current) {
          lastFocus.current = event.relatedTarget instanceof HTMLElement ? event.relatedTarget : null;
        }
        focusRef.current = true;
        syncPause();
      }}
      onBlur={(e) => {
        if (e.currentTarget.contains(e.relatedTarget as Node | null)) return;
        focusRef.current = false;
        syncPause();
      }}
    >
      {toasts.map((toast) => (
        <div
          key={toast.id}
          role={toast.tone === 'danger' ? 'alert' : 'status'}
          tabIndex={0}
          data-testid={`toast-${toast.tone}`}
          // Marked on each toast (not the stack) so clicks keep modals open and layoutAudit keeps its TOAST_QUERY check.
          data-q-persistent-overlay=""
          className={`${overlayStyles.toastItem} ${toast.tone !== 'neutral' ? overlayStyles[`toast-${toast.tone}`] : ''}`}
        >
          <span className={overlayStyles.toastMessage}>{toast.message}</span>
          {toast.summary && (
            <span aria-hidden="true" className={overlayStyles.toastSummary}>
              <strong>{toast.summary.label}</strong>
              <span>{toast.summary.subject}</span>
            </span>
          )}
          {toast.action && (
            <button
              type="button"
              data-testid={`toast-action-${toast.tone}`}
              onClick={() => {
                dismissOne(toast.id);
                toast.action?.onClick();
              }}
              className={`${btnStyles.btn} ${btnStyles['btn-ghost']} ${btnStyles['btn-xs']}`}
            >
              {toast.action.label}
            </button>
          )}
          <button
            type="button"
            aria-label={labels.dismissNotice}
            onClick={() => dismissOne(toast.id)}
            className={`${btnStyles.btn} ${btnStyles['btn-ghost']} ${btnStyles['btn-xs']} ${btnStyles['btn-iconOnly']}`}
          >
            <X size={13} aria-hidden="true" />
          </button>
        </div>
      ))}
    </div>,
    host,
  );
}

export interface QSubGroupProps {
  /** Muted sub-label above the group. */
  label: string;
  children: React.ReactNode;
  /** Dims the hairline and label while every control inside is off. */
  off?: boolean;
  testId?: string;
}

/** A quiet group of related fields inside a section: hairline start rule and muted sub-label. */
export function QSubGroup({ label, children, off = false, testId }: QSubGroupProps) {
  return (
    <div
      className={styles.subGroup}
      role="group"
      aria-label={label}
      data-q-slot="sub-group"
      data-off={off ? '' : undefined}
      data-testid={testId}
    >
      <span className={styles.subGroupLabel} aria-hidden="true">
        {label}
      </span>
      {children}
    </div>
  );
}
