import { useMemo } from 'react';
import { formatByteLimit, formatByteSize } from '@/client/humanizeError';
import type {
  AssetBatchRow,
  AssetBatchRowStatus,
  ContractBounds,
  DpiSeverity,
} from '@/client/types';
import { useAssetObjectUrl } from '@/features/useAssetObjectUrl';
import { type Translate, useI18n } from '@/i18n';
import { QBadge, QButton, QCheckbox, QDialog, QFilename, filenameEdges, QWindowedList, useDelayedPending, useMediaQuery } from '@/ui';
import { Download } from '@/ui/icons';
import { illustrationThumbnail } from './IllustrationsRail';
import { imageDpiBadge } from './IllustrationsResolution';
import type { ReplaceAllBatch } from './useReplaceAllBatch';
import { useReplacementSelection } from './useReplacementSelection';
import styles from './Illustrations.module.css';

export interface ReplaceAllDialogProps {
  batch: ReplaceAllBatch;
  bounds: ContractBounds | undefined;
  onDownloadAll: () => void;
}

function reviewBadge(
  dpi: number | null | undefined,
  severity: DpiSeverity | null | undefined,
  t: Translate,
) {
  // Each printed side carries its own severity, including vector and failed decodes.
  if (severity == null) return null;
  const unreadable = dpi == null && severity === 'critical';
  const badge = imageDpiBadge(
    { effectiveDpi: dpi ?? null, severity },
    {
      isSvg: dpi == null && severity === 'ok',
      isUnreadable: unreadable,
      isHidden: false,
      oversized: false,
    },
    t,
  );
  return { unreadable, label: <QBadge tone={badge.tone}>{badge.text}</QBadge> };
}

function targetName(row: AssetBatchRow) {
  if (row.review_target && row.matched_asset_id) return row.matched_asset_id;
  return row.matched_export_name || row.matched_asset_id || '';
}

function RowThumb({ assetId, unreadable }: { assetId?: string | null; unreadable: boolean }) {
  const url = useAssetObjectUrl(unreadable ? null : assetId ?? null);
  return (
    <span className={styles.raThumb}>
      {illustrationThumbnail(unreadable, url)}
    </span>
  );
}

