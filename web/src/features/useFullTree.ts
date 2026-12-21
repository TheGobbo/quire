import { useEffect, useState } from 'react';
import { QuireError, type QuireClient, type StructureReport } from '@/client/types';
import { useStudioShallow } from '@/state/studioStore';

async function readWholeTree(client: QuireClient, total: number) {
  const first = await client.inspectStructure(0, total + 1);
  if (!first.tree_truncated) return first;
  // A chapter may have been added since the sidebar counted the leaves.
  const next = await client.inspectStructure(0, first.total_nodes + 1);
  if (next.tree_truncated) throw new QuireError('Incomplete chapter list', 'stale_preview');
  return next;
}

/** Read a full revision without expanding the navigator's loaded window. */
export function useFullTree(source?: StructureReport) {
  const { structure, projectGen, client } = useStudioShallow((s) => ({
    structure: source ?? s.structure,
    projectGen: s.projectGen,
    client: s.client,
  }));
  const [loaded, setLoaded] = useState<{
    gen: number;
    version: number;
    report?: StructureReport;
    error?: unknown;
  } | null>(null);
  // Positional drafts must start from the current revision even when the
  // sidebar has every row. Layout and font changes can skip a sidebar refresh.
  const total = structure && (source || structure.tree_truncated) ? structure.total_nodes : null;
  const version = structure?.state_version;
  useEffect(() => {
    if (total === null || !client || version === undefined) return;
    let live = true;
    readWholeTree(client, total).then(
      (report) => {
        if (live) setLoaded({ gen: projectGen, version, report });
      },
      (error: unknown) => {
        if (live) setLoaded({ gen: projectGen, version, error });
      },
    );
    return () => {
      live = false;
    };
  }, [client, projectGen, version, total]);

  const full = loaded?.gen === projectGen && loaded.version === version ? loaded : null;
  const report = total === null ? structure : full?.report;
  return { structure, report, previous: loaded?.gen === projectGen ? loaded.report : undefined, error: full?.error };
}
