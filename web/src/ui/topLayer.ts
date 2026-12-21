import { type RefObject, useLayoutEffect } from 'react';

interface LayerEntry {
  el: HTMLElement;
  priority: number;
}

const entries = new Set<LayerEntry>();
let observer: MutationObserver | null = null;
let promoting = false;
let pendingFrame = 0;

function supportsPopover(): boolean {
  return typeof HTMLElement !== 'undefined' && typeof HTMLElement.prototype.showPopover === 'function';
}

function isOwned(node: Node | null): boolean {
  if (!node) return false;
  for (const entry of entries) {
    if (entry.el === node || entry.el.contains(node)) return true;
  }
  return false;
}

const FLOATING_MENU_QUERY = '[role="listbox"], [role="menu"], [data-q-slot="popover"]';
const MODAL_QUERY = '[role="dialog"]:not([data-q-slot="popover"]), [role="alertdialog"]';

export function isFloatingMenuNode(node: Node | null): boolean {
  if (!(node instanceof HTMLElement) || node.matches(MODAL_QUERY)) return false;
  if (node.closest(FLOATING_MENU_QUERY) || node.matches('[data-slot="select-content"], [data-slot="menu-content"]')) {
    return true;
  }
  return !node.querySelector(MODAL_QUERY) && node.querySelector(FLOATING_MENU_QUERY) !== null;
}

function isNonMenuTopLayerNode(node: Node | null): boolean {
  if (!(node instanceof HTMLElement) || isOwned(node) || isFloatingMenuNode(node)) return false;
  if (node.hasAttribute('popover') || node.matches('[role="dialog"], [role="alertdialog"]')) {
    return true;
  }
  return (
    node.querySelector(
      '[role="dialog"], [role="alertdialog"], [popover]:not([role="listbox"]):not([role="menu"])',
    ) !== null
  );
}

function promoteAll(minPriority = -Infinity): void {
  if (promoting || entries.size === 0 || !supportsPopover()) return;
  promoting = true;
  try {
    const sorted = Array.from(entries)
      .filter((e) => e.el.isConnected)
      .sort((a, b) => a.priority - b.priority);

    // Lower-priority entries that are already open stay untouched in the Top Layer
    // so opening a higher-priority layer (e.g. HoverTip) never hides/re-shows the tutorial.
    let effectiveMin = minPriority;
    for (const entry of sorted) {
      if (entry.priority < effectiveMin && !entry.el.matches(':popover-open')) {
        effectiveMin = entry.priority;
      }
    }

    for (const entry of sorted) {
      if (entry.priority < effectiveMin) continue;
      const { el } = entry;
      if (el.getAttribute('popover') !== 'manual') {
        el.setAttribute('popover', 'manual');
      }
      if (el.matches(':popover-open')) {
        try {
          el.hidePopover();
        } catch {
          // Element may already be closing.
        }
      }
      try {
        el.showPopover();
      } catch {
        // Ignore if disconnected during layout.
      }
    }
  } finally {
    promoting = false;
  }
}

function schedulePromote(): void {
  if (promoting || pendingFrame !== 0 || typeof window === 'undefined') return;
  pendingFrame = window.requestAnimationFrame(() => {
    pendingFrame = 0;
    promoteAll();
  });
}

function ensureObserver(): void {
  if (observer || typeof document === 'undefined' || typeof MutationObserver === 'undefined') return;
  observer = new MutationObserver((records) => {
    if (promoting || entries.size === 0) return;
    for (const rec of records) {
      if (isOwned(rec.target)) continue;
      if (rec.type === 'attributes') {
        if (
          rec.target instanceof HTMLElement &&
          !isFloatingMenuNode(rec.target) &&
          (rec.target.hasAttribute('popover') ||
            rec.target.matches('[role="dialog"], [role="alertdialog"]'))
        ) {
          schedulePromote();
          return;
        }
        continue;
      }
      for (const n of rec.addedNodes) {
        if (isNonMenuTopLayerNode(n)) {
          schedulePromote();
          return;
        }
      }
    }
  });
  observer.observe(document.body, {
    childList: true,
    subtree: true,
    attributes: true,
    attributeFilter: ['popover', 'data-open'],
  });
}

function teardownObserverIfEmpty(): void {
  if (entries.size > 0) return;
  if (pendingFrame !== 0 && typeof window !== 'undefined') {
    window.cancelAnimationFrame(pendingFrame);
    pendingFrame = 0;
  }
  if (observer) {
    observer.disconnect();
    observer = null;
  }
}

/**
 * Promotes an overlay element into the browser's native Top Layer (`popover="manual"`)
 * and keeps it stacked above `@ui-sdk/react` modal dialogs and their backdrops.
 * Higher `priority` values always paint above lower ones
 * (tutorial guide: 0 < tutorial ring: 1 < Spotlight: 2 < HoverTip: 3 < toasts: 4).
 * A list or menu opened later paints above it. A change of `raiseOn` lifts it above those again,
 * for an overlay that now points into such a list.
 */
export function useTopLayer(
  ref: RefObject<HTMLElement | null>,
  active: boolean,
  priority = 1,
  raiseOn?: unknown,
): void {
  useLayoutEffect(() => {
    const el = ref.current;
    if (!active || !el || !supportsPopover()) return;

    const entry: LayerEntry = { el, priority };
    entries.add(entry);
    ensureObserver();
    promoteAll(priority);

    return () => {
      entries.delete(entry);
      if (el.isConnected && el.matches(':popover-open')) {
        try {
          el.hidePopover();
        } catch {
          // Ignore teardown errors.
        }
      }
      // A closed popover is display: none; an element that stays mounted returns to the page.
      if (el.isConnected) el.removeAttribute('popover');
      teardownObserverIfEmpty();
    };
  }, [ref, active, priority, raiseOn]);
}
