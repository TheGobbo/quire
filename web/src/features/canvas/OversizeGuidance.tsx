import { Split, TriangleAlert, X } from '@/ui/icons';
import { MEMORY_PROFILE_LIMITS, parseOversizeError } from '@/client/humanizeError';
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

/**
 * Floating card in the canvas corner shown whenever the active physical volume is too large for
 * one compile: it explains the limit in bindery terms and offers the split actions directly.
 * Dismissing it leaves a status-bar chip that brings it back.
 */
export function OversizeGuidance() {
  const { t, formatNumber } = useI18n();
  const {
    activeVolumeId,
    openAutoSplit,
    setExplicitSplitsOpen,
    setSettingsOpen,
    dismissedOversize,
    setDismissedOversize,
  } = useStudio();
  const info = useOversizeInfo();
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
      <div className={styles.guidanceHead}>
        <span className={styles.guidanceIcon} aria-hidden="true">
          <TriangleAlert />
        </span>
        <h2 className={styles.guidanceTitle} id="oversize-guidance-title">
          {t('oversize.title', { id: activeVolumeId })}
        </h2>
        <QButton
          variant="ghost"
          size="xs"
          icon={<X />}
          ariaLabel={t('oversize.dismiss')}
          title={t('oversize.dismiss')}
          testId="oversize-dismiss"
          onClick={() => setDismissedOversize(info.key)}
        />
      </div>
      <p className={styles.guidanceSummary}>
        {wordsBound
          ? t('oversize.summaryWords', {
              words: formatNumber(words, 0),
              maxWords: formatNumber(maxWords, 0),
              pct: Math.round(ratio * 100),
              count,
            })
          : t('oversize.summary', {
              pages: formatNumber(pages, 0),
              maxPages: formatNumber(maxPages, 0),
              pct: Math.round(ratio * 100),
              count,
            })}
      </p>
      <span className={styles.meterTrack} aria-hidden="true">
        <span className={styles.meterFill} style={{ width: `${fillPct}%` }} />
        <span className={styles.meterLimit} style={{ insetInlineStart: `${limitPct}%` }} />
      </span>
      <div className={styles.guidanceActions}>
        <QButton
          variant="primary"
          size="sm"
          icon={<Split />}
          testId="oversize-auto-split"
          onClick={() => openAutoSplit(perVolume)}
        >
          {t('oversize.autoSplit')}
        </QButton>
        <button
          type="button"
          className={styles.textLink}
          data-testid="oversize-edit-splits"
          onClick={() => setExplicitSplitsOpen(true)}
        >
          {t('oversize.editSplits')}
        </button>
        <button
          type="button"
          className={styles.textLink}
          data-testid="oversize-open-settings"
          onClick={() => setSettingsOpen(true)}
        >
          {t('oversize.raiseLimit')}
        </button>
      </div>
    </section>
  );
}
