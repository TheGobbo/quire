// @vitest-environment happy-dom
import { act, type ReactNode } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, expect, it, onTestFinished, vi } from 'vitest';
import { I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { renderedSheets } from '@/state/store/renderedSheets';
import { makeTestVolumeSettings } from '@/state/store/testFixtures';
import { createMockClient, makeEpubReport, makePreview } from '@/state/store/testHarness';
import { StudioStoreContext } from '@/state/studioStore';
import { usePdfDocument } from './PdfPageCanvas';
import { SpreadView } from './SpreadView';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const getDocument = vi.hoisted(() => vi.fn());
vi.mock('pdfjs-dist', () => ({ getDocument, GlobalWorkerOptions: {}, PDFWorker: class {} }));
vi.mock('pdfjs-dist/build/pdf.worker.mjs?worker&url', () => ({ default: 'worker.js' }));

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (error: Error) => void;
  const promise = new Promise<T>((done, fail) => { resolve = done; reject = fail; });
  return { promise, resolve, reject };
}

function nextDocument() {
  const doc = { numPages: 8 };
  const task = {
    ...deferred<typeof doc>(), doc, destroy: vi.fn(), onImageSizeLimit: undefined as undefined | ((index: number) => void),
  };
  getDocument.mockReturnValueOnce(task);
  return task;
}

function viewer() {
  const handle = createStudioStore({ localStorage: null, sessionStorage: null });
  const host = document.body.appendChild(document.createElement('div'));
  const root = createRoot(host);
  const render = (child: ReactNode) => act(async () => root.render(
    <I18nProvider initialLocale="en">
      <StudioStoreContext.Provider value={handle.store}>{child}</StudioStoreContext.Provider>
    </I18nProvider>,
  ));
  const seen: ReturnType<typeof usePdfDocument>[] = [];
  function Probe({ bytes }: { bytes: Uint8Array }) {
    seen.push(usePdfDocument(bytes));
    return null;
  }
  onTestFinished(() => {
    act(() => root.unmount());
    handle.dispose();
    host.remove();
  });
  return { ...handle, host, seen, render, show: (bytes: Uint8Array) => render(<Probe bytes={bytes} />) };
}

afterEach(() => {
  getDocument.mockReset();
  vi.unstubAllGlobals();
});

it('reuses both PDFs on the first render and retires exactly the tasks whose bytes leave the store', async () => {
  const { store, render, show, seen, dispose } = viewer();
  const reading = new Uint8Array([1]);
  const imposed = reading.slice();
  store.setState({
    compiledPdfBytes: reading,
    imposedOutput: renderedSheets(makeTestVolumeSettings(), { pdfBytes: imposed, warnings: [] }),
  });
  const first = nextDocument();
  const second = nextDocument();
  await show(reading);
  await vi.waitFor(() => expect(getDocument).toHaveBeenCalledOnce());
  await act(async () => first.resolve(first.doc));
  await show(imposed);
  await act(async () => second.resolve(second.doc));
  await render(null);
  first.onImageSizeLimit!(4);
  for (const [source, task] of [[reading, first], [imposed, second]] as const) {
    seen.length = 0;
    await show(source);
    expect(seen[0].doc).toBe(task.doc);
    expect(seen[0].skippedImagePages?.has(5) ?? false).toBe(source === reading);
    expect(task.destroy).not.toHaveBeenCalled();
  }
  expect(getDocument).toHaveBeenCalledTimes(2);
  await render(null);
  store.setState({ imposedOutput: null });
  expect(second.destroy).toHaveBeenCalledOnce();
  expect(first.destroy).not.toHaveBeenCalled();
  store.setState({ compiledPdfBytes: reading.slice() });
  expect(first.destroy).toHaveBeenCalledOnce();
  const loading = nextDocument();
  await show(store.getState().compiledPdfBytes!);
  await render(null);
  dispose();
  expect(loading.destroy).toHaveBeenCalledOnce();
  loading.resolve(loading.doc);
});

it('reloads at the new pixel limit and ignores retired worker callbacks', async () => {
  const { store, seen, show } = viewer();
  const bytes = new Uint8Array([1]);
  store.setState({ compiledPdfBytes: bytes });
  const first = nextDocument();
  const second = nextDocument();
  await show(bytes);
  await act(async () => first.resolve(first.doc));
  await act(async () => store.setState({ memoryProfile: 'low_memory' }));
  expect(first.destroy).toHaveBeenCalledOnce();
  expect(seen.at(-1)?.doc).toBeNull();
  expect(getDocument.mock.calls[1][0].maxImageSize).toBeLessThan(getDocument.mock.calls[0][0].maxImageSize);
  await act(async () => second.resolve(second.doc));
  act(() => {
    first.onImageSizeLimit!(1);
    second.onImageSizeLimit!(2);
  });
  expect(seen.at(-1)?.skippedImagePages).toEqual(new Set([3]));
});

