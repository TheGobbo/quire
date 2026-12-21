import {
  Dialog,
  DialogBackdrop,
  DialogClose,
  DialogContent,
  DialogDescription,
  DialogTitle,
} from '@ui-sdk/react/dialog';
import { Button } from '@ui-sdk/react/button';
import { ArrowLeft, ChevronDown, X } from './icons';
import { firstDialogTabStop, FOCUSABLE_QUERY, isUsableFocusTarget, useDialogOpener } from './dialogFocus';
import { useUiLabels } from './labels';
import { useBeforeUnloadGuard } from './useBeforeUnloadGuard';
import { QButton } from './QButton';
import { useBackDismiss } from './useBackDismiss';
import { isEditableFocused } from './useKeyboardInset';
import { useCoarsePointer, usePhoneLayout } from './useMediaQuery';
import { useVerticalScrollEdges } from './useVerticalScrollEdges';
import React from 'react';
import { createPortal } from 'react-dom';
import btnStyles from './buttons.module.css';
import styles from './overlays.module.css';

export interface QScrollCueProps {
  visible: boolean;
  /** Matches the scrollable container's surface so the fade dissolves cleanly into it. */
  surface?: 'surface' | 'subtle' | 'bench';
}

/**
 * Subtle non-interactive bottom-edge fade and chevron shown when a long dialog or controls pane
 * has controls below the fold. Uses `pointer-events: none` so it never occludes controls.
 */
export function QScrollCue({ visible, surface = 'surface' }: QScrollCueProps) {
  if (!visible) return null;
  return (
    <div
      className={`${styles.scrollCue} ${surface === 'subtle' ? styles.scrollCueSubtle : surface === 'bench' ? styles.scrollCueBench : ''}`}
      aria-hidden="true"
      data-testid="dialog-scroll-cue"
    >
      <span className={styles.scrollCuePill}>
        <ChevronDown size={12} aria-hidden="true" />
      </span>
    </div>
  );
}

export type QDialogSize = 'sm' | 'md' | 'lg' | 'xl';

/** Overlays that stay usable above an open dialog: toasts and the tutorial guide beside or under it. */
const PERSISTENT_OVERLAY_SELECTORS = ['[data-q-persistent-overlay]'];
export const PERSISTENT_OVERLAY_QUERY = PERSISTENT_OVERLAY_SELECTORS.join(', ');
/**
 * @ui-sdk resolves `persistentElements` once, when a dialog opens. The toast stack and the
 * tutorial layer host stay mounted (empty when idle) so a notice or guide strip raised later still
 * counts as inside the dialog and its buttons take clicks. Neither host is in
 * PERSISTENT_OVERLAY_QUERY: layoutAudit measures visible toasts and guide surfaces, not their
 * empty wrappers.
 */
