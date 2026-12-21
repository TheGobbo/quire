import { useEffect, useState } from 'react';

/** Modal layers the guide yields to. The phone nav drawer is a dialog too, but never covers the guide. */
const DIALOG_QUERY = '[role="dialog"]:not([data-q-slot="popover"])';
const MODAL_QUERY = `${DIALOG_QUERY}:not([data-testid="left-pane-drawer"]), [role="alertdialog"]`;

/** The topmost shown modal dialog or full-screen sheet, or null when none is open. */
export function topModalDialog(): HTMLElement | null {
  const dialogs = document.querySelectorAll<HTMLElement>(MODAL_QUERY);
  for (let i = dialogs.length - 1; i >= 0; i -= 1) {
    const rect = dialogs[i].getBoundingClientRect();
    if (rect.width > 0 && rect.height > 0) return dialogs[i];
  }
  return null;
}

/** Any dialog, alertdialog, or QSheet (modal or non-modal) that covers the canvas. */
const CANVAS_OVERLAY_QUERY = `${DIALOG_QUERY}, [role="alertdialog"], [data-q-sheet]`;

/** True while any dialog, alert, or QSheet covers the canvas. */
export function canvasCoveredByOverlay(): boolean {
  const overlays = document.querySelectorAll<HTMLElement>(CANVAS_OVERLAY_QUERY);
  for (let i = overlays.length - 1; i >= 0; i -= 1) {
    const rect = overlays[i].getBoundingClientRect();
    if (rect.width > 0 && rect.height > 0) return true;
  }
  return false;
}

/** The guide can share the screen with a dialog, but must yield its controls to confirmations. */
export function useGuideDialogs(watch: boolean) {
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
      attributeFilter: ['role', 'hidden', 'open', 'data-state', 'data-open', 'data-q-dirty', 'data-q-confirm'],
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
