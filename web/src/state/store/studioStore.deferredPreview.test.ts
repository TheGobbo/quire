import { afterEach, describe, expect, it, vi } from 'vitest';
import type { QuireClient } from '@/client/types';
import { createStudioStore } from './createStudioStore';
import { createMockClient, makeFile } from './testHarness';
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

/** Opens a book with Book Options open and a typography edit already applied inside it. */
async function bookWithDeferredRefresh(overrides?: Partial<QuireClient>) {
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
  store.getState().setBookOptionsOpen(true);
  await store.getState().updateTypography({ chapter_after_space_mm: 12 });
  const busy: Array<string | null> = [];
  store.subscribe((s) => {
    if (busy[busy.length - 1] !== s.busyLabel) busy.push(s.busyLabel);
  });
  return { handle, store, client, busy };
}

/** The client's own preview render, held until `gate` settles. */
function gatedPreview(client: QuireClient, gate: Promise<void>): QuireClient['previewChapterSvg'] {
  const render = vi.mocked(client.previewChapterSvg).getMockImplementation()!;
  return async (...args) => {
    await gate;
    return render(...args);
  };
}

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
