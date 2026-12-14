import { useMemo, useState } from 'react';
import { formatByteLimit } from '@/client/humanizeError';
import type {
  AssetBatchRow,
  AssetBatchRowStatus,
  AssetBatchStageReport,
  ContractBounds,
  DpiSeverity,
} from '@/client/types';
import { shortAssetName } from '@/features/panels/assetNames';
import { useAssetObjectUrl } from '@/features/useAssetObjectUrl';
import { useI18n } from '@/i18n';
import { QBadge, QButton, QCheckbox, QDialog, QWindowedList, useMediaQuery } from '@/ui';
import { Download } from '@/ui/icons';
import styles from './Illustrations.module.css';

export interface ReplaceAllDialogProps {
  report: AssetBatchStageReport | null;
  bounds: ContractBounds | undefined;
  applying: boolean;
  onClose: () => void;
  onApply: (selectedAssetIds: string[]) => Promise<void>;
  onDownloadAll: () => void;
}

function severityTone(sev: DpiSeverity | null | undefined): 'ok' | 'warn' | 'danger' | 'neutral' {
  if (sev === 'ok') return 'ok';
  if (sev === 'low') return 'warn';
  if (sev === 'critical') return 'danger';
  return 'neutral';
}

function RowThumb({ assetId }: { assetId?: string | null }) {
  const url = useAssetObjectUrl(assetId ?? null);
  return (
    <span className={styles.raThumb}>
      {url ? <img src={url} alt="" /> : null}
    </span>
  );
}

/**
 * Staged batch Replace All review dialog (`illustrations/spec-r2.md` §2.11):
 * Displays core-classified rows (`matched`, `unchanged`, `too_large`, `unreadable`,
 * `ambiguous`, `unmatched`), DPI before -> after, archive headroom checks, and applies
 * selected rows in one atomic undo step.
 */
