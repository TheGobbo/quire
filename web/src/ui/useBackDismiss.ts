import { useEffect, useRef } from 'react';

interface BackLayerEntry {
  id: number;
  onDismiss: () => void;
  active: boolean;
  hasHistoryEntry: boolean;
  poppedByUser: boolean;
  rePushTimer: number | null;
}

const HISTORY_KEY = '__quireBackLayer';
const layerStack: BackLayerEntry[] = [];
const consumedPopEvents = new WeakSet<PopStateEvent>();
let nextLayerId = 1;
let ignoringProgrammaticPop = 0;
let pendingPops = 0;
let popFlushScheduled = false;
let listenerInstalled = false;

/** True when a History API state object belongs to a `useBackDismiss` layer entry. */
export function isBackLayerState(
  state: unknown,
): state is Record<string, unknown> & { [HISTORY_KEY]: number } {
  return (
    state !== null &&
    typeof state === 'object' &&
    typeof (state as Record<string, unknown>)[HISTORY_KEY] === 'number'
  );
}

function currentHistoryLayerId(): number | null {
  if (typeof window === 'undefined') return null;
  const state: unknown = window.history.state;
  return isBackLayerState(state) ? state[HISTORY_KEY] : null;
}

function baseHistoryState(): Record<string, unknown> {
  const state = window.history.state;
  return state && typeof state === 'object' ? (state as Record<string, unknown>) : {};
}

function pushLayerState(id: number): boolean {
  try {
    window.history.pushState(
      { ...baseHistoryState(), [HISTORY_KEY]: id },
      '',
      window.location.href,
    );
    return true;
  } catch {
    // Ignore restricted history contexts (e.g. sandboxed opaque origins).
    return false;
  }
}

function replaceLayerState(id: number): boolean {
  try {
    window.history.replaceState(
      { ...baseHistoryState(), [HISTORY_KEY]: id },
      '',
      window.location.href,
    );
    return true;
  } catch {
    return false;
  }
}

function schedulePopFlush() {
  if (popFlushScheduled) return;
  popFlushScheduled = true;
  queueMicrotask(() => {
    popFlushScheduled = false;
    if (pendingPops <= 0 || typeof window === 'undefined') return;
    const count = pendingPops;
    pendingPops = 0;
    ignoringProgrammaticPop += 1;
    try {
      window.history.go(-count);
    } catch {
      ignoringProgrammaticPop = Math.max(0, ignoringProgrammaticPop - 1);
    }
  });
}

function handlePopState(event: PopStateEvent) {
  if (ignoringProgrammaticPop > 0) {
    ignoringProgrammaticPop -= 1;
    consumedPopEvents.add(event);
    // A layer can open while this traversal is in flight; its pushed entry may then sit past the
    // landing point. The landed entry must belong to the top layer so the next Back dismisses it.
    const top = layerStack[layerStack.length - 1];
    if (top && top.hasHistoryEntry && currentHistoryLayerId() !== top.id) {
      top.hasHistoryEntry = isBackLayerState(window.history.state)
        ? replaceLayerState(top.id)
        : pushLayerState(top.id);
    }
    return;
  }
  const top = layerStack[layerStack.length - 1];
  if (!top) return;
  const stateId = currentHistoryLayerId();
  // The user navigated back past the top registered layer entry.
  if (stateId !== top.id) {
    consumedPopEvents.add(event);
    layerStack.pop();
    top.poppedByUser = true;
    // If the dismiss was refused (e.g. a dirty dialog showing its discard guard so the layer
    // stays active), re-push a history entry on the next tick so a second Back stays in the layer.
    top.rePushTimer = window.setTimeout(() => {
      top.rePushTimer = null;
      if (!top.active || !top.poppedByUser) return;
      if (layerStack.includes(top)) return;
      top.poppedByUser = false;
      top.id = nextLayerId++;
      layerStack.push(top);
      top.hasHistoryEntry = pushLayerState(top.id);
    }, 0);
    top.onDismiss();
  }
}

function ensureListener() {
  if (listenerInstalled || typeof window === 'undefined') return;
  listenerInstalled = true;
  // Capture phase so sheet dismissal runs before route sync listeners.
  window.addEventListener('popstate', handlePopState, true);
}

/** True when `event` popped a phone sheet/layer history entry rather than changing app route. */
export function isBackDismissPopState(event: PopStateEvent): boolean {
  return consumedPopEvents.has(event);
}

/**
 * Imperative registration used by `useBackDismiss`: pushes (or replaces on same-tick swap)
 * one history entry for the layer and returns its cleanup function.
 */
export function registerBackLayer(onDismiss: () => void): () => void {
  if (typeof window === 'undefined' || !window.history?.pushState) {
    return () => undefined;
  }
  ensureListener();

  const id = nextLayerId++;
  const entry: BackLayerEntry = {
    id,
    onDismiss,
    active: true,
    hasHistoryEntry: false,
    poppedByUser: false,
    rePushTimer: null,
  };
  layerStack.push(entry);

  if (pendingPops > 0) {
    pendingPops -= 1;
    entry.hasHistoryEntry = replaceLayerState(id);
  } else {
    entry.hasHistoryEntry = pushLayerState(id);
  }

  return () => {
    entry.active = false;
    if (entry.rePushTimer !== null) {
      window.clearTimeout(entry.rePushTimer);
      entry.rePushTimer = null;
    }
    const idx = layerStack.indexOf(entry);
    if (idx === -1) {
      // Already popped by user pressing Back.
      return;
    }
    layerStack.splice(idx, 1);
    if (entry.hasHistoryEntry) {
      pendingPops += 1;
      schedulePopFlush();
    }
  };
}

/**
 * Integrates a phone sheet or transient layer with browser/system Back navigation.
 * Pushes a single same-URL history entry while `active` is true, invokes `onDismiss` on Back,
 * and pops the entry cleanly when closed by button or Escape.
 *
 * Same-tick layer swaps reuse the departing entry via `replaceState` instead of racing an async
 * `history.back()` against a sync `pushState`; multi-layer closes coalesce into one `history.go(-N)`.
 * Changing `onDismiss` while `active` stays true updates the callback in place without pushing
 * a second history entry (supporting peek-to-list return transitions).
 */
export function useBackDismiss(active: boolean, onDismiss: () => void): void {
  const onDismissRef = useRef(onDismiss);
  useEffect(() => {
    onDismissRef.current = onDismiss;
  }, [onDismiss]);

  useEffect(() => {
    if (!active) return;
    return registerBackLayer(() => onDismissRef.current());
  }, [active]);
}
