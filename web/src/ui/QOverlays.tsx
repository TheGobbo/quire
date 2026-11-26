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
    <Dialog open={open} onOpenChange={(next) => onOpenChange(next)}>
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
            className={`${styles.btn} ${styles['btn-ghost']} ${styles['btn-xs']} ${styles['btn-iconOnly']}`}
          >
            <X size={15} aria-hidden="true" />
          </DialogClose>
        </div>
        <div className={styles.dialogBody}>{children}</div>
        {footer && <div className={styles.dialogFooter}>{footer}</div>}
      </DialogContent>
    </Dialog>
  );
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
