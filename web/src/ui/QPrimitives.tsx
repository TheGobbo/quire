import { ChevronRight, X } from './icons';
import React, { useEffect, useLayoutEffect, useRef } from 'react';
import { useUiLabels } from './labels';
import { useTopLayer } from './topLayer';
import btnStyles from './buttons.module.css';
import styles from './navigation.module.css';
import overlayStyles from './overlays.module.css';

export type QBadgeTone = 'neutral' | 'accent' | 'ok' | 'warn' | 'danger';

export interface QBadgeProps {
  children: React.ReactNode;
  tone?: QBadgeTone;
  className?: string;
  testId?: string;
  /** Hover/focus tip, shown by the global tip layer like `QButton`'s. */
  title?: string;
  /** Make tip-carrying badges keyboard focusable (`role="note"`, `tabIndex={0}`). */
  focusable?: boolean;
  ariaLabel?: string;
}

export function QBadge({
  children,
  tone = 'neutral',
  className,
  testId,
  title,
  focusable = false,
  ariaLabel,
}: QBadgeProps) {
  return (
    <span
      data-testid={testId}
      data-q-slot="badge"
      data-q-tip={title || undefined}
      role={focusable ? 'note' : undefined}
      tabIndex={focusable ? 0 : undefined}
      aria-label={ariaLabel}
      className={`${styles.badge} ${styles[`badge-${tone}`]} ${focusable ? styles.badgeFocusable : ''} ${className ?? ''}`}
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
  /** Optional follow-up, e.g. "Details" on an error that opens Diagnostics. */
  action?: { label: string; onClick: () => void };
}

interface Box {
  left: number;
  right: number;
  top: number;
  bottom: number;
}

const TOAST_DOCK_GAP_PX = 8;
const TOAST_DOCK_INSET_PX = 12;
/** Body height a dock always leaves: one field row plus the body's own padding. */
export const TOAST_DOCK_MIN_BODY_PX = 96;

function boxesOverlap(a: Box, b: Box): boolean {
  return a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom;
}

/**
 * Width cap for a toast stack docked inside a dialog `dialogWidth` px wide. `restingMaxWidth` is the
 * stack's own cap (`--q-toast-w` in overlays.module.css).
 */
export function toastDockMaxWidth(dialogWidth: number, restingMaxWidth: number): number {
  return Math.max(0, Math.min(restingMaxWidth, Math.floor(dialogWidth - 2 * TOAST_DOCK_INSET_PX)));
}

/** Whether the stack at its usual bottom-centre place would cover part of the dialog. */
export function toastStackTouchesDialog(stack: Box, dialog: Box): boolean {
  return boxesOverlap(stack, dialog);
}

/**
 * Height of the band that holds a stack `stackHeight` px tall with a gap above and below, or
 * `null` when the dialog body (`bodyHeight` px undocked) cannot give that up and still keep
 * `TOAST_DOCK_MIN_BODY_PX`. Below that floor the footer would leave the clipped frame.
 */
export function toastDockBand(stackHeight: number, bodyHeight: number): number | null {
  const band = Math.ceil(stackHeight) + 2 * TOAST_DOCK_GAP_PX;
  return band <= bodyHeight - TOAST_DOCK_MIN_BODY_PX ? band : null;
}

/**
 * Stack offsets that centre it in a dialog's reserved band, which ends at `bandBottom` (the footer
 * top, or the dialog's inner bottom edge without a footer). The stack is centred between `leftPx`
 * and `rightPx`, so the band reads the same in either writing direction.
 */
export function toastDockPlacement(
  dialog: Box,
  bandBottom: number,
  viewport: { width: number; height: number },
): { leftPx: number; rightPx: number; insetBlockEndPx: number } {
  return {
    leftPx: Math.round(dialog.left + TOAST_DOCK_INSET_PX),
    rightPx: Math.round(viewport.width - dialog.right + TOAST_DOCK_INSET_PX),
    insetBlockEndPx: Math.ceil(viewport.height - bandBottom + TOAST_DOCK_GAP_PX),
  };
}

/** A dialog holding the toast band: its frame is pinned at `frameHeightPx`. */
export interface ToastDock<D> {
  dialog: D;
  frameHeightPx: number;
  band: number;
}

/**
 * Moves the dock from `prev` to `target` (the dialog that should hold a band now, with its current
 * height, or `null`). `release` and `write` are the only writes to a dialog, and the caller keeps
 * the body's scroll offset across each. A dialog that stays docked keeps the frame it was pinned
 * at, so an update never unpins it to measure, and an unchanged band writes nothing.
 */
export function toastDockChange<D>(
  prev: ToastDock<D> | null,
  target: { dialog: D; band: number; heightPx: number } | null,
): { next: ToastDock<D> | null; release: D | null; write: boolean } {
  if (!target) return { next: null, release: prev?.dialog ?? null, write: false };
  if (prev && prev.dialog === target.dialog) {
    return {
      next: { dialog: prev.dialog, frameHeightPx: prev.frameHeightPx, band: target.band },
      release: null,
      write: prev.band !== target.band,
    };
  }
  return {
    next: { dialog: target.dialog, frameHeightPx: target.heightPx, band: target.band },
    release: prev?.dialog ?? null,
    write: true,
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

const TOAST_DOCK_ATTR = 'data-q-toast-dock';
/** Set on a docked dialog with no shown footer, so the band is padding at its end. */
const TOAST_DOCK_END_ATTR = 'data-q-toast-dock-end';
const TOAST_DOCK_ONE_ATTR = 'data-q-toast-dock-one';

function shownBox(el: Element): boolean {
  const r = el.getBoundingClientRect();
  return r.width > 0 && r.height > 0;
}

/** The dialog child that flexes to give up the band: the one holding `[data-q-dialog-body]`. */
function dialogBodyBox(dialog: HTMLElement): HTMLElement | null {
  let node = dialog.querySelector<HTMLElement>('[data-q-dialog-body]');
  while (node && node.parentElement !== dialog) node = node.parentElement;
  return node;
}

/** Runs a write that changes the dialog body's height without moving its scroll offset. */
function keepBodyScroll(dialog: HTMLElement, write: () => void): void {
  const body = dialog.querySelector<HTMLElement>('[data-q-dialog-body]');
  const top = body?.scrollTop ?? 0;
  write();
  if (body && body.scrollTop !== top) body.scrollTop = top;
}

/** Releases the band a dialog reserved for the toast stack. */
function undockDialog(dialog: HTMLElement): void {
  keepBodyScroll(dialog, () => {
    dialog.removeAttribute(TOAST_DOCK_ATTR);
    dialog.removeAttribute(TOAST_DOCK_END_ATTR);
    dialog.style.removeProperty('--q-toast-dock');
    dialog.style.removeProperty('--q-toast-dock-frame');
  });
}

/**
 * Keeps the stack at its bottom-centre place. While it would touch the top modal dialog, that
 * dialog reserves a band above its footer and the stack sits centred in it, so a notice never covers a
 * dialog control; the dialog keeps its size and place and its body gives up the height. When the
 * body cannot give up the whole stack, the band holds one notice (the newest error, else the
 * newest); when it cannot give up even that, the stack stays at its usual place. Otherwise the
 * stack is lifted above open bottom sheets.
 *
 * The dialog frame is pinned once, when it docks, at its height then; later updates read the
 * docked layout and write to the dialog only when the band changes, so content changes inside the
 * dialog (scroll cues, live previews) cost no dialog relayout and never move its scroll offset.
 */
function useToastPlacement(ref: React.RefObject<HTMLElement | null>, active: boolean, toasts: unknown): void {
  const updateRef = useRef<((force: boolean) => void) | null>(null);
  useLayoutEffect(() => {
    const el = ref.current;
    if (!active || !el) return;
    let frame = 0;
    let dock: ToastDock<HTMLElement> | null = null;
    // A viewport resize changes the dialog's natural height, so the pinned frame is measured again.
    // So does a bottom bar that comes, goes or changes height: full sheets end above the tutorial
    // strip (`--q-guide-dock-bottom`), so a frame pinned before the strip showed is too tall.
    let resized = false;
    let lastBarsKey: string | null = null;
    let lastDialog: HTMLElement | null = null;
    let lastKey = '';
    let observedSheets: Element[] = [];
    const sheetResizeObserver =
      typeof ResizeObserver !== 'undefined'
        ? new ResizeObserver(() => {
            schedule();
          })
        : null;
    const syncObservedSheets = (next: Element[]) => {
      if (!sheetResizeObserver) return;
      if (
        next.length === observedSheets.length &&
        next.every((node, i) => node === observedSheets[i])
      ) {
        return;
      }
      sheetResizeObserver.disconnect();
      observedSheets = next;
      for (const node of next) sheetResizeObserver.observe(node);
    };
    const resetStack = () => {
      el.removeAttribute('data-q-toast-docked');
      el.removeAttribute(TOAST_DOCK_ONE_ATTR);
      el.style.removeProperty('--q-toast-lift');
      el.style.removeProperty('--q-toast-max-w');
      el.style.removeProperty('--q-toast-left');
      el.style.removeProperty('--q-toast-right');
    };
    const liftAboveSheets = (sheets: HTMLElement[], floats: HTMLElement[] = []) => {
      if (sheets.length === 0 && floats.length === 0) return;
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
      if (lift > 0) el.style.setProperty('--q-toast-lift', `${Math.ceil(lift)}px`);
    };
    const moveDock = (target: { dialog: HTMLElement; band: number; heightPx: number } | null) => {
      const change = toastDockChange(dock, target);
      if (change.release) undockDialog(change.release);
      const next = change.next;
      if (next && change.write) {
        keepBodyScroll(next.dialog, () => {
          next.dialog.setAttribute(TOAST_DOCK_ATTR, '');
          // The exact border-box height (dialogs only translate, never scale); computed style
          // rounds to 3 decimals, which would shrink the frame by a layout unit.
          next.dialog.style.setProperty('--q-toast-dock-frame', `${next.frameHeightPx}px`);
          next.dialog.style.setProperty('--q-toast-dock', `${next.band}px`);
        });
      }
      dock = next;
    };
    const update = (force = false) => {
      frame = 0;
      // Dialogs mount in stacking order, so the last shown one is the modal the pointer can reach.
      const dialog = Array.from(document.querySelectorAll<HTMLElement>('[data-q-slot="dialog"]'))
        .filter(shownBox)
        .at(-1);
      // Modal sheets are dialogs and take the dock; non-modal bottom sheets and bottom bars that
      // mark themselves `data-q-toast-clear` (the tutorial strip and phone dock) lift the stack,
      // and so do bars marked `data-q-toast-float` (the canvas pill) the stack would cover.
      const visibleAutoSheets = Array.from(
        document.querySelectorAll<HTMLElement>(
          '[data-q-sheet="auto"]:not([data-q-slot="dialog"]), [data-q-toast-clear]',
        ),
      ).filter(shownBox);
      syncObservedSheets(visibleAutoSheets);
      const barsKey = visibleAutoSheets.map((s) => s.offsetHeight).join(' ');
      if (lastBarsKey !== null && barsKey !== lastBarsKey) resized = true;
      lastBarsKey = barsKey;

      if (!dialog) {
        lastDialog = null;
        lastKey = '';
        moveDock(null);
        resetStack();
        el.removeAttribute('data-q-dialog-open');
        el.toggleAttribute('data-q-sheet-open', visibleAutoSheets.length > 0);
        liftAboveSheets(
          visibleAutoSheets,
          Array.from(document.querySelectorAll<HTMLElement>('[data-q-toast-float]')).filter(shownBox),
        );
        return;
      }

      // Reads only until the skip check, so an update that changes nothing forces no layout.
      const bodyBox = dialogBodyBox(dialog);
      // A footer the layout hides (phone keyboard open) is not measured: its box reads as zero.
      const footerEl = dialog.querySelector<HTMLElement>(':scope > [data-q-dialog-footer]');
      const footer = footerEl && shownBox(footerEl) ? footerEl : null;
      const measure = () => ({
        rect: dialog.getBoundingClientRect(),
        bodyHeight: bodyBox?.getBoundingClientRect().height ?? 0,
        footerTop: footer?.getBoundingClientRect().top ?? null,
      });
      let m = measure();
      const key = [
        m.rect.left,
        m.rect.top,
        m.rect.width,
        m.rect.height,
        m.bodyHeight,
        m.footerTop ?? -1,
        window.innerWidth,
        window.innerHeight,
        document.documentElement.dir,
        visibleAutoSheets.length,
      ].join(' ');
      if (!force && !resized && dialog === lastDialog && key === lastKey) return;
      lastDialog = dialog;
      lastKey = key;

      if (resized && dock) {
        moveDock(null);
        m = measure();
      }
      resized = false;
      // The body height the dialog would have undocked at its pinned frame.
      const undockedBodyHeight = dock?.dialog === dialog ? m.bodyHeight + dock.band : m.bodyHeight;
      const frameHeightPx = dock?.dialog === dialog ? dock.frameHeightPx : m.rect.height;

      resetStack();
      el.setAttribute('data-q-dialog-open', '');
      el.toggleAttribute('data-q-sheet-open', visibleAutoSheets.length > 0);
      const restingMaxWidth = Number.parseFloat(getComputedStyle(el).getPropertyValue('--q-toast-w'));
      el.style.setProperty(
        '--q-toast-max-w',
        `${toastDockMaxWidth(m.rect.width, Number.isFinite(restingMaxWidth) ? restingMaxWidth : Infinity)}px`,
      );
      // The stack is fixed in the top layer, so these measurements lay out the stack alone.
      const stackRect = el.getBoundingClientRect();
      const touchesDialog = toastStackTouchesDialog(stackRect, m.rect);
      let band: number | null = null;
      if (bodyBox && touchesDialog) {
        band = toastDockBand(stackRect.height, undockedBodyHeight);
        if (band === null && el.childElementCount > 1) {
          el.setAttribute(TOAST_DOCK_ONE_ATTR, '');
          band = toastDockBand(el.getBoundingClientRect().height, undockedBodyHeight);
        }
      }
      if (band === null) {
        // No band (the stack misses the dialog, or the body cannot hold even one notice): every
        // notice shows, and a stack that touches the dialog lifts clear of its footer, or of the
        // whole modal sheet when it has no footer, so the dialog's actions stay reachable.
        el.removeAttribute(TOAST_DOCK_ONE_ATTR);
        el.style.removeProperty('--q-toast-max-w');
        moveDock(null);
        const clearOf =
          !touchesDialog ? [] : footer ? [footer] : dialog.matches('[data-q-sheet="auto"]') ? [dialog] : [];
        liftAboveSheets([...visibleAutoSheets, ...clearOf]);
        return;
      }

      // The band ends where the footer starts, and docking never moves the footer: the frame
      // keeps its height and the body gives up exactly the band.
      const bandBottom =
        m.footerTop ?? m.rect.bottom - Number.parseFloat(getComputedStyle(dialog).borderBottomWidth || '0');
      const place = toastDockPlacement(m.rect, bandBottom, {
        width: window.innerWidth,
        height: window.innerHeight,
      });
      moveDock({ dialog, band, heightPx: frameHeightPx });
      const atEnd = footer === null;
      if (dialog.hasAttribute(TOAST_DOCK_END_ATTR) !== atEnd) {
        keepBodyScroll(dialog, () => dialog.toggleAttribute(TOAST_DOCK_END_ATTR, atEnd));
      }
      el.setAttribute('data-q-toast-docked', '');
      el.style.setProperty('--q-toast-left', `${place.leftPx}px`);
      el.style.setProperty('--q-toast-right', `${place.rightPx}px`);
      el.style.setProperty('--q-toast-lift', `${place.insetBlockEndPx}px`);
    };
    const schedule = () => {
      if (frame === 0) frame = window.requestAnimationFrame(() => update());
    };
    const onResize = () => {
      resized = true;
      schedule();
    };
    // A sheet sliding in is measured at a shifted place; measure again once it comes to rest.
    const onDialogMotionEnd = (e: Event) => {
      if (e.target instanceof Element && e.target.matches('[data-q-slot="dialog"]')) schedule();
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
    // these mutations change nothing the dock reads, and update() returns before any write.
    const observer = new MutationObserver(schedule);
    observer.observe(document.body, { childList: true, subtree: true });
    window.addEventListener('resize', onResize);
    document.addEventListener('animationend', onDialogMotionEnd, true);
    document.addEventListener('transitionend', onDialogMotionEnd, true);
    return () => {
      updateRef.current = null;
      if (frame !== 0) window.cancelAnimationFrame(frame);
      observer.disconnect();
      sheetResizeObserver?.disconnect();
      window.removeEventListener('resize', onResize);
      document.removeEventListener('animationend', onDialogMotionEnd, true);
      document.removeEventListener('transitionend', onDialogMotionEnd, true);
      moveDock(null);
      el.removeAttribute('data-q-dialog-open');
      el.removeAttribute('data-q-sheet-open');
      resetStack();
    };
  }, [ref, active]);
  // A new or expired notice changes the stack height: place it before paint, keeping the dock.
  useLayoutEffect(() => {
    updateRef.current?.(true);
  }, [toasts]);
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
  useTopLayer(stackRef, toasts.length > 0, 4);
  useToastPlacement(stackRef, toasts.length > 0, toasts);

  const syncPause = () => {
    onPauseChange?.(hoverRef.current || focusRef.current);
  };

  useEffect(() => {
    if (toasts.length === 0) {
      hoverRef.current = false;
      focusRef.current = false;
      onPauseChange?.(false);
    } else if (focusRef.current) {
      const stack = stackRef.current;
      const active = document.activeElement;
      if (!stack || !active || !stack.contains(active)) {
        focusRef.current = false;
        onPauseChange?.(hoverRef.current);
      }
    }
  }, [toasts, onPauseChange]);

  const dismissOne = (id: number) => {
    // Release pointer pause after dismissing so any remaining toast sliding under a stationary
    // pointer keeps its normal auto-dismiss timer unless the pointer actively moves over it.
    hoverRef.current = false;
    focusRef.current = false;
    onPauseChange?.(false);
    onDismiss(id);
  };

  // Mounted while empty (hidden by CSS) so dialogs that open first keep it persistent; see QOverlays.
  return (
    <div
      ref={stackRef}
      className={overlayStyles.toastStack}
      role="region"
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
      onFocus={() => {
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
          <span>{toast.message}</span>
          {toast.action && (
            <button
              type="button"
              data-testid={`toast-action-${toast.tone}`}
              onClick={() => {
                toast.action?.onClick();
                dismissOne(toast.id);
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
    </div>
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
