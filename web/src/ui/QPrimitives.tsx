import { ChevronRight, X } from './icons';
import React, { useEffect, useLayoutEffect, useRef } from 'react';
import { useUiLabels } from './labels';
import { useTopLayer } from './topLayer';
import styles from './ui.module.css';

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
 * Dialog and panel section header in Quire's serif typography, with an optional leading icon,
 * trailing badge, and trailing hairline rule (`ruled` for S2 option sections).
 */
export function QSectionHeading({
  children,
  label,
  icon,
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
      {icon}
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

const MIN_TOAST_FOOTER_LANE_PX = 180;
const TOAST_FOOTER_GAP_PX = 8;

/**
 * Distance from the viewport bottom that lifts the toast stack clear of the dialog footer buttons
 * it would cover at its usual bottom-start place, or 0 when it covers none. `stack` is measured
 * without a lift, so the result never depends on a previous lift.
 */
export function toastFooterLift(stack: Box, buttons: readonly Box[], viewportHeight: number): number {
  let lift = 0;
  for (const b of buttons) {
    const covers = b.left < stack.right && stack.left < b.right && b.top < stack.bottom && stack.top < b.bottom;
    if (covers) lift = Math.max(lift, viewportHeight - b.top + TOAST_FOOTER_GAP_PX);
  }
  return lift;
}

/**
 * Available start-side width beside a dialog's footer buttons when narrowing the toast stack avoids
 * lifting it over the dialog body, or `null` when a button already sits near the start edge (e.g.
 * Reset Defaults) or the remaining lane would be too tight to read comfortably.
 */
export function toastFooterLaneWidth(
  stack: Box,
  buttons: readonly Box[],
  rtl = false,
): number | null {
  let lane = Number.POSITIVE_INFINITY;
  let overlappedVertically = false;
  for (const b of buttons) {
    if (b.top < stack.bottom && stack.top < b.bottom) {
      overlappedVertically = true;
      const gap = rtl ? stack.right - b.right - TOAST_FOOTER_GAP_PX : b.left - stack.left - TOAST_FOOTER_GAP_PX;
      lane = Math.min(lane, gap);
    }
  }
  if (!overlappedVertically || !Number.isFinite(lane)) return null;
  const width = Math.floor(lane);
  return width >= MIN_TOAST_FOOTER_LANE_PX ? width : null;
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
    lift = Math.max(lift, viewportHeight - restingTop + TOAST_FOOTER_GAP_PX);
  }
  if (lift <= 0) return 0;
  const maxLift = Math.max(
    TOAST_FOOTER_GAP_PX,
    viewportHeight - stackHeight - TOAST_FOOTER_GAP_PX,
  );
  return Math.min(lift, maxLift);
}

/** Keeps the stack at its bottom-start place, tucked beside or lifted above open dialog footers and bottom sheets. */
function useDialogFooterLift(ref: React.RefObject<HTMLElement | null>, active: boolean, toasts: unknown): void {
  useLayoutEffect(() => {
    const el = ref.current;
    if (!active || !el) return;
    let frame = 0;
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
    const update = () => {
      frame = 0;
      const dialogOpen = Array.from(document.querySelectorAll('[data-q-slot="dialog"]')).some((d) => {
        const r = d.getBoundingClientRect();
        return r.width > 0 && r.height > 0;
      });
      const visibleAutoSheets = Array.from(
        document.querySelectorAll<HTMLElement>('[data-q-sheet="auto"]'),
      ).filter((s) => {
        const r = s.getBoundingClientRect();
        return r.width > 0 && r.height > 0;
      });
      syncObservedSheets(visibleAutoSheets);
      const sheetOpen = visibleAutoSheets.length > 0;
      el.toggleAttribute('data-q-dialog-open', dialogOpen);
      el.toggleAttribute('data-q-sheet-open', sheetOpen);
      el.style.removeProperty('--q-toast-lift');
      el.style.removeProperty('--q-toast-max-w');
      if (!dialogOpen && !sheetOpen) return;

      let lift = 0;
      if (sheetOpen) {
        const stackHeight = el.getBoundingClientRect().height;
        const sheetMetrics = visibleAutoSheets.map((s) => {
          const r = s.getBoundingClientRect();
          const bottomRaw = Number.parseFloat(getComputedStyle(s).bottom);
          return {
            top: r.top,
            height: s.offsetHeight || r.height,
            bottomInset: Number.isFinite(bottomRaw) ? Math.max(0, bottomRaw) : 0,
          };
        });
        lift = Math.max(lift, toastBottomSheetLift(sheetMetrics, stackHeight, window.innerHeight));
      }

      if (dialogOpen) {
        // The footer controls layoutAudit checks toasts against (FOOTER_CONTROL_QUERY).
        const controls = document.querySelectorAll(
          '[data-q-dialog-footer] :is(button, a, input, select, [role="button"])',
        );
        const buttons = Array.from(controls, (c) => c.getBoundingClientRect()).filter(
          (r) => r.width > 0 && r.height > 0,
        );
        if (buttons.length > 0) {
          let stackRect = el.getBoundingClientRect();
          let dialogLift = toastFooterLift(stackRect, buttons, window.innerHeight);
          if (dialogLift > 0 && lift === 0) {
            const rtl = getComputedStyle(el).direction === 'rtl';
            const lane = toastFooterLaneWidth(stackRect, buttons, rtl);
            if (lane !== null) {
              el.style.setProperty('--q-toast-max-w', `${lane}px`);
              stackRect = el.getBoundingClientRect();
              dialogLift = toastFooterLift(stackRect, buttons, window.innerHeight);
              if (dialogLift > 0) el.style.removeProperty('--q-toast-max-w');
            }
          }
          lift = Math.max(lift, dialogLift);
        }
      }

      if (lift > 0) el.style.setProperty('--q-toast-lift', `${Math.ceil(lift)}px`);
    };
    const schedule = () => {
      if (frame === 0) frame = window.requestAnimationFrame(update);
    };
    update();
    // Dialogs and bottom sheets open, close, and change height while a notice is shown.
    const observer = new MutationObserver(schedule);
    observer.observe(document.body, { childList: true, subtree: true });
    window.addEventListener('resize', schedule);
    return () => {
      if (frame !== 0) window.cancelAnimationFrame(frame);
      observer.disconnect();
      sheetResizeObserver?.disconnect();
      window.removeEventListener('resize', schedule);
      el.removeAttribute('data-q-dialog-open');
      el.removeAttribute('data-q-sheet-open');
      el.style.removeProperty('--q-toast-lift');
      el.style.removeProperty('--q-toast-max-w');
    };
  }, [ref, active, toasts]);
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
  useDialogFooterLift(stackRef, toasts.length > 0, toasts);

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
      className={styles.toastStack}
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
          className={`${styles.toastItem} ${toast.tone !== 'neutral' ? styles[`toast-${toast.tone}`] : ''}`}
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
              className={`${styles.btn} ${styles['btn-ghost']} ${styles['btn-xs']}`}
            >
              {toast.action.label}
            </button>
          )}
          <button
            type="button"
            aria-label={labels.dismissNotice}
            onClick={() => dismissOne(toast.id)}
            className={`${styles.btn} ${styles['btn-ghost']} ${styles['btn-xs']} ${styles['btn-iconOnly']}`}
          >
            <X size={13} aria-hidden="true" />
          </button>
        </div>
      ))}
    </div>
  );
}
