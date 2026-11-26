import { useEffect, useRef, useState } from 'react';
import type { PDFDocumentProxy } from 'pdfjs-dist';
import { MEMORY_PROFILE_LIMITS } from '@/client/humanizeError';
import { useStudio } from '@/state/studioStore';

let pdfjsPromise: Promise<typeof import('pdfjs-dist')> | null = null;

async function loadPdfJs() {
  if (!pdfjsPromise) {
    pdfjsPromise = (async () => {
      const [pdfjs, workerUrlMod] = await Promise.all([
        import('pdfjs-dist'),
        import('pdfjs-dist/build/pdf.worker.min.mjs?url'),
      ]);
      pdfjs.GlobalWorkerOptions.workerSrc = workerUrlMod.default;
      return pdfjs;
    })();
  }
  return pdfjsPromise;
}

export function usePdfDocument(pdfBytes: Uint8Array | null) {
  const [loaded, setLoaded] = useState<{
    source: Uint8Array;
    doc: PDFDocumentProxy | null;
    numPages: number;
    error: string | null;
  } | null>(null);

  useEffect(() => {
    if (!pdfBytes || pdfBytes.byteLength === 0) {
      return;
    }
    let cancelled = false;
    let activeTask: { destroy: () => Promise<void> } | null = null;
    (async () => {
      try {
        const pdfjs = await loadPdfJs();
        // Pass a copy so PDF.js worker transferring the buffer does not detach caller's bytes.
        const task = pdfjs.getDocument({ data: new Uint8Array(pdfBytes) });
        activeTask = task;
        const loadedDoc = await task.promise;
        if (cancelled) {
          void task.destroy();
          return;
        }
        setLoaded({ source: pdfBytes, doc: loadedDoc, numPages: loadedDoc.numPages, error: null });
      } catch (err) {
        if (!cancelled) {
          setLoaded({
            source: pdfBytes,
            doc: null,
            numPages: 0,
            error: err instanceof Error ? err.message : String(err),
          });
        }
      }
    })();

    return () => {
      cancelled = true;
      if (activeTask) {
        void activeTask.destroy();
      }
    };
  }, [pdfBytes]);

  if (!pdfBytes || loaded?.source !== pdfBytes) {
    return { doc: null, numPages: 0, error: null };
  }
  return { doc: loaded.doc, numPages: loaded.numPages, error: loaded.error };
}

export function PdfPageCanvas({
  doc,
  pageNumber,
  scale,
  testId,
  fill = false,
}: {
  doc: PDFDocumentProxy;
  pageNumber: number;
  scale: number;
  testId?: string;
  /** Stretch to the parent box (which is already sized to the page) instead of sizing itself. */
  fill?: boolean;
}) {
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const { memoryProfile } = useStudio();
  const maxDpr = MEMORY_PROFILE_LIMITS[memoryProfile].maxCanvasDpr;

  useEffect(() => {
    let cancelled = false;
    let renderTask: { cancel: () => void; promise: Promise<void> } | null = null;

    (async () => {
      try {
        const page = await doc.getPage(pageNumber);
        if (cancelled) return;
        const viewport = page.getViewport({ scale });
        const dpr = Math.min(window.devicePixelRatio || 1, maxDpr);
        const canvas = canvasRef.current;
        if (!canvas) return;
        const ctx = canvas.getContext('2d');
        if (!ctx) return;

        canvas.width = Math.floor(viewport.width * dpr);
        canvas.height = Math.floor(viewport.height * dpr);
        if (!fill) {
          canvas.style.width = `${Math.floor(viewport.width)}px`;
          canvas.style.height = `${Math.floor(viewport.height)}px`;
        }

        ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
        renderTask = page.render({ canvasContext: ctx, viewport, canvas });
        await renderTask.promise;
      } catch {
        // Ignore expected render cancellation when flipping pages quickly.
      }
    })();

    return () => {
      cancelled = true;
      renderTask?.cancel();
    };
  }, [doc, pageNumber, scale, fill, maxDpr]);

  return (
    <canvas
      ref={canvasRef}
      data-testid={testId}
      style={fill ? { display: 'block', width: '100%', height: '100%' } : { display: 'block' }}
    />
  );
}

/** Size in PDF points of `pageNumber` (defaults to the first page). */
export function usePdfPageSize(doc: PDFDocumentProxy | null, pageNumber = 1) {
  const [size, setSize] = useState<{ doc: PDFDocumentProxy; width: number; height: number } | null>(
    null,
  );
  useEffect(() => {
    if (!doc) return;
    let cancelled = false;
    doc
      .getPage(Math.min(Math.max(1, pageNumber), doc.numPages))
      .then((page) => {
        if (cancelled) return;
        const vp = page.getViewport({ scale: 1 });
        setSize({ doc, width: vp.width, height: vp.height });
      })
      .catch(() => {});
    return () => {
      cancelled = true;
    };
  }, [doc, pageNumber]);
  return size && size.doc === doc ? { width: size.width, height: size.height } : null;
}
