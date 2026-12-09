import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

interface FakeHistory {
  entries: unknown[];
  index: number;
  goCalls: number[];
  pushCalls: number;
  replaceCalls: number;
  readonly state: unknown;
  readonly length: number;
  pushState: (state: unknown, title: string, url?: string | URL | null) => void;
  replaceState: (state: unknown, title: string, url?: string | URL | null) => void;
  go: (delta: number) => void;
  back: () => void;
}

/**
 * `asyncTraversal` models Chromium applying a programmatic `history.go()` after the calling task:
 * the target index is fixed at call time, and a `pushState` in between lands before it.
 */
function createFakeWindow({ asyncTraversal = false } = {}) {
  const listeners = new Map<string, Array<(event: PopStateEvent) => void>>();

  const dispatchPopState = () => {
    const event = { type: 'popstate', state: history.state } as PopStateEvent;
    for (const fn of listeners.get('popstate') ?? []) {
      fn(event);
    }
    return event;
  };

  const history: FakeHistory = {
    entries: [null],
    index: 0,
    goCalls: [],
    pushCalls: 0,
    replaceCalls: 0,
    get state() {
      return this.entries[this.index] ?? null;
    },
    get length() {
      return this.entries.length;
    },
    pushState(state: unknown) {
      this.pushCalls += 1;
      this.entries = this.entries.slice(0, this.index + 1);
      this.entries.push(state);
      this.index = this.entries.length - 1;
    },
    replaceState(state: unknown) {
      this.replaceCalls += 1;
      this.entries[this.index] = state;
    },
    go(delta: number) {
      this.goCalls.push(delta);
      const next = this.index + delta;
      if (next < 0 || next >= this.entries.length) return;
      if (asyncTraversal) {
        queueMicrotask(() => {
          this.index = next;
          dispatchPopState();
        });
        return;
      }
      this.index = next;
      // Match Chromium async popstate delivery on programmatic history.go().
      queueMicrotask(() => {
        dispatchPopState();
      });
    },
    back() {
      this.go(-1);
    },
  };

  const fakeWindow = {
    location: { href: 'http://127.0.0.1/studio' },
    history,
    addEventListener(type: string, fn: (event: PopStateEvent) => void) {
      const list = listeners.get(type) ?? [];
      list.push(fn);
      listeners.set(type, list);
    },
    removeEventListener(type: string, fn: (event: PopStateEvent) => void) {
      const list = listeners.get(type);
      if (!list) return;
      const idx = list.indexOf(fn);
      if (idx >= 0) list.splice(idx, 1);
    },
    setTimeout: globalThis.setTimeout.bind(globalThis),
    clearTimeout: globalThis.clearTimeout.bind(globalThis),
    simulateUserBack(): PopStateEvent {
      if (history.index > 0) history.index -= 1;
      return dispatchPopState();
    },
  };

  return { fakeWindow, history };
}

async function flushMicrotasks(turns = 4) {
  for (let i = 0; i < turns; i += 1) {
    await Promise.resolve();
  }
}

