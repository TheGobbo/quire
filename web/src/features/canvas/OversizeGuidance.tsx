import { Split, TriangleAlert, X } from '@/ui/icons';
import { MEMORY_PROFILE_LIMITS, parseOversizeError } from '@/client/humanizeError';
import { buildSheetModel } from '@/features/ribbon/imposeModel';
import { useI18n } from '@/i18n';
import { useStudio } from '@/state/studioStore';
import { QButton } from '@/ui';
import styles from '@/components/studio.module.css';

/** Comfortable hand-binding target used to suggest how many volumes to split into. */
const COMFORTABLE_VOLUME_PAGES = 480;
/** The size meter spans 0–150% of the single-volume limit. */
const METER_SPAN = 1.5;

export interface OversizeInfo {
  key: string;
  words: number;
  pages: number;
  maxWords: number;
  maxPages: number;
}

/** Size check for the active physical volume against the single-compile limits. */
export function useOversizeInfo(): OversizeInfo | null {
  const { structure, activeVolumeId, lastError, memoryProfile, maxCompilePagesOverride } =
    useStudio();
  if (structure?.source_kind === 'pdf') return null;
  if (maxCompilePagesOverride === 0) return null;
  const vol = structure?.volumes.find((v) => v.volume_id === activeVolumeId);
  const fromError = lastError ? parseOversizeError(lastError) : null;
  const errorForVol = fromError && fromError.volumeId === activeVolumeId ? fromError : null;
  const limits = MEMORY_PROFILE_LIMITS[memoryProfile];
  const overridePages =
    maxCompilePagesOverride !== null && maxCompilePagesOverride > 0
      ? Math.max(100, maxCompilePagesOverride)
      : null;
  // Ignore an older oversize error if the user has since raised the limit above its threshold.
  const errorStillApplies =
    errorForVol !== null &&
    (overridePages === null || errorForVol.maxPages >= overridePages);
  const activeError = errorStillApplies ? errorForVol : null;
  const maxPages = activeError?.maxPages ?? overridePages ?? limits.maxPages;
  const maxWords =
    activeError?.maxWords ??
    (overridePages !== null ? Math.max(limits.maxWords, overridePages * 350) : limits.maxWords);
  const words = vol?.word_count ?? activeError?.words ?? 0;
  const pages = vol?.estimated_pages ?? activeError?.estimatedPages ?? 0;
  const oversize = Boolean(activeError) || words > maxWords || pages > maxPages;
  if (!structure || !oversize) return null;
  return { key: `${activeVolumeId}:${words}:${maxPages}`, words, pages, maxWords, maxPages };
}

export interface SourceTurnSuggestion {
  key: string;
  /** Placement scale of the pages as they are, and turned 90°. */
  scale: number;
  turnedScale: number;
}

/**
 * An imported PDF whose pages lie across the sheet cell (landscape pages on portrait cells, or the
 * reverse) and shrink to fit, where a 90° source rotation would print them larger.
 */
export function useSourceTurnSuggestion(): SourceTurnSuggestion | null {
  const { structure, activeVolumeId, volumeSettings } = useStudio();
  const pdf = structure?.source_kind === 'pdf' ? structure.pdf_source : null;
  const imp = volumeSettings?.imposition;
  if (!pdf || !imp || (imp.source_rotation ?? 'none') !== 'none') return null;
  const query = {
    isBack: false,
    sheetInSig: 0,
    sheetsInSig: 1,
    maxSheetsInSig: 1,
    sigIndex: 0,
    numSigs: 1,
    sourcePage: { w: pdf.page_width_mm, h: pdf.page_height_mm },
  };
  const now = buildSheetModel(imp, query);
  const turned = buildSheetModel({ ...imp, source_rotation: 'cw90' }, query);
  const pageLandscape = pdf.page_width_mm > pdf.page_height_mm;
  const cellLandscape = now.cellW - now.margin > now.cellH - now.margin;
  if (pageLandscape === cellLandscape || now.scale >= 0.999 || turned.scale <= now.scale + 0.005) {
    return null;
  }
  return {
    key: `turn:${activeVolumeId}:${pdf.page_width_mm}x${pdf.page_height_mm}:${imp.format}:${imp.sheet_width_mm}x${imp.sheet_height_mm}`,
    scale: now.scale,
    turnedScale: turned.scale,
  };
}

