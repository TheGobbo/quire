import { BeforeCommandError, QuireError, type ChangeOccurrence, type HistoryScope, type QuireClient } from '@/client/types';
import { affectedReviewTargets } from '@/features/editReview/editReviewModel';
import { findNodeDisplayTitle } from '@/state/structureTree';
import type { SliceSet, StoreGet, StoreInternals, StudioDeps, StudioRuntime } from './types';

/** A request can reach the engine even when its reply is lost or truncated. */
export function outcomeUnknown(error: unknown): boolean {
  if (error instanceof BeforeCommandError) return false;
  if (error instanceof QuireError) {
    return error.code === 'network_error' || error.code === 'invalid_response' ||
      error.code === 'request_timeout' || error.code === 'internal';
  }
  const raw = error instanceof Error ? error.message : String(error);
  return error instanceof SyntaxError || error instanceof TypeError ||
    /^(?:Failed to fetch|NetworkError|Load failed)\b|^Failed to reach Local Native server|^HTTP 5\d\d\b/i.test(raw);
}

// Retain the transport failure in Details. A generic retry prompt after an
// uncertain edit could cause a second append, deletion or undo.
export function unconfirmedWrite(error: unknown): QuireError {
  return new QuireError(error instanceof Error ? error.message : String(error), 'write_unconfirmed');
}

// A read is safe to repeat while its owner is current. Repeating an edit could
// append the same book twice or undo a second change.
export async function retryRead<T>(read: () => Promise<T>, current: () => boolean): Promise<T> {
  try {
    return await read();
  } catch (error) {
    if (!outcomeUnknown(error) || !current()) throw error;
    return read();
  }
}

export function createWriteRecovery(
  set: SliceSet,
  get: StoreGet,
  rt: StudioRuntime,
  internals: StoreInternals,
  deps: Pick<StudioDeps, 'i18n'>,
  reportProblem: (error: unknown, context: string | null) => void,
) {
  const current = (gen: number) => !rt.disposed && get().projectGen === gen;

  // An ordinal can still exist after its match has moved. Only a confirmed
  // report identifies which chapters can safely retain their selections.
  const invalidateReviewTargets = (
    scope?: Pick<HistoryScope, 'node_ids' | 'blocks'>,
    only?: readonly ChangeOccurrence[],
  ) => {
    const { editTool, structure, patchEditTool } = get();
    if (!editTool.skippedKeys.length && !editTool.currentOccurrenceKey) return;
    const affected = affectedReviewTargets(scope, only);
    const removed = new Set<number>();
    const skippedKeys = editTool.skippedKeys.filter((key) => {
      const nodeId = affected(key);
      if (nodeId !== null) removed.add(nodeId);
      return nodeId === null;
    });
    const clearCurrent = editTool.currentOccurrenceKey && affected(editTool.currentOccurrenceKey) !== null;
    if (!removed.size && !clearCurrent) return;
    const [first] = removed;
    const chapter = removed.size === 1
      ? findNodeDisplayTitle(structure?.tree ?? [], first)
      : null;
    patchEditTool({
      ...(removed.size > 0 && { skippedKeys, skipsResetChapter: chapter || deps.i18n.t('edit.scopeManuscript') }),
      ...(clearCurrent && { currentOccurrenceKey: null }),
    });
  };

  // Another writer can advance the version too. Never acknowledge a draft or
  // remap paragraph indices just because the book changed.
  const reconcileUnconfirmedWrite = async (
    client: QuireClient, gen: number, expectedVersion: number | undefined, nodeId?: number,
    preview?: 'split' | 'review',
  ) => {
    if (!current(gen)) return;
    const live = await client.inspectStructure(0, 0).catch(() => null);
    if (!current(gen)) return;
    // A failed preview cannot have changed the book. Only a newer version proves another edit.
    if (preview === 'split' && (!live || live.state_version <= (get().structure?.state_version ?? 0))) return;
    if (expectedVersion !== undefined && live?.state_version === expectedVersion &&
        get().structure?.state_version === expectedVersion) return;
    // The full revision guards a write. Layout and font revisions alone
    // cannot move a skipped match, even across several consecutive edits.
    const keepTargets = live && expectedVersion !== undefined &&
      (live.review_version ?? live.state_version) <= expectedVersion;
    if (keepTargets && preview === 'review' && live.state_version === get().volumeSettings?.state_version) return;
    if (!keepTargets) invalidateReviewTargets();
    set((state) => ({
      assetVersion: state.assetVersion + (nodeId === undefined ? 1 : 0),
      textSelection: nodeId === undefined || state.textSelection?.nodeId === nodeId ? null : state.textSelection,
      focusedBlock: nodeId === undefined || state.focusedBlock?.nodeId === nodeId ? null : state.focusedBlock,
      dryRunSummary: null,
    }));
    try {
      const refreshed = await internals.refreshStructureAndSettings(
        undefined, get().treeLimit, nodeId === undefined
          ? { fromHistory: true, historyEvicted: true, resetOpenedSourceBytes: true }
          : { changedChapters: [nodeId] },
      );
      if (current(gen) && keepTargets && (!refreshed ||
          (refreshed.review_version ?? refreshed.state_version) > expectedVersion)) invalidateReviewTargets();
      if (current(gen) && refreshed && get().capabilities.can_preview_chapter) {
        const { activeVolumeId, selectedNodeId, activeModal } = get();
        if (activeModal?.kind === 'images') rt.pendingPreviewRefresh = true;
        else await internals.refreshQuickPreview(activeVolumeId, selectedNodeId);
      }
    } catch (readError) {
      if (current(gen)) reportProblem(readError, null);
    }
  };

  /** Mutations of the open book only. Replacing the project requires proving its identity. */
  const writeBook = async <T>(client: QuireClient, write: () => Promise<T>): Promise<T> => {
    const { projectGen, structure } = get();
    try {
      return await write();
    } catch (error) {
      const uncertain = outcomeUnknown(error);
      const code = error instanceof QuireError ? error.code : undefined;
      if (uncertain || code === 'stale_preview' || code === 'recovery_required') {
        await reconcileUnconfirmedWrite(client, projectGen, structure?.state_version);
      }
      throw uncertain ? unconfirmedWrite(error) : error;
    }
  };

  return { writeBook, reconcileUnconfirmedWrite, invalidateReviewTargets };
}
