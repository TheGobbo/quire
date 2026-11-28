import {
  Dialog,
  DialogBackdrop,
  DialogClose,
  DialogContent,
  DialogDescription,
  DialogTitle,
} from '@ui-sdk/react/dialog';
import { Popover, PopoverContent, PopoverTrigger } from '@ui-sdk/react/popover';
import { Tooltip, TooltipContent, TooltipTrigger } from '@ui-sdk/react/tooltip';
import { X } from './icons';
import React from 'react';
import styles from './ui.module.css';

export type QDialogSize = 'sm' | 'md' | 'lg' | 'xl';

const PERSISTENT_OVERLAY_SELECTORS = [
  '[data-testid="guided-tour-card"]',
  '[data-testid="tour-bar"]',
  '[data-q-persistent-overlay]',
];
const PERSISTENT_OVERLAY_QUERY = PERSISTENT_OVERLAY_SELECTORS.join(', ');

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
        <div className={styles.dialogBody}>{children}</div>
        {footer && (
          <div className={styles.dialogFooter} data-q-dialog-footer="">
            {footer}
          </div>
        )}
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

export interface QPopoverProps {
  triggerLabel: string;
  triggerIcon?: React.ReactNode;
  testId?: string;
  children: React.ReactNode;
}

export function QPopover({ triggerLabel, triggerIcon, testId, children }: QPopoverProps) {
  return (
    <Popover>
      <PopoverTrigger
        data-testid={testId}
        className={`${styles.btn} ${styles['btn-secondary']} ${styles['btn-sm']}`}
      >
        {triggerIcon}
        <span>{triggerLabel}</span>
      </PopoverTrigger>
      <PopoverContent sideOffset={6} className={styles.popoverContent} data-q-slot="popover">
        {children}
      </PopoverContent>
    </Popover>
  );
}

export interface QTooltipProps {
  label: string;
  children: React.ReactNode;
}

export function QTooltip({ label, children }: QTooltipProps) {
  return (
    <Tooltip>
      <TooltipTrigger render={(props) => <span {...props}>{children}</span>} />
      <TooltipContent sideOffset={6} className={styles.tooltipContent}>
        {label}
      </TooltipContent>
    </Tooltip>
  );
}