export function ReplaceAllDialog({ batch, bounds, onDownloadAll }: ReplaceAllDialogProps) {
  const { report, busy, close } = batch;
  const { t, tp, formatNumber } = useI18n();
  const isCoarse = useMediaQuery('(pointer: coarse)');
  const compact = useMediaQuery('(max-width: 880px)');
  const selection = useReplacementSelection(batch);
  const showChecking = useDelayedPending(selection.checking);
  const { selectedIds, overLimitBytes } = selection;

  const labels = useMemo(() => filenameEdges(report?.rows.map((row) => row.filename) ?? []), [report]);
  const targets = useMemo(() => filenameEdges(report?.rows.map(targetName) ?? []), [report]);
  const rowsWithOverflow = useMemo(() => {
    if (!report) return [];
    const list: Array<AssetBatchRow | { kind: 'more'; count: number }> = [...report.rows];
    if (report.unmatched_omitted > 0) {
      list.push({ kind: 'more', count: report.unmatched_omitted });
    }
    return list;
  }, [report]);

  const maxAssetBytes = bounds?.image.max_asset_bytes;

  const statusMeta = (
    status: AssetBatchRowStatus,
    maxPixels?: number,
  ): { label: string; tone: 'accent' | 'neutral' | 'warn' | 'danger'; tip?: string } => {
    switch (status) {
      case 'matched':
        return { label: t('images.replace'), tone: 'accent' };
      case 'unchanged':
        return { label: t('images.statusUnchanged'), tone: 'neutral' };
      case 'too_large':
        return {
          label: t('images.statusTooLarge'),
          tone: 'danger',
          tip: maxPixels !== undefined
            ? t('errors.imagePixelLimit', { max: maxPixels / 1_000_000 })
            : maxAssetBytes !== undefined
              ? t('errors.imageTooLarge', { size: formatByteLimit(maxAssetBytes, t) })
              : undefined,
        };
      case 'unreadable':
        return {
          label: t('images.unreadable'),
          tone: 'danger',
          tip: t('errors.invalidImage'),
        };
      case 'ambiguous':
        return {
          label: t('images.statusAmbiguous'),
          tone: 'warn',
          tip: t('images.statusAmbiguousTip'),
        };
      case 'unmatched':
        return {
          label: t('images.statusNoMatch'),
          tone: 'warn',
          tip: t('images.statusNoMatchTip'),
        };
    }
  };

  const summaryCounts: Array<{ status: AssetBatchRowStatus; count: number }> = report
    ? [
        { status: 'matched' as const, count: report.matched_count },
        { status: 'unchanged' as const, count: report.unchanged_count },
        { status: 'too_large' as const, count: report.too_large_count },
        { status: 'unreadable' as const, count: report.unreadable_count },
        { status: 'ambiguous' as const, count: report.ambiguous_count },
        { status: 'unmatched' as const, count: report.unmatched_count },
      ].filter((e) => e.count > 0)
    : [];

  const selectedCount = selectedIds.size;
  const applyDisabled = busy || !selection.canApply;
  const rowHeight = compact ? 80 : isCoarse ? 40 : 36;

  return (
    <QDialog
      confirm
      open={report !== null}
      dismissDisabled={busy}
      onOpenChange={(next) => {
        if (!next && !busy) close();
      }}
      title={
        report
          ? `${t('images.replaceAll')} (${tp('images.replaceAllFiles', report.total_files)})`
          : t('images.replaceAll')
      }
      size="lg"
      testId="images-replace-all-dialog"
      footer={
        <div className={styles.dialogFooterSpread}>
          <QButton
            variant="ghost"
            size="sm"
            icon={<Download size={14} />}
            disabled={busy}
            ariaLabel={t('images.downloadAll')}
            title={t('images.downloadAllTip')}
            testId="replace-all-download-zip"
            onClick={onDownloadAll}
          >
            {compact ? undefined : t('images.downloadAll')}
          </QButton>
          <div className={styles.footerEndGroup}>
            <QButton
              variant="secondary"
              size="sm"
              disabled={busy}
              testId="replace-all-cancel"
              dialogDismiss
              onClick={close}
            >
              {t('common.cancel')}
            </QButton>
            <QButton
              variant="primary"
              size="sm"
              busy={busy || showChecking}
              disabled={applyDisabled}
              title={t('images.replaceAllApplyTip')}
              testId="replace-all-apply"
              onClick={() => void batch.apply(Array.from(selectedIds))}
            >
              {tp('images.replaceAllApply', selectedCount)}
            </QButton>
          </div>
        </div>
      }
    >
      {report && (
        <div className={styles.raBody} data-compact={compact || undefined} aria-busy={busy || selection.checking || undefined}>
          {/* Fixed-height source ZIP subtitle slot */}
          <p
            className={styles.raZipDesc}
            data-testid="replace-all-source-zip"
            style={{ visibility: report.source_zip_name ? 'visible' : 'hidden' }}
          >
            {report.source_zip_name ? <QFilename name={report.source_zip_name} fixed focusable /> : '\u00a0'}
          </p>

          {/* Summary badges + over-limit / no-match note */}
          <div className={styles.raSummaryRow} data-testid="replace-all-summary">
            <div className={styles.raSummaryBadges}>
              {summaryCounts.map(({ status, count }) => {
                const meta = statusMeta(status);
                return (
                  <QBadge key={status} tone={meta.tone}>
                    {t('common.colonPair', {
                      a: meta.label,
                      b: formatNumber(count, 0),
                    })}
                  </QBadge>
                );
              })}
            </div>
            <div className={styles.raSummaryNote} role="status">
              {selection.failure ? (
                <>
                  <span className={styles.raError}>{selection.failure}</span>
                  <QButton size="sm" disabled={busy} onClick={batch.refresh}>
                    {t('common.refresh')}
                  </QButton>
                </>
              ) : overLimitBytes > 0 ? (
                <span
                  className={`${styles.compactNote} ${styles.compactNoteError}`}
                  role="note"
                  tabIndex={0}
                  data-q-tip={t('images.replaceAllOverCapTip')}
                  data-testid="replace-all-over-limit"
                >
                  {t('images.replaceAllOverCap', { size: t('common.sizeBytes', { size: formatNumber(overLimitBytes, 0) }) })}
                </span>
              ) : report.matched_count === 0 && report.unchanged_count === 0 ? (
                <span
                  className={styles.compactNote}
                  role="note"
                  tabIndex={0}
                  data-q-tip={t('images.statusNoMatchTip')}
                  data-testid="replace-all-no-matches"
                >
                  {t('images.replaceAllNone')}
                </span>
              ) : batch.refreshed ? t('images.replaceAllRefreshed')
                : report.rows.some((row) => row.review_target && !selectedIds.has(row.matched_asset_id!))
                  ? t('images.reviewTargetTip') : null}
            </div>
          </div>

          {/* Review grid: fixed header outside QWindowedList */}
          <div
            className={styles.raGridWrap}
            role="grid"
            aria-label={t('images.replaceAll')}
          >
            <div className={`${styles.raRow} ${styles.raHeadRow}`} role="row">
              <span role="columnheader" className={styles.raPick}>
                {report.matched_count > 0 && (
                  <QCheckbox
                    hideLabel={!compact}
                    label={t('images.selectMatches')}
                    title={t('images.selectMatches')}
                    checked={selection.all}
                    indeterminate={selectedCount > 0 && !selection.all}
                    disabled={busy}
                    testId="replace-all-select-matches"
                    onChange={selection.setAll}
                  />
                )}
              </span>
              <span aria-hidden="true" />
              <span role="columnheader">{t('images.colFile')}</span>
              <span aria-hidden="true" />
              <span role="columnheader">{t('images.colIllustration')}</span>
              <span role="columnheader">{t('images.colStatus')}</span>
              <span role="columnheader">{t('images.colPixels')}</span>
              <span role="columnheader">{t('images.colDpi')}</span>
              <span role="columnheader" className={styles.raRightCol}>
                {t('images.colSize')}
              </span>
            </div>

            <QWindowedList
              items={rowsWithOverflow}
              rowHeight={rowHeight}
              initialHeight={380}
              className={styles.raList}
              testId="replace-all-rows"
              itemKey={(entry, idx) =>
                'kind' in entry ? `more-${idx}` : `row-${entry.index}`
              }
              renderItem={(entry) => {
                if ('kind' in entry) {
                  return (
                    <div
                      className={styles.raMoreRow}
                      role="row"
                      style={{ height: rowHeight }}
                      data-testid="replace-all-more-row"
                    >
                      {tp('images.replaceAllMore', entry.count)}
                    </div>
                  );
                }
                const isMatched = entry.status === 'matched' && Boolean(entry.matched_asset_id);
                const checked = isMatched && selectedIds.has(entry.matched_asset_id!);
                const hasDecoded = entry.status === 'matched' || entry.status === 'unchanged';
                const dpi = selection.dpiOf(entry);
                const before = hasDecoded ? reviewBadge(dpi.dpi_before, dpi.severity_before, t) : null;
                const after = isMatched ? reviewBadge(dpi.dpi_after, dpi.severity_after, t) : null;
                // A repaired plate can end the only use of an ornament, or a broken one begin it.
                const notPrinted = isMatched && (before || after) &&
                  <QBadge tone="neutral">{t('pageDesign.notPrinted')}</QBadge>;
                const target = targetName(entry);
                const pair = entry.matched_asset_id ? `${entry.filename} → ${entry.matched_asset_id}` : entry.filename;
                const meta = entry.review_target && !checked
                  ? { label: t('images.reviewTarget'), tone: 'warn' as const, tip: t('images.reviewTargetTip') }
                  : statusMeta(entry.status, entry.raster_overflow?.max_pixels);

                return (
                  <div
                    className={styles.raRow}
                    role="row"
                    style={{ height: rowHeight }}
                    data-testid={`images-replace-all-row-${entry.index}`}
                  >
                    <span role="gridcell" className={styles.raPick}>
                      <QCheckbox
                        label={entry.review_target ? pair : entry.filename}
                        title={pair}
                        hideLabel
                        checked={checked}
                        disabled={!isMatched || busy}
                        onChange={(next, meta) => {
                          if (entry.matched_asset_id) selection.setChecked(entry.matched_asset_id, next, meta);
                        }}
                      />
                    </span>
                    <span role="gridcell" className={styles.raPreview}>
                      <RowThumb assetId={entry.matched_asset_id} unreadable={before?.unreadable ?? false} />
                    </span>
                    <span
                      role="gridcell"
                      className={`${styles.raFileCell} q-mono`}
                    >
                      <QFilename name={entry.filename} fixed edges={labels} focusable={!isMatched} />
                    </span>
                    <span role="gridcell" className={styles.raArrowCell} aria-hidden="true">
                      {entry.matched_asset_id ? '→' : ''}
                    </span>
                    <span role="gridcell" className={styles.raIllusCell} data-q-tip={entry.matched_asset_id || undefined}>
                      {target && <QFilename name={target} fixed edges={targets} />}
                    </span>
                    <span role="gridcell" className={styles.raStatus}>
                      <span
                        tabIndex={meta.tip ? 0 : undefined}
                        data-q-tip={meta.tip}
                        className={styles.raStatusWrap}
                      >
                        <QBadge tone={meta.tone}>{meta.label}</QBadge>
                      </span>
                    </span>
                    <span role="gridcell" className={`${styles.raMetaCell} q-mono`}>
                      {hasDecoded && entry.width_px != null && entry.height_px != null
                        ? `${entry.width_px}×${entry.height_px}`
                        : ''}
                    </span>
                    <span role="gridcell" className={styles.raDpiCell}>
                      {before?.label ?? notPrinted}
                      {notPrinted && (
                        <>
                          <span className={styles.raArrowCell} aria-hidden="true">→</span>
                          {after?.label ?? notPrinted}
                        </>
                      )}
                    </span>
                    <span role="gridcell" className={`${styles.raMetaCell} ${styles.raRightCol} q-mono`}>
                      {entry.size_bytes < 1024
                        ? t('common.sizeBytes', { size: formatNumber(entry.size_bytes, 0) })
                        : formatByteSize(entry.size_bytes, t, formatNumber)}
                    </span>
                  </div>
                );
              }}
            />
          </div>
        </div>
      )}
    </QDialog>
  );
}
