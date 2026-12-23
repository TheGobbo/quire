import type { PDFDocumentLoadingTask, PDFDocumentProxy } from 'pdfjs-dist';
import type { MemoryProfile } from '@/client/types';

export interface PdfDocSubscriber {
  onUpdate: () => void;
  onMissingResource: () => void;
}

export interface CachedPdfDoc {
  source: Uint8Array;
  maxImageSize: number;
  task: PDFDocumentLoadingTask;
  doc: PDFDocumentProxy;
  numPages: number;
  skippedImagePages: Set<number>;
  missingResource: boolean;
  inCache: boolean;
  destroyed: boolean;
  subscribers: Set<PdfDocSubscriber>;
}

const MAX_CACHED_PDF_DOCS = 2;
const pdfDocCache: CachedPdfDoc[] = [];

/**
 * Destroys `entry.task` once and only once as soon as the entry is no longer cached
 * AND has zero live mounted subscribers. This guarantees that detached or evicted
 * documents neither tear down an actively rendering canvas nor leak worker memory
 * when their last subscriber unmounts or reloads.
 */
function destroyIfUnused(entry: CachedPdfDoc): void {
  if (entry.destroyed || entry.inCache || entry.subscribers.size > 0) return;
  entry.destroyed = true;
  void entry.task.destroy();
}

export function createCachedPdfDoc(params: {
  source: Uint8Array;
  maxImageSize: number;
  task: PDFDocumentLoadingTask;
  doc: PDFDocumentProxy;
}): CachedPdfDoc {
  return {
    source: params.source,
    maxImageSize: params.maxImageSize,
    task: params.task,
    doc: params.doc,
    numPages: params.doc.numPages,
    skippedImagePages: new Set(),
    missingResource: false,
    inCache: false,
    destroyed: false,
    subscribers: new Set(),
  };
}

export function subscribeCachedPdfDoc(
  entry: CachedPdfDoc,
  subscriber: PdfDocSubscriber,
): () => void {
  entry.subscribers.add(subscriber);
  let active = true;
  return () => {
    if (!active) return;
    active = false;
    entry.subscribers.delete(subscriber);
    destroyIfUnused(entry);
  };
}

export function clearPdfDocCache(): void {
  while (pdfDocCache.length > 0) {
    const entry = pdfDocCache.pop();
    if (!entry) continue;
    entry.inCache = false;
    destroyIfUnused(entry);
  }
}

export function evictPdfDocCache(entry?: CachedPdfDoc): void {
  if (entry) {
    const idx = pdfDocCache.indexOf(entry);
    if (idx >= 0) {
      pdfDocCache.splice(idx, 1);
    }
    entry.inCache = false;
    destroyIfUnused(entry);
    return;
  }
  while (pdfDocCache.length > MAX_CACHED_PDF_DOCS) {
    const oldest = pdfDocCache.shift();
    if (!oldest) continue;
    oldest.inCache = false;
    destroyIfUnused(oldest);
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
  if (hit.missingResource || hit.destroyed) {
    evictPdfDocCache(hit);
    return undefined;
  }
  pdfDocCache.splice(idx, 1);
  pdfDocCache.push(hit);
  return hit;
}

export function putCachedPdfDoc(entry: CachedPdfDoc): void {
  if (entry.missingResource || entry.destroyed) {
    entry.inCache = false;
    destroyIfUnused(entry);
    return;
  }
  const existingIdx = pdfDocCache.findIndex(
    (item) => item.source === entry.source && item.maxImageSize === entry.maxImageSize,
  );
  if (existingIdx >= 0) {
    const [existing] = pdfDocCache.splice(existingIdx, 1);
    if (existing && existing !== entry) {
      existing.inCache = false;
      destroyIfUnused(existing);
    }
  }
  entry.inCache = true;
  pdfDocCache.push(entry);
  evictPdfDocCache();
}

export function notifyPdfDocSkippedImage(entry: CachedPdfDoc, page: number): void {
  if (entry.skippedImagePages.has(page)) return;
  entry.skippedImagePages.add(page);
  for (const sub of Array.from(entry.subscribers)) sub.onUpdate();
}

/**
 * Marks `entry` as having missed an external PDF.js resource (e.g. offline CMap/font),
 * detaches it from the reuse cache, notifies every live mounted subscriber so each active
 * view updates state and registers its own `online` reconnect listener (including cache-hit
 * remounts whose creator effect already unmounted), and destroys the task immediately if
 * no live subscriber remains.
 */
export function notifyPdfDocMissingResource(entry: CachedPdfDoc): void {
  entry.missingResource = true;
  const idx = pdfDocCache.indexOf(entry);
  if (idx >= 0) {
    pdfDocCache.splice(idx, 1);
  }
  entry.inCache = false;
  for (const sub of Array.from(entry.subscribers)) sub.onMissingResource();
  destroyIfUnused(entry);
}

/**
 * Reconciles the module-level PDF.js cache against live Studio state so closing a
 * project, replacing compiled/imposed buffers, or switching to `low_memory` frees
 * retained PDF proxies immediately when unreferenced (and upon unmount otherwise).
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
      entry.inCache = false;
      destroyIfUnused(entry);
    }
  }
}

export function cachedPdfDocCount(): number {
  return pdfDocCache.length;
}
