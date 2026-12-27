import { useEffect, useMemo, useRef, useState } from 'react';
import type { AcceptedWordsReport } from '@/client/types';
import { useStudioShallow, useStudioStoreApi } from '@/state/studioStore';

/** The tab count is book-wide. A filtered response can also establish it for this revision. */
export function useAllowedWords(filter: string, pass: number) {
  const store = useStudioStoreApi();
  const { projectGen, version, accepted, refresh } = useStudioShallow((s) => ({
    projectGen: s.projectGen,
    version: s.structure?.state_version,
    accepted: s.acceptedWords,
    refresh: s.refreshAcceptedWords,
  }));
  const [view, setView] = useState<'flagged' | 'allowed'>('flagged');
  const full = accepted?.state_version === version ? accepted : null;
  const [retry, setRetry] = useState(0);
  const read = useMemo(() => ({ projectGen, version, pass, retry }), [projectGen, version, pass, retry]);
  const [failedRead, setFailedRead] = useState<typeof read>();
  useEffect(() => {
    if (full) return;
    let current = true;
    void refresh().then((ok) => {
      if (current && !ok) setFailedRead(read);
    }).catch(() => { if (current) setFailedRead(read); });
    return () => { current = false; };
  }, [full, refresh, read]);

  // Ask core to canonicalize the filter. Re-entering the same query after clearing it or
  // switching tabs gets a fresh request identity, independent of the unfiltered read.
  const query = useMemo(() => view === 'allowed' && filter && version !== undefined
    ? { projectGen, version, pass, filter } : null, [view, filter, projectGen, version, pass]);
  const [filtered, setFiltered] = useState<{ query: NonNullable<typeof query>; report: AcceptedWordsReport }>();
  const [failedQuery, setFailedQuery] = useState<typeof query>(null);
  useEffect(() => {
    const client = store.getState().client;
    if (!query || !client) return;
    let current = true;
    void client.listAcceptedWords(query.filter).then((report) => {
      const now = store.getState();
      if (!current || now.projectGen !== query.projectGen) return;
      const known = now.structure?.state_version;
      if (known !== undefined && report.state_version > known) {
        void now.reconcileWordReviewVersion(report.state_version);
      } else if (known === query.version && report.state_version === known) {
        setFiltered({ query, report });
      }
    }).catch(() => { if (current) setFailedQuery(query); });
    return () => { current = false; };
  }, [query, store]);

  const latest = filtered?.query.projectGen === projectGen && filtered.report.state_version === version
    ? filtered.report : null;
  const count = full?.total ?? latest?.total;
  const previous = useRef<number | undefined>(undefined);
  useEffect(() => {
    if (count === undefined) return;
    if (previous.current && count === 0) setView('flagged');
    previous.current = count;
  }, [count]);

  const report = query ? (filtered?.query === query ? latest : null) : full;
  return {
    view, setView, report, count: count ?? 0,
    error: !report && (query ? failedQuery === query : failedRead === read),
    retryOnClear: () => { if (!full) setRetry((n) => n + 1); },
  };
}