describe('useBackDismiss (W3-01 & W3-04)', () => {
  const originalWindow = globalThis.window;

  beforeEach(() => {
    vi.resetModules();
  });

  afterEach(() => {
    vi.useRealTimers();
    if (originalWindow === undefined) {
      delete (globalThis as Record<string, unknown>).window;
    } else {
      globalThis.window = originalWindow;
    }
  });

  it('reuses the departing history entry via replaceState on same-tick layer swaps (W3-01)', async () => {
    const { fakeWindow, history } = createFakeWindow();
    globalThis.window = fakeWindow as unknown as Window & typeof globalThis;
    const { isBackDismissPopState, isBackLayerState, registerBackLayer } = await import(
      './useBackDismiss'
    );

    const dismissed: string[] = [];
    // Simulate Ribbon sheet -> Dialog -> Quick Find -> Review -> Peek -> Pill More -> Book Pages.
    let cleanup = registerBackLayer(() => dismissed.push('ribbon'));
    expect(history.index).toBe(1);
    expect(isBackLayerState(history.state)).toBe(true);
    const firstId = isBackLayerState(history.state) ? history.state.__quireBackLayer : -1;

    for (const nextName of ['dialog', 'quick-find', 'review', 'peek', 'pill-more', 'book-pages']) {
      cleanup();
      cleanup = registerBackLayer(() => dismissed.push(nextName));
    }

    await flushMicrotasks();
    // Zero programmatic history.go() calls; every swap replaced in place without losing the entry.
    expect(history.goCalls).toEqual([]);
    expect(history.pushCalls).toBe(1);
    expect(history.replaceCalls).toBe(6);
    expect(history.index).toBe(1);
    expect(isBackLayerState(history.state)).toBe(true);
    expect((history.state as { __quireBackLayer: number }).__quireBackLayer).toBeGreaterThan(
      firstId,
    );

    // User presses Back: dismisses the active swapped layer cleanly and lands on base state=null.
    const event = fakeWindow.simulateUserBack();
    cleanup();
    expect(isBackDismissPopState(event)).toBe(true);
    expect(dismissed).toEqual(['book-pages']);
    expect(history.index).toBe(0);
    expect(history.state).toBeNull();
  });

  it('coalesces closing multiple layers in one tick into a single history.go(-N) (W3-01)', async () => {
    const { fakeWindow, history } = createFakeWindow();
    globalThis.window = fakeWindow as unknown as Window & typeof globalThis;
    const { registerBackLayer } = await import('./useBackDismiss');

    const cleanupA = registerBackLayer(() => undefined);
    const cleanupB = registerBackLayer(() => undefined);
    expect(history.index).toBe(2);

    // Both layers unmount in the same commit.
    cleanupB();
    cleanupA();
    await flushMicrotasks();

    expect(history.goCalls).toEqual([-2]);
    expect(history.index).toBe(0);
    expect(history.state).toBeNull();
  });

  it('syncs the landed entry when 2 layers close and 1 new layer opens in the same tick', async () => {
    const { fakeWindow, history } = createFakeWindow();
    globalThis.window = fakeWindow as unknown as Window & typeof globalThis;
    const { isBackLayerState, registerBackLayer } = await import('./useBackDismiss');

    const dismissed: string[] = [];
    const cleanupA = registerBackLayer(() => dismissed.push('a'));
    const cleanupB = registerBackLayer(() => dismissed.push('b'));
    expect(history.index).toBe(2);

    cleanupB();
    cleanupA();
    const cleanupC = registerBackLayer(() => dismissed.push('c'));
    await flushMicrotasks();

    expect(history.goCalls).toEqual([-1]);
    expect(history.index).toBe(1);
    expect(isBackLayerState(history.state)).toBe(true);

    fakeWindow.simulateUserBack();
    cleanupC();
    expect(dismissed).toEqual(['c']);
    expect(history.index).toBe(0);
    expect(history.state).toBeNull();
  });

  it('keeps the top layer on the landed entry when it opens during an in-flight close traversal', async () => {
    const { fakeWindow, history } = createFakeWindow({ asyncTraversal: true });
    globalThis.window = fakeWindow as unknown as Window & typeof globalThis;
    const { isBackLayerState, registerBackLayer } = await import('./useBackDismiss');

    const dismissed: string[] = [];
    const cleanupDrawer = registerBackLayer(() => dismissed.push('drawer'));
    expect(history.index).toBe(1);

    // The drawer closes; its history.go(-1) is issued but not yet applied when a dialog opens.
    cleanupDrawer();
    await Promise.resolve();
    expect(history.goCalls).toEqual([-1]);
    const cleanupDialog = registerBackLayer(() => dismissed.push('dialog'));
    await flushMicrotasks();

    // The traversal landed on the base entry; the dialog still owns the current entry.
    expect(isBackLayerState(history.state)).toBe(true);
    expect(history.index).toBe(1);

    // Closing the dialog pops exactly its own entry and never walks past the app's base entry.
    cleanupDialog();
    await flushMicrotasks();
    expect(history.goCalls).toEqual([-1, -1]);
    expect(history.index).toBe(0);
    expect(history.state).toBeNull();
    expect(dismissed).toEqual([]);
  });

  it('re-pushes the history layer when Back is refused by a dirty dialog guard (W3-04)', async () => {
    vi.useFakeTimers();
    const { fakeWindow, history } = createFakeWindow();
    globalThis.window = fakeWindow as unknown as Window & typeof globalThis;
    const { isBackLayerState, registerBackLayer } = await import('./useBackDismiss');

    let guardShown = false;
    let dismissCalls = 0;
    const cleanup = registerBackLayer(() => {
      dismissCalls += 1;
      // Dirty dialog refuses dismissal and toggles its discard guard while staying mounted.
      guardShown = !guardShown;
    });

    expect(history.index).toBe(1);
    expect(isBackLayerState(history.state)).toBe(true);

    // First Back: opens discard guard; layer remains active so next tick re-pushes a guard entry.
    fakeWindow.simulateUserBack();
    expect(dismissCalls).toBe(1);
    expect(guardShown).toBe(true);
    expect(history.index).toBe(0);

    vi.advanceTimersByTime(1);
    expect(history.index).toBe(1);
    expect(isBackLayerState(history.state)).toBe(true);

    // Second Back: calls keepEditing() inside the dialog instead of exiting Studio.
    fakeWindow.simulateUserBack();
    expect(dismissCalls).toBe(2);
    expect(guardShown).toBe(false);

    vi.advanceTimersByTime(1);
    expect(history.index).toBe(1);
    expect(isBackLayerState(history.state)).toBe(true);

    // Closing the dialog normally pops the re-pushed entry cleanly back to base.
    cleanup();
    await flushMicrotasks();
    expect(history.index).toBe(0);
    expect(history.state).toBeNull();
  });

  it('does not re-push when Back actually dismisses and unmounts the layer', async () => {
    vi.useFakeTimers();
    const { fakeWindow, history } = createFakeWindow();
    globalThis.window = fakeWindow as unknown as Window & typeof globalThis;
    const { isBackDismissPopState, registerBackLayer } = await import('./useBackDismiss');

    let cleanup: (() => void) | null = null;
    cleanup = registerBackLayer(() => {
      cleanup?.();
      cleanup = null;
    });
    expect(history.index).toBe(1);

    const popEvent = fakeWindow.simulateUserBack();
    expect(isBackDismissPopState(popEvent)).toBe(true);
    vi.advanceTimersByTime(10);
    await flushMicrotasks();

    expect(history.index).toBe(0);
    expect(history.state).toBeNull();
    expect(history.goCalls).toEqual([]);

    // Unrelated route popstate when stack is empty is not marked consumed.
    const routeEvent = fakeWindow.simulateUserBack();
    expect(isBackDismissPopState(routeEvent)).toBe(false);
  });
});
