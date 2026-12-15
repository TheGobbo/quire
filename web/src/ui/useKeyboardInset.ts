import { useEffect, useSyncExternalStore } from 'react';
import { isPhoneLayout } from './useMediaQuery';

/** Minimum viewport shrink (px) treated as an on-screen virtual keyboard. */
export const KEYBOARD_INSET_THRESHOLD_PX = 120;

export interface KeyboardInsetState {
  keyboardOpen: boolean;
  keyboardInsetPx: number;
}

export function isEditableFocused(): boolean {
  if (typeof document === 'undefined') return false;
  const active = document.activeElement;
  if (!(active instanceof HTMLElement)) return false;
  if (active.isContentEditable) return true;
  if (active.tagName === 'TEXTAREA') return true;
  if (active.tagName === 'INPUT') {
    const type = (active as HTMLInputElement).type;
    return (
      type !== 'checkbox' &&
      type !== 'radio' &&
      type !== 'button' &&
      type !== 'submit' &&
      type !== 'range'
    );
  }
  return false;
}

const CLOSED_STATE: KeyboardInsetState = { keyboardOpen: false, keyboardInsetPx: 0 };
let activeSubscribers = 0;
let currentState: KeyboardInsetState = CLOSED_STATE;
const listeners = new Set<() => void>();
let cleanupGlobal: (() => void) | null = null;

function publishState(next: KeyboardInsetState) {
  if (
    next.keyboardOpen === currentState.keyboardOpen &&
    next.keyboardInsetPx === currentState.keyboardInsetPx
  ) {
    return;
  }
  currentState = next;
  for (const fn of listeners) fn();
}

function subscribeKeyboardInset(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

export function getKeyboardInsetSnapshot(): KeyboardInsetState {
  return currentState;
}

function getClosedKeyboardInsetSnapshot(): KeyboardInsetState {
  return CLOSED_STATE;
}

function startGlobalTracker() {
  if (cleanupGlobal || typeof window === 'undefined' || typeof document === 'undefined') return;
  const root = document.documentElement;
  let baselineWidth = window.innerWidth;
  let baselineHeight = window.innerHeight;

  const measure = () => {
    const vw = window.innerWidth;
    const vh = window.innerHeight;
    if (Math.abs(vw - baselineWidth) > 24) {
      baselineWidth = vw;
      baselineHeight = vh;
    } else if (vh > baselineHeight) {
      baselineHeight = vh;
    }

    const vv = window.visualViewport;
    const pinched = Boolean(vv && vv.scale > 1.01);
    const vvInset =
      vv && !pinched ? Math.max(0, Math.round(vh - (vv.height + vv.offsetTop))) : 0;
    const layoutShrink = Math.max(0, Math.round(baselineHeight - vh));
    const phoneWidth = vw <= 640;
    const kbOpen =
      vvInset > KEYBOARD_INSET_THRESHOLD_PX ||
      (phoneWidth &&
        (isPhoneLayout() || baselineHeight >= 501) &&
        layoutShrink > KEYBOARD_INSET_THRESHOLD_PX &&
        isEditableFocused());

    if (vvInset > 0) {
      root.style.setProperty('--q-kb-inset', `${vvInset}px`);
    } else {
      root.style.removeProperty('--q-kb-inset');
    }
    if (kbOpen) {
      root.setAttribute('data-kb-open', 'true');
    } else {
      root.removeAttribute('data-kb-open');
    }
    publishState({ keyboardOpen: kbOpen, keyboardInsetPx: vvInset });
  };

  measure();
  const vv = window.visualViewport;
  vv?.addEventListener('resize', measure);
  vv?.addEventListener('scroll', measure);
  window.addEventListener('resize', measure);
  document.addEventListener('focusin', measure, true);
  document.addEventListener('focusout', measure, true);

  cleanupGlobal = () => {
    vv?.removeEventListener('resize', measure);
    vv?.removeEventListener('scroll', measure);
    window.removeEventListener('resize', measure);
    document.removeEventListener('focusin', measure, true);
    document.removeEventListener('focusout', measure, true);
    root.style.removeProperty('--q-kb-inset');
    root.removeAttribute('data-kb-open');
    cleanupGlobal = null;
    publishState({ keyboardOpen: false, keyboardInsetPx: 0 });
  };
}

/** Reference-counted subscription helper used by `useKeyboardInset`. */
export function acquireKeyboardInsetTracker(): () => void {
  activeSubscribers += 1;
  startGlobalTracker();
  return () => {
    activeSubscribers = Math.max(0, activeSubscribers - 1);
    if (activeSubscribers === 0) {
      cleanupGlobal?.();
    }
  };
}

/**
 * Shared singleton tracker for virtual keyboard occlusion on phones via `visualViewport`
 * (Safari/iOS fallback when `interactive-widget=resizes-content` is unsupported) plus layout-viewport
 * shrink detection when `interactive-widget=resizes-content` shrinks `window.innerHeight` directly.
 *
 * Publishes `--q-kb-inset` and `data-kb-open="true"` on `<html>` while keyboard height exceeds 120px.
 */
export function useKeyboardInset(active = true): KeyboardInsetState {
  const state = useSyncExternalStore(
    subscribeKeyboardInset,
    getKeyboardInsetSnapshot,
    getClosedKeyboardInsetSnapshot,
  );

  useEffect(() => {
    if (!active) return;
    return acquireKeyboardInsetTracker();
  }, [active]);

  return active ? state : CLOSED_STATE;
}
