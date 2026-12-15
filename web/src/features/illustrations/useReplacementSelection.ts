import { useEffect, useMemo, useState } from 'react';
import { humanizeError } from '@/client/humanizeError';
import { type AssetBatchRow, QuireError } from '@/client/types';
import { useI18n } from '@/i18n';
import { useStudioSelector } from '@/state/studioStore';
import { useSingleFlightDryRun } from '@/ui';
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

/** Staging prices all matches. Any subset needs its own archive projection, including metadata. */
export function useReplacementSelection({ report, stale, invalidate }: ReplaceAllBatch) {
  const { t } = useI18n();
  const client = useStudioSelector((s) => s.client);
  const generation = useStudioSelector((s) => s.projectGen);
  const [selection, setSelection] = useState(() => initialSelection(report));
  if (selection.report !== report) setSelection(initialSelection(report, selection));
  const { ids: selectedIds, matches } = selection;
  const all = matches.size > 0 && selectedIds.size === matches.size;
  const request = useMemo(() => {
    if (!client || !report || !selectedIds.size || all || stale) return null;
    return { client, report, ids: Array.from(selectedIds) };
  }, [client, report, selectedIds, all, stale]);
  const { data, pending, error, run, reset } = useSingleFlightDryRun({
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
      return { check, over: result.over_limit_bytes };
    },
  });
  useEffect(() => {
    if (request) run(request);
    else reset();
  }, [request, generation, run, reset]);

  const failure = request && !pending && error ? humanizeError(error, t) : null;
  const over = all ? report?.over_limit_bytes
    : data?.check === request && !pending && !error ? data.over : null;
  return {
    selectedIds,
    all,
    setAll: (checked: boolean) => setSelection({ report, matches, ids: checked ? new Set(matches.keys()) : new Set() }),
    setChecked: (id: string, checked: boolean) => setSelection((current) => {
      if (current.report !== report || !matches.has(id)) return current;
      const ids = new Set(current.ids);
      if (checked) ids.add(id);
      else ids.delete(id);
      return { report, matches, ids };
    }),
    checking: Boolean(request && over == null && !failure),
    failure: stale ? t('errors.stalePreview')
      : failure && (failure.localized ? failure.message : t('errors.unknown')),
    overLimitBytes: over ?? 0,
    canApply: Boolean(client && !stale && selectedIds.size && over === 0),
  };
}
