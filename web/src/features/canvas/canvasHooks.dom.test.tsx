// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { type Size, useElementSize } from './canvasHooks';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let host: HTMLDivElement;
let root: Root;

beforeEach(() => {
  host = document.createElement('div');
  document.body.append(host);
  root = createRoot(host);
});

afterEach(() => {
  act(() => root.unmount());
  host.remove();
  vi.unstubAllGlobals();
});

it('floors fractional ResizeObserver contentRect measurements so fit layouts never overshoot high-DPR stages', () => {
  let notify: ((entries: ResizeObserverEntry[]) => void) | null = null;
  vi.stubGlobal('ResizeObserver', class {
    constructor(cb: (entries: ResizeObserverEntry[]) => void) {
      notify = cb;
    }
    observe() {}
    disconnect() {}
  });

  let latest: Size = { width: 0, height: 0 };
  function Probe() {
    const [ref, size] = useElementSize();
    latest = size;
    return <div ref={ref} />;
  }

  act(() => root.render(<Probe />));
  const emit = (width: number, height: number) => act(() => {
    notify?.([{ contentRect: { width, height } } as ResizeObserverEntry]);
  });

  emit(359.8, 497.6);
  expect(latest).toEqual({ width: 359, height: 497 });
  emit(360.0, 498.0);
  expect(latest).toEqual({ width: 360, height: 498 });
  emit(480.9, 612.5);
  expect(latest).toEqual({ width: 480, height: 612 });
});
