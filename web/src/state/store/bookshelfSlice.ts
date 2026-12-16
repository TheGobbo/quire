import { createBrowserShelf } from '@/client/draftStore';
import { QuireError } from '@/client/types';
import { parseDraftKey } from '@/features/canvas/readingSync';
import { matchesTutorialBook } from '@/features/tutorial/progress';
import { commitTutorialProgress, forgetTutorialBook, slugFile } from './helpers';
import type { RuntimeHelpers } from './runtimeHelpers';
import { outcomeUnknown, unconfirmedWrite } from './writeRecovery';
import type {
  SliceSet,
  StoreGet,
  StoreInternals,
  StudioActions,
  StudioDeps,
  StudioRuntime,
} from './types';

export type BookshelfSliceActions = Pick<
  StudioActions,
  | 'refreshBookshelf'
  | 'saveProject'
  | 'saveToBookshelf'
  | 'openFromBookshelf'
  | 'downloadFromBookshelf'
  | 'deleteFromBookshelf'
  | 'restoreDraft'
  | 'discardDraft'
>;

/** Bookshelf and draft recovery: save, open, download, and delete shelf entries; restore or discard drafts. */
export function createBookshelfSlice(
  set: SliceSet,
  get: StoreGet,
  rt: StudioRuntime,
  deps: StudioDeps,
  h: RuntimeHelpers,
  internals: StoreInternals,
): BookshelfSliceActions {
  const openViaShelf = (
    id: string,
    label: string,
    opts: {
      shelf: NonNullable<StudioRuntime['shelf']>;
      busyLabel: string;
      toastKey: 'toast.restoredDraft' | 'toast.shelfOpened' | 'toast.browserShelfOpenedCopy';
      checkpoint?: string;
      bookKey?: string;
      asCopy?: boolean;
      markUnsavedAfter?: boolean;
      refreshMainShelf?: boolean;
    },
  ) =>
    internals.enqueueImport(async (isLatest) => {
      const ok = await h.runAction(
        async () => {
          const res = await opts.shelf.load(id, {
            checkpoint: opts.checkpoint,
            bookKey: opts.bookKey,
            asCopy: opts.asCopy,
            isLatest,
          });
          if (res.kind === 'cancelled') return false;
          if (res.kind === 'locked_by_other_tab') {
            if (opts.refreshMainShelf) await h.refreshShelfState();
            h.pushToast('warn', deps.i18n.t('toast.draftOpenInAnotherTab'));
            return false;
          }
          if (res.kind === 'unavailable') {
            if (opts.refreshMainShelf) await h.refreshShelfState();
            set((cur) => ({
              recoveredDraft: cur.recoveredDraft?.id === id ? null : cur.recoveredDraft,
            }));
            h.pushToast('warn', deps.i18n.t('toast.draftUnavailable', { title: label }));
            return false;
          }
          if (res.kind === 'corrupt') {
            h.pushToast('warn', deps.i18n.t('toast.draftCorrupt', { title: label }));
            return false;
          }
          if (res.kind === 'error') {
            throw res.error ?? new Error(deps.i18n.t('toast.draftStorageUnavailable'));
          }
          set({ recoveredDraft: null, treeLimit: 200 });
          const isBrowserShelf = opts.shelf.kind === 'browser_storage';
          const isUnsavedOpen = Boolean(opts.asCopy || opts.markUnsavedAfter);
          const synced = await internals.syncAfterProjectLoad(res.report, 1, {
            preserveDocId: isBrowserShelf ? res.id : undefined,
            savedShelfEntry: isUnsavedOpen ? null : { id: res.id, bookKey: opts.bookKey },
            skipInitialDraft: !opts.asCopy,
            markUnsaved: isUnsavedOpen,
          });
          if (!synced || !isLatest()) return false;
          if (!opts.asCopy && matchesTutorialBook(get().tutorialProgress, id, opts.bookKey)) {
            set({ tutorialBookOpen: true });
          }
          if (opts.refreshMainShelf) {
            await h.refreshShelfState();
            set({ bookshelfOpen: false });
          }
          h.pushToast('ok', deps.i18n.t(opts.toastKey, { title: res.report.title }));
          return true;
        },
        opts.busyLabel,
        'open',
      );
      return ok === true;
    });

  const retireSavePoint = (entry: StudioRuntime['savedShelfEntry']) => {
    rt.savedShelfEntry = entry;
    rt.savedRevision = -1;
    rt.savedUndoDepth = null;
    h.syncDirtyFlag(true);
  };

  const shelfWriteFailed = async (error: unknown, affectsOpenBook: boolean): Promise<never> => {
    const uncertain = outcomeUnknown(error);
    const code = error instanceof QuireError ? error.code : undefined;
    if (rt.shelf?.kind === 'local_bookshelf' && (uncertain || code === 'io_error' || code === 'recovery_required')) {
      // The archive may have changed before the failure. Undo must not mark
      // the old depth clean until the library confirms another save.
      const book = get().structure;
      if (affectsOpenBook && book) {
        const needsDraft = rt.editRevision === rt.savedRevision;
        retireSavePoint('unknown');
        if (needsDraft) h.scheduleDraftSnapshot(book.title, book.asset_bytes);
      }
      await h.refreshShelfState();
      if (uncertain) throw unconfirmedWrite(error);
    }
    throw error ?? new Error(deps.i18n.t('toast.draftStorageUnavailable'));
  };

  type SaveRequest =
    | { source: 'project'; focusedDraftKey?: string }
    | { source: 'shelf'; projectId?: string; label?: string };

  const reviewDrafts = () => {
    const { projectGen } = get();
    h.pushToast('warn', deps.i18n.t('bookshelf.draftsPending'), {
      label: deps.i18n.t('replace.reviewDrafts'),
      onClick: () => {
        const s = get();
        if (s.projectGen === projectGen && !s.activeModal && !s.pendingReplace && !s.bookshelfOpen &&
            !s.settingsOpen && !s.pendingCombineFiles && !s.exportPreflight) void s.jumpToTextDraft();
      },
    });
    return false;
  };

  // File takes focus from the paragraph. Only infer a target for a single
  // draft still open in Text. A conflict needs an explicit Apply after review.
  const applyVisibleDraft = (focusedKey?: string) => {
    const { textDrafts, activeChapter, canvasView, savingText, textBlockErrors } = get();
    if (canvasView !== 'edit' || !activeChapter) return;
    const keys = Object.keys(textDrafts);
    const key = focusedKey ?? (keys.length === 1 ? keys[0] : undefined);
    if (!key || !textDrafts[key] || savingText[key] || textBlockErrors[key]) return;
    const target = parseDraftKey(key);
    if (target?.nodeId === activeChapter.node_id &&
        activeChapter.blocks.some((block) => block.index === target.blockIndex)) {
      return get().applyTextDraft(key);
    }
  };

  const save = async (request: SaveRequest) => {
    const { projectGen: genAtStart } = get();
    const { projectId, label } = request.source === 'shelf' ? request : {};
    const applying = request.source === 'project' && applyVisibleDraft(request.focusedDraftKey);
    const unchanged = h.captureWriteRequest();
    const applied = !applying || await applying;
    await h.waitForOutput();
    const superseded = () => {
      if (!rt.disposed && get().projectGen === genAtStart) {
        if (Object.keys(get().textDrafts).length) return reviewDrafts();
        h.pushToast('warn', deps.i18n.t('toast.saveSuperseded'));
      }
      return false;
    };
    if (rt.disposed || get().projectGen !== genAtStart) return false;
    const drafts = get().textDrafts;
    if (Object.keys(drafts).length) return reviewDrafts();
    if (!applied || !unchanged()) return superseded();
    const revAtStart = rt.editRevision;
    const ready = () => unchanged() && drafts === get().textDrafts && revAtStart === rt.editRevision &&
      !h.hasPendingPatches() && !h.pendingBookWrites();
    const saved = await h.runAction(async (client) => {
      if (get().capabilities.can_typeset && client.checkLibrary) {
        await client.checkLibrary();
      }
      if (!ready()) return superseded();
      const shelf = rt.shelf;
      const st = get().structure;
      if (!shelf || !st) return false;
      const depthAtStart = st.undo_depth;
      // A browser save replaces its own autosave. Native recovery is separate
      // and stays live until the library accepts this revision.
      if (shelf.kind === 'browser_storage') h.cancelDraftSnapshot();
      const seq = rt.draftWriteSeq;
      const current = () => !rt.disposed && get().projectGen === genAtStart &&
        (shelf.kind !== 'browser_storage' || (seq === rt.draftWriteSeq && revAtStart === rt.editRevision));
      const targetId =
        projectId ??
        (shelf.kind === 'browser_storage'
          ? (get().activeShelfDocId ?? deps.browserDraftStore.getActiveDocId() ?? undefined)
          : undefined);
      const res = await shelf.save({
        id: targetId,
        title: st.title,
        label,
        sourceKind: st.source_kind,
        isStillActive: current,
      });
      if (!current()) return superseded();
      if (shelf.kind === 'browser_storage' && res.kind !== 'saved') set({ browserSave: 'failed' });
      if (res.kind === 'locked_by_other_tab' || res.kind === 'conflict') {
        await h.refreshShelfState();
        h.pushToast('warn', deps.i18n.t(res.kind === 'conflict' ? 'toast.browserSaveConflict' : 'toast.draftOpenInAnotherTab'));
        return false;
      }
      if (res.kind === 'full') {
        rt.draftBlockedByFull = true;
        h.notifyDraftStorageFull(
          res.maxEntries,
          shelf.kind === 'browser_storage' && !get().bookshelfOpen,
        );
        return false;
      }
      if (res.kind === 'error') {
        if (shelf.kind === 'local_bookshelf') return shelfWriteFailed(res.error, true);
        const message = deps.i18n.t('toast.browserSaveFailed');
        h.reportProblem(res.error ?? message, null, message, 'warn');
        return false;
      }
      // A new paragraph draft can block the exit without changing the saved
      // revision. A later applied edit or history move invalidates its undo depth.
      if (shelf.kind === 'local_bookshelf' && revAtStart !== rt.editRevision) {
        retireSavePoint(res.entry);
        await h.refreshShelfState();
        return superseded();
      }
      if (shelf.kind === 'local_bookshelf') h.cancelDraftSnapshot();
      rt.draftBlockedByFull = false;
      rt.shelfCapacityFreed = false;
      rt.draftFullWarnedGen = null;
      rt.savedShelfEntry = res.entry;
      h.markSaved(revAtStart, depthAtStart);
      if (shelf.kind === 'local_bookshelf') {
        const activeDraft = deps.browserDraftStore.getActiveDocId() ?? get().activeShelfDocId;
        if (activeDraft) await deps.browserDraftStore.delete(activeDraft);
        if (!current()) return false;
        // The library entry replaces the draft, so the tutorial record follows the book there.
        const progress = get().tutorialProgress;
        if (progress && (get().tutorialBookOpen || matchesTutorialBook(progress, activeDraft))) {
          commitTutorialProgress(deps.localStorage, set, {
            ...progress,
            bookId: res.entry.id,
            bookKey: res.entry.bookKey,
            updatedAt: Date.now(),
          });
        }
        await h.refreshNativeRecoveryDraft();
        if (!current()) return false;
      } else {
        set({ activeShelfDocId: res.entry.id, browserSave: 'saved' });
        const progress = get().tutorialProgress;
        if (progress && get().tutorialBookOpen && progress.bookId !== res.entry.id) {
          commitTutorialProgress(deps.localStorage, set, {
            ...progress,
            bookId: res.entry.id,
            updatedAt: Date.now(),
          });
        }
      }
      await h.refreshShelfState();
      if (!current() || !ready() || rt.savedShelfEntry !== res.entry || rt.savedRevision !== revAtStart) return superseded();
      if (shelf.kind === 'browser_storage') {
        // Storage permission is only requested on an explicit, successful save.
        void globalThis.navigator?.storage?.persist?.().catch(() => false);
      }
      h.pushToast('ok', {
        message: deps.i18n.t(
          shelf.kind === 'browser_storage' ? 'toast.browserShelfSaved' : 'toast.shelfSaved',
          { title: res.entry.title },
        ),
        summary: { label: deps.i18n.t('toast.shelfSavedShort'), subject: res.entry.title },
      });
      return true;
    });
    return saved === true;
  };

  // A second command must never acknowledge a different label, paragraph or exit.
  const startSave = (request: SaveRequest) => {
    if (rt.disposed || rt.explicitSave || get().openingProject || !get().structure) return Promise.resolve(false);
    const job = save(request).finally(() => {
      if (rt.explicitSave !== job) return;
      rt.explicitSave = null;
      if (!rt.disposed) set({ savingProject: false });
    });
    rt.explicitSave = job;
    set({ savingProject: true });
    return job;
  };

  return {
    refreshBookshelf: async () => {
      await h.runAction(async () => {
        await h.refreshShelfState({ reportError: true });
      });
    },

    saveProject: (focusedDraftKey) => startSave({ source: 'project', focusedDraftKey }),
    saveToBookshelf: (projectId, label) => startSave({ source: 'shelf', projectId, label }),

    openFromBookshelf: (id, opts) => {
      const entry = get().bookshelf.find((b) => b.id === id);
      const label = entry?.title ?? id;
      return internals.guardReplaceOrRun(label, () => {
        const shelf = rt.shelf;
        if (!shelf) return Promise.resolve(false);
        return openViaShelf(id, label, {
          shelf,
          busyLabel: deps.i18n.t('busy.openShelf'),
          toastKey: opts?.asCopy ? 'toast.browserShelfOpenedCopy' : 'toast.shelfOpened',
          checkpoint: opts?.checkpoint,
          bookKey: opts?.bookKey ?? entry?.bookKey,
          asCopy: opts?.asCopy,
          refreshMainShelf: true,
        });
      }, { checkpointBookId: opts?.checkpoint ? id : undefined });
    },

    downloadFromBookshelf: async (id, bookKey) => {
      // The row for the open book must include edits still waiting for autosave.
      if (rt.shelf?.kind === 'browser_storage' && id === get().activeShelfDocId) {
        return get().exportArchive();
      }
      const downloaded = await h.runAction(async () => {
        const shelf = rt.shelf;
        if (!shelf || !shelf.capabilities.downloadEntry) return false;
        const entry = get().bookshelf.find((b) => b.id === id);
        const label = entry?.title ?? 'project';
        const res = await shelf.download(id, bookKey ?? entry?.bookKey);
        if (res.kind === 'ok') {
          const fname = slugFile(res.title || label, 'project.quire');
          deps.triggerDownload(res.bytes, fname, 'application/octet-stream');
          h.pushToast('ok', deps.i18n.t('toast.exportedArchive', { filename: fname }));
          return true;
        }
        if (res.kind === 'missing') {
          await h.refreshShelfState();
          h.pushToast('warn', deps.i18n.t('toast.draftUnavailable', { title: label }));
          return false;
        }
        if (res.kind === 'corrupt') {
          h.pushToast('warn', deps.i18n.t('toast.draftCorrupt', { title: label }));
          return false;
        }
        if (res.kind === 'transient_error') {
          throw res.error ?? new Error(deps.i18n.t('toast.draftStorageUnavailable'));
        }
        return false;
      });
      return downloaded === true;
    },

    deleteFromBookshelf: async (projectId, bookKey) => {
      if (rt.explicitSave) return false;
      // Save and Home must see the deletion before deciding whether to write
      // the working copy. Otherwise a delayed delete reply can resurrect it.
      const deleted = await h.whileBooksChange(() => h.runAction(async () => {
        const shelf = rt.shelf;
        if (!shelf) return false;
        const entry = get().bookshelf.find((b) => b.id === projectId);
        const title = entry?.title ?? projectId;
        const activeBrowserBook = shelf.kind === 'browser_storage' && get().activeShelfDocId === projectId;
        const gen = get().projectGen;
        // Invalidate the writer before its transaction can queue behind the delete.
        if (activeBrowserBook) h.cancelDraftSnapshot();
        const seq = rt.draftWriteSeq;
        const targetKey = bookKey ?? entry?.bookKey;
        const res = await shelf.delete(projectId, targetKey);
        if (rt.disposed) return false;
        if (get().projectGen !== gen) {
          // The book open now keeps its own save state. Only the deleted copy's tutorial record goes.
          if (res.kind === 'deleted' || res.kind === 'not_found') {
            forgetTutorialBook(
              deps.localStorage, set, get().tutorialProgress, projectId, targetKey, get().tutorialBookOpen,
            );
            await h.refreshShelfState();
          }
          return false;
        }
        if (activeBrowserBook && res.kind !== 'deleted' && res.kind !== 'not_found' && get().browserSave === 'pending') {
          const book = get().structure;
          if (book) h.scheduleDraftSnapshot(book.title, book.asset_bytes);
        }
        if (res.kind === 'locked_by_other_tab' || res.kind === 'conflict') {
          await h.refreshShelfState();
          h.pushToast('warn', deps.i18n.t(res.kind === 'conflict' ? 'toast.browserSaveConflict' : 'toast.draftOpenInAnotherTab'));
          return false;
        }
        const open = get().structure;
        const isOpenEntry = activeBrowserBook ||
          (rt.savedShelfEntry !== 'unknown' && rt.savedShelfEntry?.id === projectId &&
            rt.savedShelfEntry.bookKey === targetKey);
        if (res.kind === 'error') return shelfWriteFailed(res.error, isOpenEntry);
        if (isOpenEntry && open) {
          if (activeBrowserBook && rt.draftWriteSeq === seq) set({ browserSave: 'deleted' });
          retireSavePoint(null);
          if (shelf.kind === 'local_bookshelf') {
            h.scheduleDraftSnapshot(open.title, open.asset_bytes);
          }
        } else if (shelf.kind === 'browser_storage') {
          // Deleting another entry frees capacity immediately so saving is unblocked.
          rt.draftFullWarnedGen = null;
          rt.shelfCapacityFreed = true;
        }
        if (shelf.kind === 'browser_storage' && get().recoveredDraft?.id === projectId) {
          set({ recoveredDraft: null });
        }
        forgetTutorialBook(
          deps.localStorage,
          set,
          get().tutorialProgress,
          projectId,
          targetKey,
          get().tutorialBookOpen,
        );
        await h.refreshShelfState();
        h.pushToast('neutral', deps.i18n.t('toast.shelfDeleted', { title }));
        return true;
      }));
      return deleted === true;
    },

    restoreDraft: async (draftId?: string) => {
      const state = get();
      const target =
        (draftId && state.recoveredDraft?.id === draftId ? state.recoveredDraft : null) ??
        (draftId ? state.bookshelf.find((d) => d.id === draftId) : null) ??
        state.recoveredDraft;
      if (!target) return false;
      if (rt.shelf?.kind === 'browser_storage') {
        return get().openFromBookshelf(target.id, { asCopy: target.lockState === 'other_tab' });
      }
      const client = get().client;
      if (!client) return false;
      return internals.guardReplaceOrRun(target.title, () =>
        openViaShelf(target.id, target.title, {
          shelf: createBrowserShelf(client, deps.browserDraftStore),
          busyLabel: deps.i18n.t('busy.restoreDraft'),
          toastKey: 'toast.restoredDraft',
          markUnsavedAfter: true,
        }),
      );
    },

    discardDraft: async (draftId?: string) => {
      const targetId = draftId ?? get().recoveredDraft?.id;
      if (!targetId) return;
      if (rt.shelf?.kind === 'browser_storage') {
        // The saved book stays on the shelf; only the recovery banner goes away.
        set({ recoveredDraft: null });
        return;
      }
      const res = await deps.browserDraftStore.delete(targetId);
      if (res.kind === 'locked_by_other_tab') {
        h.pushToast('warn', deps.i18n.t('toast.draftOpenInAnotherTab'));
        return;
      }
      if (res.kind === 'deleted' || res.kind === 'not_found') {
        // A draft carries no library key, so this never matches a library book.
        const { bookshelf, tutorialProgress, tutorialBookOpen } = get();
        if (!bookshelf.some((b) => matchesTutorialBook(tutorialProgress, b.id, b.bookKey))) {
          forgetTutorialBook(deps.localStorage, set, tutorialProgress, targetId, undefined, tutorialBookOpen);
        }
      }
      await h.refreshNativeRecoveryDraft();
    },
  };
}