it('reopens a failed PDF once when a view returns to the same bytes', async () => {
  const { store, show, seen, render } = viewer();
  const bytes = new Uint8Array([1]);
  store.setState({ compiledPdfBytes: bytes });
  const first = nextDocument();
  await show(bytes);
  await act(async () => first.reject(new Error('offline')));
  expect(seen.at(-1)?.error).toBe('offline');
  expect(getDocument).toHaveBeenCalledOnce();
  await render(null);

  const retry = nextDocument();
  seen.length = 0;
  await show(bytes);
  expect(seen[0].error).toBeNull();
  await render(null);
  await show(bytes);
  expect(getDocument).toHaveBeenCalledTimes(2);
  await act(async () => retry.resolve(retry.doc));
  expect(seen.at(-1)?.doc).toBe(retry.doc);
});

it('replaces a document with missing resources once on reconnect, even between mounts', async () => {
  const { show, seen, render, store } = viewer();
  const bytes = new Uint8Array([1]);
  store.setState({ compiledPdfBytes: bytes });
  const first = nextDocument();
  const replacement = nextDocument();
  await show(bytes);
  await act(async () => first.resolve(first.doc));
  vi.stubGlobal('fetch', vi.fn().mockRejectedValue(new Error('offline')));
  const miss = async (index: number) => {
    const resources = new getDocument.mock.calls[index][0].BinaryDataFactory();
    await act(async () => {
      await expect(resources.fetch({ kind: 'standardFontDataUrl', filename: 'FoxitSymbol.pfb' }))
        .rejects.toThrow('offline');
    });
  };
  await miss(0);
  expect(seen.at(-1)?.missingResource).toBe(true);
  await render(null);
  window.dispatchEvent(new Event('online'));
  await act(async () => replacement.resolve(replacement.doc));
  expect(first.destroy).toHaveBeenCalledOnce();
  seen.length = 0;
  await show(bytes);
  expect(seen[0].doc).toBe(replacement.doc);
  expect(seen[0].missingResource).toBeFalsy();
  await miss(1);
  await render(null);
  store.setState({ compiledPdfBytes: null });
  window.dispatchEvent(new Event('online'));
  await Promise.resolve();
  expect(getDocument).toHaveBeenCalledTimes(2);
  expect(replacement.destroy).toHaveBeenCalledOnce();
});

it.each(['loaded', 'empty', 'failed', 'invalidated'])(
  'does not mount the old SVG while fetching or opening the reading PDF (%s)',
  async (outcome) => {
    const { store, host, render } = viewer();
    const request = deferred<Uint8Array>();
    const client = createMockClient({ getCompiledPdf: vi.fn(() => request.promise) });
    const { diagnostics } = await client.compileBook(1);
    store.setState({ client, diagnostics, activeSpreadPage: 6, chapterPreview: makePreview(1) });
    const waiting = () => {
      expect(host.querySelector('[aria-busy=true]')).not.toBeNull();
      expect(host.querySelector('[data-testid="svg-preview-stage"], [data-testid="preview-toolbar"]')).toBeNull();
    };
    await render(<SpreadView />);
    waiting();
    expect(client.getCompiledPdf).toHaveBeenCalledOnce();
    const task = outcome === 'loaded' ? nextDocument() : null;
    if (outcome === 'invalidated') act(() => store.setState({ diagnostics: null }));
    await act(async () => {
      if (outcome === 'failed') request.reject(new Error('cache cleared'));
      else request.resolve(outcome === 'empty' ? new Uint8Array() : new Uint8Array([1]));
    });
    if (task) {
      waiting();
      await act(async () => task.reject(new Error('broken PDF')));
      expect(host.querySelector('[data-testid="spread-pdf-error"]')).not.toBeNull();
      expect(task.destroy).toHaveBeenCalledOnce();
    } else {
      expect(store.getState().compiledPdfBytes).toBeNull();
      expect(host.querySelector('[data-testid="svg-preview-stage"]')).not.toBeNull();
      expect(getDocument).not.toHaveBeenCalled();
    }
  },
);

