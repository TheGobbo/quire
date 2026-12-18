// @vitest-environment happy-dom
import type { PDFDocumentProxy } from 'pdfjs-dist';
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { PdfPageCanvas } from '@/features/canvas/PdfPageCanvas';
import { I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { createMockClient } from '@/state/store/testHarness';
import { StudioStoreContext } from '@/state/studioStore';
import { ChangeCuesContext, ChangeMarks } from './ChangeMarks';
import type { ChangeCue } from './steps';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const bounds = { left: 0.25, top: 0.5, width: 0.125, height: 0.0625 };
const CUES: readonly ChangeCue[] = [
  { key: 'folio', kind: 'folio', mode: 'here', anchor: { page: 4, bounds } },
  { key: 'widow-4', kind: 'widow', mode: 'gone', anchor: { page: 4 } },
  { key: 'orphan-5', kind: 'orphan', mode: 'gone', anchor: { page: 5, bounds } },
  { key: 'quotes', kind: 'quotes', mode: 'here', anchor: { nodeId: 7, block: 2 } },
];

let host: HTMLDivElement;
let root: Root;
beforeEach(() => {
  host = document.createElement('div');
  root = createRoot(host);
});
afterEach(() => act(() => root.unmount()));

const marks = () => [...host.querySelectorAll<HTMLElement>('[data-change-cue]')];

it('renders nothing outside a running tutorial or with no cue shown', () => {
  act(() => root.render(<ChangeMarks page={4} />));
  expect(host.innerHTML).toBe('');
  act(() => root.render(<ChangeCuesContext.Provider value={[]}><ChangeMarks page={4} /></ChangeCuesContext.Provider>));
  expect(host.innerHTML).toBe('');
});

it('marks only the cues printed on its own page, where the core measured them', () => {
  act(() => root.render(<ChangeCuesContext.Provider value={CUES}><ChangeMarks page={4} /></ChangeCuesContext.Provider>));
  const [folio, widow] = marks();
  expect(marks().map((el) => el.dataset.changeCue)).toEqual(['folio', 'widow-4']);
  expect(folio.style).toMatchObject({ left: '25%', top: '50%', width: '12.5%', height: '6.25%' });
  expect(folio.dataset).toMatchObject({ changeKind: 'folio', changeMode: 'here' });
  expect(folio.getAttribute('aria-hidden')).toBe('true');
  // No measured box: the mark stands for the whole page.
  expect(widow.style.inset).toBe('0');
  expect(widow.dataset.changeMode).toBe('gone');
});

it('marks a page only once the page itself is painted', async () => {
  const context = vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue({
    setTransform: vi.fn(),
  } as unknown as CanvasRenderingContext2D);
  let paint!: () => void;
  const held = new Promise<void>((resolve) => { paint = resolve; });
  const doc = {
    loadingTask: { docId: 'book' },
    getPage: async () => ({
      getViewport: () => ({ width: 100, height: 200 }),
      render: () => ({ cancel: vi.fn(), promise: held }),
      cleanup: vi.fn(),
    }),
  } as unknown as PDFDocumentProxy;
  const handle = createStudioStore({ createClient: async () => createMockClient() });
  try {
    await act(async () => root.render(
      <I18nProvider initialLocale="en">
        <StudioStoreContext.Provider value={handle.store}>
          <ChangeCuesContext.Provider value={CUES}>
            <PdfPageCanvas doc={doc} pageNumber={5} scale={1} reload={vi.fn()} overlay={ChangeMarks} />
          </ChangeCuesContext.Provider>
        </StudioStoreContext.Provider>
      </I18nProvider>,
    ));
    expect(marks()).toEqual([]);
    await act(async () => paint());
    expect(marks().map((el) => el.dataset.changeCue)).toEqual(['orphan-5']);
  } finally {
    act(() => root.unmount());
    handle.dispose();
    context.mockRestore();
  }
});
