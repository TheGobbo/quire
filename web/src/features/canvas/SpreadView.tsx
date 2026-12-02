import { BookOpen, ChevronLeft, ChevronRight, FileText, PageFrame, Play, Printer, X } from '@/ui/icons';
import {
  type ReactNode,
  type UIEvent,
  useCallback,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from 'react';
import type { PDFDocumentProxy } from 'pdfjs-dist';
import { MEMORY_PROFILE_LIMITS } from '@/client/humanizeError';
import type { PageDirection } from '@/client/types';
import { useI18n } from '@/i18n';
import { collectLeafIds, findNodeSummary } from '@/state/structureTree';
import { useStudio } from '@/state/studioStore';
import { QBadge, QButton, QDialog, QSegmentedControl } from '@/ui';
import studioStyles from '@/components/studio.module.css';
import styles from './SpreadView.module.css';
import {
  type FitZoomState,
  SINGLE_PAGE_MAX_STAGE_WIDTH,
  STAGE_PAD,
  STAGE_PAD_COMPACT,
  fitScale,
  svgPageSize,
  useElementSize,
  useFitZoom,
  usePageTurnKeys,
  useSwipeTurn,
} from './canvasHooks';
import { CanvasPill, PillDivider, ZoomControls } from './CanvasPill';
import { PdfPageCanvas, usePdfDocument, usePdfPageSize } from './PdfPageCanvas';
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

const A5_PT = { width: 419.53, height: 595.28 };

interface SpreadBookProps {
  testId: string;
  /** `data-testid` prefix for each page slot. */
  pageTestId: (page: number) => string;
  numPages: number;
  page: number;
  dir: PageDirection;
  /** Render a single fitted page (1-up) instead of a facing pair (2-up). */
  singlePage?: boolean;
  pageSizePt: { width: number; height: number };
  /** CSS px per pt, already fitted to the stage. */
  scale: number;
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
  /** Receives the scroll box the spread is fitted to (it shrinks when a banner sits above it). */
  measureRef?: (el: HTMLElement | null) => void;
  /** Quiet note laid over a page that prints empty (e.g. an intentional blank verso). Not printed. */
  captionFor?: (page: number) => string | null;
}

interface StageView {
  /** Viewport centre as a fraction of the scrolled content. */
  cx: number;
  cy: number;
  overflowing: boolean;
}

function stageView(el: HTMLElement): StageView {
  return {
    cx: (el.scrollLeft + el.clientWidth / 2) / Math.max(1, el.scrollWidth),
    cy: (el.scrollTop + el.clientHeight / 2) / Math.max(1, el.scrollHeight),
    overflowing: el.scrollWidth > el.clientWidth + 1 || el.scrollHeight > el.clientHeight + 1,
  };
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
function SpreadBook({
  testId,
  pageTestId,
  numPages,
  page,
  dir,
  singlePage = false,
  pageSizePt,
  scale,
  stageWidth,
  isPageLoaded,
  renderPage,
  renderEmptySlot,
  onPageDoubleClick,
  onPrev,
  onNext,
  captionFor,
  measureRef,
}: SpreadBookProps) {
  const stageRef = useRef<HTMLDivElement | null>(null);
  const setStageEl = useCallback(
    (el: HTMLDivElement | null) => {
      stageRef.current = el;
      measureRef?.(el);
    },
    [measureRef],
  );
  const noop = useCallback(() => {}, []);
  useSwipeTurn(stageRef, {
    enabled: numPages > 1 && Boolean(onPrev || onNext),
    dir,
    onPrev: onPrev ?? noop,
    onNext: onNext ?? noop,
  });
  const spread = singlePage ? singlePageSpread(page, numPages, dir) : spreadFor(page, numPages, dir);
  const pw = Math.round(pageSizePt.width * scale);
  const ph = Math.round(pageSizePt.height * scale);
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
  const collapseSpacer =
    singlePage ||
    (leftBlank !== rightBlank &&
      stageWidth > 0 &&
      pw * 2 + STAGE_PAD.inline * 2 > stageWidth + fitSlack);

  // A page turn starts at the top of the new spread, centred when it is wider than the stage.
  // A zoom step keeps the point the reader was looking at, or centres a newly overflowing spread.
  const lastLayout = useRef<{ start: number; scale: number; collapse: boolean } | null>(null);
  const lastView = useRef<StageView | null>(null);
  useLayoutEffect(() => {
    const el = stageRef.current;
    if (!el) return;
    const prev = lastLayout.current;
    const view = lastView.current;
    if (!prev || prev.start !== spreadStartVal) {
      el.scrollTop = 0;
      centerScrollX(el);
    } else if (prev.scale !== scale) {
      if (view?.overflowing && prev.collapse === collapseSpacer) {
        el.scrollLeft = Math.round(view.cx * el.scrollWidth - el.clientWidth / 2);
        el.scrollTop = Math.round(view.cy * el.scrollHeight - el.clientHeight / 2);
      } else {
        centerScrollX(el);
      }
    }
    lastLayout.current = { start: spreadStartVal, scale, collapse: collapseSpacer };
    lastView.current = stageView(el);
  }, [scale, spreadStartVal, collapseSpacer]);
  const onStageScroll = useCallback((e: UIEvent<HTMLDivElement>) => {
    lastView.current = stageView(e.currentTarget);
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
        className={`${styles.paperSlot} ${side === 'left' ? styles.paperSlotLeft : styles.paperSlotRight} ${
          solo ? styles.paperSlotSolo : ''
        }`}
        style={{ width: pw, height: ph }}
        data-testid={pageTestId(p)}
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
    <div className={studioStyles.spreadStage} data-testid={testId} ref={setStageEl} onScroll={onStageScroll}>
      {spread && scale > 0 && (
        <div className={styles.spreadBook}>
          <div
            className={styles.spreadContainer}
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
}

function SpreadIndicator({
  page,
  numPages,
  dir,
  singlePage = false,
  visibleMin,
  visibleMax,
  estimated,
}: {
  page: number;
  numPages: number;
  dir: PageDirection;
  singlePage?: boolean;
  visibleMin?: number;
  visibleMax?: number;
  /** `numPages` is the core's page estimate, not a typeset count. */
  estimated?: boolean;
}) {
  const { t } = useI18n();
  const spread = singlePage ? singlePageSpread(page, numPages, dir) : spreadFor(page, numPages, dir);
  if (!spread) {
    return <span className={studioStyles.pageIndicator}>—</span>;
  }
  const start = visibleMin !== undefined ? Math.max(spread.start, visibleMin) : spread.start;
  const end = visibleMax !== undefined ? Math.min(spread.end, visibleMax) : spread.end;
  const safeStart = Math.min(start, end);
  const safeEnd = Math.max(start, end);
  const total = estimated ? t('canvas.totalEst', { total: numPages }) : numPages;
  return (
    <span
      className={studioStyles.pageIndicator}
      data-testid="spread-indicator"
      data-q-tip={
        singlePage
          ? t('canvas.spreadPage', { page: safeStart, total })
          : t('canvas.spreadOf', {
              index: spreadIndex(page, numPages),
              count: spreadCount(numPages),
            })
      }
    >
      {safeStart === safeEnd
        ? t('canvas.spreadPage', { page: safeStart, total })
        : t('canvas.spreadPages', { left: safeStart, right: safeEnd, total })}
    </span>
  );
}

/** Previous / indicator / next, in physical order (a right-bound book turns the other way). */
function SpreadPager({
  page,
  numPages,
  dir,
  singlePage = false,
  visibleMin,
  visibleMax,
  estimated,
  canPrev,
  canNext,
  onPrev,
  onNext,
}: {
  page: number;
  numPages: number;
  dir: PageDirection;
  singlePage?: boolean;
  visibleMin?: number;
  visibleMax?: number;
  estimated?: boolean;
  canPrev?: boolean;
  canNext?: boolean;
  onPrev: () => void;
  onNext: () => void;
}) {
  const { t } = useI18n();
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
        ariaLabel={t('canvas.prevSpread')}
        title={t('canvas.prevSpread')}
        disabled={!prevAllowed}
        testId="btn-prev-spread"
        onClick={onPrev}
      />
      <SpreadIndicator
        page={page}
        numPages={numPages}
        dir={dir}
        singlePage={singlePage}
        visibleMin={visibleMin}
        visibleMax={visibleMax}
        estimated={estimated}
      />
      <QButton
        variant="ghost"
        size="xs"
        icon={<ChevronRight />}
        ariaLabel={t('canvas.nextSpread')}
        title={t('canvas.nextSpread')}
        disabled={!nextAllowed}
        testId="btn-next-spread"
        onClick={onNext}
      />
    </>
  );
}

function TestPrintDialog({
  open,
  onOpenChange,
  visiblePages,
  blankPages,
  nodeId,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  visiblePages: number[];
  blankPages?: number[];
  nodeId?: number;
}) {
  const { t } = useI18n();
  const { downloadTestPrint, volumeSettings } = useStudio();
  const choices = visiblePages.length > 0 ? visiblePages : [1];
  const blankSet = useMemo(() => new Set(blankPages ?? []), [blankPages]);
  const [selectedPage, setSelectedPage] = useState<number | null>(null);
  const activePage =
    selectedPage !== null && choices.includes(selectedPage) ? selectedPage : choices[0];
  const isBlankActive = blankSet.has(activePage);

  const imp = volumeSettings?.imposition;
  const sheetDesc = imp
    ? `${Math.round(imp.sheet_width_mm)}×${Math.round(imp.sheet_height_mm)} mm`
    : 'A4';
  return (
    <QDialog
      open={open}
      onOpenChange={onOpenChange}
      title={t('canvas.testPrintTitle')}
      description={t('canvas.testPrintDesc', { page: activePage })}
      size="sm"
      testId="test-print-dialog"
      footer={
        <QButton variant="secondary" size="sm" onClick={() => onOpenChange(false)}>
          {t('common.close')}
        </QButton>
      }
    >
      <div className={styles.testPrintChoices}>
        {choices.length > 1 && (
          <div className={styles.testPrintPickerRow}>
            <span className={studioStyles.optLabel}>{t('canvas.testPrintPickPage')}</span>
            <QSegmentedControl<string>
              value={String(activePage)}
              ariaLabel={t('canvas.testPrintPickPage')}
              testId="test-print-page-picker"
              options={choices.map((p) => ({
                value: String(p),
                label: blankSet.has(p)
                  ? t('canvas.pageNumBlank', { page: p })
                  : t('canvas.pageNum', { page: p }),
                testId: `test-print-pick-p${p}`,
              }))}
              onChange={(val) => setSelectedPage(Number(val))}
            />
          </div>
        )}
        {isBlankActive && (
          <p
            className={`${studioStyles.optHint} ${styles.testPrintCardHint}`}
            style={{ color: 'var(--q-warn)' }}
            data-testid="test-print-blank-note"
          >
            {t('canvas.testPrintBlankNote', { page: activePage })}
          </p>
        )}

        <div className={studioStyles.blockCard}>
          <h3 className={studioStyles.optSectionTitle}>{t('canvas.testPrintSingleTitle')}</h3>
          <p className={`${studioStyles.optHint} ${styles.testPrintCardHint}`}>
            {t('canvas.testPrintSingleHint')}
          </p>
          <QButton
            variant="secondary"
            size="sm"
            icon={<Printer size={13} />}
            testId="btn-test-print-single"
            onClick={() => {
              onOpenChange(false);
              void downloadTestPrint({ page: activePage, imposedSheet: false, nodeId });
            }}
          >
            {t('canvas.testPrintSingleAction', { page: activePage })}
          </QButton>
        </div>

        <div className={studioStyles.blockCard}>
          <h3 className={studioStyles.optSectionTitle}>
            {t('canvas.testPrintSheetTitle', { sheet: sheetDesc })}
          </h3>
          <p className={`${studioStyles.optHint} ${styles.testPrintCardHint}`}>
            {t('canvas.testPrintSheetHint')}
          </p>
          <QButton
            variant="primary"
            size="sm"
            icon={<Printer size={13} />}
            testId="btn-test-print-sheet"
            onClick={() => {
              onOpenChange(false);
              void downloadTestPrint({ page: activePage, imposedSheet: true, nodeId });
            }}
          >
            {t('canvas.testPrintSheetAction')}
          </QButton>
        </div>
      </div>
    </QDialog>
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
  return [ref, scale, base > 0 ? scale / base : 1, stage.width, singlePage] as const;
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
      icon={singlePage ? <BookOpen size={13} /> : <FileText size={13} />}
      ariaLabel={label}
      title={label}
      pressed={singlePage}
      testId="toggle-spread-layout"
      onClick={onToggle}
    />
  );
}

export function SpreadView() {
  const { t } = useI18n();
  const { compiledPdfBytes, isPdfProject, structure, selectedNodeId, chapterPreview } = useStudio();
  const { doc, numPages, error } = usePdfDocument(compiledPdfBytes);
  const selectedExcluded = useMemo(() => {
    if (isPdfProject || !structure || selectedNodeId === null) return false;
    const assigned = new Set<number>();
    for (const v of structure.volumes) {
      for (const nid of v.node_ids ?? []) assigned.add(nid);
    }
    if (assigned.size === 0) return false;
    const summary = findNodeSummary(structure.tree, selectedNodeId);
    if (summary && summary.children.length > 0) {
      const leaves = collectLeafIds(summary.children);
      return leaves.length > 0 && !leaves.some((id) => assigned.has(id));
    }
    return !assigned.has(selectedNodeId);
  }, [isPdfProject, structure, selectedNodeId]);

  if (error) {
    return (
      <div className={studioStyles.canvasStage} data-testid="spread-pdf-error">
        <div className={studioStyles.emptyCard}>
          <h2 className={studioStyles.emptyCardTitle}>{t('canvas.pdfViewerFailed')}</h2>
          <p className={studioStyles.emptyCardBody}>{error}</p>
        </div>
      </div>
    );
  }
  if (selectedExcluded && chapterPreview?.node_id === selectedNodeId) {
    return <PreviewSpread isExcluded />;
  }
  if (doc && numPages > 0) {
    return <CompiledSpread doc={doc} numPages={numPages} />;
  }
  return <PreviewSpread isExcluded={selectedExcluded} />;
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
    setPageDesignTarget,
  } = useStudio();
  const [testPrintOpen, setTestPrintOpen] = useState(false);
  const [layoutOverride, setLayoutOverride] = useState<'single' | 'spread' | null>(null);
  const zoomState = useFitZoom();
  const pageSize = usePdfPageSize(doc) ?? A5_PT;
  const [measureRef, scale, relative, stageWidth, singlePage] = useSpreadScale(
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

  return (
    <div className={studioStyles.stageMeasure}>
      <SpreadBook
        testId="spread-stage"
        measureRef={measureRef}
        pageTestId={(p) => `spread-page-${p}`}
        numPages={numPages}
        page={activeSpreadPage}
        dir={dir}
        singlePage={singlePage}
        pageSizePt={pageSize}
        scale={scale}
        stageWidth={stageWidth}
        onPrev={goPrev}
        onNext={goNext}
        onPageDoubleClick={isPdfProject ? undefined : (p) => void jumpToPageChapter(p)}
        captionFor={(p) => (blankVersoSet.has(p) ? t('canvas.blankVerso') : null)}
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
          singlePage={singlePage}
          onPrev={goPrev}
          onNext={goNext}
        />
        <SpreadLayoutToggle
          stageWidth={stageWidth}
          singlePage={singlePage}
          hasOverride={layoutOverride !== null}
          onToggle={() => setLayoutOverride(singlePage ? 'spread' : 'single')}
        />
        <PillDivider />
        <ZoomControls
          zoomState={zoomState}
          scale={scale}
          relative={relative}
          fitLabel={t('canvas.zoomFitLabel')}
          fitWidth
        />
        <PillDivider />
        {!isPdfProject && visibleSpecialPage && (
          <>
            <QButton
              variant="secondary"
              size="xs"
              icon={<PageFrame size={12} />}
              ariaLabel={t('canvas.customizePage')}
              title={t('canvas.customizePageTip')}
              testId="btn-customize-special-page"
              onClick={() => {
                if (visibleSpecialPage.kind === 'title_page') {
                  setPageDesignTarget({ kind: 'title_page' });
                } else if (
                  visibleSpecialPage.kind === 'divider_page' &&
                  visibleSpecialPage.node_id !== undefined
                ) {
                  setPageDesignTarget({
                    kind: 'divider_page',
                    nodeId: visibleSpecialPage.node_id,
                    title: visibleSpecialPage.title,
                  });
                } else if (visibleSpecialPage.kind === 'end_page') {
                  setPageDesignTarget({ kind: 'end_page' });
                }
              }}
            >
              <span className={studioStyles.pillBtnLabel}>{t('canvas.customizePage')}</span>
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
          onClick={() => setTestPrintOpen(true)}
        >
          <span className={studioStyles.pillBtnLabel}>{t('canvas.testPrintBtn')}</span>
        </QButton>
      </CanvasPill>
      <TestPrintDialog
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
    </div>
  );
}

function PreviewSpread({ isExcluded = false }: { isExcluded?: boolean }) {
  const { t, tp } = useI18n();
  const {
    structure,
    volumeSettings,
    selectedNodeId,
    chapterPreview,
    previewSpreadPage,
    setPreviewSpreadPage,
    selectNode,
    loadPreviewWindow,
    compileActiveVolume,
    toggleNodeExcluded,
    setPageDesignTarget,
    memoryProfile,
  } = useStudio();
  const [testPrintOpen, setTestPrintOpen] = useState(false);
  const [layoutOverride, setLayoutOverride] = useState<'single' | 'spread' | null>(null);
  const [dismissedExcludedNodeId, setDismissedExcludedNodeId] = useState<number | null>(null);
  const selectedSummary = useMemo(
    () => (structure && selectedNodeId !== null ? findNodeSummary(structure.tree, selectedNodeId) : null),
    [structure, selectedNodeId],
  );
  const isContainerDividerPreview = Boolean(
    selectedSummary &&
      selectedSummary.children.length > 0 &&
      chapterPreview?.node_id === selectedSummary.id,
  );
  const firstChildLeafId = useMemo(
    () => (selectedSummary && selectedSummary.children.length > 0 ? collectLeafIds(selectedSummary.children)[0] : undefined),
    [selectedSummary],
  );
  const zoomState = useFitZoom();
  const svgs = useMemo(() => chapterPreview?.svgs ?? [], [chapterPreview?.svgs]);
  const numPages = svgs.length;
  const pageOffset = chapterPreview?.page_offset ?? 0;
  const shownStart = pageOffset + 1;
  const shownEnd = pageOffset + numPages;
  const totalChapterPages = Math.max(shownEnd, chapterPreview?.total_chapter_pages ?? numPages);
  const totalPagesEstimated = Boolean(chapterPreview?.total_pages_estimated);
  const windowSize = MEMORY_PROFILE_LIMITS[memoryProfile].previewPages;
  const layout = volumeSettings?.layout;
  const pageSize = svgPageSize(svgs[0]) ??
    (layout
      ? { width: (layout.trim_width_mm * 72) / 25.4, height: (layout.trim_height_mm * 72) / 25.4 }
      : A5_PT);
  const [measureRef, scale, relative, stageWidth, singlePage] = useSpreadScale(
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

  const goPrev = useCallback(() => {
    const target = singlePage
      ? prevSinglePage(clampedAbsPage, totalChapterPages)
      : prevSpreadStart(clampedAbsPage, totalChapterPages);
    if (target === null) return;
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
    setPreviewSpreadPage,
    loadPrevWindow,
  ]);

  const goNext = useCallback(() => {
    if (spreadHasUnloadedNext) {
      loadNextWindow();
      return;
    }
    const target = singlePage
      ? nextSinglePage(clampedAbsPage, totalChapterPages)
      : nextSpreadStart(clampedAbsPage, totalChapterPages);
    if (target === null) return;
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
    setPreviewSpreadPage,
    loadNextWindow,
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

  return (
    <div className={studioStyles.stageMeasure}>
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
              onClick={() => void toggleNodeExcluded(chapterPreview.node_id)}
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
            <strong>{selectedSummary.title}</strong> · {t('canvas.dividerPreview')}
          </span>
          <div className={studioStyles.ribbonRow}>
            <QButton
              variant="secondary"
              size="xs"
              icon={<PageFrame size={12} />}
              testId="btn-customize-divider-page"
              onClick={() =>
                setPageDesignTarget({
                  kind: 'divider_page',
                  nodeId: selectedSummary.id,
                  title: selectedSummary.title,
                })
              }
            >
              {t('canvas.customizePage')}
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
      {numPages > 0 ? (
        <SpreadBook
          testId="svg-preview-stage"
          measureRef={measureRef}
          pageTestId={(p) => `preview-svg-page-${p}`}
          numPages={totalChapterPages}
          page={clampedAbsPage}
          dir={dir}
          singlePage={singlePage}
          pageSizePt={pageSize}
          scale={scale}
          stageWidth={stageWidth}
          isPageLoaded={isLoaded}
          onPrev={goPrev}
          onNext={goNext}
          onPageDoubleClick={
            isContainerDividerPreview && selectedSummary
              ? () =>
                  setPageDesignTarget({
                    kind: 'divider_page',
                    nodeId: selectedSummary.id,
                    title: selectedSummary.title,
                  })
              : chapterPreview
                ? () => void selectNode(chapterPreview.node_id, true)
                : undefined
          }
          renderEmptySlot={
            showEndCard
              ? (_side, pw, ph) => (
                  <div
                    className={styles.previewEndCard}
                    style={{ width: pw, height: ph }}
                    data-testid="preview-end-card"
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
                )
              : undefined
          }
          renderPage={(p) => (
            <div
              className={styles.svgPage}
              // Typst emits self-contained SVG markup for each rendered page.
              dangerouslySetInnerHTML={{ __html: svgs[p - shownStart] ?? '' }}
            />
          )}
        />
      ) : (
        <div className={studioStyles.canvasStage} data-testid="svg-preview-stage">
          <p className={styles.emptyNote}>{t('canvas.previewEmpty')}</p>
        </div>
      )}
      <CanvasPill
        testId="preview-toolbar"
        ariaLabel={t('canvas.pillLabel')}
        attrs={{
          'data-quire-spread-left-page':
            spread?.leftPage && isLoaded(spread.leftPage) ? spread.leftPage : '',
          'data-quire-spread-right-page':
            spread?.rightPage && isLoaded(spread.rightPage) ? spread.rightPage : '',
        }}
      >
        {hasPrevWindow && (
          <QButton
            variant="ghost"
            size="xs"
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
          visibleMin={shownStart}
          visibleMax={shownEnd}
          estimated={totalPagesEstimated}
          canPrev={
            singlePage
              ? prevSinglePage(clampedAbsPage, totalChapterPages) !== null
              : prevSpreadStart(clampedAbsPage, totalChapterPages) !== null
          }
          canNext={
            spreadHasUnloadedNext ||
            (singlePage
              ? nextSinglePage(clampedAbsPage, totalChapterPages) !== null
              : nextSpreadStart(clampedAbsPage, totalChapterPages) !== null)
          }
          onPrev={goPrev}
          onNext={goNext}
        />
        {hasMoreAfterWindow && (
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
        <SpreadLayoutToggle
          stageWidth={stageWidth}
          singlePage={singlePage}
          hasOverride={layoutOverride !== null}
          onToggle={() => setLayoutOverride(singlePage ? 'spread' : 'single')}
        />
        <PillDivider />
        <ZoomControls
          zoomState={zoomState}
          scale={scale}
          relative={relative}
          fitLabel={t('canvas.zoomFitLabel')}
          fitWidth
        />
        {numPages > 0 && chapterPreview && (
          <>
            <PillDivider />
            <QButton
              variant="ghost"
              size="xs"
              icon={<Printer size={13} />}
              ariaLabel={t('canvas.testPrintBtn')}
              title={t('canvas.testPrintTip')}
              testId="btn-open-test-print"
              onClick={() => setTestPrintOpen(true)}
            >
              <span className={studioStyles.pillBtnLabel}>{t('canvas.testPrintBtn')}</span>
            </QButton>
          </>
        )}
      </CanvasPill>
      {chapterPreview && (
        <TestPrintDialog
          open={testPrintOpen}
          onOpenChange={setTestPrintOpen}
          visiblePages={visibleLoadedPages}
          nodeId={chapterPreview.node_id}
        />
      )}
    </div>
  );
}
