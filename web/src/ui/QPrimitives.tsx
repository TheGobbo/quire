import { X } from './icons';
import React, { useRef } from 'react';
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
  if (toasts.length === 0) return null;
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
