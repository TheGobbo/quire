import { X } from './icons';
import React, { useLayoutEffect, useRef } from 'react';
import { useUiLabels } from './labels';
import { useTopLayer } from './topLayer';
import styles from './ui.module.css';

export type QBadgeTone = 'neutral' | 'accent' | 'ok' | 'warn' | 'danger';

export function QBadge({
  children,
  tone = 'neutral',
  className,
  testId,
  title,
}: {
  children: React.ReactNode;
  tone?: QBadgeTone;
  className?: string;
  testId?: string;
  /** Hover tip, shown by the global tip layer like `QButton`'s. */
  title?: string;
}) {
  return (
    <span
      data-testid={testId}
      data-q-slot="badge"
      data-q-tip={title || undefined}
      className={`${styles.badge} ${styles[`badge-${tone}`]} ${className ?? ''}`}
    >
      {children}
    </span>
  );
}

export function QSeparator() {
  return <div role="separator" className={styles.separator} data-q-slot="separator" />;
}

export interface QSectionHeadingProps {
  children: React.ReactNode;
  icon?: React.ReactNode;
  /** S2 ruled dialog section header: draws a trailing hairline rule across the row. */
  ruled?: boolean;
  as?: 'h2' | 'h3' | 'h4';
  className?: string;
  testId?: string;
}

/**
 * Dialog and panel section header in Quire's serif typography, with an optional leading icon and
 * trailing hairline rule (`ruled` for S2 option sections).
 */
export function QSectionHeading({
  children,
  icon,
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
      {children}
    </Tag>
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

/** Keeps the stack at its bottom-start place, tucked beside or lifted above open dialog footers. */
function useDialogFooterLift(ref: React.RefObject<HTMLElement | null>, active: boolean, toasts: unknown): void {
  useLayoutEffect(() => {
    const el = ref.current;
    if (!active || !el) return;
    let frame = 0;
    const update = () => {
      frame = 0;
      const dialogOpen = Array.from(document.querySelectorAll('[data-q-slot="dialog"]')).some((d) => {
        const r = d.getBoundingClientRect();
        return r.width > 0 && r.height > 0;
      });
      el.toggleAttribute('data-q-dialog-open', dialogOpen);
      el.style.removeProperty('--q-toast-lift');
      el.style.removeProperty('--q-toast-max-w');
      if (!dialogOpen) return;
      // The footer controls layoutAudit checks toasts against (FOOTER_CONTROL_QUERY).
      const controls = document.querySelectorAll(
        '[data-q-dialog-footer] :is(button, a, input, select, [role="button"])',
      );
      const buttons = Array.from(controls, (c) => c.getBoundingClientRect()).filter(
        (r) => r.width > 0 && r.height > 0,
      );
      if (buttons.length === 0) return;
      let stackRect = el.getBoundingClientRect();
      let lift = toastFooterLift(stackRect, buttons, window.innerHeight);
      if (lift > 0) {
        const rtl = getComputedStyle(el).direction === 'rtl';
        const lane = toastFooterLaneWidth(stackRect, buttons, rtl);
        if (lane !== null) {
          el.style.setProperty('--q-toast-max-w', `${lane}px`);
          stackRect = el.getBoundingClientRect();
          lift = toastFooterLift(stackRect, buttons, window.innerHeight);
          if (lift > 0) el.style.removeProperty('--q-toast-max-w');
        }
      }
      if (lift > 0) el.style.setProperty('--q-toast-lift', `${lift}px`);
    };
    const schedule = () => {
      if (frame === 0) frame = window.requestAnimationFrame(update);
    };
    update();
    // Dialogs open, close, and change height while a notice is shown.
    const observer = new MutationObserver(schedule);
    observer.observe(document.body, { childList: true, subtree: true });
    window.addEventListener('resize', schedule);
    return () => {
      if (frame !== 0) window.cancelAnimationFrame(frame);
      observer.disconnect();
      window.removeEventListener('resize', schedule);
      el.removeAttribute('data-q-dialog-open');
      el.style.removeProperty('--q-toast-lift');
      el.style.removeProperty('--q-toast-max-w');
    };
  }, [ref, active, toasts]);
}

export function QToastStack({
  toasts,
  onDismiss,
}: {
  toasts: ToastNotice[];
  onDismiss: (id: number) => void;
}) {
  const labels = useUiLabels();
  const stackRef = useRef<HTMLDivElement | null>(null);
  useTopLayer(stackRef, toasts.length > 0, 4);
  useDialogFooterLift(stackRef, toasts.length > 0, toasts);
  // Mounted while empty (hidden by CSS) so dialogs that open first keep it persistent; see QOverlays.
  return (
    <div
      ref={stackRef}
      className={styles.toastStack}
      role="region"
      aria-live="polite"
      data-testid="toast-stack"
    >
      {toasts.map((toast) => (
        <div
          key={toast.id}
          role={toast.tone === 'danger' ? 'alert' : 'status'}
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
                onDismiss(toast.id);
              }}
              className={`${styles.btn} ${styles['btn-ghost']} ${styles['btn-xs']}`}
            >
              {toast.action.label}
            </button>
          )}
          <button
            type="button"
            aria-label={labels.dismissNotice}
            onClick={() => onDismiss(toast.id)}
            className={`${styles.btn} ${styles['btn-ghost']} ${styles['btn-xs']} ${styles['btn-iconOnly']}`}
          >
            <X size={13} aria-hidden="true" />
          </button>
        </div>
      ))}
    </div>
  );
}