it('replaces the previous chapter when the reading PDF is unavailable', async () => {
  const { store, host, render } = viewer();
  const preview = deferred<ReturnType<typeof makePreview>>();
  const client = createMockClient({
    getCompiledPdf: async () => new Uint8Array(),
    previewChapterSvg: vi.fn(() => preview.promise),
  });
  const { diagnostics } = await client.compileBook(1);
  const structure = makeEpubReport();
  store.setState({
    client, diagnostics, structure, capabilities: structure.capabilities,
    selectedNodeId: 2, chapterPreview: makePreview(1),
  });
  await render(<SpreadView />);
  expect(client.previewChapterSvg).toHaveBeenCalledWith(1, 2, 6, 0, true);
  expect(host.querySelector('[data-testid="svg-preview-stage"]')).toBeNull();
  await act(async () => preview.resolve(makePreview(2)));
  expect(store.getState().chapterPreview?.node_id).toBe(2);
  expect(host.querySelector('[data-testid="svg-preview-stage"]')).not.toBeNull();
});

it.each([{ font_size_pt: 13 }, { chapter_after_space_mm: 12 }])(
  'keeps the selected chapter loading through a layout change and lets the reader retry (%o)',
  async (patch) => {
    const { store, host, render } = viewer();
    const state = store.getState;
    const client = createMockClient();
    const structure = makeEpubReport();
    store.setState({
      client, structure, capabilities: structure.capabilities, canvasView: 'spread',
      volumeSettings: makeTestVolumeSettings(), selectedNodeId: 1, chapterPreview: makePreview(1),
    });
    await state().compileActiveVolume();
    await state().selectNode(2);
    expect(state().compiledPdfBytes).not.toBeNull();
    expect(state().chapterPreview).toBeNull();
    const request = deferred<ReturnType<typeof makePreview>>();
    vi.mocked(client.previewChapterSvg).mockReturnValueOnce(request.promise);
    vi.useFakeTimers();
    onTestFinished(() => { vi.useRealTimers(); });
    const edit = state().updateTypography(patch);
    await vi.advanceTimersByTimeAsync(0);
    expect(state().compiledPdfBytes).toBeNull();
    await render(<SpreadView />);
    const waiting = () => {
      expect(host.textContent).not.toContain('Select a chapter');
      expect(host.querySelector('[aria-busy=true]')).not.toBeNull();
    };
    waiting();
    await act(async () => { await vi.advanceTimersByTimeAsync(200); });
    expect(client.previewChapterSvg).toHaveBeenCalledWith(1, 2, 6, 0, true);
    waiting();
    await act(async () => {
      request.reject(new Error('preview failed'));
      expect(await edit).toBe(true);
    });
    expect(state().lastError).toBe('preview failed');
    expect(host.textContent).not.toContain('Select a chapter');
    const retry = host.querySelector('button')!;
    expect(retry.textContent).toBe('Refresh');
    await act(async () => retry.click());
    expect(state().chapterPreview?.node_id).toBe(2);
    expect(state().lastError).toBeNull();
    expect(host.querySelector('[role=alert]')).toBeNull();
  },
);

it('keeps an uncached book loading through its settings and first chapter preview', async () => {
  const { store, host, render } = viewer();
  const settings = deferred<ReturnType<typeof makeTestVolumeSettings>>();
  const preview = deferred<ReturnType<typeof makePreview>>();
  const client = createMockClient({
    getVolumeSettings: () => settings.promise, previewChapterSvg: () => preview.promise,
  });
  const structure = makeEpubReport();
  structure.volumes = [1, 2].map((id) => ({
    ...structure.volumes[0], volume_id: id, first_node: id, last_node: id, node_ids: [id],
  }));
  store.setState({
    client, structure, capabilities: structure.capabilities, canvasView: 'spread',
    selectedNodeId: 1, chapterPreview: makePreview(1),
  });
  await render(<SpreadView />);
  let opening!: Promise<void>;
  act(() => { opening = store.getState().selectVolume(2); });
  expect(store.getState().selectedNodeId).toBe(2);
  expect(host.querySelector('[aria-busy=true]')).not.toBeNull();
  await act(async () => settings.resolve({ ...makeTestVolumeSettings(), volume_id: 2 }));
  expect(host.querySelector('[aria-busy=true]')).not.toBeNull();
  expect(host.textContent).not.toContain('Select a chapter');
  await act(async () => {
    preview.resolve(makePreview(2));
    await opening;
  });
  expect(store.getState().chapterPreview?.node_id).toBe(2);
  expect(host.querySelector('[aria-busy=true]')).toBeNull();
});
