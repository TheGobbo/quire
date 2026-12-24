import { sumShelfBytes } from '@/client/shelf';
import type { QuireClient, StructureReport } from '@/client/types';
import type { RuntimeHelpers } from './runtimeHelpers';
import type { SliceSet, StoreGet, StudioDeps, StudioRuntime } from './types';

const NATIVE_DRAFT_LIMIT_MIB = 4;

type PersistenceHelpers = Pick<RuntimeHelpers,
  'tutorial' | 'markSaved' | 'refreshShelfState' | 'notifyDraftStorageFull' | 'pushToast' |
  'waitForOutput' | 'hasPendingPatches' | 'pendingBookMutations' | 'pendingBookWrites'
>;

/** Browser Storage is the working copy. Native recovery writes never mark a library book saved. */
export function createDraftPersistence(
  set: SliceSet,
  get: StoreGet,
  rt: StudioRuntime,
  deps: StudioDeps,
  h: PersistenceHelpers,
) {
  let timer: ReturnType<typeof setTimeout> | null = null;
  let writing: Promise<void> | null = null;
  const browserAutosaves = () =>
    rt.shelf?.kind === 'browser_storage' && Boolean(get().runtime?.capabilities.draftRecovery);

  // On Local Native, skip IndexedDB crash-recovery snapshots once core's authoritative
  // `StructureReport.asset_bytes` (covering book assets, referenced custom artwork, referenced
  // fonts, and source PDF bytes) reaches `NATIVE_DRAFT_LIMIT_MIB`, or while post-mutation
  // structure/size could not yet be verified.
  const isNativeRecoverySuppressedBySize = (
    client: QuireClient,
    structure: StructureReport | null,
    assetBytes?: number,
  ): boolean => {
    if (client.info.mode !== 'local_native') return false;
    const sourceBytes = Math.max(assetBytes ?? 0, structure?.asset_bytes ?? 0);
    return sourceBytes >= NATIVE_DRAFT_LIMIT_MIB * 1024 * 1024;
  };

  const isNativeRecoverySuppressed = (
    client: QuireClient,
    structure: StructureReport | null,
    assetBytes?: number,
  ): boolean => {
    if (client.info.mode !== 'local_native') return false;
    if (!structure || rt.structureUnknownGen === get().projectGen) return true;
    return isNativeRecoverySuppressedBySize(client, structure, assetBytes);
  };

  const cancelDraftSnapshot = () => {
    if (timer !== null) globalThis.clearTimeout(timer);
    timer = null;
    rt.draftWriteSeq += 1;
  };

  const write = async () => {
    const startGen = get().projectGen;
    if (!get().client || !get().structure || rt.disposed) return;
    const seq = rt.draftWriteSeq;
    const current = () => !rt.disposed && get().projectGen === startGen && rt.draftWriteSeq === seq;
    const failed = (conflict = false) => {
      if (!current() || !browserAutosaves()) return;
      if (get().browserSave !== 'failed') {
        h.pushToast('warn', deps.i18n.t(conflict ? 'toast.browserSaveConflict' : 'toast.browserSaveFailed'));
      }
      set({ browserSave: 'failed' });
    };
    try {
      // Never snapshot mid-open or while a book/editor mutation (append, replace, undo, redo,
      // rewind, image replace, structural write) is settling. Waiting here guarantees we evaluate
      // size suppression and capture the title against the settled book without cancelling an
      // armed Browser Mode autosave or losing Local Native recovery if a mutation is later rejected.
      let bytes: Uint8Array | null = null;
      let rev = 0;
      let undoDepth = 0;
      let title = '';
      let sourceKind: StructureReport['source_kind'] = 'epub';
      while (current()) {
        while (current()) {
          const opening =
            rt.opening && (get().openingProject || get().activeShelfDocId === null)
              ? rt.opening
              : null;
          const mutations = h.pendingBookMutations();
          if (!opening && !mutations) break;
          await Promise.allSettled([opening, mutations]);
        }
        if (!current()) return;
        const { client, structure } = get();
        if (!client || !structure) return;
        if (isNativeRecoverySuppressed(client, structure)) return;
        rev = rt.editRevision;
        undoDepth = structure.undo_depth;
        title = structure.title;
        sourceKind = structure.source_kind;
        bytes = await client.exportProjectArchive();
        if (!current()) return;
        if (!browserAutosaves()) {
          const overlapping = h.pendingBookMutations();
          if (overlapping) {
            // A tracked action (including a read-only dry run or a later-rejected mutation)
            // started while export was in flight. Wait for it to settle; if it succeeds it bumps
            // draftWriteSeq (`!current()`), and if it rejects/does not write we re-export cleanly.
            await overlapping;
            continue;
          }
          if (isNativeRecoverySuppressed(client, get().structure)) return;
        }
        break;
      }
      if (!current() || !bytes) return;
      let id = deps.browserDraftStore.getActiveDocId();
      if (!id) {
        id = await deps.browserDraftStore.startNewDoc(current);
        if (!id || !current()) return;
        set({ activeShelfDocId: id });
      }
      const shelfSeq = rt.shelfRefreshSeq;
      const result = await deps.browserDraftStore.save(id, title, bytes, sourceKind, current);
      if (!current()) return;
      if (result.kind === 'full') {
        rt.draftBlockedByFull = true;
        if (browserAutosaves()) set({ browserSave: 'failed' });
        if ((browserAutosaves() || get().hasUnsavedChanges) && rt.draftFullWarnedGen !== startGen) {
          rt.draftFullWarnedGen = startGen;
          h.notifyDraftStorageFull(result.maxEntries, browserAutosaves());
        }
        return;
      }
      if (result.kind !== 'saved') return failed(result.kind === 'conflict');
      rt.draftBlockedByFull = false;
      rt.shelfCapacityFreed = false;
      rt.draftFullWarnedGen = null;
      if (!browserAutosaves()) return;

      rt.savedShelfEntry = result.entry;
      h.markSaved(rev, undoDepth);
      // An edit can put a deleted working copy back on the shelf.
      if (get().tutorialProgress?.bookId === '') h.tutorial.saved(result.entry);
      set({ browserSave: 'saved' });
      if (get().shelfUsage === null || rt.shelfRefreshSeq !== shelfSeq) {
        await h.refreshShelfState({ isCancelled: () => !current() });
        return;
      }
      rt.shelfRefreshSeq += 1;
      set((s) => {
        if (!s.shelfUsage) return s;
        const entries = [
          ...s.bookshelf.filter((entry) => entry.id !== result.entry.id),
          result.entry,
        ].sort((a, b) => b.savedAtUnix - a.savedAtUnix || a.id.localeCompare(b.id));
        return {
          bookshelf: entries,
          shelfUsage: { ...s.shelfUsage, count: entries.length, totalBytes: sumShelfBytes(entries) },
        };
      });
    } catch {
      failed();
    }
  };

  const startWrite = () => {
    const work = write().finally(() => {
      if (writing === work) writing = null;
    });
    writing = work;
    return work;
  };

  const scheduleDraftSnapshot = (_title: string, assetBytes?: number) => {
    const { client, memoryProfile, structure, hasUnsavedChanges, projectGen } = get();
    if (!client?.info.capabilities.draftRecovery || rt.disposed) return;
    cancelDraftSnapshot();
    // A pending smaller snapshot would still download the whole, now larger archive.
    if (isNativeRecoverySuppressed(client, structure, assetBytes)) {
      if (
        rt.structureUnknownGen !== projectGen &&
        isNativeRecoverySuppressedBySize(client, structure, assetBytes) &&
        hasUnsavedChanges &&
        rt.nativeLargeDraftWarning?.projectGen !== projectGen
      ) {
        const id = h.pushToast('warn', deps.i18n.t('toast.nativeLargeDraft', { limit: NATIVE_DRAFT_LIMIT_MIB }), {
          label: deps.i18n.t('common.save'),
          onClick: () => {
            if (!rt.disposed && get().projectGen === projectGen) void get().saveToBookshelf();
          },
        });
        rt.nativeLargeDraftWarning = { projectGen, id };
      }
      return;
    }
    const seq = rt.draftWriteSeq;
    if (browserAutosaves()) set({ browserSave: 'pending' });
    timer = globalThis.setTimeout(async () => {
      timer = null;
      if (writing) {
        await writing;
        if (seq === rt.draftWriteSeq) {
          const live = get().structure;
          if (live) scheduleDraftSnapshot(live.title, live.asset_bytes);
        }
      } else {
        await startWrite();
      }
    }, memoryProfile === 'low_memory' ? 5000 : 1400);
  };

  // The saved flag alone is insufficient. A fresh import or a downloaded .quire may
  // still be waiting for its first shelf transaction, even with no dirty edits.
  const flushBrowserSave = async (): Promise<boolean> => {
    if (!browserAutosaves()) return true;
    const gen = get().projectGen;
    const live = () => !rt.disposed && get().projectGen === gen;
    while (live()) {
      // A visibility flush must also cover edits made during Save. Only the
      // working copy tells us whether another revision still needs writing.
      const inFlight = rt.explicitSave ?? writing;
      if (inFlight) {
        await inFlight;
        if (!live() || get().browserSave === 'failed') return false;
        continue;
      }
      await h.waitForOutput();
      if (rt.explicitSave || writing) continue;
      if (!live() || !get().structure || get().browserSave === 'deleted') return false;
      const revision = rt.editRevision;
      if (get().browserSave !== 'saved' || revision !== rt.savedRevision) {
        cancelDraftSnapshot();
        await startWrite();
      }
      // A new edit can start while the archive is being written. Only retry
      // when the document actually changed, never on a storage failure alone.
      const pending = h.pendingBookWrites();
      if (pending) await pending;
      if (!live() || h.hasPendingPatches()) return false;
      if (revision === rt.editRevision && !rt.explicitSave) {
        return get().browserSave === 'saved' && revision === rt.savedRevision;
      }
    }
    return false;
  };

  return { browserAutosaves, cancelDraftSnapshot, scheduleDraftSnapshot, flushBrowserSave };
}
