import { useEffect, useMemo } from 'react';
import type { ChangeOccurrence, ReplaceReport, TypographyDiffSample } from '@/client/types';
import { useStudioShallow } from '@/state/studioStore';
import { useSingleFlightDryRun } from '@/ui';
import {
  buildChapterMarks, listMatchAt, matchPosition, parseOccurrenceKey, readChapterMatches,
} from './editReviewModel';

export const wordMatchOptions = {
  wholeWord: true, caseSensitive: false, regex: false, includeTitles: true, captionPlacements: false,
};
const excluded = new Set<string>();

function activeNeedsDiffOverlay(
  report: ReplaceReport | undefined,
  key: string | undefined,
  replace: string | undefined,
): boolean {
  if (!report || !key || replace === undefined) return false;
  const occ = parseOccurrenceKey(key);
  if (!occ) return false;
  const blockIndex = occ.block_index ?? null;
  const sample = report.samples.find((s) => (s.block_index ?? null) === blockIndex);
  const seg = sample?.segments?.find((s) => s.ordinal === occ.ordinal);
  return !!seg && seg.text !== replace && seg.after === undefined;
}

/** The chapter is shared by nearby hits. A very long paragraph may need a new sample window. */
export function useWordMarks(
  nodeId: number | undefined,
  key: string | undefined,
  version: number,
  find: string,
  replace: string | undefined,
  scopeNodeIds: number[] | undefined,
  hasSharedCaption: boolean,
) {
  const { projectGen, replaceText } = useStudioShallow((s) => ({
    projectGen: s.projectGen, replaceText: s.replaceText,
  }));
  const query = useMemo(() => nodeId === undefined ? null : ({
    ...wordMatchOptions,
    scopeNodeIds: hasSharedCaption ? scopeNodeIds : [nodeId],
    ownOnly: !hasSharedCaption,
    find,
    replace,
  }), [nodeId, scopeNodeIds, hasSharedCaption, find, replace]);
  const { data, run, cancel } = useSingleFlightDryRun({
    generation: projectGen,
    execute: async ({ active, previous, previousMerged, cancelled }: {
      active: string; previous?: ReplaceReport; previousMerged: boolean; cancelled: () => boolean;
    }) => {
      if (!query || nodeId === undefined) return null;
      const keepScope = !query.ownOnly;
      const searchQuery = { ...query, replace: undefined };
      const read = (nextReplace?: string) =>
        readChapterMatches(replaceText, { ...query, replace: nextReplace }, nodeId, 200, cancelled, keepScope);
      const overlaySampleDiffs = async (
        sample: TypographyDiffSample,
        activeKey: string,
      ): Promise<TypographyDiffSample | null> => {
        if (!query.replace || !sample.segments?.length) return sample;
        const blockIndex = sample.block_index ?? null;
        const only: ChangeOccurrence[] = [];
        for (const seg of sample.segments) {
          if (seg.ordinal != null && seg.text !== query.replace && seg.after === undefined) {
            only.push({ node_id: nodeId, block_index: blockIndex, ordinal: seg.ordinal });
          }
        }
        if (only.length === 0) return sample;
        const diffReport = await replaceText({
          ...query, dryRun: true, only, samples: { node_id: nodeId, offset: 0, limit: 1 },
        });
        if (!diffReport || diffReport.state_version !== version || cancelled()) return null;
        const byOrdinal = new Map(
          diffReport.samples[0]?.segments?.map((seg) => [seg.ordinal, seg]) ?? [],
        );
        const activeOcc = parseOccurrenceKey(activeKey);
        if (
          activeOcc &&
          activeOcc.node_id === nodeId &&
          (activeOcc.block_index ?? null) === blockIndex &&
          only.some((o) => o.ordinal === activeOcc.ordinal) &&
          !byOrdinal.has(activeOcc.ordinal)
        ) {
          const single = await replaceText({
            ...query, dryRun: true, only: [activeOcc], samples: { node_id: nodeId, offset: 0, limit: 1 },
          });
          if (!single || single.state_version !== version || cancelled()) return null;
          for (const seg of single.samples[0]?.segments ?? []) {
            if (seg.ordinal != null) byOrdinal.set(seg.ordinal, seg);
          }
        }
        return {
          ...sample,
          segments: sample.segments.map((seg) =>
            seg.ordinal == null ? seg : byOrdinal.get(seg.ordinal) ?? seg,
          ),
        };
      };

      let report = previous ?? await read(query.replace);
      let mergedSearch = previous ? previousMerged : false;
      if (!previous && report && query.replace && report.matches !== report.replacements && !cancelled()) {
        // A spelling that already has the requested case has an ordinal but no diff. Keep it
        // in the search so navigation and clicks still count every occurrence in the chapter.
        const search = await read();
        if (!search || search.state_version !== report.state_version) return null;
        const changes = new Map(report.samples.map((sample) => [sample.block_index ?? null, sample]));
        report = {
          ...search,
          samples: search.samples.map((sample) => {
            const changed = changes.get(sample.block_index ?? null);
            if (!changed) return sample;
            const byOrdinal = new Map(changed.segments?.map((seg) => [seg.ordinal, seg]));
            return {
              ...sample,
              segments: sample.segments?.map((seg) =>
                seg.ordinal == null ? seg : byOrdinal.get(seg.ordinal) ?? seg,
              ),
            };
          }),
        };
        mergedSearch = true;
      }
      if (!report || report.state_version !== version || cancelled()) return null;

      const at = matchPosition(report.samples, active);
      if (at) {
        const pagingQuery = mergedSearch ? searchQuery : query;
        const found = await listMatchAt(replaceText, pagingQuery, nodeId, report, at, keepScope);
        if (found) report = found.report;
      }

      if (mergedSearch && activeNeedsDiffOverlay(report, active, query.replace) && !cancelled()) {
        const activeOcc = parseOccurrenceKey(active);
        const blockIndex = activeOcc?.block_index ?? null;
        const idx = report.samples.findIndex((s) => (s.block_index ?? null) === blockIndex);
        if (idx >= 0) {
          const updated = await overlaySampleDiffs(report.samples[idx]!, active);
          if (!updated) return null;
          report = {
            ...report,
            samples: report.samples.map((s, i) => (i === idx ? updated : s)),
          };
        }
      }
      if (cancelled()) return null;
      return { query, active, report, mergedSearch };
    },
  });
  const report = data && data.query === query && data.report.state_version === version ? data.report : undefined;
  const mergedSearch = data?.query === query ? data.mergedSearch : false;
  const marks = useMemo(() => buildChapterMarks(report?.samples ?? [], nodeId ?? null, key ?? null, excluded),
    [report, nodeId, key]);
  const listed = Object.values(marks).some((block) => block.some((mark) => mark.current));
  const needsDiff = mergedSearch && activeNeedsDiffOverlay(report, key, query?.replace);
  useEffect(() => {
    if (!query || !key || (listed && !needsDiff) || (report && data?.active === key)) return;
    let stopped = false;
    run({ active: key, previous: report, previousMerged: mergedSearch, cancelled: () => stopped });
    return () => { stopped = true; cancel(); };
  }, [query, key, listed, needsDiff, report, mergedSearch, data, run, cancel]);
  return { marks, samples: report?.samples };
}
