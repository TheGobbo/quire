// @vitest-environment happy-dom
import type { PDFDocumentProxy } from 'pdfjs-dist';
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vitest';
import { I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { createMockClient } from '@/state/store/testHarness';
import { StudioStoreContext } from '@/state/studioStore';
import { PdfPageCanvas } from './PdfPageCanvas';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

it.each(['display', 'print'] as const)(
  'retires each %s bitmap on turn and retries a failed page on the replacement document',
  async (intent) => {
    const handle = createStudioStore({ createClient: async () => createMockClient() });
    const host = document.createElement('div');
    const root = createRoot(host);
    const reload = vi.fn();
    const context = vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue({
      setTransform: vi.fn(),
    } as unknown as CanvasRenderingContext2D);
    const render = vi.fn(() => ({ cancel: vi.fn(), promise: Promise.resolve() }));
    const page = { getViewport: () => ({ width: 123, height: 345 }), render, cleanup: vi.fn() };
    let reject!: () => void;
    const held = new Promise<never>((_, fail) => { reject = () => fail(new Error('page unavailable')); });
    const doc = (docId: string) => ({
      loadingTask: { docId },
      getPage: (n: number) => n === 2 && docId === 'first' ? held : Promise.resolve(page),
    }) as unknown as PDFDocumentProxy;
    const turn = (doc: PDFDocumentProxy, n: number) => act(async () => root.render(
      <I18nProvider initialLocale="en">
        <StudioStoreContext.Provider value={handle.store}>
          <PdfPageCanvas doc={doc} pageNumber={n} intent={intent} reload={reload} scale={1} />
        </StudioStoreContext.Provider>
      </I18nProvider>,
    ));
    try {
      const first = doc('first');
      await turn(first, 1);
      const old = host.querySelector('canvas');
      expect(old?.width).toBe(123);
      expect(host.querySelector('[aria-busy]')).toBeNull();
      await turn(first, 2);
      expect(host.contains(old)).toBe(false);
      expect(host.querySelector('[aria-busy=true]')).not.toBeNull();
      await act(async () => reject());
      expect(host.querySelector('[role=alert]')).not.toBeNull();
      act(() => host.querySelector('button')!.click());
      expect(reload).toHaveBeenCalledOnce();
      await turn(doc('retry'), 2);
      expect(host.querySelector('canvas')?.width).toBe(123);
      expect(host.querySelector('[aria-busy], [role=alert]')).toBeNull();
      expect(render).toHaveBeenCalledTimes(2);
    } finally {
      act(() => root.unmount());
      context.mockRestore();
      handle.dispose();
    }
  },
);

it.each([
  { label: 'zoomed-out browser (dpr 0.9)', dpr: 0.9, viewport: { width: 200, height: 300 }, expectedScale: 0.9 },
  { label: 'standard 1x display (dpr 1)', dpr: 1, viewport: { width: 200, height: 300 }, expectedScale: 1 },
  { label: 'HiDPI display (dpr 2)', dpr: 2, viewport: { width: 200, height: 300 }, expectedScale: 2 },
  { label: 'maxPixels downscale (dpr 1 -> 0.8)', dpr: 1, viewport: { width: 5000, height: 5000 }, expectedScale: 0.8 },
])(
  'satisfies renderTransform × viewport = canvas size with an unscaled context for $label',
  async ({ dpr, viewport, expectedScale }) => {
    const handle = createStudioStore({ createClient: async () => createMockClient() });
    const host = document.createElement('div');
    const root = createRoot(host);
    const prevDpr = window.devicePixelRatio;
    Object.defineProperty(window, 'devicePixelRatio', { value: dpr, configurable: true });
    const setTransform = vi.fn();
    const context = vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue({
      setTransform,
    } as unknown as CanvasRenderingContext2D);
    const render = vi.fn(() => ({ cancel: vi.fn(), promise: Promise.resolve() }));
    const page = { getViewport: () => viewport, render, cleanup: vi.fn() };
    const doc = {
      loadingTask: { docId: `scale-${dpr}-${viewport.width}` },
      getPage: () => Promise.resolve(page),
    } as unknown as PDFDocumentProxy;
    try {
      await act(async () => root.render(
        <I18nProvider initialLocale="en">
          <StudioStoreContext.Provider value={handle.store}>
            <PdfPageCanvas doc={doc} pageNumber={1} reload={vi.fn()} scale={1} />
          </StudioStoreContext.Provider>
        </I18nProvider>,
      ));
      expect(setTransform).not.toHaveBeenCalled();
      expect(render).toHaveBeenCalledOnce();
      const params = (render.mock.calls as unknown as [[{ transform?: number[] }]])[0][0];
      const [sx, , , sy] = params.transform ?? [1, 0, 0, 1, 0, 0];
      expect(sx).toBeCloseTo(expectedScale, 6);
      expect(sy).toBeCloseTo(expectedScale, 6);
      const canvas = host.querySelector('canvas')!;
      expect(canvas.width).toBe(Math.max(1, Math.floor(viewport.width * sx)));
      expect(canvas.height).toBe(Math.max(1, Math.floor(viewport.height * sy)));
    } finally {
      act(() => root.unmount());
      context.mockRestore();
      Object.defineProperty(window, 'devicePixelRatio', { value: prevDpr, configurable: true });
      handle.dispose();
    }
  },
);
