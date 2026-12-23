import { type ComponentType, memo, useCallback, useEffect, useId, useRef, useState, useSyncExternalStore } from 'react';
import type { PDFDocumentProxy } from 'pdfjs-dist';
import { cachedPdfDocument, subscribePdfDocument } from './pdfDocuments';
import styles from '@/components/studio.module.css';
import { useI18n } from '@/i18n';
import { QButton, QPendingSpinner, QPreviewError, useDelayedPending } from '@/ui';
import { RefreshCw } from '@/ui/icons';
import { MEMORY_PROFILE_VIEW } from '@/state/store/helpers';
import { useStudioSelector } from '@/state/studioStore';

export function usePdfDocument(pdfBytes: Uint8Array | null) {
  const maxImageSize = useStudioSelector((s) => MEMORY_PROFILE_VIEW[s.memoryProfile].maxPdfPixels);
  const subscribe = useCallback(
    (notify: () => void) => subscribePdfDocument(pdfBytes, maxImageSize, notify),
    [pdfBytes, maxImageSize],
  );
  return useSyncExternalStore(subscribe, () => cachedPdfDocument(pdfBytes, maxImageSize));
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
