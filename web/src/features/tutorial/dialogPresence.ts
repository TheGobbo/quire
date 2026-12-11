import { useEffect, useState } from 'react';

/** Modal layers the guide yields to. The phone nav drawer is a dialog too, but never covers the guide. */
const MODAL_QUERY = '[role="dialog"]:not([data-testid="left-pane-drawer"]), [role="alertdialog"]';

/** The topmost shown modal dialog or full-screen sheet, or null when none is open. */
export function topModalDialog(): HTMLElement | null {
  const dialogs = document.querySelectorAll<HTMLElement>(MODAL_QUERY);
  for (let i = dialogs.length - 1; i >= 0; i -= 1) {
    const rect = dialogs[i].getBoundingClientRect();
    if (rect.width > 0 && rect.height > 0) return dialogs[i];
  }
  return null;
}

/**
 * True while a modal dialog or full-screen sheet is shown. Dialogs open from many places (store
 * modals, alerts, sheets), so the DOM is the one source that sees them all. Checked once per
 * animation frame after a mutation, and only while `watch` is set.
 */
export function useModalDialogShown(watch: boolean): boolean {
  const [shown, setShown] = useState(false);
  // Unwatched, the last answer is stale: the next watch starts from "none shown" until checked.
  if (!watch && shown) setShown(false);
  useEffect(() => {
    if (!watch) return;
    let frame = 0;
    const check = () => {
      frame = 0;
      setShown(topModalDialog() !== null);
    };
    const schedule = () => {
      if (frame === 0) frame = window.requestAnimationFrame(check);
    };
    const observer = new MutationObserver(schedule);
    observer.observe(document.body, {
      childList: true,
      subtree: true,
      attributes: true,
      attributeFilter: ['role', 'hidden', 'open', 'data-state', 'data-open'],
    });
    window.addEventListener('resize', schedule);
    schedule();
    return () => {
      if (frame !== 0) window.cancelAnimationFrame(frame);
      observer.disconnect();
      window.removeEventListener('resize', schedule);
    };
  }, [watch]);
  return watch && shown;
}
