// @vitest-environment happy-dom
import type { PDFDocumentProxy } from 'pdfjs-dist';
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import type { BookDiagnostics, WidowOrphanIssue } from '@/client/types';
import { I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { createMockClient } from '@/state/store/testHarness';
import { StudioStoreContext, type StudioStore } from '@/state/studioStore';
import { BreakWash } from './BreakWash';
import { PdfPageCanvas } from './PdfPageCanvas';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const bounds = { left: 0.25, top: 0.5, width: 0.125, height: 0.0625 };
const issue = (page: number, kind: 'widow' | 'orphan', extra?: Partial<WidowOrphanIssue>): WidowOrphanIssue =>
  ({ page, kind, snippet: 'line', bounds, ...extra });

let handle: ReturnType<typeof createStudioStore>;
let compiled: BookDiagnostics;
const state = () => handle.store.getState();
const set = (patch: Partial<StudioStore>) => handle.store.setState(patch);

beforeEach(async () => {
  const client = createMockClient();
  handle = createStudioStore({ createClient: async () => client });
  compiled = {
    ...(await client.compileBook(1)).diagnostics,
    widows_and_orphans: [issue(4, 'widow'), issue(5, 'orphan'), issue(7, 'widow')],
  };
  set({ diagnostics: compiled, canvasView: 'spread', activeSpreadPage: 4, selectedNodeId: 1 });
});
afterEach(() => handle.dispose());

it('retires the mark on every way off the spread and never revives it on return', () => {
  const leave: [Partial<StudioStore>, Partial<StudioStore>][] = [
    [{ activeSpreadPage: 6 }, { activeSpreadPage: 4 }],
    [{ canvasView: 'edit' }, { canvasView: 'spread' }],
    [{ canvasView: 'imposed' }, { canvasView: 'spread' }],
    [{ selectedNodeId: 2 }, { selectedNodeId: 1 }],
    // A stale layout, a fresh compile, and a cached book all swap this list, even for an equal one.
    [{ diagnostics: null }, { diagnostics: compiled }],
    [
      { diagnostics: { ...compiled, widows_and_orphans: [...compiled.widows_and_orphans] } },
      { diagnostics: compiled },
    ],
  ];
  let token = 0;
  for (const [away, back] of leave) {
    state().showBreakLines();
    expect(state().breakCue!.token).toBeGreaterThan(token);
    token = state().breakCue!.token;
    set({ compileState: 'ready' });
    expect(state().breakCue).not.toBeNull();
    set(away);
    expect(state().breakCue).toBeNull();
    set(back);
    expect(state().breakCue).toBeNull();
  }
});

it('keeps the mark when only the imposition facts around the same list change', () => {
  state().showBreakLines();
  const cue = state().breakCue;
  expect(cue).not.toBeNull();
  set({
    diagnostics: {
      ...compiled,
      signature_plan: { ...compiled.signature_plan },
      estimated_spine_mm: compiled.estimated_spine_mm + 1,
    },
  });
  expect(state().breakCue).toBe(cue);
});

it('marks nothing without a compiled spread on screen', () => {
  set({ canvasView: 'edit' });
  state().showBreakLines();
  expect(state().breakCue).toBeNull();
  set({ canvasView: 'spread', diagnostics: null });
  state().showBreakLines();
  expect(state().breakCue).toBeNull();
});

it('washes only measured lines, once their own page is painted, and replays on request', async () => {
  const host = document.createElement('div');
  const root = createRoot(host);
  const context = vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue({
    setTransform: vi.fn(),
  } as unknown as CanvasRenderingContext2D);
  let paint!: () => void;
  const held = new Promise<void>((resolve) => { paint = resolve; });
  const doc = {
    loadingTask: { docId: 'book' },
    getPage: async (n: number) => ({
      getViewport: () => ({ width: 100, height: 200 }),
      render: () => ({ cancel: vi.fn(), promise: n === 4 ? held : Promise.resolve() }),
      cleanup: vi.fn(),
    }),
  } as unknown as PDFDocumentProxy;
  const marks = () => [...host.querySelectorAll<HTMLElement>('[data-break-wash]')];
  const kinds = () => marks().map((el) => el.dataset.breakWash);
  try {
    const diagnostics = {
      ...compiled, widows_and_orphans: [...compiled.widows_and_orphans, issue(5, 'widow', { bounds: null })],
    };
    set({ diagnostics });
    state().showBreakLines();
    const overlay = vi.fn(BreakWash);
    const reload = vi.fn();
    const render = () => act(async () => root.render(
      <I18nProvider initialLocale="en">
        <StudioStoreContext.Provider value={handle.store}>
          {[4, 5].map((page) => (
            <PdfPageCanvas key={page} doc={doc} pageNumber={page} scale={1} reload={reload} overlay={overlay} />
          ))}
        </StudioStoreContext.Provider>
      </I18nProvider>,
    ));
    await render();
    expect(kinds()).toEqual(['orphan']);
    expect(overlay.mock.calls.every(([props]) => props.page === 5)).toBe(true);
    await act(async () => paint());
    expect(kinds()).toEqual(['widow', 'orphan']);
    // The spread around the pages renders often. Neither page nor its mark follows.
    overlay.mockClear();
    await render();
    expect(overlay).not.toHaveBeenCalled();
    const first = marks()[0];
    expect(first.style).toMatchObject({ left: '25%', top: '50%', width: '12.5%', height: '6.25%' });
    expect(first.getAttribute('aria-hidden')).toBe('true');
    act(() => state().showBreakLines());
    expect(kinds()).toEqual(['widow', 'orphan']);
    expect(marks()[0]).not.toBe(first);
    act(() => set({ activeSpreadPage: 6 }));
    expect(marks()).toEqual([]);
  } finally {
    act(() => root.unmount());
    context.mockRestore();
  }
});