export function ReplaceAllDialog({
  report,
  bounds,
  applying,
  onClose,
  onApply,
  onDownloadAll,
}: ReplaceAllDialogProps) {
  const { t, tp, formatNumber } = useI18n();
  const isCoarse = useMediaQuery('(pointer: coarse)');
  const [selectedIds, setSelectedIds] = useState<Set<string>>(() => new Set());
  const [prevBatchId, setPrevBatchId] = useState<string | null>(null);

  // Initialize ticked selection to all matched rows whenever a new batch report arrives.
  const batchId = report?.batch_id ?? null;
  if (batchId !== prevBatchId) {
    setPrevBatchId(batchId);
    const initial = new Set<string>();
    if (report) {
      for (const row of report.rows) {
        if (row.status === 'matched' && row.matched_asset_id) {
          initial.add(row.matched_asset_id);
        }
      }
    }
    setSelectedIds(initial);
  }

  const rowsWithOverflow = useMemo(() => {
    if (!report) return [];
    const list: Array<AssetBatchRow | { kind: 'more'; count: number }> = [...report.rows];
    if (report.unmatched_omitted > 0) {
      list.push({ kind: 'more', count: report.unmatched_omitted });
    }
    return list;
  }, [report]);

  const selectedDeltaBytes = useMemo(() => {
    if (!report) return 0;
    let sum = 0;
    for (const row of report.rows) {
      if (row.status === 'matched' && row.matched_asset_id && selectedIds.has(row.matched_asset_id)) {
        sum += row.size_delta_bytes;
      }
    }
    return sum;
  }, [report, selectedIds]);

  const overLimitBytes = report ? Math.max(0, selectedDeltaBytes - report.project_headroom_bytes) : 0;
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
  const applyDisabled = applying || selectedCount === 0 || overLimitBytes > 0;
  const rowHeight = isCoarse ? 40 : 36;

  return (
    <QDialog
      open={report !== null}
      onOpenChange={(next) => {
        if (!next && !applying) onClose();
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
            disabled={applying}
            title={t('images.downloadAllTip')}
            testId="replace-all-download-zip"
            onClick={onDownloadAll}
          >
            {t('images.downloadAll')}
          </QButton>
          <div className={styles.footerEndGroup}>
            <QButton
              variant="secondary"
              size="sm"
              disabled={applying}
              testId="replace-all-cancel"
              onClick={onClose}
            >
              {t('common.cancel')}
            </QButton>
            <QButton
              variant="primary"
              size="sm"
              busy={applying}
              disabled={applyDisabled}
              title={t('images.replaceAllApplyTip')}
              testId="replace-all-apply"
              onClick={() => void onApply(Array.from(selectedIds))}
            >
              {tp('images.replaceAllApply', selectedCount)}
            </QButton>
          </div>
        </div>
      }
    >
      {report && (
        <div className={styles.raBody} aria-busy={applying ? true : undefined}>
          {/* Fixed-height source ZIP subtitle slot */}
          <p
            className={styles.raZipDesc}
            data-testid="replace-all-source-zip"
            style={{ visibility: report.source_zip_name ? 'visible' : 'hidden' }}
          >
            {report.source_zip_name || '\u00a0'}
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
            <div className={styles.raSummaryNote}>
              {overLimitBytes > 0 ? (
                <span
                  className={styles.compactNote}
                  role="note"
                  tabIndex={0}
                  data-q-tip={t('images.replaceAllOverCapTip')}
                  data-testid="replace-all-over-limit"
                >
                  {t('images.replaceAllOverCap', { size: formatByteLimit(overLimitBytes, t) })}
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
              ) : null}
            </div>
          </div>

          {/* Review grid: fixed header outside QWindowedList */}
          <div
            className={styles.raGridWrap}
            role="grid"
            aria-label={t('images.replaceAll')}
          >
            <div className={`${styles.raRow} ${styles.raHeadRow}`} role="row">
              <span role="columnheader" aria-label={t('images.replace')} />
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
                const meta = statusMeta(entry.status, entry.raster_overflow?.max_pixels);
                const isMatched = entry.status === 'matched' && Boolean(entry.matched_asset_id);
                const checked = isMatched && selectedIds.has(entry.matched_asset_id!);
                const hasDecoded = entry.status === 'matched' || entry.status === 'unchanged';
                const targetName = entry.matched_export_name
                  ? shortAssetName(entry.matched_export_name)
                  : entry.matched_asset_id
                    ? shortAssetName(entry.matched_asset_id)
                    : '';

                return (
                  <div
                    className={styles.raRow}
                    role="row"
                    style={{ height: rowHeight }}
                    data-testid={`images-replace-all-row-${entry.index}`}
                  >
                    <span role="gridcell">
                      <QCheckbox
                        label={entry.filename}
                        hideLabel
                        checked={checked}
                        disabled={!isMatched || applying}
                        onChange={(next) => {
                          if (!entry.matched_asset_id) return;
                          setSelectedIds((prev) => {
                            const copy = new Set(prev);
                            if (next) copy.add(entry.matched_asset_id!);
                            else copy.delete(entry.matched_asset_id!);
                            return copy;
                          });
                        }}
                      />
                    </span>
                    <span role="gridcell">
                      <RowThumb assetId={entry.matched_asset_id} />
                    </span>
                    <span
                      role="gridcell"
                      className={`${styles.raFileCell} q-mono`}
                      data-q-tip={entry.filename}
                    >
                      {entry.filename}
                    </span>
                    <span role="gridcell" className={styles.raArrowCell} aria-hidden="true">
                      {entry.matched_asset_id ? '→' : ''}
                    </span>
                    <span role="gridcell" className={styles.raIllusCell}>
                      {targetName}
                    </span>
                    <span role="gridcell">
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
                      {hasDecoded && (
                        <>
                          {entry.dpi_before != null ? (
                            <QBadge tone={severityTone(entry.severity_before)}>
                              {t('images.dpiValue', { dpi: Math.floor(entry.dpi_before) })}
                            </QBadge>
                          ) : entry.mime?.toLowerCase() === 'image/svg+xml' ? (
                            <QBadge tone="ok">{t('images.vector')}</QBadge>
                          ) : null}
                          {entry.status === 'matched' && entry.dpi_after != null && (
                            <>
                              <span className={styles.raArrowCell} aria-hidden="true">
                                →
                              </span>
                              <QBadge tone={severityTone(entry.severity_after)}>
                                {t('images.dpiValue', { dpi: Math.floor(entry.dpi_after) })}
                              </QBadge>
                            </>
                          )}
                        </>
                      )}
                    </span>
                    <span role="gridcell" className={`${styles.raMetaCell} ${styles.raRightCol} q-mono`}>
                      {formatByteLimit(entry.size_bytes, t)}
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
