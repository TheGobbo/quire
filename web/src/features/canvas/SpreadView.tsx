import { ChevronLeft, ChevronRight } from '@/ui/icons';
import { type ReactNode, useCallback, useEffect, useMemo, useRef } from 'react';
import type { PDFDocumentProxy } from 'pdfjs-dist';
import type { PageDirection } from '@/client/types';
import { useI18n } from '@/i18n';
import { useStudio } from '@/state/studioStore';
import { QBadge, QButton } from '@/ui';
import styles from '@/components/studio.module.css';
import {
  type FitZoomState,
  STAGE_PAD,
  fitScale,
  svgPageSize,
  useElementSize,
  useFitZoom,
  usePageTurnKeys,
} from './canvasHooks';
import { CanvasPill, PillDivider, ZoomControls } from './CanvasPill';
import { PdfPageCanvas, usePdfDocument, usePdfPageSize } from './PdfPageCanvas';
import {
  nextSpreadStart,
  prevSpreadStart,
  spreadCount,
  spreadFor,
  spreadIndex,
} from './spreadMath';

const A5_PT = { width: 419.53, height: 595.28 };

interface SpreadBookProps {
  testId: string;
  /** `data-testid` prefix for each page slot. */
  pageTestId: (page: number) => string;
  numPages: number;
  page: number;
  dir: PageDirection;
  pageSizePt: { width: number; height: number };
  /** CSS px per pt, already fitted to the stage. */
  scale: number;
  renderPage: (page: number, scale: number) => ReactNode;
  /** Double-clicking a page opens its chapter in Text view. */
  onPageDoubleClick?: (page: number) => void;
}

/** Facing-page book spread fitted to the canvas. Page 1 sits alone beside an empty spacer. */
function SpreadBook({
  testId,
  pageTestId,
  numPages,
  page,
  dir,
  pageSizePt,
  scale,
  renderPage,
  onPageDoubleClick,
}: SpreadBookProps) {
  const { t } = useI18n();
  const stageRef = useRef<HTMLDivElement | null>(null);
  const spread = spreadFor(page, numPages, dir);
  const pw = Math.round(pageSizePt.width * scale);
  const ph = Math.round(pageSizePt.height * scale);
  const spreadStart = spread?.start ?? 1;

  // A page turn starts reading the new spread from its top (matters in Fit width).
  useEffect(() => {
    stageRef.current?.scrollTo({ top: 0 });
  }, [spreadStart]);

  const slot = (side: 'left' | 'right', p: number | null) => {
    if (p === null) {
      return <div className={styles.pageSpacer} style={{ width: pw, height: ph }} aria-hidden="true" />;
    }
    const solo = spread?.leftPage === null || spread?.rightPage === null;
    return (
      <div
        className={`${styles.paperSlot} ${side === 'left' ? styles.paperSlotLeft : styles.paperSlotRight} ${
          solo ? styles.paperSlotSolo : ''
        }`}
        style={{ width: pw, height: ph }}
        data-testid={pageTestId(p)}
        title={onPageDoubleClick ? t('canvas.editChapterFromPage') : undefined}
        onDoubleClick={onPageDoubleClick ? () => onPageDoubleClick(p) : undefined}
      >
        {scale > 0 && renderPage(p, scale)}
      </div>
    );
  };

  return (
    <div className={styles.spreadStage} data-testid={testId} ref={stageRef}>
      {spread && scale > 0 && (
        <div className={styles.spreadBook}>
          <div
            className={styles.spreadContainer}
            style={{ width: pw * 2, height: ph }}
            data-testid="spread-book"
          >
            {slot('left', spread.leftPage)}
            {slot('right', spread.rightPage)}
            {spread.leftPage !== null && spread.rightPage !== null && (
              <div className={styles.spine} aria-hidden="true" />
            )}
          </div>
        </div>
      )}
    </div>
  );
}

function SpreadIndicator({ page, numPages, dir }: { page: number; numPages: number; dir: PageDirection }) {
  const { t } = useI18n();
  const spread = spreadFor(page, numPages, dir);
  if (!spread) {
    return <span className={styles.pageIndicator}>—</span>;
  }
  return (
    <span
      className={styles.pageIndicator}
      data-testid="spread-indicator"
      title={t('canvas.spreadOf', {
        index: spreadIndex(page, numPages),
        count: spreadCount(numPages),
      })}
    >
      {spread.start === spread.end
        ? t('canvas.spreadPage', { page: spread.start, total: numPages })
        : t('canvas.spreadPages', { left: spread.start, right: spread.end, total: numPages })}
    </span>
  );
}

