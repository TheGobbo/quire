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
