import { type FocusEvent, useCallback, useLayoutEffect, useRef } from 'react';

export const MODAL_QUERY = '[data-q-slot="dialog"]';
/** Every modal layer in document order: dialogs, and the media lightbox that opens above one. */
export const MODAL_LAYER_QUERY = `${MODAL_QUERY}, [data-q-slot="lightbox"]`;

export const FOCUSABLE_QUERY =
  'button:not(:disabled), input:not(:disabled), select:not(:disabled), textarea:not(:disabled), [tabindex]:not([tabindex="-1"])';

export function isUsableFocusTarget(el: HTMLElement | null | undefined): el is HTMLElement {
  if (!el || !el.isConnected || el === document.body) return false;
  if (el.closest('[inert]')) return false;
  if ('disabled' in el && Boolean((el as HTMLButtonElement).disabled)) return false;
  if (typeof el.checkVisibility === 'function' && !el.checkVisibility()) return false;
  return true;
}

export function firstDialogTabStop(dialog: HTMLElement, skip?: HTMLElement): HTMLElement {
  for (const element of dialog.querySelectorAll<HTMLElement>(`a[href], ${FOCUSABLE_QUERY}`)) {
    if (element.tabIndex < 0 || skip?.contains(element)) continue;
    if (isUsableFocusTarget(element) && getComputedStyle(element).visibility !== 'hidden') return element;
  }
  return dialog;
}

/**
 * During a dialog swap, the outgoing dialog can restore its opener between layout and the
 * incoming dialog's first focus. Only that first entry can supply a missing opener.
 */
export function useDialogOpener(alive: boolean, content: HTMLElement | null) {
  const openerRef = useRef<HTMLElement | null>(null);
  const wasAlive = useRef(false);
  const awaitingEntry = useRef(false);
  useLayoutEffect(() => {
    if (alive && !wasAlive.current) {
      const active = document.activeElement;
      openerRef.current =
        active instanceof HTMLElement && active !== document.body && !content?.contains(active)
          ? active
          : null;
      awaitingEntry.current = active === document.body;
    }
    wasAlive.current = alive;
  }, [alive, content]);

  const onFocusCapture = useCallback((event: FocusEvent<HTMLElement>) => {
    if (!awaitingEntry.current || event.target.closest(MODAL_LAYER_QUERY) !== event.currentTarget) return;
    awaitingEntry.current = false;
    const from = event.relatedTarget;
    if (from instanceof HTMLElement && !event.currentTarget.contains(from) && isUsableFocusTarget(from)) {
      openerRef.current = from;
    }
  }, []);
  return { openerRef, onFocusCapture };
}

/** A lazy dialog or a chapter tree still loading has no interactive body or footer yet. */
export function isDialogPlaceholder(body: Element | null, footer: Element | null): boolean {
  return !footer && body?.childElementCount === 1 && body.firstElementChild?.getAttribute('aria-busy') === 'true';
}
