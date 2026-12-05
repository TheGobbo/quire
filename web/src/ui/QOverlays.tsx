import {
  Dialog,
  DialogBackdrop,
  DialogClose,
  DialogContent,
  DialogDescription,
  DialogTitle,
} from '@ui-sdk/react/dialog';
import { Button } from '@ui-sdk/react/button';
import { ChevronDown, X } from './icons';
import { useUiLabels } from './labels';
import { QButton } from './QButton';
import { useVerticalScrollEdges } from './useVerticalScrollEdges';
import React from 'react';
import styles from './ui.module.css';

export interface QScrollCueProps {
  visible: boolean;
  /** Matches the scrollable container's surface so the fade dissolves cleanly into it. */
  surface?: 'surface' | 'subtle';
}

/**
 * Subtle non-interactive bottom-edge fade and chevron shown when a long dialog or controls pane
 * has controls below the fold. Uses `pointer-events: none` so it never occludes controls.
 */
export function QScrollCue({ visible, surface = 'surface' }: QScrollCueProps) {
  if (!visible) return null;
  return (
    <div
      className={`${styles.scrollCue} ${surface === 'subtle' ? styles.scrollCueSubtle : ''}`}
      aria-hidden="true"
      data-testid="dialog-scroll-cue"
    >
      <span className={styles.scrollCuePill}>
        <ChevronDown size={12} strokeWidth={2.25} aria-hidden="true" />
      </span>
    </div>
  );
}

export type QDialogSize = 'sm' | 'md' | 'lg' | 'xl';

const PERSISTENT_OVERLAY_SELECTORS = [
  '[data-testid="guided-tour-card"]',
  '[data-testid="tour-bar"]',
  '[data-q-persistent-overlay]',
];
export const PERSISTENT_OVERLAY_QUERY = PERSISTENT_OVERLAY_SELECTORS.join(', ');
/**
 * @ui-sdk resolves `persistentElements` once, when a dialog opens. The toast stack and tour host
 * stay mounted (empty when idle) so a notice or tour card raised later still counts as inside the
 * dialog and its buttons take clicks. Neither host is in PERSISTENT_OVERLAY_QUERY: layoutAudit
 * measures visible toasts and `tour-bar`, not their empty wrappers.
 */
const DIALOG_PERSISTENT_ELEMENTS = [
  ...PERSISTENT_OVERLAY_SELECTORS,
  '[data-testid="toast-stack"]',
  '[data-testid="tour-layer-host"]',
];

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

/**
 * Blurs a focused `QNumberInput` inside `root` so it commits its typed value. Escape, an outside
 * press, or a button an agent presses without moving focus would otherwise act on the old value.
 */
export function flushFocusedNumberInput(root: Element | null) {
  const active = document.activeElement;
  if (
    root &&
    active instanceof HTMLInputElement &&
    root.contains(active) &&
    active.closest('[data-q-slot="number-input"]')
  ) {
    active.blur();
  }
}

/**
 * Unsaved work in a dialog. While `dirty`, every exit (header dismiss, footer close, Escape,
 * outside press) asks before it closes. The strings come from the caller so `ui/` stays free of
 * i18n.
 */
export interface QDialogDirtyGuard {
  dirty: boolean;
  /** Synchronous live check read on Escape/dismiss before a child-to-parent re-render commits. */
  isDirty?: () => boolean;
  message: string;
  keepLabel: string;
  discardLabel: string;
  onDiscard?: () => void;
}

export interface QDialogActions {
  /** Closes the dialog the same way as its header dismiss button, through the dirty guard. */
  requestClose: () => void;
  /**
   * Closes the dialog through the dirty guard and runs `afterClose` once closing proceeds
   * (immediately when clean, or after the user confirms Discard).
   */
  requestCloseAnd: (afterClose: () => void) => void;
  /**
   * Guards an in-dialog action (such as switching the selected item) with the same unsaved-edits
   * bar without closing the dialog when Discard is confirmed.
   */
  requestGuard: (action: () => void) => void;
}

export interface QDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  title: string;
  description?: string;
  wide?: boolean;
  size?: QDialogSize;
  testId?: string;
  /**
   * Marks a confirmation: it asks before a destructive or replacing action. Window file drops
   * return early while one is open (`data-q-confirm`), so a dropped book never acts behind it.
   */
  confirm?: boolean;
  /** A render function gets `requestClose` so footer Close/Cancel buttons share every exit's rules. */
  footer?: React.ReactNode | ((actions: QDialogActions) => React.ReactNode);
  dirtyGuard?: QDialogDirtyGuard;
  /** Accepts a render function to run body actions that close the dialog through `dirtyGuard`. */
  children: React.ReactNode | ((actions: QDialogActions) => React.ReactNode);
}

