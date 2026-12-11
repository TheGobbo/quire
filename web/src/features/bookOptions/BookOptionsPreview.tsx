import { useEffect, useId, useMemo, useState } from 'react';
import type {
  ChapterLabelWord,
  ContractBounds,
  LayoutSpec,
  TitlePageLines,
  TocConfig,
  TocPreviewEntry,
} from '@/client/types';
import optStyles from '@/features/ribbon/OptionsDialog.module.css';
import {
  HitArea,
  PAPER,
  PAPER_ACCENT,
  PAPER_RULE,
  STAGE_W,
} from '@/features/imposeOptions/imposePreviewStage';
import { useAssetObjectUrl } from '@/features/useAssetObjectUrl';
import { useI18n } from '@/i18n';
import { isPreviewLinkActive, matchesMedia, QButton, QPreviewStage, useMediaQuery } from '@/ui';
import { BookOpen, ChevronDown, ChevronUp, FileText, StackedPages } from '@/ui/icons';
import { layoutBodyView } from './bodySpreadPreview';
import {
  type BookPreviewLink,
  type BookPreviewTab,
  cutText,
  viewForBookLink,
} from './bookOptionsModel';
import { layoutChapterView } from './chapterPreview';
import { PagesPreview } from './PagesPreview';
import { offViewForLink, type PreviewViewModel } from './previewLinkParts';
import { PreviewMarks } from './PreviewMarks';
import { buildSpreadContext } from './previewPage';
import { labelWordFor, measurePreviewText } from './previewType';
import styles from './BookOptions.module.css';

const STAGE_PAD = 8;

/** Width and height ratio of an image asset once it loads, or `null` before. */
function useImageAspect(url: string | null): number | null {
  const [meta, setMeta] = useState<{ url: string; ratio: number } | null>(null);
  useEffect(() => {
    if (!url) return;
    let cancelled = false;
    const img = new Image();
    img.onload = () => {
      if (!cancelled && img.naturalWidth > 0 && img.naturalHeight > 0) {
        setMeta({ url, ratio: img.naturalWidth / img.naturalHeight });
      }
    };
    img.src = url;
    return () => {
      cancelled = true;
    };
  }, [url]);
  return meta && meta.url === url ? meta.ratio : null;
}

/** Re-renders once web fonts finish loading so measured type uses the preview serif. */
function useFontsReady(): number {
  const [tick, setTick] = useState(0);
  useEffect(() => {
    let cancelled = false;
    void document.fonts?.ready.then(() => {
      if (!cancelled) setTick((n) => n + 1);
    });
    return () => {
      cancelled = true;
    };
  }, []);
  return tick;
}

export interface BookOptionsPreviewProps {
  layout: LayoutSpec;
  toc: TocConfig;
  tocPreview: readonly TocPreviewEntry[];
  bounds: ContractBounds['layout'];
  effectiveChapterBreakSpaceMm: number;
  /** Words the label line prints around its numeral in the book's language, from core. */
  defaultChapterLabel: ChapterLabelWord;
  titlePageLines: TitlePageLines | null;
  pending: boolean;
  mode: BookPreviewTab;
  onModeChange: (mode: BookPreviewTab) => void;
  linked: BookPreviewLink | null;
  hoverLink: BookPreviewLink | null;
  stageHandlers: React.HTMLAttributes<HTMLDivElement>;
}

/**
 * Live flat-paper Book Options preview (`QPreviewStage`) with `Chapter`, `Body Spread`, and
 * `Pages` views. Real type shows wherever a setting styles it; hovering a control rings or
 * measures the parts it changes without recoloring printed ink.
 */
