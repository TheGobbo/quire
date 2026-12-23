import { afterEach, describe, expect, it, vi } from 'vitest';
import type { QuireClient } from '@/client/types';
import { createStudioStore } from './createStudioStore';
import { createMockClient, makeFile, makePreview } from './testHarness';
import { DEFERRED_PREVIEW_BUSY_DELAY_MS } from './uiSlice';

interface Deferred<T> {
  promise: Promise<T>;
  resolve: (value: T) => void;
  reject: (error: unknown) => void;
}

function deferred<T>(): Deferred<T> {
  let resolve!: (value: T) => void;
  let reject!: (error: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

/** Opens a book, with every dialog closed. */
async function openBook(overrides?: Partial<QuireClient>) {
  const client = createMockClient(overrides);
  const handle = createStudioStore({
    createClient: async () => client,
    localStorage: null,
    sessionStorage: null,
    triggerDownload: vi.fn(),
  });
  const { store } = handle;
  await store.getState().connectClient();
  await store.getState().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));
  await vi.runAllTimersAsync();
  return { handle, store, client };
}

/** Opens a book with Book Options open and a typography edit already applied inside it. */
async function bookWithDeferredRefresh(overrides?: Partial<QuireClient>) {
  const book = await openBook(overrides);
  const { store } = book;
  store.getState().setBookOptionsOpen(true);
  await store.getState().updateTypography({ chapter_after_space_mm: 12 });
  const busy: Array<string | null> = [];
  store.subscribe((s) => {
    if (busy[busy.length - 1] !== s.busyLabel) busy.push(s.busyLabel);
  });
  return { ...book, busy };
}

/**
 * A book whose canvas preview render is still running (held by `running`) when Book Options
 * closes with an edit owed, so the refresh Close asks for waits as that render's follow-up.
 */
async function closeDuringRunningRender(running: Promise<void>, followUp: Promise<void>) {
  const book = await openBook();
  const { store, client } = book;
  vi.mocked(client.previewChapterSvg)
    .mockImplementationOnce(gatedPreview(client, running))
    .mockImplementationOnce(gatedPreview(client, followUp));
  // An edit made with no dialog open renders the canvas preview after its short debounce.
  await store.getState().updateTypography({ chapter_after_space_mm: 10 });
  await vi.advanceTimersByTimeAsync(200);
  const calls = vi.mocked(client.previewChapterSvg).mock.calls.length;
  store.getState().setBookOptionsOpen(true);
  await store.getState().updateTypography({ chapter_after_space_mm: 12 });
  store.getState().setBookOptionsOpen(false);
  await vi.advanceTimersByTimeAsync(DEFERRED_PREVIEW_BUSY_DELAY_MS + 20);
  return { ...book, calls };
}

/** The client's own preview render, held until `gate` settles. */
function gatedPreview(client: QuireClient, gate: Promise<void>): QuireClient['previewChapterSvg'] {
  const render = vi.mocked(client.previewChapterSvg).getMockImplementation()!;
  return async (...args) => {
    await gate;
    return render(...args);
  };
}

