import { useEffect, useMemo, useState } from 'react';
import { humanizeError } from '@/client/humanizeError';
import { type AssetBatchDpi, type AssetBatchRow, QuireError } from '@/client/types';
import { useI18n } from '@/i18n';
import { useStudioSelector } from '@/state/studioStore';
import { type CheckboxMeta, useRangeSelection, useSingleFlightDryRun } from '@/ui';
import type { ReplaceAllBatch } from './useReplaceAllBatch';

interface Selection {
  report: ReplaceAllBatch['report'];
  matches: Map<string, AssetBatchRow>;
  ids: Set<string>;
}

function initialSelection(report: Selection['report'], previous?: Selection): Selection {
  const matches = new Map<string, AssetBatchRow>();
  const ids = new Set<string>();
  for (const row of report?.rows ?? []) {
    const id = row.matched_asset_id;
    if (row.status !== 'matched' || !id) continue;
    matches.set(id, row);
    if (!previous?.report) {
      if (!row.review_target) ids.add(id);
      continue;
    }
    // A re-stage can reassign a filename while both target IDs still exist.
    const prior = previous.matches.get(id);
    if (previous.ids.has(id) && prior?.filename === row.filename &&
      prior.matched_export_name === row.matched_export_name && prior.review_target === row.review_target) {
      ids.add(id);
    }
  }
  return { report, matches, ids };
}

/**
 * Staging measures all matches. Any subset needs its own archive projection, including metadata, and
 * its own print resolutions: one replacement can decide whether another illustration still prints.
 */
export function useReplacementSelection({ report, stale, invalidate }: ReplaceAllBatch) {
  const { t } = useI18n();
  const client = useStudioSelector((s) => s.client);
  const generation = useStudioSelector((s) => s.projectGen);
  const [selection, setSelection] = useState(() => initialSelection(report));
  if (selection.report !== report) setSelection(initialSelection(report, selection));
  const { ids: selectedIds, matches } = selection;
  const orderedIds = useMemo(() => [...matches.keys()], [matches]);
  const { range, resetAnchor } = useRangeSelection(orderedIds, report);
  const all = matches.size > 0 && selectedIds.size === matches.size;
  const request = useMemo(() => {
    if (!client || !report || !matches.size || all || stale) return null;
    return { client, report, ids: Array.from(selectedIds) };
  }, [client, report, matches, selectedIds, all, stale]);
  const { data, pending, error, run, cancel, reset } = useSingleFlightDryRun({
    generation,
    onError: (err) => { if (err instanceof QuireError) invalidate(err.code); },
    execute: async (check: NonNullable<typeof request>) => {
      const { batch_id, state_version } = check.report;
      const result = await check.client.previewBookAssetBatch(batch_id, {
        expectedStateVersion: state_version,
        selectedAssetIds: check.ids,
      });
      if (result.batch_id !== batch_id || result.state_version !== state_version) {
        throw new QuireError('', 'stale_preview');
      }
      return {
        check,
        over: result.over_limit_bytes,
        dpi: new Map(result.dpi.map((row) => [row.asset_id, row])),
      };
    },
  });
  useEffect(() => {
    if (request) run(request);
    // A stale review keeps the readings it showed last.
    else if (stale) cancel();
    else reset();
  }, [request, generation, stale, run, cancel, reset]);

  const failure = request && !pending && error ? humanizeError(error, t) : null;
  const over = all ? report?.over_limit_bytes
    : data?.check === request && !pending && !error ? data.over : null;
  // While a check runs, the rows keep the readings of the one before it.
  const measured = !all && data?.check.report === report ? data.dpi : null;
  return {
    selectedIds,
    all,
    /** Print resolution of a row's illustration now, and with its new file next to the selected ones. */
    dpiOf: (row: AssetBatchRow): Omit<AssetBatchDpi, 'asset_id'> =>
      (row.matched_asset_id && measured?.get(row.matched_asset_id)) || row,
    setAll: (checked: boolean) => {
      resetAnchor();
      setSelection({ report, matches, ids: checked ? new Set(orderedIds) : new Set() });
    },
    setChecked: (id: string, checked: boolean, meta?: CheckboxMeta) => {
      if (!matches.has(id)) return;
      const { update } = range(id, checked, meta);
      setSelection((current) => current.report !== report ? current : { report, matches, ids: update(current.ids) });
    },
    checking: Boolean(request && over == null && !failure),
    failure: stale ? t('errors.stalePreview')
      : failure && (failure.localized ? failure.message : t('errors.unknown')),
    overLimitBytes: over ?? 0,
    canApply: Boolean(client && !stale && selectedIds.size && over === 0),
  };
}
