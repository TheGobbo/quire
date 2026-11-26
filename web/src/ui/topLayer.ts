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

function promoteAll(): void {
  if (promoting || entries.size === 0 || !supportsPopover()) return;
  promoting = true;
  try {
    const sorted = Array.from(entries)
      .filter((e) => e.el.isConnected)
      .sort((a, b) => a.priority - b.priority);
    for (const { el } of sorted) {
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
        schedulePromote();
        return;
      }
      for (const n of rec.addedNodes) {
        if (
          n instanceof HTMLElement &&
          !isOwned(n) &&
          (n.hasAttribute('popover') || n.querySelector('[popover], [role="dialog"]'))
        ) {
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
 * Higher `priority` values always paint above lower ones (Tour: 1 < Spotlight: 2 < HoverTip: 3).
 */
export function useTopLayer(
  ref: RefObject<HTMLElement | null>,
  active: boolean,
  priority = 1,
): void {
  useLayoutEffect(() => {
    const el = ref.current;
    if (!active || !el || !supportsPopover()) return;

    const entry: LayerEntry = { el, priority };
    entries.add(entry);
    ensureObserver();
    promoteAll();

    return () => {
      entries.delete(entry);
      if (el.isConnected && el.matches(':popover-open')) {
        try {
          el.hidePopover();
        } catch {
          // Ignore teardown errors.
        }
      }
      teardownObserverIfEmpty();
    };
  }, [ref, active, priority]);
}