describe('Edits with a visible spread', () => {
  afterEach(() => {
    vi.useRealTimers();
  });

  it.each(['failed', 'superseded'])(
    'starts a new chapter at its window start after a %s opening render, preserving later turns',
    async (outcome) => {
      vi.useFakeTimers();
      const { handle, store, client } = await openBook();
      const state = store.getState;
      const windowFor = (node: number) => ({
        ...makePreview(node), total_chapter_pages: 6, rendered_pages: 6, svgs: Array(6).fill('<svg/>'),
      });
      const opening = deferred<ReturnType<typeof makePreview>>();
      try {
        store.setState({ chapterPreview: windowFor(1), previewSpreadPage: 5 });
        await state().selectNode(2, true);
        vi.mocked(client.previewChapterSvg).mockReturnValueOnce(opening.promise).mockResolvedValue(windowFor(2));
        state().switchCanvasView('spread');
        expect(state().chapterPreview).toBeNull();
        if (outcome === 'failed') {
          opening.reject(new Error('preview unavailable'));
          await vi.advanceTimersByTimeAsync(0);
        }
        await state().updateTypography({ font_size_pt: 13 });
        if (outcome === 'superseded') opening.reject(new Error('late failure'));
        await vi.runAllTimersAsync();
        expect(state()).toMatchObject({ chapterPreview: { node_id: 2 }, previewSpreadPage: 1, lastError: null });
        state().setPreviewSpreadPage(4);
        await state().updateTypography({ font_size_pt: 14 });
        expect(state().previewSpreadPage).toBe(4);
      } finally {
        handle.dispose();
      }
    },
  );

  it('acknowledges a saved block while its updated chapter preview is still rendering', async () => {
    vi.useFakeTimers();
    const { handle, store, client } = await openBook();
    const gate = deferred<void>();
    const preview = vi.mocked(client.previewChapterSvg).mockClear();
    preview.mockImplementationOnce(gatedPreview(client, gate.promise));
    const acknowledged = vi.fn();
    try {
      void store.getState().editBlock(1, 0, 'Applied text').then(acknowledged);
      await vi.advanceTimersByTimeAsync(0);
      expect(preview).toHaveBeenCalledTimes(1);
      expect(acknowledged).toHaveBeenCalledWith(expect.objectContaining({ changed: true }));
      expect(store.getState().hasUnsavedChanges).toBe(true);
      await store.getState().closeProject();
      gate.resolve();
      await vi.advanceTimersByTimeAsync(0);
      expect(store.getState().chapterPreview).toBeNull();
    } finally {
      gate.resolve();
      handle.dispose();
    }
  });

  it.each(['changed', 'unchanged', 'refused'])(
    'renders the last confirmed settings before one scan when the final write is %s',
    async (outcome) => {
      vi.useFakeTimers();
      const { handle, store, client } = await openBook();
      const preview = vi.mocked(client.previewChapterSvg).mockClear();
      const inspect = vi.mocked(client.inspectStructure).mockClear();
      await store.getState().exportArchive();
      const write = vi.mocked(client.setTypography);
      write.mockImplementationOnce(write.getMockImplementation()!);
      if (outcome === 'refused') write.mockRejectedValueOnce(new Error('invalid margins'));
      if (outcome === 'unchanged') write.mockImplementationOnce(() => client.getVolumeSettings(1));
      const first = store.getState().updateTypography({ font_size_pt: 12 });
      const last = store.getState().updateTypography({ margin_inner_mm: 22 });
      expect(await Promise.all([first, last])).toEqual([true, outcome !== 'refused']);
      await vi.runAllTimersAsync();
      expect(preview).toHaveBeenCalledTimes(1);
      expect(inspect).toHaveBeenCalledTimes(1);
      expect(preview).toHaveBeenCalledBefore(inspect);
      expect(store.getState().volumeSettings?.layout.font_size_pt).toBe(12);
      const steps = outcome === 'changed' ? 2 : 1;
      expect(store.getState().structure?.undo_depth).toBe(steps);
      for (let step = 0; step < steps; step++) {
        expect(store.getState().hasUnsavedChanges).toBe(true);
        await store.getState().undo();
      }
      expect(store.getState().hasUnsavedChanges).toBe(false);
      handle.dispose();
    },
  );

  it('uses one final scan when another edit lands during the render', async () => {
    vi.useFakeTimers();
    const { handle, store, client } = await openBook();
    const gate = deferred<void>();
    const preview = vi.mocked(client.previewChapterSvg).mockClear();
    const inspect = vi.mocked(client.inspectStructure).mockClear();
    preview.mockImplementationOnce(gatedPreview(client, gate.promise));
    const first = store.getState().updateTypography({ font_size_pt: 12 });
    await vi.advanceTimersByTimeAsync(0);
    expect(preview).toHaveBeenCalledTimes(1);
    expect(inspect).not.toHaveBeenCalled();
    const last = store.getState().updateTypography({ font_size_pt: 14 });
    gate.resolve();
    expect(await Promise.all([first, last])).toEqual([true, true]);
    expect(preview).toHaveBeenCalledTimes(2);
    expect(inspect).toHaveBeenCalledTimes(1);
    expect(preview.mock.invocationCallOrder.at(-1)).toBeLessThan(inspect.mock.invocationCallOrder[0]);
    expect(store.getState().volumeSettings?.layout.font_size_pt).toBe(14);
    handle.dispose();
  });

  it('drops a pending scan when the project closes during the chapter render', async () => {
    vi.useFakeTimers();
    const { handle, store, client } = await openBook();
    const gate = deferred<void>();
    const inspect = vi.mocked(client.inspectStructure).mockClear();
    vi.mocked(client.previewChapterSvg).mockImplementationOnce(gatedPreview(client, gate.promise));
    const edit = store.getState().updateTypography({ margin_bottom_mm: 24 });
    await vi.advanceTimersByTimeAsync(0);
    await store.getState().closeProject();
    gate.resolve();
    expect(await edit).toBe(false);
    expect(inspect).not.toHaveBeenCalled();
    expect(store.getState().structure).toBeNull();
    expect(store.getState().chapterPreview).toBeNull();
    handle.dispose();
  });

  it('preserves the edit and invalidates compiled pages even when the report cannot refresh', async () => {
    vi.useFakeTimers();
    const { handle, store, client } = await openBook();
    await store.getState().compileActiveVolume();
    await store.getState().exportArchive();
    vi.mocked(client.inspectStructure).mockRejectedValueOnce(new Error('report unavailable'));
    expect(await store.getState().updateTypography({ font_size_pt: 13 })).toBe(true);
    expect(store.getState().lastError).toBe('report unavailable');
    expect(store.getState().hasUnsavedChanges).toBe(true);
    expect(store.getState().diagnostics).toBeNull();
    expect(store.getState().compiledPdfBytes).toBeNull();
    handle.dispose();
  });
});

