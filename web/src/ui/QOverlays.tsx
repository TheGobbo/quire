import {
  Dialog,
  DialogBackdrop,
  DialogClose,
  DialogContent,
  DialogDescription,
  DialogTitle,
} from '@ui-sdk/react/dialog';
import { X } from './icons';
import React from 'react';
import styles from './ui.module.css';

export type QDialogSize = 'sm' | 'md' | 'lg' | 'xl';

const PERSISTENT_OVERLAY_SELECTORS = [
  '[data-testid="guided-tour-card"]',
  '[data-testid="tour-bar"]',
  '[data-q-persistent-overlay]',
];
export const PERSISTENT_OVERLAY_QUERY = PERSISTENT_OVERLAY_SELECTORS.join(', ');

function isEventInPersistentOverlay(event: Event | undefined): boolean {
  if (!event) return false;
  if (typeof event.composedPath === 'function') {
    for (const node of event.composedPath()) {
      if (node instanceof Element && node.matches(PERSISTENT_OVERLAY_QUERY)) {
        return true;
      }
    }
  }
  const target = event.target;
  return target instanceof Element && target.closest(PERSISTENT_OVERLAY_QUERY) !== null;
}

export interface QDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  title: string;
  description?: string;
  wide?: boolean;
  size?: QDialogSize;
  testId?: string;
  footer?: React.ReactNode;
  children: React.ReactNode;
}

export function QDialog({
  open,
  onOpenChange,
  title,
  description,
  wide = false,
  size,
  testId,
  footer,
  children,
}: QDialogProps) {
  const resolvedSize: QDialogSize = size ?? (wide ? 'lg' : 'md');
  const sizeClass =
    resolvedSize === 'xl'
      ? styles.dialogXl
      : resolvedSize === 'lg'
        ? styles.dialogWide
        : resolvedSize === 'sm'
          ? styles.dialogSm
          : '';
  return (
    <Dialog
      open={open}
      persistentElements={PERSISTENT_OVERLAY_SELECTORS}
      onOpenChange={(next, details) => {
        if (
          !next &&
          details.reason === 'outside-press' &&
          isEventInPersistentOverlay(details.event)
        ) {
          details.cancel();
          return;
        }
        onOpenChange(next);
      }}
    >
      <DialogBackdrop className={styles.dialogBackdrop} />
      <DialogContent
        data-testid={testId}
        data-q-slot="dialog"
        className={`${styles.dialogContent} ${sizeClass}`}
      >
        <div className={styles.dialogHeader}>
          <div>
            <DialogTitle className={styles.dialogTitle}>{title}</DialogTitle>
            {description && (
              <DialogDescription className={styles.dialogDesc}>{description}</DialogDescription>
            )}
          </div>
          <DialogClose
            aria-label="Dismiss dialog"
            data-q-dialog-dismiss=""
            className={`${styles.btn} ${styles['btn-ghost']} ${styles['btn-xs']} ${styles['btn-iconOnly']}`}
          >
            <X size={15} aria-hidden="true" />
          </DialogClose>
        </div>
        <div className={styles.dialogBody} data-q-dialog-body="">
          {children}
        </div>
        {footer && (
          <div className={styles.dialogFooter} data-q-dialog-footer="">
            {footer}
          </div>
        )}
      </DialogContent>
    </Dialog>
  );
}

export interface QLightboxProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  title: string;
  closeLabel: string;
  toolbar?: React.ReactNode;
  testId?: string;
  children: React.ReactNode;
}

/** Full-bleed media viewer stacking above an open QDialog. */
export function QLightbox({
  open,
  onOpenChange,
  title,
  closeLabel,
  toolbar,
  testId,
  children,
}: QLightboxProps) {
  return (
    <Dialog open={open} onOpenChange={(next) => onOpenChange(next)}>
      <DialogBackdrop className={styles.lightboxBackdrop} />
      <DialogContent data-testid={testId} className={styles.lightboxContent}>
        <div className={styles.lightboxBar}>
          <DialogTitle className={styles.lightboxTitle}>{title}</DialogTitle>
          {toolbar}
          <DialogClose
            aria-label={closeLabel}
            className={`${styles.btn} ${styles['btn-ghost']} ${styles['btn-sm']} ${styles['btn-iconOnly']}`}
          >
            <X size={16} aria-hidden="true" />
          </DialogClose>
        </div>
        <div
          className={styles.lightboxBody}
          onClick={(e) => {
            if (e.target === e.currentTarget) onOpenChange(false);
          }}
        >
          {children}
        </div>
      </DialogContent>
    </Dialog>
  );
}

/**
 * The control that leaves an open QDialog: the last primary button in its footer (Save, Close,
 * Apply), else the header's dismiss button. Guidance overlays point here while a dialog is open.
 */
export function dialogExitButton(dialog: Element): HTMLElement | null {
  const primaries = dialog.querySelectorAll<HTMLElement>(
    '[data-q-dialog-footer] [data-q-variant="primary"]',
  );
  for (let i = primaries.length - 1; i >= 0; i -= 1) {
    const r = primaries[i].getBoundingClientRect();
    if (r.width > 0 && r.height > 0) return primaries[i];
  }
  return dialog.querySelector<HTMLElement>('[data-q-dialog-dismiss]');
}
