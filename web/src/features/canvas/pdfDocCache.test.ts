// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { PDFDocumentLoadingTask, PDFDocumentProxy } from 'pdfjs-dist';
import { createStudioStore } from '@/state/store/createStudioStore';
import { createMockClient } from '@/state/store/testHarness';
import { StudioStoreContext } from '@/state/studioStore';
import {
  cachedPdfDocCount,
  clearPdfDocCache,
  createCachedPdfDoc,
  findCachedPdfDoc,
  notifyPdfDocMissingResource,
  putCachedPdfDoc,
  subscribeCachedPdfDoc,
  syncPdfDocCache,
  type CachedPdfDoc,
} from './pdfDocCache';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

interface MockPdfTask {
  destroy: ReturnType<typeof vi.fn>;
  factory: new () => { fetch: (req: { kind: string; filename: string }) => Promise<Uint8Array> };
}

const mockTasks: MockPdfTask[] = [];

vi.mock('pdfjs-dist', () => {
  class PDFWorker {}
  return {
    GlobalWorkerOptions: { workerSrc: '' },
    PDFWorker,
    getDocument: vi.fn((opts: { BinaryDataFactory: MockPdfTask['factory'] }) => {
      const destroy = vi.fn(() => Promise.resolve());
      const doc = { numPages: 4, loadingTask: { docId: `doc-${mockTasks.length + 1}` } };
      mockTasks.push({ destroy, factory: opts.BinaryDataFactory });
      return {
        promise: Promise.resolve(doc),
        destroy,
        onImageSizeLimit: null,
      };
    }),
  };
});

vi.mock('pdfjs-dist/build/pdf.worker.mjs?worker&url', () => ({ default: 'mock-worker.mjs' }));

function makeEntry(source: Uint8Array, maxImageSize = 4096): {
  entry: CachedPdfDoc;
  destroy: ReturnType<typeof vi.fn>;
} {
  const destroy = vi.fn(() => Promise.resolve());
  const entry = createCachedPdfDoc({
    source,
    maxImageSize,
    task: { destroy } as unknown as PDFDocumentLoadingTask,
    doc: { numPages: 4 } as unknown as PDFDocumentProxy,
  });
  return { entry, destroy };
}

