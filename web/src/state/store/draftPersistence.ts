import { sumShelfBytes } from '@/client/shelf';
import type { RuntimeHelpers } from './runtimeHelpers';
import type { SliceSet, StoreGet, StudioDeps, StudioRuntime } from './types';

const NATIVE_DRAFT_LIMIT_MIB = 4;

type PersistenceHelpers = Pick<RuntimeHelpers,
  'tutorial' | 'markSaved' | 'refreshShelfState' | 'notifyDraftStorageFull' | 'pushToast' |
  'waitForOutput' | 'hasPendingPatches' | 'pendingBookWrites'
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

  const cancelDraftSnapshot = () => {
    if (timer !== null) globalThis.clearTimeout(timer);
    timer = null;
    rt.draftWriteSeq += 1;
  };

  const write = async (title: string) => {
    const { client, projectGen, structure } = get();
    if (!client || !structure || rt.disposed) return;
    const seq = rt.draftWriteSeq;
    const rev = rt.editRevision;
    const current = () => !rt.disposed && get().projectGen === projectGen && rt.draftWriteSeq === seq;
    const failed = (conflict = false) => {
      if (!current() || !browserAutosaves()) return;
      if (get().browserSave !== 'failed') {
        h.pushToast('warn', deps.i18n.t(conflict ? 'toast.browserSaveConflict' : 'toast.browserSaveFailed'));
      }
      set({ browserSave: 'failed' });
    };
    try {
      // During a switch the engine can lead the visible book, then the visible book
      // can lead its storage lock. Never pair bytes and an ID from different books.
      if (rt.opening && (get().openingProject || get().activeShelfDocId === null)) {
        await rt.opening;
        if (!current()) return;
      }
      const bytes = await client.exportProjectArchive();
      if (!current()) return;
      let id = deps.browserDraftStore.getActiveDocId();
      if (!id) {
        id = await deps.browserDraftStore.startNewDoc(current);
        if (!id || !current()) return;
        set({ activeShelfDocId: id });
      }
      const shelfSeq = rt.shelfRefreshSeq;
      const result = await deps.browserDraftStore.save(id, title, bytes, structure.source_kind, current);
      if (!current()) return;
      if (result.kind === 'full') {
        rt.draftBlockedByFull = true;
        if (browserAutosaves()) set({ browserSave: 'failed' });
        if ((browserAutosaves() || get().hasUnsavedChanges) && rt.draftFullWarnedGen !== projectGen) {
          rt.draftFullWarnedGen = projectGen;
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
      h.markSaved(rev, structure.undo_depth);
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

  const startWrite = (title: string) => {
    const work = write(title).finally(() => {
      if (writing === work) writing = null;
    });
    writing = work;
    return work;
  };

  const scheduleDraftSnapshot = (title: string, assetBytes?: number) => {
    const { client, memoryProfile, hasUnsavedChanges, projectGen } = get();
    if (!client?.info.capabilities.draftRecovery || rt.disposed) return;
    cancelDraftSnapshot();
    // A pending smaller snapshot would still download the whole, now larger archive.
    if (client.info.mode === 'local_native' && (assetBytes ?? 0) >= NATIVE_DRAFT_LIMIT_MIB * 1024 * 1024) {
      if (hasUnsavedChanges && rt.nativeLargeDraftWarning?.projectGen !== projectGen) {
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
        if (seq === rt.draftWriteSeq) scheduleDraftSnapshot(title, assetBytes);
      } else {
        await startWrite(title);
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
        await startWrite(get().structure!.title);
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
