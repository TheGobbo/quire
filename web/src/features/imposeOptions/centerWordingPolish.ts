// polish candidate: center-wording, the polish topic of that id. This file and every
// `centerWordingPolish` call go away when the owner's pick lands in the locale catalogs.
import { useSyncExternalStore } from 'react';

const ATTRIBUTE = 'data-polish-center-wording';

// polish candidate copy: plain English until the pick gets locale keys. `a` keeps the catalog label.
const LABELS: Record<string, { x: string; y: string }> = {
  b: { x: 'Whole print ←→', y: 'Whole print ↑↓' },
  c: { x: 'Move print across', y: 'Move print up/down' },
  d: { x: 'Paper middle ΔX', y: 'Paper middle ΔY' },
};

// The options builder also runs in node tests, which have no document.
const readPick = () => (typeof document === 'undefined' ? null : document.documentElement.getAttribute(ATTRIBUTE));

function subscribe(notify: () => void): () => void {
  const observer = new MutationObserver(notify);
  observer.observe(document.documentElement, { attributes: true, attributeFilter: [ATTRIBUTE] });
  return () => observer.disconnect();
}

/** Re-renders the caller when the switcher changes the candidate. */
export function useCenterWordingPolish(): string | null {
  return useSyncExternalStore(subscribe, readPick, () => null);
}

/** The candidate's label for the whole-print correction on `axis`, or `fallback` for `a`. */
export function centerWordingLabel(axis: 'x' | 'y', fallback: string): string {
  return LABELS[readPick() ?? '']?.[axis] ?? fallback;
}
