import {
  ChevronLeft,
  ChevronRight,
  FileEdit,
  Play,
  ZoomIn,
  ZoomOut,
} from '@/ui/icons';
import { useMemo, useState } from 'react';
import { useI18n } from '@/i18n';
import { useStudio } from '@/state/studioStore';
import { QBadge, QButton } from '@/ui';
import styles from '@/components/studio.module.css';
import { PdfPageCanvas, usePdfDocument } from './PdfPageCanvas';

export function SpreadView() {
  const { t } = useI18n();
  const {
    volumeSettings,
    diagnostics,
    compiledPdfBytes,
    chapterPreview,
    compileState,
    activeSpreadPage,
    setActiveSpreadPage,
    compileActiveVolume,
    jumpToPageChapter,
  } = useStudio();
  const [scale, setScale] = useState(1.1);
  const { doc, numPages } = usePdfDocument(compiledPdfBytes);

  const pageDir = volumeSettings?.layout.page_direction ?? 'ltr';
  const blankVersoSet = useMemo(
    () => new Set(diagnostics?.blank_verso_pages ?? []),
    [diagnostics?.blank_verso_pages],
  );

  // Compute physical [leftPage, rightPage] for the current spread respecting LTR/RTL binding!
  // LTR (left-bound): page 1 solo on right; then [2, 3], [4, 5], ...
  // RTL (right-bound): page 1 solo on left; then [3, 2], [5, 4], ...
  const { leftPage, rightPage } = useMemo(() => {
    if (!doc || numPages === 0) return { leftPage: null, rightPage: null };
    const p = Math.max(1, Math.min(numPages, activeSpreadPage));
    if (p === 1) {
      return pageDir === 'rtl' ? { leftPage: 1, rightPage: null } : { leftPage: null, rightPage: 1 };
    }
    const even = p % 2 === 0 ? p : p - 1;
    const odd = even + 1 <= numPages ? even + 1 : null;
    return pageDir === 'rtl'
      ? { leftPage: odd, rightPage: even }
      : { leftPage: even, rightPage: odd };
  }, [doc, numPages, activeSpreadPage, pageDir]);

  const goPrev = () => {
    if (activeSpreadPage <= 1) return;
    if (activeSpreadPage <= 3) {
      setActiveSpreadPage(1);
    } else {
      const even = activeSpreadPage % 2 === 0 ? activeSpreadPage : activeSpreadPage - 1;
      setActiveSpreadPage(Math.max(1, even - 2));
    }
  };

  const goNext = () => {
    if (!numPages) return;
    if (activeSpreadPage === 1) {
      if (numPages >= 2) setActiveSpreadPage(2);
    } else {
      const even = activeSpreadPage % 2 === 0 ? activeSpreadPage : activeSpreadPage - 1;
      if (even + 2 <= numPages) setActiveSpreadPage(even + 2);
    }
  };

  // Compiled PDF Spread View
  if (doc && numPages > 0) {
    const activePageForEdit = rightPage ?? leftPage ?? 1;
    return (
      <>
        <div
          className={styles.canvasToolbar}
          data-testid="spread-toolbar"
          data-quire-spread-left-page={leftPage ?? ''}
          data-quire-spread-right-page={rightPage ?? ''}
        >
          <div style={{ display: 'flex', alignItems: 'center', gap: 6 }}>
            <QBadge tone="ok">{t('canvas.spreadModeCompiled')}</QBadge>
            <QBadge tone="neutral">{pageDir.toUpperCase()}</QBadge>
            <QButton
              variant="ghost"
              size="xs"
              icon={<ChevronLeft size={14} />}
              ariaLabel={t('canvas.prevSpread')}
              disabled={activeSpreadPage <= 1}
              testId="btn-prev-spread"
              onClick={goPrev}
            />
            <span className="q-mono" style={{ fontSize: 'var(--q-text-xs)' }}>
              {leftPage && rightPage
                ? `${leftPage}–${rightPage} / ${numPages}`
                : `${leftPage ?? rightPage ?? 1} / ${numPages}`}
            </span>
            <QButton
              variant="ghost"
              size="xs"
              icon={<ChevronRight size={14} />}
              ariaLabel={t('canvas.nextSpread')}
              disabled={(rightPage ?? leftPage ?? numPages) >= numPages && (leftPage ?? 0) >= numPages}
              testId="btn-next-spread"
              onClick={goNext}
            />
          </div>

          <div style={{ display: 'flex', alignItems: 'center', gap: 6 }}>
            <QButton
              variant="ghost"
              size="xs"
              icon={<ZoomOut size={14} />}
              ariaLabel={t('canvas.zoomOut')}
              onClick={() => setScale((s) => Math.max(0.5, Number((s - 0.15).toFixed(2))))}
            />
            <span className="q-mono" style={{ fontSize: 'var(--q-text-xs)' }}>
              {Math.round(scale * 100)}%
            </span>
            <QButton
              variant="ghost"
              size="xs"
              icon={<ZoomIn size={14} />}
              ariaLabel={t('canvas.zoomIn')}
              onClick={() => setScale((s) => Math.min(2.2, Number((s + 0.15).toFixed(2))))}
            />
            <QButton
              variant="secondary"
              size="xs"
              icon={<FileEdit size={13} />}
              testId="btn-edit-from-spread"
              onClick={() => void jumpToPageChapter(activePageForEdit)}
            >
              {t('canvas.editChapterFromPage')}
            </QButton>
          </div>
        </div>

        <div className={styles.canvasStage} data-testid="spread-stage">
          <div className={styles.spreadContainer}>
            {leftPage !== null ? (
              <div
                className={`${styles.paperSlot} ${styles.paperSlotLeft}`}
                data-testid={`spread-page-${leftPage}`}
                onClick={() => void jumpToPageChapter(leftPage)}
                title={t('canvas.editChapterFromPage')}
              >
                <PdfPageCanvas doc={doc} pageNumber={leftPage} scale={scale} />
                <div className={styles.pageCaption}>
                  <QBadge tone="neutral">{t('canvas.pageNum', { page: leftPage })}</QBadge>
                  {blankVersoSet.has(leftPage) && (
                    <QBadge tone="warn">{t('canvas.blankVerso')}</QBadge>
                  )}
                </div>
              </div>
            ) : (
              <div
                className={styles.paperPlaceholder}
                style={{ width: Math.round(419 * scale), height: Math.round(595 * scale) }}
              >
                {pageDir === 'ltr' ? 'Inside cover' : ''}
              </div>
            )}

            {rightPage !== null ? (
              <div
                className={`${styles.paperSlot} ${styles.paperSlotRight}`}
                data-testid={`spread-page-${rightPage}`}
                onClick={() => void jumpToPageChapter(rightPage)}
                title={t('canvas.editChapterFromPage')}
              >
                <PdfPageCanvas doc={doc} pageNumber={rightPage} scale={scale} />
                <div className={styles.pageCaption}>
                  <QBadge tone="neutral">{t('canvas.pageNum', { page: rightPage })}</QBadge>
                  {blankVersoSet.has(rightPage) && (
                    <QBadge tone="warn">{t('canvas.blankVerso')}</QBadge>
                  )}
                </div>
              </div>
            ) : (
              <div
                className={styles.paperPlaceholder}
                style={{ width: Math.round(419 * scale), height: Math.round(595 * scale) }}
              >
                {pageDir === 'rtl' ? 'Inside cover' : ''}
              </div>
            )}
          </div>
        </div>
      </>
    );
  }

  // Instant Typst SVG Chapter Preview (before full-book compile)
  return (
    <>
      <div className={styles.canvasToolbar} data-testid="preview-toolbar">
        <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
          <QBadge tone="accent">{t('canvas.spreadModePreview')}</QBadge>
          {chapterPreview && (
            <span style={{ fontSize: 'var(--q-text-xs)', color: 'var(--q-ink-secondary)' }}>
              {chapterPreview.title} ({chapterPreview.rendered_pages}/{chapterPreview.total_chapter_pages} pp)
            </span>
          )}
        </div>
      </div>

      <div className={styles.canvasStage} data-testid="svg-preview-stage">
        <div className={styles.banner} style={{ maxWidth: 680, width: '100%' }}>
          <span>{t('canvas.compilePrompt')}</span>
          <QButton
            variant="primary"
            size="xs"
            icon={<Play size={13} />}
            disabled={compileState === 'compiling'}
            testId="canvas-compile-btn"
            ariaLabel="Compile Active Volume"
            onClick={compileActiveVolume}
          >
            {compileState === 'compiling' ? t('typeset.compiling') : t('typeset.compileBook')}
          </QButton>
        </div>

        {chapterPreview?.svgs && chapterPreview.svgs.length > 0 && (
          <div className={styles.svgPreviewGrid}>
            {chapterPreview.svgs.map((svg, idx) => (
              <div
                key={idx}
                className={styles.svgPageFrame}
                style={{ width: 340 }}
                data-testid={`preview-svg-page-${idx + 1}`}
                dangerouslySetInnerHTML={{ __html: svg }}
              />
            ))}
          </div>
        )}
      </div>
    </>
  );
}