describe('deferred preview refresh after a Typeset dialog closes', () => {
  afterEach(() => {
    vi.useRealTimers();
  });

  it('renders once on Close and never raises the busy signal for a refresh that ends at once', async () => {
    vi.useFakeTimers();
    const { handle, store, client, busy } = await bookWithDeferredRefresh();
    const calls = vi.mocked(client.previewChapterSvg).mock.calls.length;
    store.getState().setBookOptionsOpen(false);
    await vi.advanceTimersByTimeAsync(DEFERRED_PREVIEW_BUSY_DELAY_MS * 3);
    expect(vi.mocked(client.previewChapterSvg).mock.calls.length).toBe(calls + 1);
    expect(busy.filter(Boolean)).toEqual([]);
    expect(store.getState().busyLabel).toBeNull();
    handle.dispose();
  });

  it('shows busy while a slow refresh runs and clears it when the pages arrive', async () => {
    vi.useFakeTimers();
    const gate = deferred<void>();
    const { handle, store, client } = await bookWithDeferredRefresh();
    vi.mocked(client.previewChapterSvg).mockImplementationOnce(gatedPreview(client, gate.promise));
    store.getState().setBookOptionsOpen(false);
    await vi.advanceTimersByTimeAsync(DEFERRED_PREVIEW_BUSY_DELAY_MS - 20);
    expect(store.getState().busyLabel).toBeNull();
    await vi.advanceTimersByTimeAsync(40);
    expect(store.getState().previewBusyLabel).not.toBeNull();
    gate.resolve();
    await vi.advanceTimersByTimeAsync(0);
    expect(store.getState().busyLabel).toBeNull();
    handle.dispose();
  });

  it('leaves the single preview render to Close for a pagination change still in flight', async () => {
    vi.useFakeTimers();
    const { handle, store, client } = await openBook();
    const preview = vi.mocked(client.previewChapterSvg).mockClear();
    store.getState().setBookOptionsOpen(true);
    const edit = store.getState().updateTypography({ chapter_top_space_mm: 18 });
    store.getState().setBookOptionsOpen(false);
    expect(await edit).toBe(true);
    await vi.runAllTimersAsync();
    expect(preview).toHaveBeenCalledTimes(1);
    handle.dispose();
  });

  it.each([false, true])(
    'renders once when Book Options closes during a ribbon write (dialog edit: %s)',
    async (editDialog) => {
      vi.useFakeTimers();
      const { handle, store, client } = await openBook();
      const preview = vi.mocked(client.previewChapterSvg).mockClear();
      const gate = deferred<void>();
      const write = vi.mocked(client.setTypography);
      const apply = write.getMockImplementation()!;
      write.mockImplementationOnce(async (...args) => {
        await gate.promise;
        return apply(...args);
      });
      const ribbon = store.getState().updateTypography({ font_size_pt: 12 });
      store.getState().setBookOptionsOpen(true);
      const dialog = editDialog
        ? store.getState().updateTypography({ chapter_top_space_mm: 18 })
        : Promise.resolve(true);
      store.getState().setBookOptionsOpen(false);
      expect(preview).not.toHaveBeenCalled();
      gate.resolve();
      expect(await Promise.all([ribbon, dialog])).toEqual([true, true]);
      await vi.runAllTimersAsync();
      expect(preview).toHaveBeenCalledTimes(1);
      expect(store.getState().previewBusyLabel).toBeNull();
      handle.dispose();
    },
  );

  it('enables Undo when the first dialog edit succeeds but the report fails', async () => {
    vi.useFakeTimers();
    const { handle, store, client } = await openBook();
    await store.getState().exportArchive();
    expect(store.getState().hasUnsavedChanges).toBe(false);
    expect(store.getState().structure?.undo_depth).toBe(0);
    store.getState().setBookOptionsOpen(true);
    vi.mocked(client.inspectStructure).mockRejectedValueOnce(new Error('report unavailable'));
    expect(await store.getState().updateTypography({ chapter_top_space_mm: 18 })).toBe(true);
    expect(store.getState().lastError).toBe('report unavailable');
    expect(store.getState().hasUnsavedChanges).toBe(true);
    expect(store.getState().structure).toMatchObject({
      undo_depth: 1, undo_scope: { affects_text: false }, redo_depth: 0, redo_scope: null,
    });
    store.getState().setBookOptionsOpen(false);
    await vi.runAllTimersAsync();
    await store.getState().undo();
    expect(store.getState().hasUnsavedChanges).toBe(false);
    handle.dispose();
  });

  it('covers an edit still in flight at Close, and clears when that edit fails', async () => {
    vi.useFakeTimers();
    const reply = deferred<never>();
    const { handle, store, client } = await bookWithDeferredRefresh();
    vi.mocked(client.setTypography).mockImplementationOnce(() => reply.promise);
    const calls = vi.mocked(client.previewChapterSvg).mock.calls.length;
    void store.getState().updateTypography({ chapter_after_space_mm: 14 });
    store.getState().setBookOptionsOpen(false);
    await vi.advanceTimersByTimeAsync(DEFERRED_PREVIEW_BUSY_DELAY_MS + 20);
    expect(store.getState().previewBusyLabel).not.toBeNull();
    reply.reject(new Error('engine refused'));
    await vi.advanceTimersByTimeAsync(DEFERRED_PREVIEW_BUSY_DELAY_MS * 3);
    expect(store.getState().busyLabel).toBeNull();
    expect(vi.mocked(client.previewChapterSvg).mock.calls.length).toBeGreaterThan(calls);
    handle.dispose();
  });

  it('clears when another dialog opens before the refresh ends, and when the render fails', async () => {
    vi.useFakeTimers();
    const gate = deferred<void>();
    const { handle, store, client } = await bookWithDeferredRefresh();
    vi.mocked(client.previewChapterSvg).mockImplementationOnce(async () => {
      await gate.promise;
      throw new Error('render failed');
    });
    store.getState().setBookOptionsOpen(false);
    await vi.advanceTimersByTimeAsync(DEFERRED_PREVIEW_BUSY_DELAY_MS + 20);
    store.getState().setImposeOptionsOpen(true);
    expect(store.getState().previewBusyLabel).not.toBeNull();
    gate.resolve();
    await vi.advanceTimersByTimeAsync(0);
    expect(store.getState().busyLabel).toBeNull();
    expect(store.getState().activeModal).toEqual({ kind: 'imposeOptions' });
    handle.dispose();
  });

  it('clears when a newer edit supersedes the refresh while it runs', async () => {
    vi.useFakeTimers();
    const gate = deferred<void>();
    const { handle, store, client } = await bookWithDeferredRefresh();
    vi.mocked(client.previewChapterSvg).mockImplementationOnce(gatedPreview(client, gate.promise));
    store.getState().setBookOptionsOpen(false);
    await vi.advanceTimersByTimeAsync(DEFERRED_PREVIEW_BUSY_DELAY_MS + 20);
    expect(store.getState().previewBusyLabel).not.toBeNull();
    await store.getState().updateTypography({ chapter_after_space_mm: 16 });
    await vi.advanceTimersByTimeAsync(200);
    gate.resolve();
    await vi.advanceTimersByTimeAsync(DEFERRED_PREVIEW_BUSY_DELAY_MS * 3);
    expect(store.getState().busyLabel).toBeNull();
    handle.dispose();
  });

  it('stays up through a render already running at Close and the follow-up it queued', async () => {
    vi.useFakeTimers();
    const running = deferred<void>();
    const followUp = deferred<void>();
    const { handle, store, client, calls } = await closeDuringRunningRender(
      running.promise,
      followUp.promise,
    );
    expect(store.getState().previewBusyLabel).not.toBeNull();
    running.resolve();
    await vi.advanceTimersByTimeAsync(DEFERRED_PREVIEW_BUSY_DELAY_MS);
    // The render Close asked for is the follow-up, still running.
    expect(vi.mocked(client.previewChapterSvg).mock.calls.length).toBe(calls + 1);
    expect(store.getState().previewBusyLabel).not.toBeNull();
    followUp.resolve();
    await vi.advanceTimersByTimeAsync(0);
    expect(store.getState().busyLabel).toBeNull();
    handle.dispose();
  });

  it('raises nothing on the empty workspace when the book closes while the refresh waits', async () => {
    vi.useFakeTimers();
    const running = deferred<void>();
    const never = new Promise<void>(() => {});
    const book = await openBook();
    const { handle, store, client } = book;
    vi.mocked(client.previewChapterSvg)
      .mockImplementationOnce(gatedPreview(client, running.promise))
      .mockImplementationOnce(gatedPreview(client, never));
    await store.getState().updateTypography({ chapter_after_space_mm: 10 });
    await vi.advanceTimersByTimeAsync(200);
    store.getState().setBookOptionsOpen(true);
    await store.getState().updateTypography({ chapter_after_space_mm: 12 });
    store.getState().setBookOptionsOpen(false);
    // The refresh is now waiting on the running render; the book closes before the signal is due.
    await vi.advanceTimersByTimeAsync(DEFERRED_PREVIEW_BUSY_DELAY_MS / 2);
    void store.getState().closeProject();
    await vi.advanceTimersByTimeAsync(DEFERRED_PREVIEW_BUSY_DELAY_MS * 3);
    expect(store.getState().structure).toBeNull();
    expect(store.getState().previewBusyLabel).toBeNull();
    running.resolve();
    await vi.advanceTimersByTimeAsync(0);
    expect(store.getState().busyLabel).toBeNull();
    handle.dispose();
  });

  it('comes down when the store is disposed while the refresh waits on a running render', async () => {
    vi.useFakeTimers();
    const running = deferred<void>();
    const never = new Promise<void>(() => {});
    const { handle, store, client } = await closeDuringRunningRender(running.promise, never);
    expect(store.getState().previewBusyLabel).not.toBeNull();
    // Disposing the client settles its pending calls, as the browser engine does.
    vi.mocked(client.dispose).mockImplementationOnce(async () => {
      running.reject(new Error('client disposed'));
    });
    handle.dispose();
    await vi.advanceTimersByTimeAsync(DEFERRED_PREVIEW_BUSY_DELAY_MS);
    expect(store.getState().previewBusyLabel).toBeNull();
  });

  it('raises nothing when the dialog closes with no edit owed', async () => {
    vi.useFakeTimers();
    const { handle, store, client, busy } = await bookWithDeferredRefresh();
    store.getState().setBookOptionsOpen(false);
    await vi.advanceTimersByTimeAsync(DEFERRED_PREVIEW_BUSY_DELAY_MS * 3);
    const calls = vi.mocked(client.previewChapterSvg).mock.calls.length;
    store.getState().setBookOptionsOpen(true);
    store.getState().setBookOptionsOpen(false);
    await vi.advanceTimersByTimeAsync(DEFERRED_PREVIEW_BUSY_DELAY_MS * 3);
    expect(vi.mocked(client.previewChapterSvg).mock.calls.length).toBe(calls);
    expect(busy.filter(Boolean)).toEqual([]);
    handle.dispose();
  });
});
