import { type ComponentType, memo, useEffect, useId, useRef, useState } from 'react';
import type { PDFDocumentLoadingTask, PDFDocumentProxy, PDFWorker } from 'pdfjs-dist';
import dingbatsUrl from 'pdfjs-dist/standard_fonts/FoxitDingbats.pfb?url';
import symbolUrl from 'pdfjs-dist/standard_fonts/FoxitSymbol.pfb?url';
import jbig2Url from 'pdfjs-dist/wasm/jbig2.wasm?url';
import openJpegUrl from 'pdfjs-dist/wasm/openjpeg.wasm?url';
import styles from '@/components/studio.module.css';
import { useI18n } from '@/i18n';
import { QButton, QPendingSpinner, QPreviewError, useDelayedPending } from '@/ui';
import { RefreshCw } from '@/ui/icons';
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

interface CachedPdfDoc {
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

function evictPdfDocCache(entry?: CachedPdfDoc) {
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

function findCachedPdfDoc(source: Uint8Array, maxImageSize: number): CachedPdfDoc | undefined {
  const idx = pdfDocCache.findIndex(
    (entry) => entry.source === source && entry.maxImageSize === maxImageSize,
  );
  if (idx < 0) return undefined;
  const [hit] = pdfDocCache.splice(idx, 1);
  if (hit) pdfDocCache.push(hit);
  return hit;
}

export function usePdfDocument(pdfBytes: Uint8Array | null) {
  const memoryProfile = useStudioSelector((s) => s.memoryProfile);
  const maxImageSize = MEMORY_PROFILE_VIEW[memoryProfile].maxPdfPixels;
  const cacheable = memoryProfile !== 'low_memory';
  const [loaded, setLoaded] = useState<{
    source: Uint8Array;
    reload: () => Promise<void>;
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
    if (!cacheable) {
      // Release any previously cached proxies immediately when entering low-memory mode.
      while (pdfDocCache.length > 0) {
        const entry = pdfDocCache.pop();
        if (entry) void entry.task.destroy();
      }
    }

    let cancelled = false;
    let activeTask: PDFDocumentLoadingTask | null = null;
    let ownedEntry: CachedPdfDoc | null = null;
    let unsubscribeCached: (() => void) | null = null;
    const onOnline = () => {
      void load(true);
    };

    const attachCached = (entry: CachedPdfDoc, reloadFn: () => Promise<void>) => {
      const sync = () => {
        if (cancelled) return;
        setLoaded({
          source: pdfBytes,
          reload: reloadFn,
          doc: entry.doc,
          numPages: entry.numPages,
          error: null,
          skippedImagePages:
            entry.skippedImagePages.size > 0 ? new Set(entry.skippedImagePages) : undefined,
          missingResource: entry.missingResource || undefined,
        });
      };
      entry.listeners.add(sync);
      unsubscribeCached = () => {
        entry.listeners.delete(sync);
      };
      sync();
    };

    const load = async (forceReload = false) => {
      unsubscribeCached?.();
      unsubscribeCached = null;
      if (forceReload && ownedEntry) {
        evictPdfDocCache(ownedEntry);
        ownedEntry = null;
      }
      if (cacheable && !forceReload) {
        const hit = findCachedPdfDoc(pdfBytes, maxImageSize);
        if (hit) {
          ownedEntry = hit;
          attachCached(hit, () => load(true));
          return;
        }
      }

      // Reconnecting replaces the task without unmounting this document.
      let task = activeTask;
      const isCurrent = () => !cancelled && activeTask === task;
      try {
        const pdfjs = await loadPdfJs();
        if (!isCurrent()) return;
        if (!sharedPdfWorker) {
          sharedPdfWorker = new pdfjs.PDFWorker();
        }
        let createdEntry: CachedPdfDoc | null = null;
        // Pass a copy so PDF.js worker transferring the buffer does not detach caller's bytes.
        task = pdfjs.getDocument({
          data: new Uint8Array(pdfBytes),
          worker: sharedPdfWorker,
          useWorkerFetch: false,
          // PDF.js can cache a blank glyph or image even if the resource later loads.
          // Reopen only that document on reconnect, keeping the view and its zoom mounted.
          BinaryDataFactory: pdfBinaryDataFactory(() => {
            if (createdEntry) {
              createdEntry.missingResource = true;
              for (const fn of createdEntry.listeners) fn();
            }
            if (!isCurrent()) return;
            window.addEventListener('online', onOnline, { once: true });
            setLoaded((current) => current?.source === pdfBytes && !current.missingResource
              ? { ...current, missingResource: true }
              : current);
          }),
          maxImageSize,
        });
        if (!ownedEntry) {
          void activeTask?.destroy();
        }
        activeTask = task;
        const loadedDoc = await task.promise;
        if (!isCurrent()) {
          void task.destroy();
          return;
        }
        if (cacheable) {
          const entry: CachedPdfDoc = {
            source: pdfBytes,
            maxImageSize,
            task,
            doc: loadedDoc,
            numPages: loadedDoc.numPages,
            skippedImagePages: new Set(),
            missingResource: false,
            listeners: new Set(),
          };
          createdEntry = entry;
          task.onImageSizeLimit = (index) => {
            const page = index + 1;
            if (entry.skippedImagePages.has(page)) return;
            entry.skippedImagePages.add(page);
            for (const fn of entry.listeners) fn();
          };
          pdfDocCache.push(entry);
          evictPdfDocCache();
          ownedEntry = entry;
          attachCached(entry, () => load(true));
        } else {
          task.onImageSizeLimit = (index) => {
            if (!isCurrent()) return;
            const page = index + 1;
            setLoaded((current) => {
              if (current?.doc !== loadedDoc || current.skippedImagePages?.has(page)) return current;
              return { ...current, skippedImagePages: new Set(current.skippedImagePages).add(page) };
            });
          };
          setLoaded({
            source: pdfBytes,
            reload: () => load(true),
            doc: loadedDoc,
            numPages: loadedDoc.numPages,
            error: null,
          });
        }
      } catch (err) {
        if (isCurrent()) {
          setLoaded({
            source: pdfBytes,
            reload: () => load(true),
            doc: null,
            numPages: 0,
            error: err instanceof Error ? err.message : String(err),
          });
        }
      }
    };
    void load(false);

    return () => {
      cancelled = true;
      window.removeEventListener('online', onOnline);
      unsubscribeCached?.();
      unsubscribeCached = null;
      if (activeTask && (!ownedEntry || ownedEntry.task !== activeTask)) {
        void activeTask.destroy();
      }
      // Drop stale source reference immediately so GC can reclaim large compiled PDFs.
      setLoaded((prev) => (prev?.source === pdfBytes ? null : prev));
    };
  }, [pdfBytes, maxImageSize, cacheable]);

  if (!pdfBytes || loaded?.source !== pdfBytes) {
    return {
      doc: null, numPages: 0, error: null, skippedImagePages: undefined, missingResource: false, reload: null,
    } as const;
  }
  return loaded;
}

export function PdfDocumentError({ error, reload, testId }: {
  error: string;
  reload: () => Promise<void>;
  testId: string;
}) {
  const { t } = useI18n();
  const [pending, setPending] = useState(false);
  const busy = useDelayedPending(pending);
  return (
    <div className={styles.canvasStage} data-testid={testId}>
      <div className={styles.emptyCard} data-q-empty-card="">
        <h2 className={styles.emptyCardTitle}>{t('canvas.pdfViewerFailed')}</h2>
        <p className={styles.emptyCardBody} role="alert">{error}</p>
        <QButton
          busy={busy}
          held={pending}
          onClick={() => {
            setPending(true);
            void reload().finally(() => setPending(false));
          }}
        >
          {t('common.refresh')}
        </QButton>
      </div>
    </div>
  );
}

function PageError({ retry }: { retry: () => void }) {
  const { t } = useI18n();
  const id = useId();
  const message = t('canvas.pdfViewerFailed');
  return (
    <div className={styles.pdfPaintStatus} data-testid="pdf-paint-error">
      <div className={styles.pdfRetryDetail}>
        <QPreviewError message={message} retryLabel={t('common.refresh')} onRetry={retry} />
      </div>
      <div className={styles.pdfRetryCompact} data-q-toast-float="">
        <span className="q-sr-only" id={id} role="alert">{message}</span>
        <QButton
          icon={<RefreshCw />}
          ariaLabel={t('common.refresh')}
          ariaDescribedBy={id}
          title={message}
          onClick={retry}
        />
      </div>
    </div>
  );
}

interface PageProps {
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
  reload: () => void;
  /**
   * Screen-only layer, mounted once the page itself is painted. A component rather than an
   * element, so the same prop on every render lets `memo` skip the page.
   */
  overlay?: ComponentType<{ page: number }>;
}

// Retire the previous bitmap synchronously on every page turn, including a document retry.
export const PdfPageCanvas = memo(function PdfPageCanvas(props: PageProps) {
  return <PageBitmap key={`${props.doc.loadingTask.docId}:${props.pageNumber}`} {...props} />;
});

function PageBitmap({
  doc, pageNumber, scale, intent = 'display', testId, fill = false, maxWidth, maxHeight, reload, overlay: Overlay,
}: PageProps) {
  const { t } = useI18n();
  const [paint, setPaint] = useState<'pending' | 'ready' | 'error'>('pending');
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
        if (!ctx) {
          setPaint('error');
          return;
        }

        canvas.width = Math.max(1, Math.floor(viewport.width * dpr));
        canvas.height = Math.max(1, Math.floor(viewport.height * dpr));
        if (contain || !fill) {
          canvas.style.width = `${Math.max(1, Math.round(viewport.width))}px`;
          canvas.style.height = `${Math.max(1, Math.round(viewport.height))}px`;
        }

        // Assigning canvas.width resets the 2D context transform to identity per the HTML spec;
        // pass DPR via PDF.js's render transform so its background fillRect covers the whole canvas
        // even when effective dpr < 1 (browser zoom < 100% or maxPixels cap).
        renderTask = page.render({
          canvasContext: ctx,
          viewport,
          canvas,
          intent,
          transform: dpr !== 1 ? [dpr, 0, 0, dpr, 0, 0] : undefined,
        });
        await renderTask.promise;
        if (!cancelled) {
          page.cleanup();
          setPaint('ready');
        }
      } catch {
        if (!cancelled) setPaint('error');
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

  if (paint === 'error') {
    // PDF.js caches a rejected getPage promise for the life of this document.
    return <PageError retry={() => {
      setPaint('pending');
      reload();
    }} />;
  }

  return (
    <>
      <canvas
        ref={canvasRef}
        data-testid={testId}
        style={
          fill && !contain
            ? { display: 'block', width: '100%', height: '100%' }
            : { display: 'block' }
        }
      />
      {paint === 'ready' && Overlay && <Overlay page={pageNumber} />}
      {paint === 'pending' && (
        <div className={styles.pdfPaintStatus} aria-busy="true">
          <QPendingSpinner pending label={t('common.loading')} testId="pdf-paint-pending" />
        </div>
      )}
    </>
  );
}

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