/** Previous / indicator / next, in physical order (a right-bound book turns the other way). */
function SpreadPager({
  page,
  numPages,
  dir,
  onPrev,
  onNext,
}: {
  page: number;
  numPages: number;
  dir: PageDirection;
  onPrev: () => void;
  onNext: () => void;
}) {
  const { t } = useI18n();
  return (
    <>
      <QButton
        variant="ghost"
        size="xs"
        icon={<ChevronLeft />}
        ariaLabel={t('canvas.prevSpread')}
        title={t('canvas.prevSpread')}
        disabled={prevSpreadStart(page, numPages) === null}
        testId="btn-prev-spread"
        onClick={onPrev}
      />
      <SpreadIndicator page={page} numPages={numPages} dir={dir} />
      <QButton
        variant="ghost"
        size="xs"
        icon={<ChevronRight />}
        ariaLabel={t('canvas.nextSpread')}
        title={t('canvas.nextSpread')}
        disabled={nextSpreadStart(page, numPages) === null}
        testId="btn-next-spread"
        onClick={onNext}
      />
    </>
  );
}

/**
 * Measures the canvas stage and returns [ref, on-screen scale, zoom relative to the spread fit]
 * for a two-page spread.
 */
function useSpreadScale(pageSizePt: { width: number; height: number }, zoomState: FitZoomState) {
  const [ref, stage] = useElementSize();
  const content = { width: pageSizePt.width * 2, height: pageSizePt.height };
  const scale = fitScale(stage, content, STAGE_PAD, zoomState.zoom, zoomState.mode);
  const base = fitScale(stage, content, STAGE_PAD, 1, 'spread');
  return [ref, scale, base > 0 ? scale / base : 1] as const;
}

export function SpreadView() {
  const { t } = useI18n();
  const { compiledPdfBytes } = useStudio();
  const { doc, numPages, error } = usePdfDocument(compiledPdfBytes);
  if (error) {
    return (
      <div className={styles.canvasStage} data-testid="spread-pdf-error">
        <div className={styles.emptyCard}>
          <h2 className={styles.emptyCardTitle}>{t('canvas.pdfViewerFailed')}</h2>
          <p className={styles.emptyCardBody}>{error}</p>
        </div>
      </div>
    );
  }
  if (doc && numPages > 0) {
    return <CompiledSpread doc={doc} numPages={numPages} />;
  }
  return <PreviewSpread />;
}

function CompiledSpread({ doc, numPages }: { doc: PDFDocumentProxy; numPages: number }) {
  const { t } = useI18n();
  const {
    isPdfProject,
    volumeSettings,
    diagnostics,
    activeSpreadPage,
    setActiveSpreadPage,
    jumpToPageChapter,
  } = useStudio();
  const zoomState = useFitZoom();
  const pageSize = usePdfPageSize(doc) ?? A5_PT;
  const [measureRef, scale, relative] = useSpreadScale(pageSize, zoomState);
  const dir: PageDirection = volumeSettings?.layout.page_direction ?? 'ltr';
  const blankVersoSet = useMemo(
    () => new Set(diagnostics?.blank_verso_pages ?? []),
    [diagnostics?.blank_verso_pages],
  );
  const spread = spreadFor(activeSpreadPage, numPages, dir);
  const showsBlankVerso = [spread?.leftPage, spread?.rightPage].some(
    (p) => p !== null && p !== undefined && blankVersoSet.has(p),
  );

  const goPrev = useCallback(() => {
    const target = prevSpreadStart(activeSpreadPage, numPages);
    if (target !== null) setActiveSpreadPage(target);
  }, [activeSpreadPage, numPages, setActiveSpreadPage]);
  const goNext = useCallback(() => {
    const target = nextSpreadStart(activeSpreadPage, numPages);
    if (target !== null) setActiveSpreadPage(target);
  }, [activeSpreadPage, numPages, setActiveSpreadPage]);
  usePageTurnKeys(true, dir, goPrev, goNext);

  return (
    <div className={styles.stageMeasure} ref={measureRef}>
      <SpreadBook
        testId="spread-stage"
        pageTestId={(p) => `spread-page-${p}`}
        numPages={numPages}
        page={activeSpreadPage}
        dir={dir}
        pageSizePt={pageSize}
        scale={scale}
        onPageDoubleClick={isPdfProject ? undefined : (p) => void jumpToPageChapter(p)}
        renderPage={(p, s) => (
          <PdfPageCanvas
            doc={doc}
            pageNumber={p}
            scale={s}
            maxWidth={Math.round(pageSize.width * s)}
            maxHeight={Math.round(pageSize.height * s)}
          />
        )}
      />
      <CanvasPill
        testId="spread-toolbar"
        ariaLabel={t('canvas.pillLabel')}
        attrs={{
          'data-quire-spread-left-page': spread?.leftPage ?? '',
          'data-quire-spread-right-page': spread?.rightPage ?? '',
        }}
      >
        <SpreadPager
          page={activeSpreadPage}
          numPages={numPages}
          dir={dir}
          onPrev={goPrev}
          onNext={goNext}
        />
        {showsBlankVerso && <QBadge tone="warn">{t('canvas.blankVerso')}</QBadge>}
        <PillDivider />
        <ZoomControls
          zoomState={zoomState}
          scale={scale}
          relative={relative}
          fitLabel={t('canvas.zoomFitLabel')}
          fitWidth
        />
      </CanvasPill>
    </div>
  );
}

