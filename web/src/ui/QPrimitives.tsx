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

/**
 * Distance from the viewport bottom that lifts the toast stack clear of the dialog footer buttons
 * it would cover at its usual bottom-start place, or 0 when it covers none. `stack` is measured
 * without a lift, so the result never depends on a previous lift.
 */
export function toastFooterLift(stack: Box, buttons: readonly Box[], viewportHeight: number): number {
  let lift = 0;
  for (const b of buttons) {
    const covers = b.left < stack.right && stack.left < b.right && b.top < stack.bottom && stack.top < b.bottom;
    if (covers) lift = Math.max(lift, viewportHeight - b.top + 8);
  }
  return lift;
}

/** Keeps the stack at its bottom-start place but above any open dialog's footer buttons. */
function useDialogFooterLift(ref: React.RefObject<HTMLElement | null>, active: boolean, toasts: unknown): void {
  useLayoutEffect(() => {
    const el = ref.current;
    if (!active || !el) return;
    let frame = 0;
    const update = () => {
      frame = 0;
      el.style.removeProperty('--q-toast-lift');
      // The footer controls layoutAudit checks toasts against (FOOTER_CONTROL_QUERY).
      const controls = document.querySelectorAll(
        '[data-q-dialog-footer] :is(button, a, input, select, [role="button"])',
      );
      const buttons = Array.from(controls, (c) => c.getBoundingClientRect()).filter(
        (r) => r.width > 0 && r.height > 0,
      );
      const lift = toastFooterLift(el.getBoundingClientRect(), buttons, window.innerHeight);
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