describe('pdfDocCache lifecycle invariants', () => {
  afterEach(() => {
    clearPdfDocCache();
    mockTasks.length = 0;
    document.body.innerHTML = '';
    vi.restoreAllMocks();
  });

  it('evicts least-recently-used entries past the 2-slot cap', () => {
    const a = makeEntry(new Uint8Array([1]));
    const b = makeEntry(new Uint8Array([2]));
    const c = makeEntry(new Uint8Array([3]));

    putCachedPdfDoc(a.entry);
    putCachedPdfDoc(b.entry);
    // Touch `a` so `b` becomes least recently used.
    expect(findCachedPdfDoc(a.entry.source, 4096)).toBe(a.entry);
    putCachedPdfDoc(c.entry);

    expect(cachedPdfDocCount()).toBe(2);
    expect(b.destroy).toHaveBeenCalledTimes(1);
    expect(a.destroy).not.toHaveBeenCalled();
    expect(findCachedPdfDoc(a.entry.source, 4096)).toBe(a.entry);
    expect(findCachedPdfDoc(c.entry.source, 4096)).toBe(c.entry);
  });

  it('notifies active cache-hit subscribers on missingResource and destroys once unsubscribed', () => {
    const a = makeEntry(new Uint8Array([1]));
    putCachedPdfDoc(a.entry);

    const onUpdate = vi.fn();
    const onMissingResource = vi.fn();
    const unsubscribe = subscribeCachedPdfDoc(a.entry, { onUpdate, onMissingResource });

    notifyPdfDocMissingResource(a.entry);

    expect(a.entry.missingResource).toBe(true);
    expect(onMissingResource).toHaveBeenCalledTimes(1);
    expect(cachedPdfDocCount()).toBe(0);
    expect(findCachedPdfDoc(a.entry.source, 4096)).toBeUndefined();
    // Stays alive while the mounted view is still subscribed.
    expect(a.destroy).not.toHaveBeenCalled();

    // Unsubscribing (reload or unmount) immediately disposes the detached task exactly once.
    unsubscribe();
    expect(a.destroy).toHaveBeenCalledTimes(1);
    unsubscribe();
    expect(a.destroy).toHaveBeenCalledTimes(1);
  });

  it('destroys stale entries on project close, buffer replacement, or low_memory transition', () => {
    const compiled = makeEntry(new Uint8Array([1, 2]));
    const imposed = makeEntry(new Uint8Array([3, 4]));
    putCachedPdfDoc(compiled.entry);
    putCachedPdfDoc(imposed.entry);

    // Recompile replaces compiled buffer -> old compiled evicted immediately, imposed kept.
    const nextCompiled = new Uint8Array([5, 6]);
    syncPdfDocCache({ memoryProfile: 'balanced', activeSources: [nextCompiled, imposed.entry.source] });
    expect(compiled.destroy).toHaveBeenCalledTimes(1);
    expect(imposed.destroy).not.toHaveBeenCalled();
    expect(cachedPdfDocCount()).toBe(1);

    // Entering low_memory immediately destroys remaining cached proxies even without a mounted canvas.
    syncPdfDocCache({ memoryProfile: 'low_memory', activeSources: [nextCompiled, imposed.entry.source] });
    expect(imposed.destroy).toHaveBeenCalledTimes(1);
    expect(cachedPdfDocCount()).toBe(0);

    // Closing a project (empty activeSources) frees all entries.
    const fresh = makeEntry(new Uint8Array([7, 8]));
    putCachedPdfDoc(fresh.entry);
    syncPdfDocCache({ memoryProfile: 'balanced', activeSources: [null, undefined] });
    expect(fresh.destroy).toHaveBeenCalledTimes(1);
    expect(cachedPdfDocCount()).toBe(0);
  });

  it('recovers and destroys the old task when a cache-hit remount hits missingResource offline and reconnects', async () => {
    const { usePdfDocument } = await import('./PdfPageCanvas');
    const handle = createStudioStore({
      createClient: async () => createMockClient(),
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const pdfBytes = new Uint8Array([0x25, 0x50, 0x44, 0x46]);
    const latest: { current: ReturnType<typeof usePdfDocument> | null } = { current: null };

    function Probe({ bytes }: { bytes: Uint8Array | null }) {
      latest.current = usePdfDocument(bytes);
      return null;
    }

    const container = document.createElement('div');
    document.body.appendChild(container);
    const root = createRoot(container);

    const render = async (mounted: boolean) => {
      await act(async () => {
        root.render(
          createElement(
            StudioStoreContext.Provider,
            { value: handle.store },
            mounted ? createElement(Probe, { bytes: pdfBytes }) : null,
          ),
        );
        await Promise.resolve();
        await Promise.resolve();
      });
    };

    try {
      // 1. Mount #1: loads task #1 and populates cache.
      await render(true);
      expect(mockTasks).toHaveLength(1);
      expect(latest.current?.doc).not.toBeNull();
      expect(latest.current?.missingResource).toBeFalsy();

      // 2. Unmount #1 (e.g. Spread -> Sheets): task #1 stays cached.
      await render(false);
      expect(mockTasks[0]!.destroy).not.toHaveBeenCalled();

      // 3. Remount #2 (Sheets -> Spread): cache hit on task #1 (still only 1 getDocument call).
      await render(true);
      expect(mockTasks).toHaveLength(1);
      expect(latest.current?.doc).not.toBeNull();

      // 4. Offline resource fetch fails through task #1's BinaryDataFactory.
      vi.spyOn(globalThis, 'fetch').mockRejectedValueOnce(new TypeError('offline'));
      await act(async () => {
        const instance = new mockTasks[0]!.factory();
        await expect(
          instance.fetch({ kind: 'wasmUrl', filename: 'jbig2.wasm' }),
        ).rejects.toThrow('offline');
        await Promise.resolve();
      });
      expect(latest.current?.missingResource).toBe(true);
      expect(cachedPdfDocCount()).toBe(0);
      expect(mockTasks[0]!.destroy).not.toHaveBeenCalled();

      // 5. Reconnect (`online` event): reloads task #2, clears missingResource, destroys task #1!
      await act(async () => {
        window.dispatchEvent(new Event('online'));
        await Promise.resolve();
        await Promise.resolve();
      });
      expect(mockTasks).toHaveLength(2);
      expect(mockTasks[0]!.destroy).toHaveBeenCalledTimes(1);
      expect(latest.current?.missingResource).toBeFalsy();
      expect(latest.current?.doc).not.toBeNull();
    } finally {
      await render(false);
      act(() => root.unmount());
      handle.dispose();
    }
  });
});
