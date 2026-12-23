import { afterEach, describe, expect, it, vi } from 'vitest';
import type { PDFDocumentLoadingTask, PDFDocumentProxy } from 'pdfjs-dist';
import {
  cachedPdfDocCount,
  clearPdfDocCache,
  detachMissingResourceEntry,
  findCachedPdfDoc,
  putCachedPdfDoc,
  syncPdfDocCache,
  type CachedPdfDoc,
} from './pdfDocCache';

function makeEntry(source: Uint8Array, maxImageSize = 4096): {
  entry: CachedPdfDoc;
  destroy: ReturnType<typeof vi.fn>;
} {
  const destroy = vi.fn(() => Promise.resolve());
  const entry: CachedPdfDoc = {
    source,
    maxImageSize,
    task: { destroy } as unknown as PDFDocumentLoadingTask,
    doc: { numPages: 4 } as unknown as PDFDocumentProxy,
    numPages: 4,
    skippedImagePages: new Set(),
    missingResource: false,
    listeners: new Set(),
  };
  return { entry, destroy };
}

describe('pdfDocCache lifecycle invariants', () => {
  afterEach(() => {
    clearPdfDocCache();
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

  it('detaches entries that hit missingResource so remounting reloads fresh with reconnect recovery', () => {
    const a = makeEntry(new Uint8Array([1]));
    const listener = vi.fn();
    a.entry.listeners.add(listener);
    putCachedPdfDoc(a.entry);

    detachMissingResourceEntry(a.entry);

    expect(a.entry.missingResource).toBe(true);
    expect(listener).toHaveBeenCalledTimes(1);
    expect(cachedPdfDocCount()).toBe(0);
    expect(findCachedPdfDoc(a.entry.source, 4096)).toBeUndefined();
    // Detaching does not destroy the currently mounted task until unmount/reload.
    expect(a.destroy).not.toHaveBeenCalled();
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
});