const DIALOG_PERSISTENT_ELEMENTS = [
  ...PERSISTENT_OVERLAY_SELECTORS,
  '[data-testid="toast-stack"]',
  '[data-testid="tutorial-layer-host"]',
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

/** Wait for the shell to become usable without taking focus from a newer interaction. */
function restoreShellFocus(resolve: () => HTMLElement | null | undefined, options?: FocusOptions) {
  const previous = document.activeElement;
  window.requestAnimationFrame(() => {
    if (modalDialogOpen() || (document.activeElement !== document.body && document.activeElement !== previous)) return;
    resolve()?.focus(options);
  });
}

export function restoreFocusAfterClose(opener: HTMLElement | null, ...fallbackSelectors: string[]) {
  restoreShellFocus(() => {
    const candidates = [opener, ...fallbackSelectors.map((selector) => document.querySelector<HTMLElement>(selector))];
    return candidates.find(isUsableFocusTarget);
  });
}

/**
 * Fallback focus target when a dialog/modal sheet closes after its opener unmounted (e.g. a
 * command inside the phone ribbon bottom sheet, which closes when opening the dialog).
 */
function fallbackShellFocusTarget(): HTMLElement | null {
  if (typeof document === 'undefined') return null;
  const candidates = [
    document.querySelector<HTMLElement>('[data-testid^="ribbon-tab-"][aria-selected="true"]'),
    document.querySelector<HTMLElement>('[data-testid="ribbon-tab-file"]'),
    document.querySelector<HTMLElement>('[data-testid="toggle-left-pane"]'),
    document.querySelector<HTMLElement>('[data-testid="btn-settings"]'),
  ];
  return candidates.find(isUsableFocusTarget) ?? null;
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
  /**
   * A dialog this one handed off to is open and returns here when it closes. The dialog is
   * hidden (its content unmounts, so nothing in it is reachable) but keeps its state, and on
   * return it gets back its body scroll and the control that was focused when it left.
   */
  suspended?: boolean;
  /** A cold import owns the modal before it needs a visible progress card. */
  deferContent?: boolean;
  title: string;
  description?: React.ReactNode;
  wide?: boolean;
  size?: QDialogSize;
  /** `document` adds a tab stop to overflowing read-only text. `fill` leaves scrolling to children. */
  bodyLayout?: 'scroll' | 'document' | 'fill';
  testId?: string;
  dismissTutorialTarget?: string;
  /**
   * Marks a confirmation: it asks before a destructive or replacing action. Window file drops
   * return early while one is open (`data-q-confirm`), so a dropped book never acts behind it.
   */
  confirm?: boolean;
  headerActions?: React.ReactNode | ((actions: QDialogActions) => React.ReactNode);
  /** Hold all dismissals while a confirmed action cannot be cancelled. */
  dismissDisabled?: boolean;
  /** A render function gets `requestClose` so footer Close/Cancel buttons share every exit's rules. */
  footer?: React.ReactNode | ((actions: QDialogActions) => React.ReactNode);
  dirtyGuard?: QDialogDirtyGuard;
  /** Accepts a render function to run body actions that close the dialog through `dirtyGuard`. */
  children: React.ReactNode | ((actions: QDialogActions) => React.ReactNode);
}

const FOCUS_KEY_ATTRS = ['data-testid', 'data-section-tab', 'data-side-tab', 'data-field'] as const;

/** An attribute selector that finds `el` again after its dialog content remounts. */
function focusKeyOf(el: Element, root: Element): string | null {
  for (let node: Element | null = el; node && node !== root; node = node.parentElement) {
    for (const attr of FOCUS_KEY_ATTRS) {
      const value = node.getAttribute(attr);
      if (value) return `[${attr}="${CSS.escape(value)}"]`;
    }
  }
  return null;
}

/** The discard bar replaces the footer. Find its initiating control again after Keep editing. */
function guardReturnTarget(dialog: HTMLElement, origin: HTMLElement | null, body: HTMLElement | null) {
  const usable = (el: HTMLElement | null) =>
    isUsableFocusTarget(el) && dialog.contains(el) && !el.matches('[aria-disabled="true"]') &&
    getComputedStyle(el).visibility !== 'hidden';
  if (usable(origin)) return origin;
  const key = origin && focusKeyOf(origin, dialog);
  const replacement = key ? dialog.querySelector<HTMLElement>(key) : null;
  if (replacement?.matches(FOCUSABLE_QUERY) && usable(replacement)) return replacement;
  const exit = dialogExitButton(dialog);
  if (origin?.hasAttribute('data-q-dialog-exit') && exit?.hasAttribute('data-q-dialog-exit')) return exit;
  const field = body && firstDialogTabStop(body);
  return field !== body && usable(field) ? field : exit;
}

/** How long a returning dialog waits for its content to grow tall enough for the saved scroll. */
const SCROLL_RESTORE_MS = 1000;
/** Input that means the user took the scroll back, so a pending restore gives up. */
const USER_SCROLL_EVENTS = ['wheel', 'pointerdown', 'keydown', 'touchstart'] as const;

/**
 * Puts `el` back at `top`. Content that is still laying out may be too short at first, which
 * clamps the scroll, so it tries again as the content grows, until it lands or the user scrolls.
 */
function restoreScrollTop(el: HTMLElement, top: number): () => void {
  el.scrollTop = top;
  if (el.scrollTop >= top || typeof ResizeObserver === 'undefined') return () => {};
  const observer = new ResizeObserver(() => {
    el.scrollTop = top;
    if (el.scrollTop >= top) stop();
  });
  const stop = () => {
    observer.disconnect();
    window.clearTimeout(timer);
    for (const type of USER_SCROLL_EVENTS) el.removeEventListener(type, stop);
  };
  const timer = window.setTimeout(stop, SCROLL_RESTORE_MS);
  for (const child of el.children) observer.observe(child);
  for (const type of USER_SCROLL_EVENTS) el.addEventListener(type, stop, { passive: true });
  return stop;
}

/**
 * What a suspended dialog gets back on return: the control focused when it left (as the
 * content's `initialFocus`) and the scroll top of every `[data-q-keep-scroll]` container. Both are
 * recorded while the dialog is shown, because its content unmounts when it is suspended.
 */
function useSuspendedPlace(
  content: HTMLElement | null,
  alive: boolean,
  suspended: boolean,
): (() => HTMLElement | null) | undefined {
  // The focused control is a ref: recording it must not re-render the dialog on every focus move.
  const focusKey = React.useRef<string | null>(null);
  // State changes only when the dialog first suspends or closes, never while it is in use.
  const [returning, setReturning] = React.useState(false);
  const [wasSuspended, setWasSuspended] = React.useState(suspended);
  if (wasSuspended !== suspended) {
    setWasSuspended(suspended);
    if (suspended) setReturning(true);
  }
  const [wasAlive, setWasAlive] = React.useState(alive);
  if (wasAlive !== alive) {
    setWasAlive(alive);
    if (!alive) setReturning(false);
  }
  const scrollTops = React.useRef(new Map<string, number>());
  const resumePending = React.useRef(false);

  React.useEffect(() => {
    if (!content || suspended) return;
    const onFocusIn = (event: FocusEvent) => {
      if (event.target instanceof Element) focusKey.current = focusKeyOf(event.target, content);
    };
    const onScroll = (event: Event) => {
      const key = event.target instanceof HTMLElement && event.target.dataset.qKeepScroll;
      if (key) scrollTops.current.set(key, (event.target as HTMLElement).scrollTop);
    };
    content.addEventListener('focusin', onFocusIn);
    content.addEventListener('scroll', onScroll, true);
    return () => {
      content.removeEventListener('focusin', onFocusIn);
      content.removeEventListener('scroll', onScroll, true);
    };
  }, [content, suspended]);

  React.useLayoutEffect(() => {
    if (suspended) resumePending.current = true;
    else if (!alive) {
      scrollTops.current.clear();
      focusKey.current = null;
    }
  }, [suspended, alive]);

  // The first content that mounts after a suspension is the return.
  React.useLayoutEffect(() => {
    if (!content || suspended || !resumePending.current) return;
    resumePending.current = false;
    const cleanups: Array<() => void> = [];
    for (const el of content.querySelectorAll<HTMLElement>('[data-q-keep-scroll]')) {
      const top = scrollTops.current.get(el.dataset.qKeepScroll ?? '');
      if (top) cleanups.push(restoreScrollTop(el, top));
    }
    return () => cleanups.forEach((stop) => stop());
  }, [content, suspended]);

  const contentRef = React.useRef(content);
  React.useLayoutEffect(() => {
    contentRef.current = content;
  }, [content]);
  const returnFocus = React.useCallback((): HTMLElement | null => {
    const root = contentRef.current;
    if (!root) return null;
    const hit = focusKey.current ? root.querySelector<HTMLElement>(focusKey.current) : null;
    if (hit?.matches(FOCUSABLE_QUERY)) return hit;
    // No recorded control (or it is gone): the first control, as a fresh open would pick.
    return (hit ?? root).querySelector<HTMLElement>(FOCUSABLE_QUERY);
  }, []);
  // A first open keeps the dialog primitive's own choice; only a return reads the recorded control.
  return returning ? returnFocus : undefined;
}

export function QDialog({
  open: openProp,
  onOpenChange,
  suspended = false,
  deferContent = false,
  title,
  description,
  wide = false,
  size,
  bodyLayout = 'scroll',
  testId,
  dismissTutorialTarget,
  confirm = false,
  dismissDisabled = false,
  headerActions,
  footer,
  dirtyGuard,
  children,
}: QDialogProps) {
  const labels = useUiLabels();
  // `open` is what the user sees; the dialog's life (opener, place) spans its suspensions.
  const open = openProp && !suspended;
  const alive = openProp || suspended;
  const [content, setContent] = React.useState<HTMLDivElement | null>(null);
  const [bodyEl, setBodyEl] = React.useState<HTMLDivElement | null>(null);
  const bodyScrollable = bodyLayout !== 'fill';
  const bodyScroll = useVerticalScrollEdges(bodyEl, open && bodyScrollable);
  const focusBody = bodyLayout === 'document' && (bodyScroll.canScrollTop || bodyScroll.canScrollBottom);
  const { openerRef, onFocusCapture } = useDialogOpener(alive, content);
  const returnFocus = useSuspendedPlace(content, alive, suspended);

  const resolveFinalFocus = React.useCallback((): HTMLElement | null => {
    if (isUsableFocusTarget(openerRef.current)) return openerRef.current;
    return fallbackShellFocusTarget();
  }, [openerRef]);
  // The element focused when the guard opened, or null while the guard is hidden.
  const [confirmingDiscard, setConfirmingDiscard] = React.useState<{
    returnFocus: HTMLElement | null;
    closeOnDiscard: boolean;
    afterConfirm?: () => void;
  } | null>(null);
  const isDirtyNow = () => open && Boolean(dirtyGuard?.dirty || dirtyGuard?.isDirty?.());
  useBeforeUnloadGuard(open && Boolean(dirtyGuard), isDirtyNow);
  const dirty = isDirtyNow();
  if (confirmingDiscard && (!dirty || dismissDisabled)) setConfirmingDiscard(null);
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
  const keepFocus = React.useRef<{ owner: HTMLElement; origin: HTMLElement | null } | null>(null);
  const keepEditing = () => {
    if (content && confirmingDiscard) {
      keepFocus.current = { owner: content, origin: confirmingDiscard.returnFocus };
    }
    setConfirmingDiscard(null);
  };
  React.useLayoutEffect(() => {
    const pending = keepFocus.current;
    keepFocus.current = null;
    if (!pending || !open || showGuard || dismissDisabled || pending.owner !== content) return;
    if (!isUsableFocusTarget(content)) return;
    if (document.activeElement !== document.body && document.activeElement !== content) return;
    guardReturnTarget(content, pending.origin, bodyEl)?.focus();
  });
  const closeClean = () => {
    flushFocusedNumberInput(content);
    onOpenChange(false);
  };
  const requestCloseAnd = (afterClose?: () => void) => {
    if (dismissDisabled) return;
    if (isDirtyNow()) {
      askToDiscard(true, afterClose);
    } else {
      closeClean();
      afterClose?.();
    }
  };
  const requestClose = () => requestCloseAnd();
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

  const isPhone = usePhoneLayout();
  const isTouch = useCoarsePointer();
  const backDismissActive = isPhone || isTouch;

  useBackDismiss(open && backDismissActive, () => {
    if (confirmingDiscard) {
      keepEditing();
    } else {
      requestClose();
    }
  });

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
      dismissible={!dirty && !dismissDisabled}
      onDismissAttempt={(details) => {
        if (dismissDisabled) return;
        if (details.reason === 'outside-press' && isEventInPersistentOverlay(details.event)) {
          return;
        }
        if (
          (details.reason === 'escape-key' || details.reason === 'back') &&
          confirmingDiscard
        ) {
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
        if (dismissDisabled || (details.reason === 'outside-press' && isEventInPersistentOverlay(details.event))) {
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
        onFocusCapture={onFocusCapture}
        initialFocus={returnFocus}
        finalFocus={resolveFinalFocus}
        data-testid={testId}
        data-q-slot="dialog"
        data-q-deferred={deferContent || undefined}
        data-q-confirm={confirm ? 'true' : undefined}
        data-q-dirty={dirty ? 'true' : undefined}
        className={`${styles.dialogContent} ${sizeClass}`}
      >
        <div className={deferContent ? 'q-sr-only' : styles.dialogHeader}>
          <div className={styles.dialogHeaderText}>
            <DialogTitle className={styles.dialogTitle}>{title}</DialogTitle>
            {description && (
              <DialogDescription className={styles.dialogDesc}>{description}</DialogDescription>
            )}
          </div>
          {!deferContent && (typeof headerActions === 'function' ? headerActions(dialogActions) : headerActions)}
          {!deferContent && (
            <Button
              type="button"
              aria-label={labels.dismissDialog}
              data-q-dialog-dismiss=""
              data-tutorial-target={dismissTutorialTarget}
              disabled={dismissDisabled}
              className={`${btnStyles.btn} ${btnStyles['btn-ghost']} ${btnStyles['btn-xs']} ${btnStyles['btn-iconOnly']}`}
              onClick={requestClose}
            >
              <X size={15} aria-hidden="true" />
            </Button>
          )}
        </div>
        <div className={styles.dialogBodyWrap}>
          <div
            ref={setBodyEl}
            className={`${styles.dialogBody} ${bodyLayout === 'fill' ? styles.dialogBodyFill : ''}`}
            role={focusBody ? 'region' : undefined}
            aria-label={focusBody ? title : undefined}
            tabIndex={focusBody ? 0 : undefined}
            data-q-dialog-body=""
            data-q-keep-scroll="body"
          >
            {bodyContent}
          </div>
          {bodyScrollable && <QScrollCue visible={bodyScroll.canScrollBottom} />}
        </div>
        {(footerContent || showGuard) && (
          <div
            className={`${styles.dialogFooter} ${showGuard ? styles.dialogFooterGuard : ''}`}
            data-q-dialog-footer=""
          >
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

/** Ref-counted `inert` toggle for shell regions covered by a non-modal `QSheet size="auto"`. */
let activeShellAutoSheets = 0;

function syncShellAutoSheetInert(delta: 1 | -1) {
  if (typeof document === 'undefined') return;
  activeShellAutoSheets = Math.max(0, activeShellAutoSheets + delta);
  const targets = document.querySelectorAll<HTMLElement>('[data-q-sheet-inert-target]');
  for (const el of targets) {
    el.inert = activeShellAutoSheets > 0;
  }
}

/**
 * Menus and lists that float over the page. A listbox that sits in the layout (an options
 * dialog's subject rail, the tutorial's step list) is not one.
 */
export const FLOATING_MENU_SELECTORS =
  '[data-q-slot="select-content"], [role="menu"], [role="listbox"][data-floating], [role="listbox"][data-open]';

function hasVisibleFloatingMenu(): boolean {
  if (typeof document === 'undefined') return false;
  const menus = document.querySelectorAll<HTMLElement>(FLOATING_MENU_SELECTORS);
  for (const menu of menus) {
    if (menu.hidden) continue;
    const rect = menu.getBoundingClientRect();
    if (rect.width > 0 && rect.height > 0) return true;
  }
  return false;
}

export interface QSheetProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  /** `full`: full-screen modal sheet above any tutorial strip; `auto`: bottom-anchored non-modal sheet. */
  size: 'full' | 'auto';
  title: string;
  icon?: React.ReactNode;
  /** Optional back button in the 48px header (e.g. Rules view or picker sheets). */
  onBack?: () => void;
  backLabel?: string;
  /** Optional handler specifically for the header X close button (defaults to closing via `onOpenChange(false)`). */
  onCloseClick?: () => void;
  /** Optional right-aligned header readout (e.g. `~32 pp`, `8 sheets`). */
  readout?: React.ReactNode;
  /** Reserve the 88px readout slot width even when `readout` is empty. */
  reserveReadout?: boolean;
  /** Optional action buttons placed before Close in the 48px header. */
  headerActions?: React.ReactNode;
  /** Optional pinned 56px footer (+ safe-area-inset-bottom). */
  footer?: React.ReactNode;
  /** Stacking layer for `size="auto"`: `'shell'` leaves TopBar reachable; `'modal'` stacks above a dialog. */
  layer?: 'shell' | 'modal';
  /** Custom `max-height` override for `size="auto"`. */
  maxHeight?: string;
  /** When false, children manage their own internal scrolling & footer layout. */
  bodyScrollable?: boolean;
  id?: string;
  testId?: string;
  closeTestId?: string;
  closeAriaLabel?: string;
  ariaBusy?: boolean;
  bodyClassName?: string;
  contentClassName?: string;
  returnFocusTo?: HTMLElement | null | (() => HTMLElement | null);
  children: React.ReactNode;
}

/**
 * Shared phone sheet primitive (`DA-10`, `phone/spec.md` §2.1.3):
 * - `size="full"`: modal dialog ending at `--q-guide-dock-bottom` with focus trap and return focus.
 * - `size="auto"`: bottom-anchored `role="region"` with transparent canvas tap catcher, `inert`
 *   covered workspace, and reachable top bar.
 */
export function QSheet({
  open,
  onOpenChange,
  size,
  title,
  icon,
  onBack,
  backLabel,
  onCloseClick,
  readout,
  reserveReadout = false,
  headerActions,
  footer,
  layer = 'shell',
  maxHeight,
  bodyScrollable = true,
  id,
  testId,
  closeTestId,
  closeAriaLabel,
  ariaBusy,
  bodyClassName,
  contentClassName,
  returnFocusTo,
  children,
}: QSheetProps) {
  const labels = useUiLabels();
  const [sheetEl, setSheetEl] = React.useState<HTMLElement | null>(null);
  const [bodyEl, setBodyEl] = React.useState<HTMLDivElement | null>(null);
  const bodyScroll = useVerticalScrollEdges(bodyEl, open && bodyScrollable);
  const { openerRef, onFocusCapture } = useDialogOpener(open, sheetEl);
  const [catcherTop, setCatcherTop] = React.useState<number>(83);
  const useModalDialog = size === 'full' || layer === 'modal';

  const resolveFinalFocus = React.useCallback((): HTMLElement | null => {
    const explicit = typeof returnFocusTo === 'function' ? returnFocusTo() : returnFocusTo;
    if (isUsableFocusTarget(explicit)) return explicit;
    if (isUsableFocusTarget(openerRef.current)) return openerRef.current;
    return fallbackShellFocusTarget();
  }, [openerRef, returnFocusTo]);

  const closeSheet = React.useCallback((onClose?: () => void) => {
    flushFocusedNumberInput(sheetEl);
    if (onClose) onClose();
    else onOpenChange(false);
    if (!useModalDialog) restoreShellFocus(resolveFinalFocus, { preventScroll: true });
  }, [sheetEl, onOpenChange, useModalDialog, resolveFinalFocus]);

  // System Back dismisses one level at a time (`onBack` when nested, else closes sheet).
  useBackDismiss(open, () => {
    if (onBack) onBack();
    else closeSheet();
  });

  // Inert covered shell inner wrappers while a non-modal shell auto sheet is open.
  React.useEffect(() => {
    if (!open || useModalDialog) return;
    syncShellAutoSheetInert(1);
    return () => {
      syncShellAutoSheetInert(-1);
    };
  }, [open, useModalDialog]);

  // For non-modal shell `auto` sheets: measure top-bar bottom and bind capture-phase Escape
  // so shell sheets intercept Escape before other bubble listeners.
  React.useEffect(() => {
    if (!open || useModalDialog) return;

    const measureTop = () => {
      const topBar = document.querySelector<HTMLElement>('[data-testid="top-bar"]');
      const bottom = topBar ? Math.round(topBar.getBoundingClientRect().bottom) : 83;
      setCatcherTop(Math.max(0, bottom));
    };
    measureTop();
    window.addEventListener('resize', measureTop);

    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key !== 'Escape' || e.defaultPrevented) return;
      if (modalDialogOpen(e)) return;
      if (hasVisibleFloatingMenu()) return;
      e.preventDefault();
      e.stopPropagation();
      if (onBack) onBack();
      else closeSheet();
    };
    window.addEventListener('keydown', onKeyDown, true);

    return () => {
      window.removeEventListener('resize', measureTop);
      window.removeEventListener('keydown', onKeyDown, true);
    };
  }, [open, useModalDialog, onBack, closeSheet]);

  const dismissLabel = closeAriaLabel ?? labels.dismissDialog;

  const headerNode = (
    <div className={styles.sheetHeader} data-q-sheet-header="">
      {onBack && (
        <Button
          type="button"
          aria-label={backLabel ?? labels.back}
          data-q-tip={backLabel ?? undefined}
          data-testid="sheet-back"
          className={`${btnStyles.btn} ${btnStyles['btn-ghost']} ${btnStyles['btn-sm']} ${btnStyles['btn-iconOnly']} ${styles.sheetHeaderBtn}`}
          onClick={onBack}
        >
          <ArrowLeft size={16} aria-hidden="true" />
        </Button>
      )}
      {icon && (
        <span className={styles.sheetHeaderIcon} aria-hidden="true">
          {icon}
        </span>
      )}
      {useModalDialog ? (
        <DialogTitle className={styles.sheetTitle}>{title}</DialogTitle>
      ) : (
        <h2 className={styles.sheetTitle}>{title}</h2>
      )}
      {(reserveReadout || readout !== undefined) && (
        <div className={styles.sheetReadout} data-q-sheet-readout="">
          {readout}
        </div>
      )}
      {headerActions && <div className={styles.sheetHeaderActions}>{headerActions}</div>}
      <Button
        type="button"
        aria-label={dismissLabel}
        data-q-dialog-dismiss=""
        data-testid={closeTestId}
        className={`${btnStyles.btn} ${btnStyles['btn-ghost']} ${btnStyles['btn-sm']} ${btnStyles['btn-iconOnly']} ${styles.sheetHeaderBtn}`}
        onClick={() => closeSheet(onCloseClick)}
      >
        <X size={16} aria-hidden="true" />
      </Button>
    </div>
  );

  const bodyNode = bodyScrollable ? (
    <div className={styles.dialogBodyWrap}>
      <div
        ref={setBodyEl}
        className={`${styles.sheetBody} ${bodyClassName ?? ''}`}
        data-q-dialog-body=""
      >
        {children}
      </div>
      <QScrollCue visible={bodyScroll.canScrollBottom} />
    </div>
  ) : (
    <div className={`${styles.sheetBodyFlex} ${bodyClassName ?? ''}`} data-q-dialog-body="">
      {children}
    </div>
  );

  const footerNode = footer ? (
    <div className={styles.sheetFooter} data-q-dialog-footer="">
      {footer}
    </div>
  ) : null;

  if (useModalDialog) {
    return (
      <Dialog
        open={open}
        persistentElements={DIALOG_PERSISTENT_ELEMENTS}
        onOpenChange={(next, details) => {
          if (next) {
            onOpenChange(true);
            return;
          }
          if (details.reason === 'outside-press' && isEventInPersistentOverlay(details.event)) {
            details.cancel();
            return;
          }
          if ((details.reason === 'escape-key' || details.reason === 'back') && onBack) {
            details.cancel();
            onBack();
            return;
          }
          flushFocusedNumberInput(sheetEl);
          onOpenChange(false);
        }}
      >
        {size === 'auto' && <DialogBackdrop className={styles.sheetCatcherModal} />}
        <DialogContent
          ref={setSheetEl}
          onFocusCapture={onFocusCapture}
          finalFocus={resolveFinalFocus}
          id={id}
          data-testid={testId}
          data-q-slot="dialog"
          data-q-sheet={size}
          aria-busy={ariaBusy ? true : undefined}
          className={`${styles.sheet} ${
            size === 'full' ? styles.sheetFull : `${styles.sheetAuto} ${styles.sheetAutoModal}`
          } ${contentClassName ?? ''}`}
          style={size === 'auto' && maxHeight ? { maxHeight } : undefined}
        >
          {headerNode}
          {bodyNode}
          {footerNode}
        </DialogContent>
      </Dialog>
    );
  }

  if (!open || typeof document === 'undefined') return null;

  return createPortal(
    <>
      <div
        className={styles.sheetCatcher}
        style={{ top: `${catcherTop}px` }}
        data-q-sheet-catcher=""
        data-testid={testId ? `${testId}-catcher` : 'sheet-catcher'}
        aria-hidden="true"
        onClick={() => closeSheet()}
      />
      <section
        ref={setSheetEl}
        id={id}
        role="region"
        aria-label={title}
        aria-busy={ariaBusy ? true : undefined}
        data-testid={testId}
        data-q-sheet="auto"
        className={`${styles.sheet} ${styles.sheetAuto} ${contentClassName ?? ''}`}
        style={maxHeight ? { maxHeight } : undefined}
      >
        {headerNode}
        {bodyNode}
        {footerNode}
      </section>
    </>,
    document.body,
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
  const isPhone = usePhoneLayout();
  const isTouch = useCoarsePointer();
  useBackDismiss(open && (isPhone || isTouch), () => onOpenChange(false));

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
            className={`${btnStyles.btn} ${btnStyles['btn-ghost']} ${btnStyles['btn-sm']} ${btnStyles['btn-iconOnly']}`}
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
  // A held key belongs to the confirmation, dialog or workspace that received its first press.
  // Focus can move before the key is released, including when a dialog unmounts.
  const heldKeys = new Map<string, { owner: WeakRef<Node>; button?: WeakRef<HTMLButtonElement> }>();
  window.addEventListener('keyup', (event) => heldKeys.delete(event.key), true);
  window.addEventListener('blur', () => heldKeys.clear());

  // Window capture runs before every other listener for the press. This module loads before any
  // component mounts, so the listener also precedes the capture listeners components add.
  window.addEventListener(
    'keydown',
    (event) => {
      if (!event.isComposing && (event.key === 'Enter' || event.key === 'Escape')) {
        const owner = event.target instanceof Element
          ? event.target.closest(`[data-q-confirm="true"], ${MODAL_DIALOG_QUERY}`) ?? document
          : document;
        // Enter may repeat a move on the same button, never a removal on its successor.
        const button = event.key === 'Enter' && event.target instanceof HTMLButtonElement ? event.target : undefined;
        const first = heldKeys.get(event.key);
        if (!event.repeat || !first) {
          heldKeys.set(event.key, { owner: new WeakRef(owner), button: button && new WeakRef(button) });
        } else if (first.owner.deref() !== owner || first.button?.deref() !== button) {
          event.preventDefault();
          event.stopImmediatePropagation();
          return;
        }
      }
      // An in-place guide can own shortcuts while the shell is inert. Its own
      // Escape handler still needs to dismiss it, just like an open menu.
      if (document.querySelector(MODAL_DIALOG_QUERY) === null) {
        if (event.key !== 'Escape' && document.querySelector('[data-q-modal-shortcuts]')) {
          modalOpenAtKeydown.add(event);
        }
        return;
      }
      modalOpenAtKeydown.add(event);
      // WebKit can route Undo from a dialog button to the last edited field behind it.
      // Stop the shortcut before it consumes that field's undo entry.
      if (event.isComposing || event.altKey || !(event.ctrlKey || event.metaKey)) return;
      if (/^[zy]$/i.test(event.key) && !isEditableFocused()) event.preventDefault();
    },
    true,
  );

  // A field inside a dialog can run out of local edits and reach an inert editor too.
  window.addEventListener('beforeinput', (event) => {
    if (
      event.cancelable &&
      (event.inputType === 'historyUndo' || event.inputType === 'historyRedo') &&
      event.target instanceof Element && event.target.closest('[inert]') && modalDialogOpen()
    ) {
      event.preventDefault();
    }
  });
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
 * The pure close/cancel control that leaves an open QDialog: a visible dismiss/close/cancel button
 * in its footer (`[data-q-dialog-footer] [data-q-dialog-exit]`), else the header's dismiss
 * button (`[data-q-dialog-dismiss]`). Never selects primary submit or action buttons.
 */
export function dialogExitButton(dialog: Element): HTMLElement | null {
  for (const selector of [
    '[data-q-dialog-footer] [data-q-dialog-exit]',
    '[data-q-dialog-dismiss]',
  ]) {
    const buttons = dialog.querySelectorAll<HTMLElement>(selector);
    for (let i = buttons.length - 1; i >= 0; i -= 1) {
      const btn = buttons[i];
      if (btn.matches(':disabled, [aria-disabled="true"]')) continue;
      const r = btn.getBoundingClientRect();
      if (r.width > 0 && r.height > 0) return btn;
    }
  }
  return null;
}
