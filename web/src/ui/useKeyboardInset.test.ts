import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

function createFakeDom(initial: { width: number; height: number; vvHeight?: number; scale?: number }) {
  const attrs = new Map<string, string>();
  const styleProps = new Map<string, string>();
  const vvListeners = new Map<string, Set<() => void>>();
  const winListeners = new Map<string, Set<() => void>>();
  const docListeners = new Map<string, Set<() => void>>();

  const add = (map: Map<string, Set<() => void>>, type: string, fn: () => void) => {
    const set = map.get(type) ?? new Set();
    set.add(fn);
    map.set(type, set);
  };
  const remove = (map: Map<string, Set<() => void>>, type: string, fn: () => void) => {
    map.get(type)?.delete(fn);
  };
  const emit = (map: Map<string, Set<() => void>>, type: string) => {
    for (const fn of map.get(type) ?? []) fn();
  };

  const visualViewport = {
    height: initial.vvHeight ?? initial.height,
    offsetTop: 0,
    scale: initial.scale ?? 1,
    addEventListener: (type: string, fn: () => void) => add(vvListeners, type, fn),
    removeEventListener: (type: string, fn: () => void) => remove(vvListeners, type, fn),
    emit: (type: string) => emit(vvListeners, type),
  };

  const root = {
    setAttribute: (name: string, value: string) => attrs.set(name, value),
    getAttribute: (name: string) => attrs.get(name) ?? null,
    removeAttribute: (name: string) => attrs.delete(name),
    style: {
      setProperty: (name: string, value: string) => styleProps.set(name, value),
      getPropertyValue: (name: string) => styleProps.get(name) ?? '',
      removeProperty: (name: string) => {
        styleProps.delete(name);
      },
    },
  };

  const fakeWindow = {
    innerWidth: initial.width,
    innerHeight: initial.height,
    visualViewport,
    matchMedia: () => ({
      matches: initial.width <= 640 && initial.height >= 501,
      addEventListener: () => undefined,
      removeEventListener: () => undefined,
    }),
    addEventListener: (type: string, fn: () => void) => add(winListeners, type, fn),
    removeEventListener: (type: string, fn: () => void) => remove(winListeners, type, fn),
    emit: (type: string) => emit(winListeners, type),
  };

  const fakeDocument = {
    documentElement: root,
    activeElement: null as unknown,
    addEventListener: (type: string, fn: () => void) => add(docListeners, type, fn),
    removeEventListener: (type: string, fn: () => void) => remove(docListeners, type, fn),
  };

  return { fakeWindow, fakeDocument, visualViewport, root, vvListeners, winListeners, docListeners };
}

describe('useKeyboardInset (W3-03 & W3-13)', () => {
  const originalWindow = globalThis.window;
  const originalDocument = globalThis.document;

  beforeEach(() => {
    vi.resetModules();
  });

  afterEach(() => {
    if (originalWindow === undefined) {
      delete (globalThis as Record<string, unknown>).window;
    } else {
      globalThis.window = originalWindow;
    }
    if (originalDocument === undefined) {
      delete (globalThis as Record<string, unknown>).document;
    } else {
      globalThis.document = originalDocument;
    }
  });

  it('sets data-kb-open="true" and --q-kb-inset when visualViewport shrinks past threshold and cleans up on release (W3-03)', async () => {
    const { fakeWindow, fakeDocument, visualViewport, root, vvListeners } = createFakeDom({
      width: 390,
      height: 844,
    });
    globalThis.window = fakeWindow as unknown as Window & typeof globalThis;
    globalThis.document = fakeDocument as unknown as Document;

    const { acquireKeyboardInsetTracker, getKeyboardInsetSnapshot } = await import(
      './useKeyboardInset'
    );

    const release = acquireKeyboardInsetTracker();
    expect(root.getAttribute('data-kb-open')).toBeNull();
    expect(root.style.getPropertyValue('--q-kb-inset')).toBe('');
    expect(getKeyboardInsetSnapshot()).toEqual({ keyboardOpen: false, keyboardInsetPx: 0 });

    // Open virtual keyboard (300px shrink at scale 1).
    visualViewport.height = 544;
    visualViewport.emit('resize');
    expect(root.getAttribute('data-kb-open')).toBe('true');
    expect(root.style.getPropertyValue('--q-kb-inset')).toBe('300px');
    expect(getKeyboardInsetSnapshot()).toEqual({ keyboardOpen: true, keyboardInsetPx: 300 });

    // Release / unmount cleans attributes, CSS property, and listeners.
    release();
    expect(root.getAttribute('data-kb-open')).toBeNull();
    expect(root.style.getPropertyValue('--q-kb-inset')).toBe('');
    expect(getKeyboardInsetSnapshot()).toEqual({ keyboardOpen: false, keyboardInsetPx: 0 });
    expect(vvListeners.get('resize')?.size ?? 0).toBe(0);
  });

  it('suppresses visualViewport inset when shrink is caused by pinch-zoom (scale > 1.01) (W3-13)', async () => {
    const { fakeWindow, fakeDocument, visualViewport, root } = createFakeDom({
      width: 390,
      height: 844,
    });
    globalThis.window = fakeWindow as unknown as Window & typeof globalThis;
    globalThis.document = fakeDocument as unknown as Document;

    const { acquireKeyboardInsetTracker, getKeyboardInsetSnapshot } = await import(
      './useKeyboardInset'
    );

    const release = acquireKeyboardInsetTracker();

    // Pinch-zoom to 1.8x shrinks visualViewport.height by > 300px without opening a keyboard.
    visualViewport.scale = 1.8;
    visualViewport.height = 468;
    visualViewport.emit('resize');
    expect(root.getAttribute('data-kb-open')).toBeNull();
    expect(root.style.getPropertyValue('--q-kb-inset')).toBe('');
    expect(getKeyboardInsetSnapshot()).toEqual({ keyboardOpen: false, keyboardInsetPx: 0 });

    // Returning to scale 1 with an actual keyboard shrink reports open again.
    visualViewport.scale = 1;
    visualViewport.height = 544;
    visualViewport.emit('resize');
    expect(root.getAttribute('data-kb-open')).toBe('true');
    expect(getKeyboardInsetSnapshot()).toEqual({ keyboardOpen: true, keyboardInsetPx: 300 });

    release();
  });
});
