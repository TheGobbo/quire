import { memo, useEffect, useRef, useState } from 'react';
import type { PDFDocumentLoadingTask, PDFDocumentProxy, PDFWorker } from 'pdfjs-dist';
import dingbatsUrl from 'pdfjs-dist/standard_fonts/FoxitDingbats.pfb?url';
import symbolUrl from 'pdfjs-dist/standard_fonts/FoxitSymbol.pfb?url';
import jbig2Url from 'pdfjs-dist/wasm/jbig2.wasm?url';
import openJpegUrl from 'pdfjs-dist/wasm/openjpeg.wasm?url';
import { MEMORY_PROFILE_VIEW } from '@/state/store/helpers';
import { useStudioSelector } from '@/state/studioStore';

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

export function usePdfDocument(pdfBytes: Uint8Array | null) {
  const maxImageSize = useStudioSelector((s) => MEMORY_PROFILE_VIEW[s.memoryProfile].maxPdfPixels);
  const [loaded, setLoaded] = useState<{
    source: Uint8Array;
    doc: PDFDocumentProxy | null;
    numPages: number;
    error: string | null;
    skippedImagePages?: ReadonlySet<number>;
    missingResource?: boolean;
  } | null>(null);

  useEffect(() => {
    if (!pdfBytes || pdfBytes.byteLength === 0) {
      return;
    }
    let cancelled = false;
    let activeTask: PDFDocumentLoadingTask | null = null;
    const load = async () => {
      // Reconnecting replaces the task without unmounting this document.
      let task = activeTask;
      const isCurrent = () => !cancelled && activeTask === task;
      try {
        const pdfjs = await loadPdfJs();
        if (!isCurrent()) return;
        if (!sharedPdfWorker) {
          sharedPdfWorker = new pdfjs.PDFWorker();
        }
        // Pass a copy so PDF.js worker transferring the buffer does not detach caller's bytes.
        task = pdfjs.getDocument({
          data: new Uint8Array(pdfBytes),
          worker: sharedPdfWorker,
          useWorkerFetch: false,
          // PDF.js can cache a blank glyph or image even if the resource later loads.
          // Reopen only that document on reconnect, keeping the view and its zoom mounted.
          BinaryDataFactory: pdfBinaryDataFactory(() => {
            if (!isCurrent()) return;
            window.addEventListener('online', load, { once: true });
            setLoaded((current) => current?.source === pdfBytes && !current.missingResource
              ? { ...current, missingResource: true }
              : current);
          }),
          maxImageSize,
        });
        void activeTask?.destroy();
        activeTask = task;
        const loadedDoc = await task.promise;
        if (!isCurrent()) return;
        // A render can succeed without an oversized image. The worker reports
        // the actual omission, including inline images and rasterized SVGs.
        task.onImageSizeLimit = (index) => {
          if (!isCurrent()) return;
          const page = index + 1;
          setLoaded((current) => {
            if (current?.doc !== loadedDoc || current.skippedImagePages?.has(page)) return current;
            return { ...current, skippedImagePages: new Set(current.skippedImagePages).add(page) };
          });
        };
        setLoaded({ source: pdfBytes, doc: loadedDoc, numPages: loadedDoc.numPages, error: null });
      } catch (err) {
        if (isCurrent()) {
          setLoaded({
            source: pdfBytes,
            doc: null,
            numPages: 0,
            error: err instanceof Error ? err.message : String(err),
          });
        }
      }
    };
    void load();

    return () => {
      cancelled = true;
      window.removeEventListener('online', load);
      if (activeTask) {
        void activeTask.destroy();
      }
      // Drop stale source reference immediately so GC can reclaim large compiled PDFs.
      setLoaded((prev) => (prev?.source === pdfBytes ? null : prev));
    };
  }, [pdfBytes, maxImageSize]);

  if (!pdfBytes || loaded?.source !== pdfBytes) {
    return { doc: null, numPages: 0, error: null, skippedImagePages: undefined, missingResource: false };
  }
  return loaded;
}

