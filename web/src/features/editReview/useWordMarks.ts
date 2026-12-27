import { useEffect, useMemo } from 'react';
import type { ReplaceReport } from '@/client/types';
import { useStudioShallow } from '@/state/studioStore';
import { useSingleFlightDryRun } from '@/ui';
import { buildChapterMarks, listMatchAt, matchPosition, readChapterMatches, sharedCaptionNodes } from './editReviewModel';

export const wordMatchOptions = {
  wholeWord: true, caseSensitive: false, regex: false, includeTitles: true, captionPlacements: false,
};
const excluded = new Set<string>();

/** The chapter is shared by nearby hits. A very long paragraph may need a new sample window. */
export function useWordMarks(nodeId: number | undefined, key: string | undefined, version: number, find: string, replace?: string) {
  const { projectGen, images, replaceText } = useStudioShallow((s) => ({
    projectGen: s.projectGen, images: s.images, replaceText: s.replaceText,
  }));
  const shared = useMemo(() => sharedCaptionNodes(images), [images]);
  const query = useMemo(() => nodeId === undefined ? null : ({
    ...wordMatchOptions, scopeNodeIds: [nodeId], ownOnly: !shared.has(nodeId), find, replace,
  }), [nodeId, shared, find, replace]);
  const { data, run, cancel } = useSingleFlightDryRun({
    generation: projectGen,
    execute: async ({ active, previous, cancelled }: {
      active: string; previous?: ReplaceReport; cancelled: () => boolean;
    }) => {
      if (!query || nodeId === undefined) return null;
      const read = (replace?: string) =>
        readChapterMatches(replaceText, { ...query, replace }, nodeId, 200, cancelled, !query.ownOnly);
      let report = previous ?? await read(query.replace);
      if (!previous && report && query.replace && report.matches !== report.replacements && !cancelled()) {
        // A spelling that already has the requested case has an ordinal but no diff. Keep it
        // in the search so navigation and clicks still count every occurrence in the chapter.
        const search = await read();
        if (!search || search.state_version !== report.state_version) return null;
        const changes = new Map(report.samples.map((sample) => [sample.block_index, sample]));
        report = { ...search, samples: search.samples.map((sample) => {
          const changed = changes.get(sample.block_index);
          if (!changed) return sample;
          const byOrdinal = new Map(changed.segments?.map((seg) => [seg.ordinal, seg]));
          return { ...sample, segments: sample.segments?.map((seg) =>
            seg.ordinal == null ? seg : byOrdinal.get(seg.ordinal) ?? seg) };
        }) };
      }
      if (!report || report.state_version !== version || cancelled()) return null;
      const at = matchPosition(report.samples, active);
      const found = at && await listMatchAt(replaceText, query, nodeId, report, at, !query.ownOnly);
      return { query, active, report: found ? found.report : report };
    },
  });
  const report = data && data.query === query && data.report.state_version === version ? data.report : undefined;
  const marks = useMemo(() => buildChapterMarks(report?.samples ?? [], nodeId ?? null, key ?? null, excluded),
    [report, nodeId, key]);
  const listed = Object.values(marks).some((block) => block.some((mark) => mark.current));
  useEffect(() => {
    if (!query || !key || listed || (report && data?.active === key)) return;
    let stopped = false;
    run({ active: key, previous: report, cancelled: () => stopped });
    return () => { stopped = true; cancel(); };
  }, [query, key, listed, report, data, run, cancel]);
  return { marks, samples: report?.samples };
}
