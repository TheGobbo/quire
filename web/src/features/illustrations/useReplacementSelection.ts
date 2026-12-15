import { useEffect, useMemo, useState } from 'react';
import { humanizeError } from '@/client/humanizeError';
import { QuireError } from '@/client/types';
import { useI18n } from '@/i18n';
import { useStudioSelector } from '@/state/studioStore';
import { useSingleFlightDryRun } from '@/ui';
import type { ReplaceAllBatch } from './useReplaceAllBatch';

/** Staging prices all matches. Any subset needs its own archive projection, including metadata. */
export function useReplacementSelection({ report, stale, invalidate }: ReplaceAllBatch) {
  const { t } = useI18n();
  const client = useStudioSelector((s) => s.client);
  const generation = useStudioSelector((s) => s.projectGen);
  const matches = useMemo(() => {
    const ids = new Set<string>();
    for (const row of report?.rows ?? []) {
      if (row.status === 'matched' && row.matched_asset_id) ids.add(row.matched_asset_id);
    }
    return ids;
  }, [report]);
  const [selection, setSelection] = useState(() => ({ report, ids: matches }));
  if (selection.report !== report) {
    // An outdated preview can be staged again while the dialog is open. Never
    // re-check a row the user excluded, or add a newly matched file to their edit.
    const ids = selection.report
      ? new Set([...selection.ids].filter((id) => matches.has(id)))
      : matches;
    setSelection({ report, ids });
  }
  const selectedIds = selection.ids;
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
    setAll: (checked: boolean) => setSelection({ report, ids: checked ? matches : new Set() }),
    setChecked: (id: string, checked: boolean) => setSelection((current) => {
      if (current.report !== report || !matches.has(id)) return current;
      const ids = new Set(current.ids);
      if (checked) ids.add(id);
      else ids.delete(id);
      return { report, ids };
    }),
    checking: Boolean(request && over == null && !failure),
    failure: stale ? t('errors.stalePreview')
      : failure && (failure.localized ? failure.message : t('errors.unknown')),
    overLimitBytes: over ?? 0,
    canApply: Boolean(client && !stale && selectedIds.size && over === 0),
  };
}
