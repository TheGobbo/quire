import {
  BookOpen,
  BookPages,
  ChevronLeft,
  ChevronRight,
  MoveHorizontal,
  Play,
  Printer,
  SinglePage,
  X,
} from '@/ui/icons';
import {
  lazy,
  memo,
  type ReactNode,
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from 'react';
import type { PDFDocumentProxy } from 'pdfjs-dist';
import { MEMORY_PROFILE_VIEW } from '@/state/store/helpers';
import type { BookDiagnostics, PageDirection } from '@/client/types';
import { useI18n } from '@/i18n';
import {
  adjacentReadingNodeId,
  chapterLocation,
  nodeDisplayTitle,
} from '@/state/structureTree';
import { type PageDesignTarget, useStudioShallow, useStudioStoreApi } from '@/state/studioStore';
import { LazyDialogSlot, QBadge, QButton, QPendingSpinner, QPreviewError, QSheet, usePhoneLayout } from '@/ui';
import studioStyles from '@/components/studio.module.css';
import styles from './SpreadView.module.css';
import {
  type FitZoomState,
  PX_PER_PT,
  SINGLE_PAGE_MAX_STAGE_WIDTH,
  STAGE_PAD,
  STAGE_PAD_COMPACT,
  type StageView,
  centerStageView,
  fitScale,
  stageView,
  svgPageSize,
  useElementSize,
  useFitZoom,
  usePageTurnKeys,
} from './canvasHooks';
import {
  CanvasPill,
  PillDivider,
  PillMoreButton,
  PillMoreRow,
  pillMoreTrigger,
  usePillMoreSheet,
  ZoomControls,
} from './CanvasPill';
import { ChangeMarks } from '@/features/tutorial/ChangeMarks';
import { BreakWash } from './BreakWash';
import { PdfDocumentError, PdfPageCanvas, usePdfDocument, usePdfPageSize } from './PdfPageCanvas';
import { PdfPreviewNotice } from './PdfPreviewNotice';
import {
  nextSinglePage,
  nextSpreadStart,
  prevSinglePage,
  prevSpreadStart,
  singlePageSpread,
  spreadCount,
  spreadFor,
  spreadIndex,
  spreadStart,
} from './spreadMath';
import { useCanvasGestures } from './useCanvasGestures';
import { SvgPageImage } from './SvgPageImage';

const LazyTestPrintDialog = lazy(() =>
  import('./TestPrintDialog').then((m) => ({ default: m.TestPrintDialog })),
);

const A5_PT = { width: 419.53, height: 595.28 };
const compiledPageTestId = (p: number) => `spread-page-${p}`;
const previewPageTestId = (p: number) => `preview-svg-page-${p}`;

interface SpreadBookProps {
  testId: string;
  /** `data-testid` prefix for each page slot. */
  pageTestId: (page: number) => string;
  numPages: number;
  page: number;
  dir: PageDirection;
  /** Render a single fitted page (1-up) instead of a facing pair (2-up). */
  singlePage?: boolean;
  /** Matches `STAGE_PAD_COMPACT` when the stage is narrow enough for compact padding. */
  compactPad?: boolean;
  pageSizePt: { width: number; height: number };
  /** CSS px per pt, already fitted to the stage. */
  scale: number;
  zoom: FitZoomState;
  relative: number;
  /** Measured stage width in CSS px (0 before the first measure). */
  stageWidth: number;
  /** Optional predicate filtering which absolute page numbers are currently loaded into memory. */
  isPageLoaded?: (page: number) => boolean;
  renderPage: (page: number, scale: number) => ReactNode;
  /** Optional custom facing card rendered inside an otherwise vacant slot (e.g. End of Quick Preview). */
  renderEmptySlot?: (side: 'left' | 'right', width: number, height: number) => ReactNode;
  /** Double-clicking a page opens its chapter in Text view. */
  onPageDoubleClick?: (page: number) => void;
  /** Touch swipe page-turn callbacks. */
  onPrev?: () => void;
  onNext?: () => void;
  /** Quiet note laid over a page that prints empty (e.g. an intentional blank verso). Not printed. */
  captionFor?: (page: number) => string | null;
}

function centerScrollX(el: HTMLElement): void {
  if (el.scrollWidth > el.clientWidth + 1) {
    el.scrollLeft = Math.round((el.scrollWidth - el.clientWidth) / 2);
  }
}

/**
 * Facing-page book spread fitted to the canvas. A solo page (page 1, a lone last page) sits
 * beside an empty spacer at Fit, so it keeps its recto or verso side. Once zoom makes the
 * spread wider than the stage, the spacer collapses so the page itself stays in view.
 */
const SpreadBook = memo(function SpreadBook({
  testId,
  pageTestId,
  numPages,
  page,
  dir,
  singlePage = false,
  compactPad = false,
  pageSizePt,
  scale,
  zoom,
  relative,
  stageWidth,
  isPageLoaded,
  renderPage,
  renderEmptySlot,
  onPageDoubleClick,
  onPrev,
  onNext,
  captionFor,
}: SpreadBookProps) {
  const stageRef = useRef<HTMLDivElement | null>(null);
  const noop = useCallback(() => {}, []);
  const spread = singlePage ? singlePageSpread(page, numPages, dir) : spreadFor(page, numPages, dir);
  const pw = Math.floor(pageSizePt.width * scale);
  const ph = Math.floor(pageSizePt.height * scale);
  const spreadStartVal = spread?.start ?? 1;

  const effectiveLeft =
    spread?.leftPage !== null && spread?.leftPage !== undefined && (!isPageLoaded || isPageLoaded(spread.leftPage))
      ? spread.leftPage
      : null;
  const effectiveRight =
    spread?.rightPage !== null && spread?.rightPage !== undefined && (!isPageLoaded || isPageLoaded(spread.rightPage))
      ? spread.rightPage
      : null;
  const solo = singlePage || effectiveLeft === null || effectiveRight === null;
  const leftEmpty = !singlePage && effectiveLeft === null ? (renderEmptySlot?.('left', pw, ph) ?? null) : null;
  const rightEmpty = !singlePage && effectiveRight === null ? (renderEmptySlot?.('right', pw, ph) ?? null) : null;
  const leftBlank = effectiveLeft === null && !leftEmpty;
  const rightBlank = effectiveRight === null && !rightEmpty;
  // fitScale rounds to 0.01 px/pt, so a spread fitted to the stage width can overshoot it by
  // up to 1% of a page width (plus pixel rounding); only a real overflow collapses the spacer.
  const fitSlack = pageSizePt.width * 0.01 + 2;
  const padInline = compactPad ? STAGE_PAD_COMPACT.inline : STAGE_PAD.inline;
  const collapseSpacer =
    singlePage ||
    (leftBlank !== rightBlank &&
      stageWidth > 0 &&
      pw * 2 + padInline * 2 > stageWidth + fitSlack);

  // A page turn starts at the top of the new spread, centred when it is wider than the stage.
  // A zoom step keeps the point the reader was looking at, or centres a newly overflowing spread.
  const lastLayout = useRef<{ start: number; scale: number; collapse: boolean } | null>(null);
  const lastView = useRef<StageView | null>(null);
  const scrollRafRef = useRef<number | null>(null);

  useEffect(() => {
    return () => {
      if (scrollRafRef.current !== null) {
        window.cancelAnimationFrame(scrollRafRef.current);
        scrollRafRef.current = null;
      }
    };
  }, []);

  useLayoutEffect(() => {
    const el = stageRef.current;
    if (!el) return;
    if (scrollRafRef.current !== null) {
      window.cancelAnimationFrame(scrollRafRef.current);
      scrollRafRef.current = null;
    }
    const prev = lastLayout.current;
    const view = lastView.current;
    if (!prev || prev.start !== spreadStartVal) {
      el.scrollTop = 0;
      centerScrollX(el);
    } else if (prev.scale !== scale) {
      if (view?.overflowing && prev.collapse === collapseSpacer) {
        centerStageView(el, view);
      } else {
        centerScrollX(el);
      }
    }
    lastLayout.current = { start: spreadStartVal, scale, collapse: collapseSpacer };
    lastView.current = stageView(el);
  }, [scale, spreadStartVal, collapseSpacer]);

  useCanvasGestures(stageRef, {
    zoom,
    relative,
    enabled: numPages > 1 && Boolean(onPrev || onNext),
    dir,
    onPrev: onPrev ?? noop,
    onNext: onNext ?? noop,
  });

  const onStageScroll = useCallback(() => {
    if (scrollRafRef.current !== null) return;
    scrollRafRef.current = window.requestAnimationFrame(() => {
      scrollRafRef.current = null;
      const el = stageRef.current;
      if (el) lastView.current = stageView(el);
    });
  }, []);

  const slot = (side: 'left' | 'right', p: number | null) => {
    if (p === null) {
      const custom = side === 'left' ? leftEmpty : rightEmpty;
      if (custom) return custom;
      return <div className={styles.pageSpacer} style={{ width: pw, height: ph }} aria-hidden="true" />;
    }
    const caption = captionFor?.(p) ?? null;
    return (
      <div
        className={`${styles.paperSlot} ${solo ? styles.paperSlotSolo : ''}`}
        style={{ width: pw, height: ph }}
        data-testid={pageTestId(p)}
        data-canvas-page={p}
        data-page-side={side}
        onDoubleClick={onPageDoubleClick ? () => onPageDoubleClick(p) : undefined}
      >
        {scale > 0 && renderPage(p, scale)}
        {caption && (
          <span className={styles.pageCaption} data-testid={`page-caption-${p}`}>
            {caption}
          </span>
        )}
      </div>
    );
  };

  return (
    <div className={studioStyles.spreadStage} data-testid={testId} ref={stageRef} onScroll={onStageScroll}>
      {spread && scale > 0 && (
        <div className={styles.spreadBook} data-compact-pad={compactPad || undefined}>
          <div
            className={`${styles.spreadContainer} ${!solo ? styles.spreadPaired : ''}`}
            style={{ width: collapseSpacer ? pw : pw * 2, height: ph }}
            data-testid="spread-book"
            data-layout-mode={singlePage ? 'single' : 'spread'}
          >
            {!(collapseSpacer && leftBlank) && slot('left', effectiveLeft)}
            {!(collapseSpacer && rightBlank) && slot('right', effectiveRight)}
            {effectiveLeft !== null && effectiveRight !== null && (
              <div className={styles.spine} aria-hidden="true" />
            )}
          </div>
        </div>
      )}
    </div>
  );
});

function SpreadIndicator({
  page,
  numPages,
  dir,
  singlePage = false,
  previewLabel,
  visibleMin,
  visibleMax,
  estimated,
  compact = false,
}: {
  page: number;
  numPages: number;
  dir: PageDirection;
  singlePage?: boolean;
  previewLabel?: string;
  visibleMin?: number;
  visibleMax?: number;
  /** `numPages` is the core's page estimate, not a typeset count. */
  estimated?: boolean;
  /** Phone compact readout (`12 / 32`) with full sentence in `aria-label` and tip. */
  compact?: boolean;
}) {
  const { t } = useI18n();
  const spread = singlePage ? singlePageSpread(page, numPages, dir) : spreadFor(page, numPages, dir);
  if (!spread) {
    return <span className={studioStyles.pageIndicator}>–</span>;
  }
  const start = visibleMin !== undefined ? Math.max(spread.start, visibleMin) : spread.start;
  const end = visibleMax !== undefined ? Math.min(spread.end, visibleMax) : spread.end;
  const safeStart = Math.min(start, end);
  const safeEnd = Math.max(start, end);
  const total = estimated ? t('canvas.totalEst', { total: numPages }) : numPages;
  const fullLabel =
    safeStart === safeEnd
      ? t('canvas.spreadPage', { page: safeStart, total })
      : t('canvas.spreadPages', { left: safeStart, right: safeEnd, total });
  const description = previewLabel ? `${previewLabel} · ${fullLabel}` : fullLabel;
  const shortLabel = t('canvas.pageShort', {
    pages: safeStart === safeEnd ? String(safeStart) : `${safeStart}–${safeEnd}`,
    total,
  });
  return (
    <span
      className={studioStyles.pageIndicator}
      data-testid="spread-indicator"
      aria-label={compact || previewLabel ? description : undefined}
      data-q-tip={
        compact || previewLabel
          ? description
          : singlePage
            ? t('canvas.spreadPage', { page: safeStart, total })
            : t('canvas.spreadOf', {
                index: spreadIndex(page, numPages),
                count: spreadCount(numPages),
              })
      }
    >
      {previewLabel && <span className={styles.previewScope}>{previewLabel}</span>}
      {compact ? shortLabel : fullLabel}
    </span>
  );
}

/**
 * The pager labels name the arrow key of a left-bound book. A right-bound book turns the other
 * way (see `usePageTurnKeys`), so its labels swap the two arrows.
 */
function withTurnKeyHint(label: string, dir: PageDirection): string {
  if (dir !== 'rtl') return label;
  return label.replace(/[←→]/g, (arrow) => (arrow === '←' ? '→' : '←'));
}

/** Previous / indicator / next, in physical order (a right-bound book turns the other way). */
function SpreadPager({
  page,
  numPages,
  dir,
  singlePage = false,
  previewLabel,
  visibleMin,
  visibleMax,
  estimated,
  compact,
  canPrev,
  canNext,
  onPrev,
  onNext,
}: {
  page: number;
  numPages: number;
  dir: PageDirection;
  singlePage?: boolean;
  previewLabel?: string;
  visibleMin?: number;
  visibleMax?: number;
  estimated?: boolean;
  compact?: boolean;
  canPrev?: boolean;
  canNext?: boolean;
  onPrev: () => void;
  onNext: () => void;
}) {
  const { t } = useI18n();
  const prevLabel = withTurnKeyHint(t('canvas.prevSpread'), dir);
  const nextLabel = withTurnKeyHint(t('canvas.nextSpread'), dir);
  const prevAllowed =
    canPrev ?? (singlePage ? prevSinglePage(page, numPages) !== null : prevSpreadStart(page, numPages) !== null);
  const nextAllowed =
    canNext ?? (singlePage ? nextSinglePage(page, numPages) !== null : nextSpreadStart(page, numPages) !== null);
  return (
    <>
      <QButton
        variant="ghost"
        size="xs"
        icon={<ChevronLeft />}
        ariaLabel={prevLabel}
        title={prevLabel}
        disabled={!prevAllowed}
        testId="btn-prev-spread"
        onClick={onPrev}
      />
      <SpreadIndicator
        page={page}
        numPages={numPages}
        dir={dir}
        singlePage={singlePage}
        previewLabel={previewLabel}
        visibleMin={visibleMin}
        visibleMax={visibleMax}
        estimated={estimated}
        compact={compact}
      />
      <QButton
        variant="ghost"
        size="xs"
        icon={<ChevronRight />}
        ariaLabel={nextLabel}
        title={nextLabel}
        disabled={!nextAllowed}
        testId="btn-next-spread"
        onClick={onNext}
      />
    </>
  );
}

/**
 * Measures the canvas stage and returns fitted scale, zoom relative to fit, stage width, and
 * whether the stage is in single-page (1-up) mode. Stages at or below `SINGLE_PAGE_MAX_STAGE_WIDTH`
 * default to 1-up so mobile pages stay full-width and legible unless the reader switches to 2-up.
 */
function useSpreadScale(
  pageSizePt: { width: number; height: number },
  zoomState: FitZoomState,
  layoutOverride: 'single' | 'spread' | null,
) {
  const [ref, stage] = useElementSize();
  const autoSingle = stage.width > 0 && stage.width <= SINGLE_PAGE_MAX_STAGE_WIDTH;
  const singlePage = layoutOverride ? layoutOverride === 'single' : autoSingle;
  const pad = autoSingle ? STAGE_PAD_COMPACT : STAGE_PAD;
  const content = {
    width: singlePage ? pageSizePt.width : pageSizePt.width * 2,
    height: pageSizePt.height,
  };
  const scale = fitScale(stage, content, pad, zoomState.zoom, zoomState.mode);
  const base = fitScale(stage, content, pad, 1, 'spread');
  return [ref, scale, base > 0 ? scale / base : 1, stage.width, singlePage, autoSingle] as const;
}

function SpreadLayoutToggle({
  stageWidth,
  singlePage,
  hasOverride,
  onToggle,
}: {
  stageWidth: number;
  singlePage: boolean;
  hasOverride: boolean;
  onToggle: () => void;
}) {
  const { t } = useI18n();
  if (!hasOverride && (stageWidth <= 0 || stageWidth > 900)) return null;
  const label = singlePage ? t('canvas.switchToTwoPage') : t('canvas.switchToSinglePage');
  return (
    <QButton
      variant="ghost"
      size="xs"
      icon={singlePage ? <BookOpen size={13} /> : <SinglePage size={13} />}
      ariaLabel={label}
      title={label}
      pressed={singlePage}
      testId="toggle-spread-layout"
      onClick={onToggle}
    />
  );
}

function LoadingSpread() {
  const { t } = useI18n();
  return (
    <div className={studioStyles.bootLoadingStage} aria-busy="true">
      <QPendingSpinner pending label={t('common.loading')} />
    </div>
  );
}

export function SpreadView({ markBreaks = false }: {
  /** Keep the widows and orphans marked on every spread opened while this is set. */
  markBreaks?: boolean;
}) {
  const { t } = useI18n();
  const {
    compiledPdfBytes,
    diagnostics,
    client,
    activeVolumeId,
    projectGen,
    previewBusy,
    canPreview,
    isPdfProject,
    structure,
    selectedNodeId,
    chapterPreview,
  } = useStudioShallow((s) => ({
    compiledPdfBytes: s.compiledPdfBytes,
    diagnostics: s.diagnostics,
    client: s.client,
    activeVolumeId: s.activeVolumeId,
    projectGen: s.projectGen,
    canPreview: s.capabilities.can_preview_chapter,
    previewBusy: s.previewBusyLabel !== null || s.structuralBusyLabel !== null ||
      s.typographyPending || s.quickPreviewPending,
    isPdfProject: s.isPdfProject,
    structure: s.structure,
    selectedNodeId: s.selectedNodeId,
    chapterPreview: s.chapterPreview,
  }));
  const location = useMemo(
    () => isPdfProject || !structure || selectedNodeId === null
      ? null
      : chapterLocation(structure, selectedNodeId),
    [isPdfProject, structure, selectedNodeId],
  );
  const selectedExcluded = location?.volumeId === null &&
    Boolean(structure?.volumes.some((v) => v.node_ids?.length));

  const { doc, numPages, error, skippedImagePages, missingResource, reload } =
    usePdfDocument(selectedExcluded ? null : compiledPdfBytes);

  // A compile for Sheets can skip the reading PDF. Low Memory also releases it.
  // Treat the request as pending on the first render, before the effect runs.
  const store = useStudioStoreApi();
  const needed = !selectedExcluded && !compiledPdfBytes && client?.getCompiledPdf ? diagnostics : null;
  const [unavailable, setUnavailable] = useState<BookDiagnostics | null>(null);
  if (unavailable && unavailable !== needed) setUnavailable(null);
  useEffect(() => {
    if (!needed || !client?.getCompiledPdf) return;
    let cancelled = false;
    const current = () => {
      const s = store.getState();
      return !cancelled && s.client === client && s.projectGen === projectGen &&
        s.activeVolumeId === activeVolumeId && s.diagnostics === needed && !s.compiledPdfBytes;
    };
    const fallback = () => {
      if (!current()) return;
      const s = store.getState();
      if (s.selectedNodeId !== null && s.chapterPreview?.node_id !== s.selectedNodeId &&
          !s.previewBusyLabel && !s.quickPreviewPending) {
        void s.loadPreviewWindow(0, { forSelection: true });
      }
      setUnavailable(needed);
    };
    void client.getCompiledPdf(activeVolumeId).then((bytes) => {
      if (!bytes.length) return fallback();
      if (!current()) return;
      store.setState((s) => ({
        compiledPdfBytes: bytes,
        imposedOutput: s.memoryProfile === 'low_memory' ? null : s.imposedOutput,
      }));
    }).catch(fallback);
    return () => { cancelled = true; };
  }, [needed, client, activeVolumeId, projectGen, store]);

  if (error) {
    return <PdfDocumentError error={error} reload={reload} testId="spread-pdf-error" />;
  }
  if (doc && numPages > 0) {
    return (
      <CompiledSpread
        doc={doc}
        reload={reload}
        numPages={numPages}
        skippedImagePages={skippedImagePages}
        missingResource={missingResource}
        markBreaks={markBreaks}
      />
    );
  }
  if ((!selectedExcluded && compiledPdfBytes) || (needed && unavailable !== needed)) {
    return <LoadingSpread />;
  }
  if (!chapterPreview?.svgs?.length) {
    if (previewBusy) return <LoadingSpread />;
    return (
      <div className={studioStyles.bootLoadingStage} data-testid="svg-preview-stage">
        {canPreview && selectedNodeId !== null ? (
          <QPreviewError
            message={t('canvas.previewUnavailable')}
            retryLabel={t('common.refresh')}
            onRetry={() => void store.getState().loadPreviewWindow(0, { forSelection: true })}
          />
        ) : <p className={styles.emptyNote}>{t('canvas.previewEmpty')}</p>}
      </div>
    );
  }
  return <PreviewSpread location={location} isExcluded={selectedExcluded} />;
}

function specialPageDesignTarget(
  page: NonNullable<BookDiagnostics['special_pages']>[number],
): PageDesignTarget {
  if (page.kind === 'title_page') return { kind: 'title_page' };
  if (page.kind === 'divider_page' && page.node_id !== undefined) {
    return { kind: 'divider_page', nodeId: page.node_id, title: page.title };
  }
  if (page.kind === 'added_page' && page.added_page_id) {
    return { kind: 'added_page', id: page.added_page_id };
  }
  if (page.kind === 'end_page') return { kind: 'end_page' };
  return { kind: 'title_page' };
}

/** Screen-only marks on a painted page: the widow and orphan wash, and the tutorial's change marks. */
function PageMarks({ page }: { page: number }) {
  return (
    <>
      <BreakWash page={page} />
      <ChangeMarks page={page} />
    </>
  );
}

function CompiledSpread({
  doc, numPages, skippedImagePages, missingResource, reload, markBreaks,
}: {
  doc: PDFDocumentProxy;
  reload: () => void;
  numPages: number;
  skippedImagePages?: ReadonlySet<number>;
  missingResource?: boolean;
  markBreaks: boolean;
}) {
  const { t } = useI18n();
  const store = useStudioStoreApi();
  const isPhone = usePhoneLayout();
  const {
    isPdfProject,
    volumeSettings,
    diagnostics,
    activeSpreadPage,
    setActiveSpreadPage,
    jumpToPageChapter,
    setPageDesignTarget,
    ribbonSheetOpen,
    leftPaneOpen,
  } = useStudioShallow((s) => ({
    isPdfProject: s.isPdfProject,
    volumeSettings: s.volumeSettings,
    diagnostics: s.diagnostics,
    activeSpreadPage: s.activeSpreadPage,
    setActiveSpreadPage: s.setActiveSpreadPage,
    jumpToPageChapter: s.jumpToPageChapter,
    setPageDesignTarget: s.setPageDesignTarget,
    ribbonSheetOpen: s.ribbonSheetOpen,
    leftPaneOpen: s.leftPaneOpen,
  }));
  // An Inspector link marks the spread itself, so a guide opening on it must not restart the mark.
  useEffect(() => {
    if (markBreaks && !store.getState().breakCue) store.getState().showBreakLines();
  }, [markBreaks, store, activeSpreadPage, diagnostics]);
  const [testPrintOpen, setTestPrintOpen] = useState(false);
  const [testPrintMounted, setTestPrintMounted] = useState(false);
  const openTestPrint = useCallback(() => {
    setTestPrintMounted(true);
    setTestPrintOpen(true);
  }, []);
  const [moreOpen, setMoreOpen] = usePillMoreSheet(isPhone, ribbonSheetOpen, leftPaneOpen);
  const [layoutOverride, setLayoutOverride] = useState<'single' | 'spread' | null>(null);
  const zoomState = useFitZoom();
  const pageSize = usePdfPageSize(doc) ?? A5_PT;
  const [measureRef, scale, relative, stageWidth, singlePage, compactPad] = useSpreadScale(
    pageSize,
    zoomState,
    layoutOverride,
  );
  const dir: PageDirection = volumeSettings?.layout.page_direction ?? 'ltr';
  const blankVersoSet = useMemo(
    () => new Set(diagnostics?.blank_verso_pages ?? []),
    [diagnostics?.blank_verso_pages],
  );
  const spread = singlePage
    ? singlePageSpread(activeSpreadPage, numPages, dir)
    : spreadFor(activeSpreadPage, numPages, dir);
  const visibleSpecialPage = useMemo(() => {
    const specials = diagnostics?.special_pages ?? [];
    if (specials.length === 0 || !spread) return null;
    return (
      specials.find((sp) => sp.page === spread.leftPage || sp.page === spread.rightPage) ?? null
    );
  }, [diagnostics?.special_pages, spread]);

  const goPrev = useCallback(() => {
    const target = singlePage
      ? prevSinglePage(activeSpreadPage, numPages)
      : prevSpreadStart(activeSpreadPage, numPages);
    if (target !== null) setActiveSpreadPage(target);
  }, [singlePage, activeSpreadPage, numPages, setActiveSpreadPage]);
  const goNext = useCallback(() => {
    const target = singlePage
      ? nextSinglePage(activeSpreadPage, numPages)
      : nextSpreadStart(activeSpreadPage, numPages);
    if (target !== null) setActiveSpreadPage(target);
  }, [singlePage, activeSpreadPage, numPages, setActiveSpreadPage]);
  usePageTurnKeys(true, dir, goPrev, goNext);

  const handlePageDoubleClick = useCallback(
    (p: number) => {
      void jumpToPageChapter(p);
    },
    [jumpToPageChapter],
  );
  const captionFor = useCallback(
    (p: number) => (blankVersoSet.has(p) ? t('canvas.blankVerso') : null),
    [blankVersoSet, t],
  );
  const renderPage = useCallback(
    (p: number, s: number) => (
      <PdfPageCanvas
        doc={doc}
        reload={reload}
        pageNumber={p}
        scale={s}
        maxWidth={Math.floor(pageSize.width * s)}
        maxHeight={Math.floor(pageSize.height * s)}
        overlay={PageMarks}
      />
    ),
    [doc, pageSize, reload],
  );

  return (
    <>
      <PdfPreviewNotice
        missingResource={missingResource}
        locations={[spread?.leftPage, spread?.rightPage]
          .filter((n): n is number => n != null && !!skippedImagePages?.has(n))
          .map((page) => t('canvas.pageNum', { page }))}
      />
      <div className={studioStyles.stageMeasure} ref={measureRef}>
        <SpreadBook
          testId="spread-stage"
          pageTestId={compiledPageTestId}
          numPages={numPages}
          page={activeSpreadPage}
          dir={dir}
          singlePage={singlePage}
          compactPad={compactPad}
          pageSizePt={pageSize}
          scale={scale}
          zoom={zoomState}
          relative={relative}
          stageWidth={stageWidth}
          onPrev={goPrev}
          onNext={goNext}
          onPageDoubleClick={isPdfProject ? undefined : handlePageDoubleClick}
          captionFor={captionFor}
          renderPage={renderPage}
        />
      <CanvasPill
        testId="spread-toolbar"
        ariaLabel={t('canvas.pillLabel')}
        attrs={{
          'data-quire-spread-left-page': spread?.leftPage ?? '',
          'data-quire-spread-right-page': spread?.rightPage ?? '',
        }}
        trailing={
          isPhone ? (
            <>
              <PillDivider />
              <PillMoreButton
                open={moreOpen}
                hasContextDot={!isPdfProject && Boolean(visibleSpecialPage)}
                onClick={() => setMoreOpen((v) => !v)}
              />
            </>
          ) : undefined
        }
      >
        <SpreadPager
          page={activeSpreadPage}
          numPages={numPages}
          dir={dir}
          singlePage={singlePage}
          compact={isPhone}
          onPrev={goPrev}
          onNext={goNext}
        />
        {!isPhone && (
          <SpreadLayoutToggle
            stageWidth={stageWidth}
            singlePage={singlePage}
            hasOverride={layoutOverride !== null}
            onToggle={() => setLayoutOverride(singlePage ? 'spread' : 'single')}
          />
        )}
        <PillDivider />
        <ZoomControls
          zoomState={zoomState}
          shown={scale / PX_PER_PT}
          relative={relative}
          fitLabel={t('canvas.zoomFitLabel')}
          fitWidth={!isPhone}
        />
        {!isPhone && (
          <>
            <PillDivider />
            {!isPdfProject && visibleSpecialPage && (
              <>
                <QButton
                  variant="secondary"
                  size="xs"
                  icon={<BookPages size={13} />}
                  ariaLabel={t('pageDesign.dialogTitle')}
                  title={t('tip.bookPages')}
                  testId="btn-customize-special-page"
                  onClick={() => setPageDesignTarget(specialPageDesignTarget(visibleSpecialPage))}
                >
                  <span className={studioStyles.pillBtnLabel}>{t('pageDesign.dialogTitle')}</span>
                </QButton>
                <PillDivider />
              </>
            )}
            <QButton
              variant="ghost"
              size="xs"
              icon={<Printer size={13} />}
              ariaLabel={t('canvas.testPrintBtn')}
              title={t('canvas.testPrintTip')}
              testId="btn-open-test-print"
              onClick={openTestPrint}
            >
              <span className={studioStyles.pillBtnLabel}>{t('canvas.testPrintBtn')}</span>
            </QButton>
          </>
        )}
      </CanvasPill>
      {isPhone && (
        <QSheet
          open={moreOpen}
          onOpenChange={setMoreOpen}
          size="auto"
          id="pill-more-sheet"
          testId="pill-more-sheet"
          title={t('canvas.pillLabel')}
          closeAriaLabel={t('common.close')}
          returnFocusTo={pillMoreTrigger}
        >
          <div className={studioStyles.pillMoreList}>
            {!isPdfProject && visibleSpecialPage && (
              <PillMoreRow
                icon={<BookPages size={16} />}
                label={t('pageDesign.dialogTitle')}
                tip={t('tip.bookPages')}
                accent
                testId="canvas-customize-page"
                onClick={() => {
                  setMoreOpen(false);
                  setPageDesignTarget(specialPageDesignTarget(visibleSpecialPage));
                }}
              />
            )}
            <PillMoreRow
              icon={singlePage ? <BookOpen size={16} /> : <SinglePage size={16} />}
              label={singlePage ? t('canvas.switchToTwoPage') : t('canvas.switchToSinglePage')}
              testId="toggle-spread-layout"
              onClick={() => {
                setLayoutOverride(singlePage ? 'spread' : 'single');
                setMoreOpen(false);
              }}
            />
            <PillMoreRow
              icon={<MoveHorizontal size={16} />}
              label={t('canvas.zoomFitWidth')}
              active={zoomState.mode === 'width'}
              testId="btn-zoom-width"
              onClick={() => {
                zoomState.zoomWidth();
                setMoreOpen(false);
              }}
            />
            <PillMoreRow
              icon={<Printer size={16} />}
              label={t('canvas.testPrintBtn')}
              tip={t('canvas.testPrintTip')}
              testId="btn-open-test-print"
              onClick={() => {
                setMoreOpen(false);
                openTestPrint();
              }}
            />
          </div>
        </QSheet>
      )}
      {testPrintMounted && (
        <LazyDialogSlot
          resetKey={testPrintOpen}
          title={t('canvas.testPrintTitle')}
          onClose={() => {
            setTestPrintMounted(false);
            setTestPrintOpen(false);
          }}
          onError={() => {
            store.getState().pushToast('danger', t('errorBoundary.title'), {
              label: t('errorBoundary.reload'),
              onClick: () => window.location.reload(),
            });
          }}
        >
          <LazyTestPrintDialog
            open={testPrintOpen}
            onOpenChange={setTestPrintOpen}
            blankPages={diagnostics?.blank_verso_pages}
            visiblePages={
              spread
                ? spread.start === spread.end
                  ? [spread.start]
                  : [spread.start, spread.end]
                : [activeSpreadPage]
            }
          />
        </LazyDialogSlot>
      )}
      </div>
    </>
  );
}

function PreviewSpread({ location, isExcluded }: {
  location: ReturnType<typeof chapterLocation> | null;
  isExcluded: boolean;
}) {
  const { t, tp } = useI18n();
  const store = useStudioStoreApi();
  const isPhone = usePhoneLayout();
  const {
    structure,
    activeVolumeId,
    volumeSettings,
    selectedNodeId,
    chapterPreview,
    previewSpreadPage,
    setPreviewSpreadPage,
    selectNode,
    loadPreviewWindow,
    compileActiveVolume,
    setNodeExcluded,
    setPageDesignTarget,
    memoryProfile,
    ribbonSheetOpen,
    leftPaneOpen,
  } = useStudioShallow((s) => ({
    structure: s.structure,
    activeVolumeId: s.activeVolumeId,
    volumeSettings: s.volumeSettings,
    selectedNodeId: s.selectedNodeId,
    chapterPreview: s.chapterPreview,
    previewSpreadPage: s.previewSpreadPage,
    setPreviewSpreadPage: s.setPreviewSpreadPage,
    selectNode: s.selectNode,
    loadPreviewWindow: s.loadPreviewWindow,
    compileActiveVolume: s.compileActiveVolume,
    setNodeExcluded: s.setNodeExcluded,
    setPageDesignTarget: s.setPageDesignTarget,
    memoryProfile: s.memoryProfile,
    ribbonSheetOpen: s.ribbonSheetOpen,
    leftPaneOpen: s.leftPaneOpen,
  }));
  const [testPrintOpen, setTestPrintOpen] = useState(false);
  const [testPrintMounted, setTestPrintMounted] = useState(false);
  const openTestPrint = useCallback(() => {
    setTestPrintMounted(true);
    setTestPrintOpen(true);
  }, []);
  const [moreOpen, setMoreOpen] = usePillMoreSheet(isPhone, ribbonSheetOpen, leftPaneOpen);
  const [layoutOverride, setLayoutOverride] = useState<'single' | 'spread' | null>(null);
  const [dismissedExcludedNodeId, setDismissedExcludedNodeId] = useState<number | null>(null);
  const selectedSummary = location?.summary;
  const isContainerDividerPreview = Boolean(
    selectedSummary &&
      selectedSummary.children.length > 0 &&
      chapterPreview?.node_id === selectedSummary.id,
  );
  const firstChildLeafId = location?.container ? location.leafId : undefined;
  const previewKind = selectedSummary?.id === chapterPreview?.node_id ? selectedSummary?.kind : undefined;
  const previewLabel = previewKind === 'chapter'
    ? t('canvas.quickPreviewBadge')
    : previewKind && t(`structure.kind.${previewKind}`);
  const zoomState = useFitZoom();
  const svgs = useMemo(() => chapterPreview?.svgs ?? [], [chapterPreview?.svgs]);
  const numPages = svgs.length;
  const pageOffset = chapterPreview?.page_offset ?? 0;
  const shownStart = pageOffset + 1;
  const shownEnd = pageOffset + numPages;
  const totalChapterPages = Math.max(shownEnd, chapterPreview?.total_chapter_pages ?? numPages);
  const totalPagesEstimated = Boolean(chapterPreview?.total_pages_estimated);
  const windowSize = MEMORY_PROFILE_VIEW[memoryProfile].previewPages;
  const layout = volumeSettings?.layout;
  const firstSvg = svgs[0];
  const trimWidthMm = layout?.trim_width_mm;
  const trimHeightMm = layout?.trim_height_mm;
  const pageSize = useMemo(
    () =>
      svgPageSize(firstSvg) ??
      (trimWidthMm !== undefined && trimHeightMm !== undefined
        ? { width: (trimWidthMm * 72) / 25.4, height: (trimHeightMm * 72) / 25.4 }
        : A5_PT),
    [firstSvg, trimWidthMm, trimHeightMm],
  );
  const [measureRef, scale, relative, stageWidth, singlePage, compactPad] = useSpreadScale(
    pageSize,
    zoomState,
    layoutOverride,
  );
  const dir: PageDirection = layout?.page_direction ?? 'ltr';
  const clampedAbsPage = Math.max(shownStart, Math.min(Math.max(shownStart, shownEnd), previewSpreadPage));
  const spread = singlePage
    ? singlePageSpread(clampedAbsPage, totalChapterPages, dir)
    : spreadFor(clampedAbsPage, totalChapterPages, dir);

  const hasMoreAfterWindow =
    chapterPreview !== null && shownEnd < totalChapterPages;
  const hasPrevWindow = pageOffset > 0;
  const isLoaded = useCallback(
    (p: number) => p >= shownStart && p <= shownEnd,
    [shownStart, shownEnd],
  );
  const spreadHasUnloadedNext =
    spread !== null && hasMoreAfterWindow && spread.end > shownEnd;
  const atWindowEnd =
    numPages > 0 &&
    (spreadHasUnloadedNext ||
      (singlePage
        ? nextSinglePage(clampedAbsPage, shownEnd) === null
        : nextSpreadStart(clampedAbsPage, shownEnd) === null));
  const showEndCard = !singlePage && atWindowEnd && (hasMoreAfterWindow || hasPrevWindow);

  const remainingPages = Math.max(0, totalChapterPages - shownEnd);
  const nextBatch = Math.min(windowSize, remainingPages);

  const previewNodeId = chapterPreview?.node_id;
  const [prevChapterId, nextChapterId] = useMemo(() => {
    if (!structure || previewNodeId === undefined) return [null, null];
    const bookIds = structure.volumes.find((v) => v.volume_id === activeVolumeId)?.node_ids ?? [];
    return [
      adjacentReadingNodeId(structure.tree, bookIds, previewNodeId, -1),
      adjacentReadingNodeId(structure.tree, bookIds, previewNodeId, 1),
    ];
  }, [structure, activeVolumeId, previewNodeId]);

  // Step to the next window overlapping the final even verso page so facing spreads
  // (e.g. [6, 7], [12, 13]) keep authentic physical recto/verso geometry in both LTR & RTL.
  const loadNextWindow = useCallback(() => {
    const firstUnloaded = shownEnd + 1;
    const nextSpread = spreadStart(firstUnloaded, totalChapterPages);
    const nextOffset = Math.max(0, nextSpread - 1);
    const overlap = Math.max(0, firstUnloaded - nextSpread);
    void loadPreviewWindow(nextOffset, {
      maxPages: windowSize + overlap,
      targetSpreadPage: singlePage ? firstUnloaded : nextSpread,
    });
  }, [shownEnd, totalChapterPages, windowSize, singlePage, loadPreviewWindow]);

  const loadPrevWindow = useCallback(
    (targetPage?: number) => {
      const prevOffset = Math.max(0, pageOffset - windowSize);
      const maxPages = prevOffset === 0 ? windowSize : windowSize + 1;
      void loadPreviewWindow(prevOffset, {
        maxPages,
        targetSpreadPage: targetPage ?? prevOffset + 1,
      });
    },
    [pageOffset, windowSize, loadPreviewWindow],
  );

  const goPrev = useCallback((repeat = false) => {
    const target = singlePage
      ? prevSinglePage(clampedAbsPage, totalChapterPages)
      : prevSpreadStart(clampedAbsPage, totalChapterPages);
    if (target === null) {
      if (!repeat && prevChapterId !== null) void selectNode(prevChapterId, false, { atEnd: true });
      return;
    }
    if (target >= shownStart) {
      setPreviewSpreadPage(target);
    } else if (hasPrevWindow) {
      loadPrevWindow(target);
    }
  }, [
    singlePage,
    clampedAbsPage,
    totalChapterPages,
    shownStart,
    hasPrevWindow,
    prevChapterId,
    setPreviewSpreadPage,
    loadPrevWindow,
    selectNode,
  ]);

  const goNext = useCallback((repeat = false) => {
    if (spreadHasUnloadedNext) {
      loadNextWindow();
      return;
    }
    const target = singlePage
      ? nextSinglePage(clampedAbsPage, totalChapterPages)
      : nextSpreadStart(clampedAbsPage, totalChapterPages);
    if (target === null) {
      if (!repeat && nextChapterId !== null) void selectNode(nextChapterId);
      return;
    }
    if (target <= shownEnd) {
      setPreviewSpreadPage(target);
    } else if (hasMoreAfterWindow) {
      loadNextWindow();
    }
  }, [
    singlePage,
    spreadHasUnloadedNext,
    clampedAbsPage,
    totalChapterPages,
    shownEnd,
    hasMoreAfterWindow,
    nextChapterId,
    setPreviewSpreadPage,
    loadNextWindow,
    selectNode,
  ]);
  usePageTurnKeys(numPages > 0, dir, goPrev, goNext);

  const visibleLoadedPages = spread
    ? [spread.start, spread.end].filter((p, i, arr) => isLoaded(p) && arr.indexOf(p) === i)
    : [clampedAbsPage];

  const showExcludedBanner =
    isExcluded &&
    chapterPreview !== null &&
    chapterPreview.node_id === selectedNodeId &&
    dismissedExcludedNodeId !== chapterPreview.node_id;

  const canDoubleClickPage = Boolean(
    (isContainerDividerPreview && selectedSummary) || chapterPreview,
  );
  const handlePageDoubleClick = useCallback(() => {
    if (isContainerDividerPreview && selectedSummary) {
      setPageDesignTarget({
        kind: 'divider_page',
        nodeId: selectedSummary.id,
        title: nodeDisplayTitle(selectedSummary),
      });
    } else if (chapterPreview) {
      void selectNode(chapterPreview.node_id, true);
    }
  }, [isContainerDividerPreview, selectedSummary, setPageDesignTarget, chapterPreview, selectNode]);

  const renderEndCard = useCallback(
    (_side: 'left' | 'right', pw: number, ph: number) => (
      <div
        className={styles.previewEndCard}
        style={{ width: pw, height: ph }}
        data-testid="preview-end-card"
        data-canvas-card=""
      >
        <div className={styles.previewEndInner}>
          <QBadge tone="accent">{t('canvas.quickPreviewBadge')}</QBadge>
          <h3 className={styles.previewEndTitle}>
            {hasMoreAfterWindow
              ? t('canvas.previewWindowEndTitle')
              : t('canvas.previewChapterEndTitle')}
          </h3>
          <p className={styles.previewEndBody}>
            {t('canvas.previewWindowRange', {
              start: shownStart,
              end: shownEnd,
              total: totalPagesEstimated
                ? t('canvas.totalEst', { total: totalChapterPages })
                : totalChapterPages,
            })}
          </p>
          <p className={styles.previewEndHint}>{t('canvas.previewWindowWhy')}</p>
          <div className={styles.previewEndActions}>
            {hasMoreAfterWindow && (
              <QButton
                variant="primary"
                size="sm"
                icon={<ChevronRight size={14} />}
                testId="btn-preview-next-window"
                onClick={loadNextWindow}
              >
                {tp('canvas.previewNextWindow', nextBatch)}
              </QButton>
            )}
            {hasPrevWindow && (
              <QButton
                variant="secondary"
                size="sm"
                icon={<ChevronLeft size={14} />}
                testId="btn-preview-prev-window"
                onClick={() => loadPrevWindow()}
              >
                {t('canvas.previewPrevWindow')}
              </QButton>
            )}
            <QButton
              variant={hasMoreAfterWindow ? 'secondary' : 'primary'}
              size="sm"
              icon={<Play size={13} />}
              testId="btn-preview-compile-volume"
              onClick={() => void compileActiveVolume()}
            >
              {t('typeset.compileBook')}
            </QButton>
          </div>
        </div>
      </div>
    ),
    [
      t,
      tp,
      hasMoreAfterWindow,
      hasPrevWindow,
      shownStart,
      shownEnd,
      totalPagesEstimated,
      totalChapterPages,
      nextBatch,
      loadNextWindow,
      loadPrevWindow,
      compileActiveVolume,
    ],
  );

  const renderPage = useCallback(
    (p: number) => <SvgPageImage svg={svgs[p - shownStart] ?? ''} className={styles.svgPage} />,
    [svgs, shownStart],
  );

  return (
    <>
      {showExcludedBanner && chapterPreview && (
        <div
          className={`${studioStyles.banner} ${studioStyles.bannerWarn} ${studioStyles.inlineBanner}`}
          data-testid="excluded-chapter-banner"
        >
          <span>{t('canvas.excludedBanner', { title: chapterPreview.title })}</span>
          <div className={studioStyles.ribbonRow}>
            <QButton
              variant="secondary"
              size="xs"
              testId="btn-reinclude-chapter"
              onClick={() => void setNodeExcluded(chapterPreview.node_id, false)}
            >
              {t('canvas.reincludeChapter')}
            </QButton>
            <QButton
              variant="ghost"
              size="xs"
              icon={<X size={13} />}
              ariaLabel={t('oversize.dismiss')}
              testId="btn-dismiss-excluded-banner"
              onClick={() => setDismissedExcludedNodeId(chapterPreview.node_id)}
            />
          </div>
        </div>
      )}
      {isContainerDividerPreview && selectedSummary && (
        <div
          className={`${studioStyles.banner} ${studioStyles.inlineBanner}`}
          data-testid="divider-preview-banner"
        >
          <span>
            <strong>{nodeDisplayTitle(selectedSummary)}</strong> · {t('canvas.dividerPreview')}
          </span>
          <div className={studioStyles.ribbonRow}>
            <QButton
              variant="secondary"
              size="xs"
              icon={<BookPages size={13} />}
              title={t('tip.bookPages')}
              testId="btn-customize-divider-page"
              onClick={() =>
                setPageDesignTarget({
                  kind: 'divider_page',
                  nodeId: selectedSummary.id,
                  title: nodeDisplayTitle(selectedSummary),
                })
              }
            >
              {t('pageDesign.dialogTitle')}
            </QButton>
            {firstChildLeafId !== undefined && (
              <QButton
                variant="ghost"
                size="xs"
                testId="btn-divider-open-first-chapter"
                onClick={() => void selectNode(firstChildLeafId, false)}
              >
                {t('canvas.dividerFirstChapter')}
              </QButton>
            )}
          </div>
        </div>
      )}
      <div className={studioStyles.stageMeasure} ref={measureRef}>
        <SpreadBook
          testId="svg-preview-stage"
          pageTestId={previewPageTestId}
          numPages={totalChapterPages}
          page={clampedAbsPage}
          dir={dir}
          singlePage={singlePage}
          compactPad={compactPad}
          pageSizePt={pageSize}
          scale={scale}
          zoom={zoomState}
          relative={relative}
          stageWidth={stageWidth}
          isPageLoaded={isLoaded}
          onPrev={goPrev}
          onNext={goNext}
          onPageDoubleClick={canDoubleClickPage ? handlePageDoubleClick : undefined}
          renderEmptySlot={showEndCard ? renderEndCard : undefined}
          renderPage={renderPage}
        />
      <CanvasPill
        testId="preview-toolbar"
        ariaLabel={t('canvas.pillLabel')}
        attrs={{
          'data-quire-spread-left-page':
            spread?.leftPage && isLoaded(spread.leftPage) ? spread.leftPage : '',
          'data-quire-spread-right-page':
            spread?.rightPage && isLoaded(spread.rightPage) ? spread.rightPage : '',
        }}
        trailing={
          isPhone ? (
            <>
              <PillDivider />
              <PillMoreButton
                open={moreOpen}
                hasContextDot={hasPrevWindow || hasMoreAfterWindow}
                onClick={() => setMoreOpen((v) => !v)}
              />
            </>
          ) : undefined
        }
      >
        {!isPhone && hasPrevWindow && (
          <QButton
            variant="ghost"
            size="xs"
            ariaLabel={t('canvas.previewPrevWindow')}
            title={t('canvas.previewPrevWindow')}
            testId="pill-preview-prev-window"
            onClick={() => loadPrevWindow()}
          >
            «
          </QButton>
        )}
        <SpreadPager
          page={clampedAbsPage}
          numPages={totalChapterPages}
          dir={dir}
          singlePage={singlePage}
          previewLabel={isPhone && previewKind === 'chapter' ? t('structure.kind.chapter') : previewLabel}
          visibleMin={shownStart}
          visibleMax={shownEnd}
          estimated={totalPagesEstimated}
          compact={isPhone}
          canPrev={
            prevChapterId !== null ||
            (singlePage
              ? prevSinglePage(clampedAbsPage, totalChapterPages) !== null
              : prevSpreadStart(clampedAbsPage, totalChapterPages) !== null)
          }
          canNext={
            spreadHasUnloadedNext ||
            nextChapterId !== null ||
            (singlePage
              ? nextSinglePage(clampedAbsPage, totalChapterPages) !== null
              : nextSpreadStart(clampedAbsPage, totalChapterPages) !== null)
          }
          onPrev={goPrev}
          onNext={goNext}
        />
        {!isPhone && hasMoreAfterWindow && (
          <QButton
            variant="secondary"
            size="xs"
            title={tp('canvas.previewNextWindow', nextBatch)}
            testId="pill-preview-next-window"
            onClick={loadNextWindow}
          >
            {t('canvas.previewNextWindowShort', { count: nextBatch })}
          </QButton>
        )}
        {!isPhone && (
          <SpreadLayoutToggle
            stageWidth={stageWidth}
            singlePage={singlePage}
            hasOverride={layoutOverride !== null}
            onToggle={() => setLayoutOverride(singlePage ? 'spread' : 'single')}
          />
        )}
        <PillDivider />
        <ZoomControls
          zoomState={zoomState}
          shown={scale / PX_PER_PT}
          relative={relative}
          fitLabel={t('canvas.zoomFitLabel')}
          fitWidth={!isPhone}
        />
        {!isPhone && numPages > 0 && chapterPreview && (
          <>
            <PillDivider />
            <QButton
              variant="ghost"
              size="xs"
              icon={<Printer size={13} />}
              ariaLabel={t('canvas.testPrintBtn')}
              title={t('canvas.testPrintTip')}
              testId="btn-open-test-print"
              onClick={openTestPrint}
            >
              <span className={studioStyles.pillBtnLabel}>{t('canvas.testPrintBtn')}</span>
            </QButton>
          </>
        )}
      </CanvasPill>
      {isPhone && (
        <QSheet
          open={moreOpen}
          onOpenChange={setMoreOpen}
          size="auto"
          id="pill-more-sheet"
          testId="pill-more-sheet"
          title={t('canvas.pillLabel')}
          closeAriaLabel={t('common.close')}
          returnFocusTo={pillMoreTrigger}
        >
          <div className={studioStyles.pillMoreList}>
            {hasPrevWindow && (
              <PillMoreRow
                icon={<ChevronLeft size={16} />}
                label={t('canvas.previewPrevWindow')}
                testId="pill-preview-prev-window"
                onClick={() => {
                  setMoreOpen(false);
                  loadPrevWindow();
                }}
              />
            )}
            {hasMoreAfterWindow && (
              <PillMoreRow
                icon={<ChevronRight size={16} />}
                label={tp('canvas.previewNextWindow', nextBatch)}
                accent
                testId="pill-preview-next-window"
                onClick={() => {
                  setMoreOpen(false);
                  loadNextWindow();
                }}
              />
            )}
            <PillMoreRow
              icon={singlePage ? <BookOpen size={16} /> : <SinglePage size={16} />}
              label={singlePage ? t('canvas.switchToTwoPage') : t('canvas.switchToSinglePage')}
              testId="toggle-spread-layout"
              onClick={() => {
                setLayoutOverride(singlePage ? 'spread' : 'single');
                setMoreOpen(false);
              }}
            />
            <PillMoreRow
              icon={<MoveHorizontal size={16} />}
              label={t('canvas.zoomFitWidth')}
              active={zoomState.mode === 'width'}
              testId="btn-zoom-width"
              onClick={() => {
                zoomState.zoomWidth();
                setMoreOpen(false);
              }}
            />
            {numPages > 0 && chapterPreview && (
              <PillMoreRow
                icon={<Printer size={16} />}
                label={t('canvas.testPrintBtn')}
                tip={t('canvas.testPrintTip')}
                testId="btn-open-test-print"
                onClick={() => {
                  setMoreOpen(false);
                  openTestPrint();
                }}
              />
            )}
          </div>
        </QSheet>
      )}
      {chapterPreview && testPrintMounted && (
        <LazyDialogSlot
          resetKey={testPrintOpen}
          title={t('canvas.testPrintTitle')}
          onClose={() => {
            setTestPrintMounted(false);
            setTestPrintOpen(false);
          }}
          onError={() => {
            store.getState().pushToast('danger', t('errorBoundary.title'), {
              label: t('errorBoundary.reload'),
              onClick: () => window.location.reload(),
            });
          }}
        >
          <LazyTestPrintDialog
            open={testPrintOpen}
            onOpenChange={setTestPrintOpen}
            visiblePages={visibleLoadedPages}
            nodeId={chapterPreview.node_id}
            previewLabel={previewLabel}
          />
        </LazyDialogSlot>
      )}
      </div>
    </>
  );
}