function PreviewSpread() {
  const { t } = useI18n();
  const {
    volumeSettings,
    chapterPreview,
    previewSpreadPage,
    setPreviewSpreadPage,
    selectNode,
  } = useStudio();
  const zoomState = useFitZoom();
  const svgs = useMemo(() => chapterPreview?.svgs ?? [], [chapterPreview?.svgs]);
  const numPages = svgs.length;
  const layout = volumeSettings?.layout;
  const pageSize = svgPageSize(svgs[0]) ??
    (layout
      ? { width: (layout.trim_width_mm * 72) / 25.4, height: (layout.trim_height_mm * 72) / 25.4 }
      : A5_PT);
  const [measureRef, scale, relative] = useSpreadScale(pageSize, zoomState);
  const dir: PageDirection = layout?.page_direction ?? 'ltr';
  const spread = spreadFor(previewSpreadPage, numPages, dir);

  const goPrev = useCallback(() => {
    const target = prevSpreadStart(previewSpreadPage, numPages);
    if (target !== null) setPreviewSpreadPage(target);
  }, [previewSpreadPage, numPages, setPreviewSpreadPage]);
  const goNext = useCallback(() => {
    const target = nextSpreadStart(previewSpreadPage, numPages);
    if (target !== null) setPreviewSpreadPage(target);
  }, [previewSpreadPage, numPages, setPreviewSpreadPage]);
  usePageTurnKeys(numPages > 0, dir, goPrev, goNext);

  // The "first N of M pages" note only matters once the reader reaches the last previewed spread.
  const truncatedHere =
    chapterPreview !== null &&
    chapterPreview.total_chapter_pages > chapterPreview.rendered_pages &&
    numPages > 0 &&
    nextSpreadStart(previewSpreadPage, numPages) === null;

  return (
    <div className={styles.stageMeasure} ref={measureRef}>
      {numPages > 0 ? (
        <SpreadBook
          testId="svg-preview-stage"
          pageTestId={(p) => `preview-svg-page-${p}`}
          numPages={numPages}
          page={previewSpreadPage}
          dir={dir}
          pageSizePt={pageSize}
          scale={scale}
          onPageDoubleClick={
            chapterPreview ? () => void selectNode(chapterPreview.node_id, true) : undefined
          }
          renderPage={(p) => (
            <div
              className={styles.svgPage}
              // Typst emits self-contained SVG markup for each rendered page.
              dangerouslySetInnerHTML={{ __html: svgs[p - 1] ?? '' }}
            />
          )}
        />
      ) : (
        <div className={styles.canvasStage} data-testid="svg-preview-stage">
          <p className={styles.emptyNote}>{t('canvas.previewEmpty')}</p>
        </div>
      )}
      <CanvasPill
        testId="preview-toolbar"
        ariaLabel={t('canvas.pillLabel')}
        attrs={{
          'data-quire-spread-left-page': spread?.leftPage ?? '',
          'data-quire-spread-right-page': spread?.rightPage ?? '',
        }}
      >
        <SpreadPager
          page={previewSpreadPage}
          numPages={numPages}
          dir={dir}
          onPrev={goPrev}
          onNext={goNext}
        />
        <PillDivider />
        <ZoomControls
          zoomState={zoomState}
          scale={scale}
          relative={relative}
          fitLabel={t('canvas.zoomFitLabel')}
          fitWidth
        />
        {truncatedHere && (
          <>
            <PillDivider />
            <span className={styles.pillNote}>
              {t('canvas.previewTruncated', {
                shown: chapterPreview.rendered_pages,
                total: chapterPreview.total_chapter_pages,
              })}
            </span>
          </>
        )}
      </CanvasPill>
    </div>
  );
}
