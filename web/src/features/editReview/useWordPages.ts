import { useEffect } from 'react';
import { useStudioSelector } from '@/state/studioStore';
import { useSingleFlightDryRun } from '@/ui';

interface Page {
  offset: number;
  limit: number;
  has_more: boolean;
  state_version: number;
}

/** A page belongs to the exact scope, version and dictionary used to start it. */
export function useWordPages<Q, P extends Page, T>(
  query: Q | null,
  read: (query: Q, offset: number) => Promise<P>,
  rows: (page: P) => T[],
  delay = 0,
) {
  const projectGen = useStudioSelector((s) => s.projectGen);
  type Request = { query: Q; offset: number; previous: T[] };
  const { data, pending, error, run, reset, cancel } = useSingleFlightDryRun({
    generation: projectGen,
    execute: async ({ query, offset, previous }: Request) => {
      const page = await read(query, offset);
      return { query, page, items: [...previous, ...rows(page)] };
    },
  });

  useEffect(() => {
    reset();
    if (!query) return;
    const timer = window.setTimeout(() => run({ query, offset: 0, previous: [] }), delay);
    return () => {
      window.clearTimeout(timer);
      cancel();
    };
  }, [query, delay, run, reset, cancel]);

  const result = data?.query === query ? data : null;
  const loadMore = () => {
    if (pending || !result?.page.has_more) return;
    const { page, items, query } = result;
    run({ query, offset: page.offset + page.limit, previous: items });
  };
  return { result, pending, error, loadMore };
}
