import { useCallback, useRef } from 'react';
import { useStudioStoreApi } from '@/state/studioStore';

/**
 * Field writes may finish after the user moves on. Only the latest flush in the
 * same opening may dismiss the dialog, hand off to another one or reveal an error.
 */
export function useOptionDrafts(kind: 'bookOptions' | 'imposeOptions' | 'pageDesign') {
  const store = useStudioStoreApi();
  const revision = useRef(0);
  const invalidate = useCallback(() => { revision.current++; }, []);
  const captureScope = useCallback(() => {
    const { projectGen, activeVolumeId, activeModal } = store.getState();
    return { projectGen, activeVolumeId, activeModal };
  }, [store]);
  const isScopeCurrent = useCallback((scope: ReturnType<typeof captureScope>) => {
    const state = store.getState();
    return scope.activeModal?.kind === kind && state.activeModal === scope.activeModal &&
      state.projectGen === scope.projectGen && state.activeVolumeId === scope.activeVolumeId;
  }, [kind, store]);

  const begin = useCallback(() => {
    const scope = captureScope();
    const request = ++revision.current;
    return () => revision.current === request && isScopeCurrent(scope);
  }, [captureScope, isScopeCurrent]);

  const flush = useCallback(async (commits: readonly (() => Promise<boolean>)[]) => {
    const current = begin();
    const results = await Promise.all(commits.map((commit) => commit()));
    return { current, failed: results.indexOf(false) };
  }, [begin]);

  return {
    begin,
    flush,
    invalidate,
    fieldOptions: {
      captureScope,
      isScopeCurrent,
      onDraftChange: invalidate,
      readError: () => {
        const state = store.getState();
        return (state.lastError && state.problemLog[0]?.message) || null;
      },
    },
  };
}