export function BookOptionsPreview({
  layout,
  toc,
  tocPreview,
  bounds,
  effectiveChapterBreakSpaceMm,
  defaultChapterLabel,
  titlePageLines,
  pending,
  mode,
  onModeChange,
  linked,
  hoverLink,
  stageHandlers,
}: BookOptionsPreviewProps) {
  const { t } = useI18n();
  const uid = `bo${useId().replace(/:/g, '')}`;
  const narrowPreview = useMediaQuery('(max-width: 900px)');
  const phone = useMediaQuery('(max-width: 519px)');
  const [collapsed, setCollapsed] = useState(() => matchesMedia('(max-height: 500px)'));
  const isCollapsed = narrowPreview && collapsed;
  const fontsTick = useFontsReady();

  const sceneArtUrl = useAssetObjectUrl(layout.scene_break_asset ?? null, 'ornaments');
  const headingArtUrl = useAssetObjectUrl(layout.chapter_heading_ornament_asset ?? null, 'ornaments');
  const sceneAspect = useImageAspect(sceneArtUrl);
  const headingAspect = useImageAspect(headingArtUrl);

  const accent = layout.accent_color ?? null;
  const inkTargets = layout.accent_targets;

  const texts = useMemo(() => {
    const chapter = tocPreview.find((e) => !e.is_divider && !e.added_page_id);
    const part = tocPreview.find((e) => e.is_divider);
    const bookTitle = titlePageLines?.title?.trim() || t('bookOpt.previewBookTitle');
    return {
      bookTitle,
      versoHead: titlePageLines?.author?.trim() || bookTitle,
      chapterTitle: cutText(chapter?.title || t('bookOpt.previewChapterHeading'), 60),
      partTitle: part ? cutText(part.title, 40) : null,
      labelWord: labelWordFor(layout.chapter_label_text, defaultChapterLabel),
      sampleWords: t('bookOpt.previewSampleText').split(/\s+/).filter(Boolean),
    };
  }, [tocPreview, titlePageLines, layout.chapter_label_text, defaultChapterLabel, t]);

  const ctx = useMemo(
    () => buildSpreadContext(layout, bounds, measurePreviewText, texts),
    // `fontsTick` re-measures once the preview serif has loaded.
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [layout, bounds, texts, fontsTick],
  );
  const chapterModel = useMemo<PreviewViewModel>(
    () =>
      layoutChapterView(
        ctx,
        effectiveChapterBreakSpaceMm,
        { aspect: headingAspect },
        t('bookOpt.previewBlankVerso'),
      ),
    [ctx, effectiveChapterBreakSpaceMm, headingAspect, t],
  );
  const bodyModel = useMemo<PreviewViewModel>(
    () => layoutBodyView(ctx, { aspect: sceneAspect }),
    [ctx, sceneAspect],
  );

  const { tw, th } = ctx;
  const s = (STAGE_W - 2 * STAGE_PAD) / (2 * tw);
  const viewH = th * s + 2 * STAGE_PAD;
  const X = (mm: number) => STAGE_PAD + mm * s;

  // On a phone, a recto opener with a blank verso frames the opener page alone so its type
  // stays legible.
  const zoomOpener = phone && mode === 'chapter' && layout.chapter_start === 'recto';
  const zoomBox = { x: X(ctx.recto.pageX) - 4, y: STAGE_PAD - 4, w: tw * s + 8, h: th * s + 8 };
  const viewBox = zoomOpener
    ? `${zoomBox.x} ${zoomBox.y} ${zoomBox.w} ${zoomBox.h}`
    : `0 0 ${STAGE_W} ${viewH}`;

  const model = mode === 'chapter' ? chapterModel : mode === 'body' ? bodyModel : null;

  // Outline the other view's tab while a hovered control changes only parts that view draws.
  const offViewLinkedTab = useMemo<BookPreviewTab | null>(() => {
    if (!hoverLink) return null;
    const owner = viewForBookLink(hoverLink, mode, toc.enabled);
    if (owner === 'pages' || mode === 'pages') return owner && owner !== mode ? owner : null;
    const other = mode === 'chapter' ? 'body' : 'chapter';
    return offViewForLink<BookPreviewTab>(
      hoverLink,
      { view: mode, model: mode === 'chapter' ? chapterModel : bodyModel },
      { view: other, model: other === 'chapter' ? chapterModel : bodyModel },
      inkTargets,
    );
  }, [hoverLink, mode, toc.enabled, chapterModel, bodyModel, inkTargets]);

  const tocHasEstimates = tocPreview.length === 0 || tocPreview.some((e) => !e.exact);
  const notToScaleTip = tocHasEstimates
    ? `${t('bookOpt.previewSchematicTip')} ${t('bookOpt.previewEstimatedTip')}`
    : t('bookOpt.previewSchematicTip');

  const notToScaleChip = (
    <span
      className={styles.notToScaleChip}
      role="note"
      tabIndex={0}
      data-q-tip={notToScaleTip}
      data-testid="book-options-preview-fidelity"
    >
      {t('impose.preview.notToScale')}
    </span>
  );

  const noteText = {
    openerFull: t('bookOpt.previewNoteOpenerFull'),
    titleWide: t('bookOpt.previewNoteTitleWide'),
    headWide: t('bookOpt.previewNoteHeadWide'),
  } as const;
  const notes = model?.notes ?? [];
  const bindingLinked = isPreviewLinkActive(linked, 'binding');

  return (
    <QPreviewStage<BookPreviewTab>
      className={optStyles.bookOptPreviewPane}
      stageClassName={styles.bookOptPreviewStage}
      testId="book-options-preview"
      stageTestId="book-options-preview-stage"
      pending={pending}
      pendingLabel={t('status.updating')}
      collapsed={isCollapsed}
      cornerExtra={narrowPreview ? notToScaleChip : undefined}
      reasonSlot={
        notes.length > 0 ? (
          <div className={styles.previewNotes} data-testid="book-preview-notes">
            {notes.map((key) => (
              <span
                key={key}
                className={optStyles.bookOptNote}
                role="note"
                tabIndex={0}
                data-q-tip={t('bookOpt.previewNoteTip')}
                data-testid={`book-preview-note-${key}`}
              >
                {noteText[key]}
              </span>
            ))}
          </div>
        ) : undefined
      }
      stageProps={{
        ...stageHandlers,
        'data-active-link': linked ?? undefined,
      } as React.HTMLAttributes<HTMLDivElement>}
      viewSwitch={{
        value: mode,
        onChange: onModeChange,
        ariaLabel: t('bookOpt.previewModeAria'),
        testId: 'book-preview-mode',
        linkedValue: offViewLinkedTab,
        options: [
          {
            value: 'chapter',
            label: t('bookOpt.previewChapter'),
            icon: <FileText size={15} />,
            testId: 'book-preview-chapter',
          },
          {
            value: 'body',
            label: t('bookOpt.previewBody'),
            icon: <BookOpen size={15} />,
            testId: 'book-preview-body',
          },
          {
            value: 'pages',
            label: t('bookOpt.previewPages'),
            icon: <StackedPages size={15} />,
            testId: 'book-preview-toc',
          },
        ],
      }}
      headerEnd={
        <>
          {!narrowPreview && notToScaleChip}
          {narrowPreview && (
            <QButton
              variant="ghost"
              size="xs"
              icon={isCollapsed ? <ChevronDown size={14} /> : <ChevronUp size={14} />}
              ariaLabel={isCollapsed ? t('bookOpt.showPreview') : t('bookOpt.hidePreview')}
              title={isCollapsed ? t('bookOpt.showPreview') : t('bookOpt.hidePreview')}
              pressed={!isCollapsed}
              testId="btn-toggle-options-preview"
              className={optStyles.bookOptPreviewToggle}
              onClick={() => setCollapsed((v) => !v)}
            />
          )}
        </>
      }
    >
      <svg
        viewBox={viewBox}
        className={styles.previewSvg}
        role="img"
        aria-label={t('bookOpt.previewLabel')}
        data-testid="book-options-preview-svg"
        data-mode={mode}
        data-zoom={zoomOpener ? 'opener' : undefined}
      >
        {zoomOpener && (
          <defs>
            <clipPath id={`${uid}-zoom`}>
              <rect x={zoomBox.x} y={zoomBox.y} width={zoomBox.w} height={zoomBox.h} />
            </clipPath>
          </defs>
        )}
        {model ? (
          <g clipPath={zoomOpener ? `url(#${uid}-zoom)` : undefined}>
            {/* Flat paper surface and fold */}
            <g data-link="binding">
              <rect
                x={STAGE_PAD}
                y={STAGE_PAD}
                width={2 * tw * s}
                height={th * s}
                rx={2}
                fill={PAPER}
                stroke={PAPER_RULE}
                strokeWidth={1.1}
              />
              <line
                x1={X(tw)}
                y1={STAGE_PAD - 4}
                x2={X(tw)}
                y2={STAGE_PAD + th * s + 4}
                stroke={PAPER_ACCENT}
                strokeWidth={bindingLinked ? 1.8 : 1.1}
                strokeDasharray="4 2.5"
                aria-hidden="true"
              />
              <HitArea r={{ x: X(tw) - 7, y: STAGE_PAD, w: 14, h: th * s }} band={6} inside />
            </g>
            <PreviewMarks
              model={model}
              map={{ s, pad: STAGE_PAD }}
              linked={linked}
              accent={accent}
              inkTargets={inkTargets}
              artUrls={{ heading: headingArtUrl, scene: sceneArtUrl }}
              uid={uid}
            />
          </g>
        ) : (
          <PagesPreview
            layout={layout}
            toc={toc}
            tocPreview={tocPreview}
            titlePageLines={titlePageLines}
            linked={linked}
            viewH={viewH}
          />
        )}
      </svg>
    </QPreviewStage>
  );
}
