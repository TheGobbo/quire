import type { PDFDocumentLoadingTask, PDFDocumentProxy } from 'pdfjs-dist';
import type { MemoryProfile } from '@/client/types';

export interface CachedPdfDoc {
  source: Uint8Array;
  maxImageSize: number;
  task: PDFDocumentLoadingTask;
  doc: PDFDocumentProxy;
  numPages: number;
  skippedImagePages: Set<number>;
  missingResource: boolean;
  listeners: Set<() => void>;
}

const MAX_CACHED_PDF_DOCS = 2;
const pdfDocCache: CachedPdfDoc[] = [];

export function clearPdfDocCache(): void {
  while (pdfDocCache.length > 0) {
    const entry = pdfDocCache.pop();
    if (entry) void entry.task.destroy();
  }
}

export function evictPdfDocCache(entry?: CachedPdfDoc): void {
  if (entry) {
    const idx = pdfDocCache.indexOf(entry);
    if (idx >= 0) {
      pdfDocCache.splice(idx, 1);
      void entry.task.destroy();
    }
    return;
  }
  while (pdfDocCache.length > MAX_CACHED_PDF_DOCS) {
    const oldest = pdfDocCache.shift();
    if (oldest) void oldest.task.destroy();
  }
}

/**
 * Looks up a cached PDF.js document by buffer identity and pixel cap.
 * Never returns an entry that previously suffered a missing-resource error so
 * switching away and back always reloads fresh with a live reconnect listener.
 */
export function findCachedPdfDoc(
  source: Uint8Array,
  maxImageSize: number,
): CachedPdfDoc | undefined {
  const idx = pdfDocCache.findIndex(
    (entry) => entry.source === source && entry.maxImageSize === maxImageSize,
  );
  if (idx < 0) return undefined;
  const hit = pdfDocCache[idx]!;
  if (hit.missingResource) {
    evictPdfDocCache(hit);
    return undefined;
  }
  pdfDocCache.splice(idx, 1);
  pdfDocCache.push(hit);
  return hit;
}

export function putCachedPdfDoc(entry: CachedPdfDoc): void {
  if (entry.missingResource) {
    void entry.task.destroy();
    return;
  }
  const existingIdx = pdfDocCache.findIndex(
    (item) => item.source === entry.source && item.maxImageSize === entry.maxImageSize,
  );
  if (existingIdx >= 0) {
    const [existing] = pdfDocCache.splice(existingIdx, 1);
    if (existing && existing !== entry) void existing.task.destroy();
  }
  pdfDocCache.push(entry);
  evictPdfDocCache();
}

/**
 * Marks `entry` as having missed an external PDF.js resource (e.g. offline CMap/font)
 * and removes it from the reuse cache without destroying the currently mounted task so
 * its live `online` listener can recover it, while remounting always loads fresh.
 */
export function detachMissingResourceEntry(entry: CachedPdfDoc): void {
  entry.missingResource = true;
  const idx = pdfDocCache.indexOf(entry);
  if (idx >= 0) {
    pdfDocCache.splice(idx, 1);
  }
  for (const fn of entry.listeners) fn();
}

/**
 * Reconciles the module-level PDF.js cache against live Studio state so closing a
 * project, replacing compiled/imposed buffers, or switching to `low_memory` frees
 * retained PDF proxies immediately even when no canvas is currently mounted.
 */
export function syncPdfDocCache(opts: {
  memoryProfile: MemoryProfile;
  activeSources: ReadonlyArray<Uint8Array | null | undefined>;
}): void {
  if (opts.memoryProfile === 'low_memory') {
    clearPdfDocCache();
    return;
  }
  const keep = new Set<Uint8Array>();
  for (const src of opts.activeSources) {
    if (src) keep.add(src);
  }
  for (let i = pdfDocCache.length - 1; i >= 0; i -= 1) {
    const entry = pdfDocCache[i]!;
    if (!keep.has(entry.source)) {
      pdfDocCache.splice(i, 1);
      void entry.task.destroy();
    }
  }
}

export function cachedPdfDocCount(): number {
  return pdfDocCache.length;
}