export const PdfPageCanvas = memo(function PdfPageCanvas({
  doc,
  pageNumber,
  scale,
  intent = 'display',
  testId,
  fill = false,
  maxWidth,
  maxHeight,
}: {
  doc: PDFDocumentProxy;
  pageNumber: number;
  scale: number;
  intent?: 'display' | 'print';
  testId?: string;
  /** Stretch to the parent box (when uniform) instead of sizing itself. Ignored when maxWidth/maxHeight are provided. */
  fill?: boolean;
  /** Contain-fit this page's own aspect ratio inside a fixed spread slot without stretching. */
  maxWidth?: number;
  maxHeight?: number;
}) {
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const memoryProfile = useStudioSelector((s) => s.memoryProfile);
  const lowMemory = memoryProfile === 'low_memory';
  const { maxCanvasDpr: maxDpr, maxPdfPixels: maxPixels } = MEMORY_PROFILE_VIEW[memoryProfile];
  const contain = Boolean(maxWidth && maxHeight);

  useEffect(() => {
    let cancelled = false;
    let renderTask: { cancel: () => void; promise: Promise<void> } | null = null;
    let activePage: { cleanup: () => void } | null = null;

    (async () => {
      try {
        const page = await doc.getPage(pageNumber);
        activePage = page;
        if (cancelled) {
          page.cleanup();
          return;
        }
        let effScale = scale;
        if (maxWidth && maxHeight) {
          const baseVp = page.getViewport({ scale: 1 });
          if (baseVp.width > 0 && baseVp.height > 0) {
            effScale = Math.min(maxWidth / baseVp.width, maxHeight / baseVp.height);
          }
        }
        const viewport = page.getViewport({ scale: effScale });
        const baseDpr = Math.min(window.devicePixelRatio || 1, maxDpr);
        const rawPixels = viewport.width * baseDpr * viewport.height * baseDpr;
        const pixelScale = rawPixels > maxPixels ? Math.sqrt(maxPixels / rawPixels) : 1;
        const dpr = baseDpr * pixelScale;
        const canvas = canvasRef.current;
        if (!canvas) return;
        const ctx = canvas.getContext('2d');
        if (!ctx) return;

        canvas.width = Math.max(1, Math.floor(viewport.width * dpr));
        canvas.height = Math.max(1, Math.floor(viewport.height * dpr));
        if (contain || !fill) {
          canvas.style.width = `${Math.max(1, Math.round(viewport.width))}px`;
          canvas.style.height = `${Math.max(1, Math.round(viewport.height))}px`;
        }

        ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
        renderTask = page.render({ canvasContext: ctx, viewport, canvas, intent });
        await renderTask.promise;
        if (!cancelled) {
          page.cleanup();
        }
      } catch {
        // Ignore expected render cancellation when flipping pages quickly.
      }
    })();

    return () => {
      cancelled = true;
      renderTask?.cancel();
      try {
        activePage?.cleanup();
      } catch {
        // Ignore cleanup races when cancelling an in-flight render.
      }
      if (lowMemory) {
        void doc.cleanup().catch(() => {});
      }
    };
  }, [doc, pageNumber, scale, intent, fill, contain, maxWidth, maxHeight, maxDpr, maxPixels, lowMemory]);

  useEffect(() => {
    const canvas = canvasRef.current;
    return () => {
      if (canvas) {
        canvas.width = 0;
        canvas.height = 0;
      }
    };
  }, []);

  return (
    <canvas
      ref={canvasRef}
      data-testid={testId}
      style={
        fill && !contain
          ? { display: 'block', width: '100%', height: '100%' }
          : { display: 'block' }
      }
    />
  );
});

/** Size in PDF points of `pageNumber` (defaults to the first page). */
export function usePdfPageSize(doc: PDFDocumentProxy | null, pageNumber = 1) {
  const [entry, setEntry] = useState<{
    doc: PDFDocumentProxy;
    size: { width: number; height: number };
  } | null>(null);
  useEffect(() => {
    if (!doc) return;
    let cancelled = false;
    doc
      .getPage(Math.min(Math.max(1, pageNumber), doc.numPages))
      .then((page) => {
        if (cancelled) return;
        const vp = page.getViewport({ scale: 1 });
        setEntry({ doc, size: { width: vp.width, height: vp.height } });
      })
      .catch(() => {});
    return () => {
      cancelled = true;
    };
  }, [doc, pageNumber]);
  return entry && entry.doc === doc ? entry.size : null;
}