/** One-line offer to turn an imported PDF's pages 90° so they print larger. */
function SourceTurnGuidance() {
  const { t } = useI18n();
  const { updateImposition, dismissedOversize, setDismissedOversize, canvasView } = useStudio();
  const turn = useSourceTurnSuggestion();
  // The Sheets view folds this offer into its own scale-down banner.
  if (!turn || canvasView === 'imposed' || dismissedOversize === turn.key) return null;
  return (
    <div className={`${styles.banner} ${styles.inlineBanner}`} role="status" data-testid="source-turn-guidance">
      <span>{t('oversize.turnSummary', { pct: Math.round(Math.min(1, turn.turnedScale) * 100) })}</span>
      <div className={styles.ribbonRow}>
        <QButton
          variant="secondary"
          size="xs"
          testId="btn-rotate-source-pages"
          onClick={() => void updateImposition({ source_rotation: 'cw90' })}
        >
          {t('oversize.turnPages')}
        </QButton>
        <QButton
          variant="ghost"
          size="xs"
          icon={<X size={13} />}
          ariaLabel={t('oversize.dismiss')}
          testId="source-turn-dismiss"
          onClick={() => setDismissedOversize(turn.key)}
        />
      </div>
    </div>
  );
}

/**
 * One-band banner at the top of the canvas (in normal flow, stacking with the other canvas
 * banners) shown whenever the active physical book is too large for one compile: how far over
 * the limit it is, how many books to split into, and the split actions. The exact counts live in
 * the hover tip. Dismissing it leaves a status-bar chip that brings it back.
 */
export function OversizeGuidance() {
  const { t, formatNumber } = useI18n();
  const {
    structure,
    activeVolumeId,
    openAutoSplit,
    setExplicitSplitsOpen,
    setSettingsOpen,
    dismissedOversize,
    setDismissedOversize,
  } = useStudio();
  const info = useOversizeInfo();
  // A PDF is never too thick to compile (`useOversizeInfo` skips it); its guidance is the page turn.
  if (structure?.source_kind === 'pdf') return <SourceTurnGuidance />;
  if (!info || dismissedOversize === info.key) return null;
  const { words, pages, maxWords, maxPages } = info;

  const wordRatio = words / maxWords;
  const pageRatio = pages / maxPages;
  const wordsBound = wordRatio > pageRatio && words > maxWords;
  const ratio = Math.max(wordRatio, pageRatio);
  const count = Math.max(
    2,
    Math.ceil(pages / COMFORTABLE_VOLUME_PAGES),
    wordsBound ? Math.ceil(words / Math.max(1, maxWords * 0.85)) : 2,
  );
  const perVolume = Math.ceil(pages / count);
  const fillPct = Math.min(1, ratio / METER_SPAN) * 100;
  const limitPct = 100 / METER_SPAN;

  return (
    <section
      className={styles.guidance}
      role="alert"
      aria-labelledby="oversize-guidance-title"
      data-testid="oversize-guidance"
    >
      <div
        className={styles.guidanceInfo}
        data-q-tip={t('oversize.tip', {
          pages: formatNumber(pages, 0),
          words: formatNumber(words, 0),
          maxPages: formatNumber(maxPages, 0),
          maxWords: formatNumber(maxWords, 0),
        })}
      >
        <span className={styles.guidanceIcon} aria-hidden="true">
          <TriangleAlert />
        </span>
        <h2 className={styles.guidanceTitle} id="oversize-guidance-title">
          {t('oversize.title', { id: activeVolumeId, pct: Math.round(ratio * 100), count })}
        </h2>
        <span className={styles.meterTrack} aria-hidden="true">
          <span className={styles.meterFill} style={{ width: `${fillPct}%` }} />
          <span className={styles.meterLimit} style={{ insetInlineStart: `${limitPct}%` }} />
        </span>
      </div>
      <div className={styles.guidanceActions}>
        <QButton
          variant="primary"
          size="xs"
          icon={<Split />}
          title={t('oversize.autoSplitTip', { pages: formatNumber(perVolume, 0) })}
          testId="oversize-auto-split"
          onClick={() => openAutoSplit(perVolume)}
        >
          {t('oversize.autoSplit')}
        </QButton>
        <QButton
          variant="ghost"
          size="xs"
          title={t('oversize.editSplitsTip')}
          testId="oversize-edit-splits"
          onClick={() => setExplicitSplitsOpen(true)}
        >
          {t('oversize.editSplits')}
        </QButton>
        <QButton
          variant="ghost"
          size="xs"
          title={t('oversize.raiseLimitTip')}
          testId="oversize-open-settings"
          onClick={() => setSettingsOpen(true)}
        >
          {t('oversize.raiseLimit')}
        </QButton>
        <QButton
          variant="ghost"
          size="xs"
          icon={<X size={13} />}
          ariaLabel={t('oversize.dismiss')}
          title={t('oversize.dismiss')}
          testId="oversize-dismiss"
          onClick={() => setDismissedOversize(info.key)}
        />
      </div>
    </section>
  );
}