export function QDialog({
  open,
  onOpenChange,
  title,
  description,
  wide = false,
  size,
  testId,
  confirm = false,
  footer,
  dirtyGuard,
  children,
}: QDialogProps) {
  const labels = useUiLabels();
  const [content, setContent] = React.useState<HTMLDivElement | null>(null);
  const [bodyEl, setBodyEl] = React.useState<HTMLDivElement | null>(null);
  const bodyScroll = useVerticalScrollEdges(bodyEl, open);
  // The element focused when the guard opened, or null while the guard is hidden.
  const [confirmingDiscard, setConfirmingDiscard] = React.useState<{
    returnFocus: HTMLElement | null;
    closeOnDiscard: boolean;
    afterConfirm?: () => void;
  } | null>(null);
  const isDirtyNow = () => open && Boolean(dirtyGuard?.dirty || dirtyGuard?.isDirty?.());
  const dirty = isDirtyNow();
  if (confirmingDiscard && !dirty) setConfirmingDiscard(null);
  const showGuard = confirmingDiscard !== null && dirty;

  React.useEffect(() => {
    if (showGuard) {
      content?.querySelector<HTMLElement>('[data-testid="dialog-dirty-keep"]')?.focus();
    }
  }, [showGuard, content]);

  const askToDiscard = (closeOnDiscard: boolean, afterConfirm?: () => void) => {
    if (confirmingDiscard) {
      if (
        closeOnDiscard !== confirmingDiscard.closeOnDiscard ||
        afterConfirm !== confirmingDiscard.afterConfirm
      ) {
        setConfirmingDiscard({ ...confirmingDiscard, closeOnDiscard, afterConfirm });
      }
      return;
    }
    const active = document.activeElement;
    setConfirmingDiscard({
      returnFocus: active instanceof HTMLElement && content?.contains(active) ? active : null,
      closeOnDiscard,
      afterConfirm,
    });
  };
  const keepEditing = () => {
    const back = confirmingDiscard?.returnFocus;
    setConfirmingDiscard(null);
    if (back?.isConnected) back.focus();
  };
  const closeClean = () => {
    flushFocusedNumberInput(content);
    onOpenChange(false);
  };
  const requestClose = () => {
    if (isDirtyNow()) askToDiscard(true, undefined);
    else closeClean();
  };
  const requestCloseAnd = (afterClose: () => void) => {
    if (isDirtyNow()) {
      askToDiscard(true, afterClose);
    } else {
      closeClean();
      afterClose();
    }
  };
  const requestGuard = (action: () => void) => {
    if (isDirtyNow()) {
      askToDiscard(false, action);
    } else {
      flushFocusedNumberInput(content);
      action();
    }
  };
  const discard = () => {
    const { closeOnDiscard = true, afterConfirm } = confirmingDiscard ?? {};
    setConfirmingDiscard(null);
    dirtyGuard?.onDiscard?.();
    if (closeOnDiscard) onOpenChange(false);
    afterConfirm?.();
  };

  const resolvedSize: QDialogSize = size ?? (wide ? 'lg' : 'md');
  const sizeClass =
    resolvedSize === 'xl'
      ? styles.dialogXl
      : resolvedSize === 'lg'
        ? styles.dialogWide
        : resolvedSize === 'sm'
          ? styles.dialogSm
          : '';
  const dialogActions: QDialogActions = { requestClose, requestCloseAnd, requestGuard };
  const footerContent = typeof footer === 'function' ? footer(dialogActions) : footer;
  const bodyContent = typeof children === 'function' ? children(dialogActions) : children;
  return (
    <Dialog
      open={open}
      persistentElements={DIALOG_PERSISTENT_ELEMENTS}
      dismissible={!dirty}
      onDismissAttempt={(details) => {
        if (details.reason === 'outside-press' && isEventInPersistentOverlay(details.event)) {
          return;
        }
        if (details.reason === 'escape-key' && confirmingDiscard) {
          keepEditing();
        } else {
          askToDiscard(true, undefined);
        }
      }}
      onOpenChange={(next, details) => {
        if (next) {
          onOpenChange(true);
          return;
        }
        if (details.reason === 'outside-press' && isEventInPersistentOverlay(details.event)) {
          details.cancel();
          return;
        }
        if (isDirtyNow()) {
          details.cancel();
          askToDiscard(true, undefined);
          return;
        }
        closeClean();
      }}
    >
      <DialogBackdrop className={styles.dialogBackdrop} />
      <DialogContent
        ref={setContent}
        data-testid={testId}
        data-q-slot="dialog"
        data-q-confirm={confirm ? 'true' : undefined}
        data-q-dirty={dirty ? 'true' : undefined}
        className={`${styles.dialogContent} ${sizeClass}`}
      >
        <div className={styles.dialogHeader}>
          <div>
            <DialogTitle className={styles.dialogTitle}>{title}</DialogTitle>
            {description && (
              <DialogDescription className={styles.dialogDesc}>{description}</DialogDescription>
            )}
          </div>
          <Button
            type="button"
            aria-label={labels.dismissDialog}
            data-q-dialog-dismiss=""
            className={`${styles.btn} ${styles['btn-ghost']} ${styles['btn-xs']} ${styles['btn-iconOnly']}`}
            onClick={requestClose}
          >
            <X size={15} aria-hidden="true" />
          </Button>
        </div>
        <div className={styles.dialogBodyWrap}>
          <div ref={setBodyEl} className={styles.dialogBody} data-q-dialog-body="">
            {bodyContent}
          </div>
          <QScrollCue visible={bodyScroll.canScrollBottom} />
        </div>
        {(footerContent || showGuard) && (
          <div className={styles.dialogFooter} data-q-dialog-footer="">
            {showGuard && dirtyGuard ? (
              <div
                role="alert"
                className={styles.dialogDirtyGuard}
                data-testid="dialog-dirty-guard"
                data-q-confirm="true"
              >
                <span className={styles.dialogDirtyGuardText}>{dirtyGuard.message}</span>
                <span className={styles.dialogDirtyGuardActions}>
                  <QButton variant="secondary" testId="dialog-dirty-keep" onClick={keepEditing}>
                    {dirtyGuard.keepLabel}
                  </QButton>
                  <QButton variant="danger" testId="dialog-dirty-discard" onClick={discard}>
                    {dirtyGuard.discardLabel}
                  </QButton>
                </span>
              </div>
            ) : (
              footerContent
            )}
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
    <Dialog
      open={open}
      persistentElements={DIALOG_PERSISTENT_ELEMENTS}
      onOpenChange={(next, details) => {
        if (!next && details.reason === 'outside-press' && isEventInPersistentOverlay(details.event)) {
          details.cancel();
          return;
        }
        onOpenChange(next);
      }}
    >
      <DialogBackdrop className={styles.lightboxBackdrop} />
      <DialogContent
        data-testid={testId}
        data-q-slot="lightbox"
        className={styles.lightboxContent}
      >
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

const MODAL_DIALOG_QUERY = '[role="dialog"], [role="alertdialog"]';

/**
 * Key presses that began while a modal dialog was open. A dialog's own Escape handler unmounts it
 * before a later window listener runs for the same press, so the DOM alone would tell that
 * listener no dialog is open.
 */
const modalOpenAtKeydown = new WeakSet<KeyboardEvent>();

if (typeof window !== 'undefined') {
  // Window capture runs before every other listener for the press. This module loads before any
  // component mounts, so the listener also precedes the capture listeners components add.
  window.addEventListener(
    'keydown',
    (event) => {
      if (document.querySelector(MODAL_DIALOG_QUERY) !== null) modalOpenAtKeydown.add(event);
    },
    true,
  );
}

/**
 * True while a modal dialog is open. Window-level `keydown` listeners return early on it, so a
 * shortcut never acts on the shell behind the dialog. A `keydown` listener passes its event: the
 * press that closes a dialog still counts as made in that dialog.
 */
export function modalDialogOpen(event?: KeyboardEvent): boolean {
  if (event !== undefined && modalOpenAtKeydown.has(event)) return true;
  return document.querySelector(MODAL_DIALOG_QUERY) !== null;
}

/**
 * The control that leaves an open QDialog: the last primary button in its footer (Save, Apply),
 * else the last button in its footer (Close on live-apply dialogs), else the header's dismiss
 * button. Guidance overlays point here while a dialog is open.
 */
export function dialogExitButton(dialog: Element): HTMLElement | null {
  for (const selector of [
    '[data-q-dialog-footer] [data-q-variant="primary"]',
    '[data-q-dialog-footer] [data-q-slot="button"]',
  ]) {
    const buttons = dialog.querySelectorAll<HTMLElement>(selector);
    for (let i = buttons.length - 1; i >= 0; i -= 1) {
      const r = buttons[i].getBoundingClientRect();
      if (r.width > 0 && r.height > 0) return buttons[i];
    }
  }
  return dialog.querySelector<HTMLElement>('[data-q-dialog-dismiss]');
}
