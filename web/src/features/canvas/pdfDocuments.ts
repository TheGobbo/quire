import type { PDFDocumentLoadingTask, PDFDocumentProxy, PDFWorker } from 'pdfjs-dist';
import dingbatsUrl from 'pdfjs-dist/standard_fonts/FoxitDingbats.pfb?url';
import symbolUrl from 'pdfjs-dist/standard_fonts/FoxitSymbol.pfb?url';
import jbig2Url from 'pdfjs-dist/wasm/jbig2.wasm?url';
import openJpegUrl from 'pdfjs-dist/wasm/openjpeg.wasm?url';

let pdfjsPromise: Promise<typeof import('pdfjs-dist')> | null = null;
let sharedPdfWorker: PDFWorker | null = null;

// Only fetch bundled resources requested by PDF.js. JBIG2 also handles CCITT fax.
const pdfResources = new Map([
  ['wasmUrl/jbig2.wasm', jbig2Url],
  ['wasmUrl/openjpeg.wasm', openJpegUrl],
  ['standardFontDataUrl/FoxitDingbats.pfb', dingbatsUrl],
  ['standardFontDataUrl/FoxitSymbol.pfb', symbolUrl],
]);

function pdfBinaryDataFactory(onFailure: () => void) {
  return class {
    async fetch({ kind, filename }: { kind: string; filename: string }) {
      const url = pdfResources.get(`${kind}/${filename}`);
      if (!url && kind !== 'cMapUrl') throw new Error(`Unbundled PDF.js resource: ${filename}`);
      try {
        if (!url) return await (await import('./pdfCMaps')).getCMap(filename);
        const response = await fetch(url);
        if (!response.ok) throw new Error(response.statusText);
        return new Uint8Array(await response.arrayBuffer());
      } catch (error) {
        onFailure();
        throw error;
      }
    }
  };
}

async function loadPdfJs() {
  if (!pdfjsPromise) {
    pdfjsPromise = (async () => {
      const [pdfjs, workerUrlMod] = await Promise.all([
        import('pdfjs-dist'),
        // Bundle the patched worker as a module so it matches the document API.
        import('pdfjs-dist/build/pdf.worker.mjs?worker&url'),
      ]);
      pdfjs.GlobalWorkerOptions.workerSrc = workerUrlMod.default;
      return pdfjs;
    })().catch((err) => {
      // Allow retry if an offline or transient load failed.
      pdfjsPromise = null;
      throw err;
    });
  }
  return pdfjsPromise;
}

interface DocumentSnapshot {
  doc: PDFDocumentProxy | null;
  numPages: number;
  error: string | null;
  skippedImagePages?: ReadonlySet<number>;
  missingResource?: boolean;
  reload: () => Promise<void>;
}

const pending = {
  doc: null, numPages: 0, error: null, skippedImagePages: undefined, missingResource: false, reload: null,
} as const;

// The store owns the two byte arrays. A view only subscribes for the time it is on screen.
const documents = new Map<Uint8Array, ReturnType<typeof openDocument>>();

function openDocument(bytes: Uint8Array, maxImageSize: number) {
  const listeners = new Set<() => void>();
  let snapshot: DocumentSnapshot | null = null;
  let task: PDFDocumentLoadingTask | null = null;
  let loading: PDFDocumentLoadingTask | null = null;
  let disposed = false;

  const publish = (next: DocumentSnapshot | null) => {
    snapshot = next;
    for (const notify of listeners) notify();
  };

  const reload = async () => {
    if (disposed || loading) return;
    if (snapshot?.error != null) publish(null);
    window.removeEventListener('online', reload);
    try {
      const pdfjs = await loadPdfJs();
      if (disposed || loading) return;
      sharedPdfWorker ??= new pdfjs.PDFWorker();
      // The worker transfers this buffer. Keep the store's own bytes attached.
      const next = pdfjs.getDocument({
        data: new Uint8Array(bytes),
        worker: sharedPdfWorker,
        useWorkerFetch: false,
        maxImageSize,
        BinaryDataFactory: pdfBinaryDataFactory(() => {
          if (disposed || task !== next || !snapshot || snapshot.missingResource) return;
          // PDF.js can cache a blank glyph or image until the document is reopened.
          window.addEventListener('online', reload, { once: true });
          publish({ ...snapshot, missingResource: true });
        }),
      });
      loading = next;
      const doc = await next.promise;
      if (disposed) return;
      // Keep zoom and focus mounted until the replacement is ready.
      void task?.destroy();
      task = next;
      loading = null;
      next.onImageSizeLimit = (index) => {
        const page = index + 1;
        if (disposed || task !== next || !snapshot || snapshot.skippedImagePages?.has(page)) return;
        publish({ ...snapshot, skippedImagePages: new Set(snapshot.skippedImagePages).add(page) });
      };
      publish({ doc, numPages: doc.numPages, error: null, reload });
    } catch (err) {
      if (disposed) return;
      void loading?.destroy();
      void task?.destroy();
      loading = task = null;
      publish({ doc: null, numPages: 0, error: err instanceof Error ? err.message : String(err), reload });
    }
  };

  void reload();
  return {
    maxImageSize,
    get snapshot() { return snapshot; },
    listeners,
    destroy() {
      disposed = true;
      window.removeEventListener('online', reload);
      listeners.clear();
      void loading?.destroy();
      void task?.destroy();
      snapshot = null;
    },
  };
}

function evict(bytes: Uint8Array) {
  documents.get(bytes)?.destroy();
  documents.delete(bytes);
}

export function syncCachedPdfDocuments(keep: readonly (Uint8Array | null | undefined)[], maxImageSize?: number) {
  for (const [bytes, entry] of documents) {
    if (!keep.includes(bytes) || (maxImageSize !== undefined && entry.maxImageSize !== maxImageSize)) evict(bytes);
  }
}

export function cachedPdfDocument(bytes: Uint8Array | null, maxImageSize: number) {
  const entry = bytes && documents.get(bytes);
  // A returning view reads the cache once before it subscribes and starts the retry.
  if (entry?.snapshot?.error != null && !entry.listeners.size) return pending;
  return entry?.maxImageSize === maxImageSize && entry.snapshot ? entry.snapshot : pending;
}

export function subscribePdfDocument(bytes: Uint8Array | null, maxImageSize: number, notify: () => void) {
  if (!bytes?.length) return () => {};
  let entry = documents.get(bytes);
  if (entry?.maxImageSize !== maxImageSize) {
    if (entry) evict(bytes);
    if (documents.size === 2) evict(documents.keys().next().value!);
    entry = openDocument(bytes, maxImageSize);
    documents.set(bytes, entry);
  } else if (entry.snapshot?.error != null) {
    void entry.snapshot.reload();
  }
  const { listeners } = entry;
  listeners.add(notify);
  return () => { listeners.delete(notify); };
}
