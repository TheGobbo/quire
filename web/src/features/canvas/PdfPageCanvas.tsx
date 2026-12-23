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

import {
  clearPdfDocCache,
  createCachedPdfDoc,
  evictPdfDocCache,
  findCachedPdfDoc,
  notifyPdfDocMissingResource,
  notifyPdfDocSkippedImage,
  putCachedPdfDoc,
  subscribeCachedPdfDoc,
  type CachedPdfDoc,
} from './pdfDocCache';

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
      clearPdfDocCache();
    }

    let cancelled = false;
    let loadSeq = 0;
    // Uncached tasks (low_memory or pre-cache failure) are owned directly by this effect;
    // cached entries own their own task disposal through `pdfDocCache` subscriber counts.
    let uncachedTask: PDFDocumentLoadingTask | null = null;
    let subscribedEntry: CachedPdfDoc | null = null;
    let unsubscribeCached: (() => void) | null = null;
    const onOnline = () => {
      void load(true);
    };

    const detachSubscription = () => {
      unsubscribeCached?.();
      unsubscribeCached = null;
      subscribedEntry = null;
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
      subscribedEntry = entry;
      unsubscribeCached = subscribeCachedPdfDoc(entry, {
        onUpdate: sync,
        onMissingResource: () => {
          if (cancelled) return;
          window.addEventListener('online', onOnline, { once: true });
          sync();
        },
      });
      sync();
    };

    const load = async (forceReload = false) => {
      const seq = ++loadSeq;
      window.removeEventListener('online', onOnline);
      const prevEntry = subscribedEntry;
      detachSubscription();
      if (forceReload && prevEntry) {
        evictPdfDocCache(prevEntry);
      }
      if (cacheable && !forceReload) {
        const hit = findCachedPdfDoc(pdfBytes, maxImageSize);
        if (hit) {
          if (uncachedTask) {
            void uncachedTask.destroy();
            uncachedTask = null;
          }
          attachCached(hit, () => load(true));
          return;
        }
      }

      const isCurrent = () => !cancelled && loadSeq === seq;
      try {
        const pdfjs = await loadPdfJs();
        if (!isCurrent()) return;
        if (!sharedPdfWorker) {
          sharedPdfWorker = new pdfjs.PDFWorker();
        }
        let createdEntry: CachedPdfDoc | null = null;
        let missedResource = false;
        // Pass a copy so PDF.js worker transferring the buffer does not detach caller's bytes.
        const localTask = pdfjs.getDocument({
          data: new Uint8Array(pdfBytes),
          worker: sharedPdfWorker,
          useWorkerFetch: false,
          // PDF.js can cache a blank glyph or image even if the resource later loads.
          // Reopen only that document on reconnect, keeping the view and its zoom mounted.
          BinaryDataFactory: pdfBinaryDataFactory(() => {
            missedResource = true;
            if (createdEntry) {
              // Broadcast through the cache entry so even cache-hit remounts (whose creator
              // effect already unmounted) update state, register `online`, and dispose cleanly.
              notifyPdfDocMissingResource(createdEntry);
              return;
            }
            if (!isCurrent()) return;
            window.addEventListener('online', onOnline, { once: true });
            setLoaded((current) => current?.source === pdfBytes && !current.missingResource
              ? { ...current, missingResource: true }
              : current);
          }),
          maxImageSize,
        });
        void uncachedTask?.destroy();
        uncachedTask = localTask;
        const loadedDoc = await localTask.promise;
        if (!isCurrent()) {
          void localTask.destroy();
          if (uncachedTask === localTask) uncachedTask = null;
          return;
        }
        if (cacheable && !missedResource) {
          const entry = createCachedPdfDoc({
            source: pdfBytes,
            maxImageSize,
            task: localTask,
            doc: loadedDoc,
          });
          createdEntry = entry;
          // Ownership transfers from `uncachedTask` to `entry` in `pdfDocCache`.
          if (uncachedTask === localTask) uncachedTask = null;
          localTask.onImageSizeLimit = (index) => {
            notifyPdfDocSkippedImage(entry, index + 1);
          };
          putCachedPdfDoc(entry);
          attachCached(entry, () => load(true));
        } else {
          localTask.onImageSizeLimit = (index) => {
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
            missingResource: missedResource || undefined,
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
      detachSubscription();
      if (uncachedTask) {
        void uncachedTask.destroy();
        uncachedTask = null;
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
