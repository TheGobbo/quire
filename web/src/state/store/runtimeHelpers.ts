import { createTutorialSession } from './tutorialSession';
import { humanizeError } from '@/client/humanizeError';
import { type ChapterView, type QuireClient, QuireError, type StructureReport, type VolumeSettingsView } from '@/client/types';
import type { ToastNotice } from '@/ui';
import { noticeReadMs, readingLetters } from '@/ui/readingTime';
import { createDraftPersistence } from './draftPersistence';
import {
  applyOptimisticImposition,
  applyOptimisticTypography,
  MAX_PROBLEMS,
  maxUndoDepthOf,
  writeStoredProblems,
} from './helpers';
import type { SelectionController } from './selection';
import { createTextWrites } from './textWrites';
import { settleTypography } from './typographyQueue';
import { createWriteRecovery, outcomeUnknown } from './writeRecovery';
import type {
  BusyKind,
  FieldRefusal,
  SliceSet,
  StoreGet,
  StoreInternals,
  StudioDeps,
  StudioRuntime,
} from './types';

// A rejected local read happens before dispatch. It cannot be an unconfirmed write.
export async function readLocalFile(file: Blob): Promise<Uint8Array> {
  try {
    return new Uint8Array(await file.arrayBuffer());
  } catch (error) {
    throw new QuireError(error instanceof Error ? error.message : String(error), 'file_read_failed');
  }
}

/**
 * Remaps a `${nodeId}:${blockIndex}` draft or error key after blocks in `nodeId` are deleted.
 * Keys in other chapters pass through unchanged; deleted block indices return `null`.
 */
export function remapDeletedBlockKey(
  key: string,
  nodeId: number,
  sortedDeleted: readonly number[],
  deletedSet: ReadonlySet<number>,
): string | null {
  const prefix = `${nodeId}:`;
  if (!key.startsWith(prefix)) return key;
  const rest = key.slice(prefix.length);
  if (!/^\d+$/.test(rest)) return null;
  const idx = Number(rest);
  if (!Number.isInteger(idx) || idx < 0) return null;
  if (deletedSet.has(idx)) return null;
  let shift = 0;
  for (const d of sortedDeleted) {
    if (d < idx) shift += 1;
    else break;
  }
  return `${nodeId}:${idx - shift}`;
}

type RecoveryState = 'ready' | 'locked' | 'unavailable';

type NoticeContent = string | Pick<ToastNotice, 'message' | 'summary'>;

export interface RuntimeHelpers extends ReturnType<typeof createWriteRecovery> {
  tutorial: ReturnType<typeof createTutorialSession>;
  textWrites: ReturnType<typeof createTextWrites>;
  withBusy: <T>(label: string, fn: () => Promise<T>, kind?: BusyKind) => Promise<T>;
  withStructuralLock: <T>(fn: () => Promise<T>) => Promise<T>;
  whileBooksChange: <T>(fn: () => Promise<T>) => Promise<T>;
  booksSettled: () => Promise<void> | null;
  pendingBookMutations: () => Promise<void> | null;
  pendingBookWrites: () => Promise<void> | null;
  waitForOutput: () => Promise<void>;
  captureWriteRequest: () => () => boolean;
  capturePrintRequest: () => { active: () => boolean; current: () => boolean };
  invalidateWriteRequests: () => void;
  captureOutput: () => () => boolean;
  invalidateOutput: (volId?: number) => void;
  retireInspectorPages: () => void;
  runAction: <T>(
    fn: (client: QuireClient) => Promise<T>,
    busy?: string,
    kind?: BusyKind | 'open',
  ) => Promise<T | null>;
  pushToast: (
    tone: ToastNotice['tone'],
    content: NoticeContent,
    action?: ToastNotice['action'],
    opts?: Pick<ToastNotice, 'onDismiss' | 'persistent'>,
  ) => number;
  dismissToast: (id: number) => void;
  setToastsPaused: (paused: boolean) => void;
  reportProblem: (errOrRaw: unknown, context: string | null, shown?: NoticeContent, tone?: 'warn' | 'danger') => void;
  /** `fix` replaces the toast's Details action with the change that makes the refused value fit. */
  reportFieldRefusal: (error: QuireError, onInvalid: FieldRefusal, fix?: ToastNotice['action']) => void;
  syncDirtyFlag: (committedDirty?: boolean) => void;
  markUnsaved: () => void;
  markSaved: (revAtSave: number, undoDepthAtSave: number) => void;
  syncHistoryDirty: (currentUndoDepth: number, historyEvicted?: boolean) => void;
  clearTextDrafts: () => void;
  remapChapterTextDrafts: (
    nodeId: number,
    deletedIndices: number[],
    nextChapter?: ChapterView | null,
  ) => void;
  browserAutosaves: () => boolean;
  flushBrowserSave: () => Promise<boolean>;
  cancelDraftSnapshot: () => void;
  scheduleDraftSnapshot: (title: string, assetBytes?: number) => void;
  /** Captures the current freshness epoch before starting an `inspectStructure` request. */
  beginStructureRead: () => number;
  /** Marks live structure/asset_bytes unknown after a failed read and suppresses native recovery. */
  markStructureUnknown: (gen: number) => void;
  /** Clears unknown structure state only if the read began at/after the last invalidation. */
  noteStructureFresh: (
    gen: number,
    report: StructureReport,
    opts: { readEpoch: number; rescheduleIfDirty?: boolean; schedule?: boolean },
  ) => boolean;
  notifyDraftStorageFull: (maxEntries: number, includeManageAction?: boolean) => void;
  refreshShelfState: (opts?: {
    afterOom?: boolean;
    preferredOomDocId?: string | null;
    isCancelled?: () => boolean;
    reportError?: boolean;
  }) => Promise<boolean>;
  refreshNativeRecoveryDraft: (
    isCancelled?: () => boolean,
    preferredDocId?: string | null,
  ) => Promise<RecoveryState>;
  hasPendingPatches: () => boolean;
  waitForPendingPatches: (options?: { releaseStaged?: boolean }) => Promise<void>;
  clearPendingPatches: () => void;
  withQueuedOptimistic: (volId: number, base: VolumeSettingsView) => VolumeSettingsView;
  isStillActive: (gen: number, volId: number) => boolean;
  clearTimers: () => void;
}

export function createRuntimeHelpers(
  set: SliceSet,
  get: StoreGet,
  rt: StudioRuntime,
  deps: StudioDeps,
  selection: SelectionController,
  internals: StoreInternals,
): RuntimeHelpers {
  const publishBusy = () => {
    const structuralBusyLabel =
      rt.structuralBusyStack[rt.structuralBusyStack.length - 1] ?? null;
    const previewBusyLabel = rt.previewBusyStack[rt.previewBusyStack.length - 1] ?? null;
    set({
      structuralBusyLabel,
      previewBusyLabel,
      structuralBusy: structuralBusyLabel !== null || rt.unlabeledStructuralCount > 0,
      busyLabel: structuralBusyLabel ?? previewBusyLabel,
    });
  };

  const withBusy = async <T>(
    label: string,
    fn: () => Promise<T>,
    kind: BusyKind = 'structural',
  ): Promise<T> => {
    const stack = kind === 'preview' ? rt.previewBusyStack : rt.structuralBusyStack;
    stack.push(label);
    publishBusy();
    try {
      return await fn();
    } finally {
      const idx = stack.lastIndexOf(label);
      if (idx >= 0) stack.splice(idx, 1);
      publishBusy();
    }
  };

  const withStructuralLock = async <T>(fn: () => Promise<T>): Promise<T> => {
    rt.unlabeledStructuralCount += 1;
    publishBusy();
    try {
      return await fn();
    } finally {
      rt.unlabeledStructuralCount = Math.max(0, rt.unlabeledStructuralCount - 1);
      publishBusy();
    }
  };

  /**
   * Runs work that renumbers the books or takes the selection. A book is known to the user by its
   * place in the list, which such work changes, so a book picked meanwhile is opened after it.
   * The work must not pick a book itself: it would wait for its own end.
   */
  const whileBooksChange = async <T>(fn: () => Promise<T>): Promise<T> => {
    invalidateWriteRequests();
    rt.bookChanges += 1;
    try {
      return await fn();
    } finally {
      rt.bookChanges -= 1;
      if (rt.bookChanges === 0) {
        for (const resolve of rt.bookChangeWaiters.splice(0)) resolve();
      }
    }
  };

  /** Resolves once no work that renumbers the books is in flight, or is null when none is. */
  const booksSettled = (): Promise<void> | null =>
    rt.bookChanges === 0 || rt.disposed
      ? null
      : new Promise<void>((resolve) => rt.bookChangeWaiters.push(resolve));

  /** Resolves once no whole-book, editor, typography, or imposition mutation is in flight. */
  const pendingBookMutations = (): Promise<void> | null => {
    if (
      rt.disposed ||
      (!rt.editorWrites.size && !rt.bookChanges && !rt.typoInFlight && !rt.impInFlight)
    ) {
      return null;
    }
    return Promise.allSettled([
      booksSettled(),
      ...rt.editorWrites,
      rt.typoInFlight || rt.impInFlight
        ? waitForPendingPatches({ releaseStaged: false })
        : null,
    ]).then(() => pendingBookMutations() ?? undefined);
  };

  const pendingBookWrites = (): Promise<void> | null => {
    if (rt.disposed || (!rt.opening && !rt.editorWrites.size && !rt.bookChanges)) return null;
    return Promise.allSettled([rt.opening, booksSettled(), ...rt.editorWrites]).then(
      () => pendingBookWrites() ?? undefined,
    );
  };

  const dismissToast = (id: number) => {
    const dismissed = get().toasts.find((item) => item.id === id);
    const timer = rt.toastTimers.get(id);
    if (timer !== undefined) {
      globalThis.clearTimeout(timer);
      rt.toastTimers.delete(id);
    }
    rt.toastDeadlines.delete(id);
    set((s) => ({ toasts: s.toasts.filter((item) => item.id !== id) }));
    dismissed?.onDismiss?.();
  };

  const scheduleToastTimer = (id: number, delayMs: number) => {
    if (rt.disposed) return;
    rt.toastDeadlines.set(id, { remainingMs: delayMs, startedAt: Date.now() });
    if (rt.toastPaused) return;
    const timer = globalThis.setTimeout(() => {
      rt.toastTimers.delete(id);
      rt.toastDeadlines.delete(id);
      set((s) => ({ toasts: s.toasts.filter((item) => item.id !== id) }));
    }, delayMs);
    rt.toastTimers.set(id, timer);
  };

  const setToastsPaused = (paused: boolean) => {
    if (rt.toastPaused === paused) return;
    rt.toastPaused = paused;
    const now = Date.now();
    if (paused) {
      for (const [id, timer] of rt.toastTimers) {
        globalThis.clearTimeout(timer);
        const entry = rt.toastDeadlines.get(id);
        if (entry) {
          const elapsed = now - entry.startedAt;
          entry.remainingMs = Math.max(800, entry.remainingMs - elapsed);
        }
      }
      rt.toastTimers.clear();
    } else if (!rt.disposed) {
      for (const [id, entry] of rt.toastDeadlines) {
        entry.startedAt = now;
        const timer = globalThis.setTimeout(() => {
          rt.toastTimers.delete(id);
          rt.toastDeadlines.delete(id);
          set((s) => ({ toasts: s.toasts.filter((item) => item.id !== id) }));
        }, entry.remainingMs);
        rt.toastTimers.set(id, timer);
      }
    }
  };

  const pushToast: RuntimeHelpers['pushToast'] = (tone, content, action, opts) => {
    const { message, summary } = typeof content === 'string' ? { message: content } : content;
    const id = rt.toastSeq++;
    const removedIds: number[] = [];
    // Stack up to 3 distinct concurrent notices, collapsing identical active toasts.
    set((s) => {
      const deduped: ToastNotice[] = [];
      for (const item of s.toasts) {
        if (item.tone === tone && item.message === message) {
          removedIds.push(item.id);
        } else {
          deduped.push(item);
        }
      }
      while (deduped.length >= 3) {
        const oldestTimed = deduped.findIndex((item) => !item.persistent);
        removedIds.push(deduped.splice(Math.max(0, oldestTimed), 1)[0].id);
      }
      return {
        lastToast: message,
        toasts: [...deduped, { id, tone, message, summary, action, ...opts }],
      };
    });
    for (const oldId of removedIds) {
      const prevTimer = rt.toastTimers.get(oldId);
      if (prevTimer !== undefined) {
        globalThis.clearTimeout(prevTimer);
        rt.toastTimers.delete(oldId);
      }
      rt.toastDeadlines.delete(oldId);
    }
    if (opts?.persistent) return id;
    // The stack shows the message, or the summary where only a compact row fits.
    const letters = Math.max(readingLetters(message), readingLetters(summary?.label, summary?.subject));
    scheduleToastTimer(id, noticeReadMs(tone, letters));
    return id;
  };

  const reportProblem = (
    errOrRaw: unknown,
    context: string | null,
    shown?: NoticeContent,
    requestedTone?: 'warn' | 'danger',
    onInvalid?: FieldRefusal,
    fix?: ToastNotice['action'],
  ) => {
    const raw = errOrRaw instanceof Error ? errOrRaw.message : String(errOrRaw);
    const now = Date.now();
    const human = humanizeError(errOrRaw, deps.i18n.t);
    const content = shown ?? human.message;
    const message = typeof content === 'string' ? content : content.message;
    const tone = requestedTone ?? (human.kind === 'oversize' ? 'warn' : 'danger');
    const status = { lastError: raw, lastOversizeError: human.oversize ?? null };
    // The caller owns the draft. Only a confirmed text refusal can be delivered inline.
    let inline = false;
    if (onInvalid) {
      const range = errOrRaw instanceof QuireError ? errOrRaw.detail.range : undefined;
      const count = range?.unit === 'characters' ? range.got : undefined;
      const reason = count === undefined ? message : deps.i18n.t('errors.charactersEntered', { message, count });
      inline = onInvalid(reason, range?.field) === true && count !== undefined;
    }
    // A retry clears the last error. It may reuse the same advice only while it is visible.
    if (
      !onInvalid &&
      rt.lastProblem?.raw === raw && rt.lastProblem.message === message &&
      now - rt.lastProblem.at < 2000 &&
      get().toasts.some((toast) => toast.tone === tone && toast.message === message)
    ) {
      set(status);
      return;
    }
    rt.lastProblem = { raw, message, at: now };
    console.warn(`[quire] ${context ?? 'operation'} failed: ${raw}`);
    set((s) => {
      const next = [
        { id: rt.problemSeq++, at: now, context, message, raw, rawIsCause: human.rawIsCause },
        ...s.problemLog,
      ].slice(0, MAX_PROBLEMS);
      writeStoredProblems(deps.sessionStorage, next);
      return { ...status, problemLog: next };
    });
    if (inline) return;
    pushToast(tone, content, fix ?? {
      label: deps.i18n.t('diagnostics.toastDetails'),
      onClick: () => get().openDiagnostics(),
    });
  };

  const runAction = async <T>(
    fn: (client: QuireClient) => Promise<T>,
    busy?: string,
    kind: BusyKind | 'open' = 'structural',
  ): Promise<T | null> => {
    // Until the incoming structure is published, the visible controls belong to
    // the outgoing book but the engine can already be operating on its replacement.
    if (kind !== 'open' && get().openingProject) return null;
    const { client, projectGen } = get();
    if (!client) return null;
    const exec = async (): Promise<T | null> => {
      try {
        set({ lastError: null, lastOversizeError: null });
        return await fn(client);
      } catch (err) {
        if (kind === 'open' && !rt.disposed && get().projectGen === projectGen &&
            get().openingProject && outcomeUnknown(err)) {
          // A lost load reply proves neither shelf identity. Retire the session's
          // project before the next open, keeping both books and any recovery draft.
          const previous = deps.browserDraftStore.getActiveDocId() ?? get().activeShelfDocId;
          internals.resetWorkspaceState('error');
          await client.closeProject().catch(() => {});
          if (rt.shelf?.kind === 'local_bookshelf') await refreshNativeRecoveryDraft(undefined, previous);
          else await refreshShelfState();
        }
        reportProblem(err, busy ?? null);
        return null;
      }
    };
    return busy ? withBusy(busy, exec, kind === 'open' ? 'structural' : kind) : exec();
  };

  const syncDirtyFlag = (committedDirty?: boolean) => {
    const hasDrafts = Object.keys(get().textDrafts).length > 0;
    const isCommittedDirty =
      committedDirty !== undefined ? committedDirty : rt.editRevision !== rt.savedRevision;
    set({ hasUnsavedChanges: isCommittedDirty || hasDrafts });
  };

  const markUnsaved = () => {
    rt.editRevision += 1;
    const prevDepth = rt.lastUndoDepth;
    const depth = get().structure?.undo_depth;
    const maxUndoDepth = maxUndoDepthOf(get().structure);
    rt.lastUndoDepth = depth ?? null;
    // Invalidate the saved undo anchor whenever the depth is unknown, the new edit branched at
    // or past the saved depth, the engine hit its undo cap, or a forward edit did not advance
    // undo depth by exactly 1 (text/asset memory-budget eviction shifted older snapshots down).
    if (
      rt.savedUndoDepth !== null &&
      (depth === undefined ||
        depth <= rt.savedUndoDepth ||
        depth >= maxUndoDepth ||
        (prevDepth !== null && depth !== prevDepth + 1))
    ) {
      rt.savedUndoDepth = null;
    }
    syncDirtyFlag(true);
  };

  const markSaved = (revAtSave: number, undoDepthAtSave: number) => {
    if (revAtSave !== rt.editRevision) return;
    rt.savedRevision = revAtSave;
    rt.savedUndoDepth = undoDepthAtSave;
    rt.lastUndoDepth = undoDepthAtSave;
    syncDirtyFlag(false);
  };

  const syncHistoryDirty = (currentUndoDepth: number, historyEvicted = false) => {
    // Returning to the saved step is still a different document from the one
    // a pending compile or save captured before the history move.
    rt.editRevision += 1;
    rt.lastUndoDepth = currentUndoDepth;
    if (historyEvicted) {
      rt.savedUndoDepth = null;
    }
    if (rt.savedUndoDepth !== null && currentUndoDepth === rt.savedUndoDepth) {
      rt.savedRevision = rt.editRevision;
      syncDirtyFlag(false);
    } else {
      syncDirtyFlag(true);
    }
  };

  const clearTextDrafts = () => {
    rt.textDraftBases.clear();
    const dirty = rt.editRevision !== rt.savedRevision;
    set({ textDrafts: {}, textBlockErrors: {}, textSelection: null, hasUnsavedChanges: dirty });
  };

  // Drop drafts/errors on deleted indices and shift surviving same-chapter drafts down so
  // deleting another block never wipes an unrelated open draft in the same or other chapters.
  // When `nextChapter` is provided, drafts and `activeChapter` swap in one atomic store update
  // so dirty draft editors never flash onto a shifted neighbor block for a frame.
  const remapChapterTextDrafts = (
    nodeId: number,
    deletedIndices: number[],
    nextChapter?: ChapterView | null,
  ) => {
    const deletedSet = new Set(deletedIndices);
    const sortedDeleted = Array.from(deletedSet).sort((a, b) => a - b);
    const nextBases = new Map<string, { text: string; markup: string | null }>();
    for (const [k, v] of rt.textDraftBases.entries()) {
      const mapped = remapDeletedBlockKey(k, nodeId, sortedDeleted, deletedSet);
      if (mapped !== null) nextBases.set(mapped, v);
    }
    rt.textDraftBases = nextBases;
    const buildDraftPatch = (s: ReturnType<StoreGet>) => {
      const nextDrafts: typeof s.textDrafts = {};
      for (const [k, v] of Object.entries(s.textDrafts)) {
        const mapped = remapDeletedBlockKey(k, nodeId, sortedDeleted, deletedSet);
        if (mapped === null) continue;
        // Only our acknowledged deletions have a known mapping. A further deletion by another
        // writer must leave a detectable count mismatch, even if the paragraph text repeats.
        nextDrafts[mapped] = v.target && k.startsWith(`${nodeId}:`)
          ? { ...v, target: { ...v.target, count: v.target.count - deletedSet.size } }
          : v;
      }
      const nextErrors: typeof s.textBlockErrors = {};
      for (const [k, v] of Object.entries(s.textBlockErrors)) {
        const mapped = remapDeletedBlockKey(k, nodeId, sortedDeleted, deletedSet);
        if (mapped !== null) nextErrors[mapped] = v;
      }
      const nextSel = s.textSelection?.nodeId === nodeId ? null : s.textSelection;
      const dirty = rt.editRevision !== rt.savedRevision || Object.keys(nextDrafts).length > 0;
      return {
        textDrafts: nextDrafts,
        textBlockErrors: nextErrors,
        textSelection: nextSel,
        focusedBlock: s.focusedBlock?.nodeId === nodeId ? null : s.focusedBlock,
        pendingTextScrollBlock: s.pendingTextScrollBlock?.nodeId === nodeId ? null : s.pendingTextScrollBlock,
        hasUnsavedChanges: dirty,
      };
    };
    if (nextChapter !== undefined) {
      selection.refreshInPlace({
        chapter: nextChapter,
        extra: buildDraftPatch,
      });
    } else {
      set(buildDraftPatch);
    }
  };

  const refreshShelfState = async (opts?: {
    afterOom?: boolean;
    preferredOomDocId?: string | null;
    isCancelled?: () => boolean;
    reportError?: boolean;
  }): Promise<boolean> => {
    const shelf = rt.shelf;
    if (!shelf) return false;
    const seq = ++rt.shelfRefreshSeq;
    const listed = await shelf.list();
    if (rt.disposed || opts?.isCancelled?.()) return false;
    if (listed.kind !== 'ok') {
      if (opts?.reportError) {
        if (shelf.kind === 'browser_storage') {
          pushToast('warn', deps.i18n.t('toast.draftStorageUnavailable'));
        } else {
          throw listed.error ?? new Error(deps.i18n.t('toast.draftStorageUnavailable'));
        }
      }
      return false;
    }
    const isLatestList = seq === rt.shelfRefreshSeq;
    if (!isLatestList && !opts?.afterOom) return false;
    set((s) => {
      let nextRecovered = s.recoveredDraft;
      if (opts?.afterOom && !s.structure) {
        const preferred = opts.preferredOomDocId
          ? listed.entries.find(
              (e) => e.id === opts.preferredOomDocId && e.lockState !== 'other_tab',
            )
          : undefined;
        const target = preferred ?? listed.entries.find((e) => e.lockState !== 'other_tab') ?? null;
        nextRecovered = target ? { ...target, afterOom: true } : null;
      }
      return isLatestList
        ? {
            bookshelf: listed.entries,
            shelfUsage: listed.usage,
            recoveredDraft: nextRecovered,
          }
        : { recoveredDraft: nextRecovered };
    });
    return isLatestList;
  };

  const refreshNativeRecoveryDraft = async (
    isCancelled?: () => boolean,
    preferredDocId?: string | null,
  ): Promise<RecoveryState> => {
    const seq = ++rt.nativeRecoveryRefreshSeq;
    const res = await deps.browserDraftStore.list();
    if (
      res.kind !== 'ok' ||
      rt.disposed ||
      isCancelled?.() ||
      seq !== rt.nativeRecoveryRefreshSeq
    ) {
      return 'unavailable';
    }
    const preferred = preferredDocId ? res.entries.find((e) => e.id === preferredDocId) : undefined;
    const locked = preferred?.lockState === 'other_tab';
    const candidate = preferred && !locked ? preferred : res.entries.find((e) => e.lockState !== 'other_tab');
    set({ recoveredDraft: candidate ?? null });
    return locked ? 'locked' : 'ready';
  };

  const notifyDraftStorageFull = (maxEntries: number, includeManageAction = true) => {
    const isNative = rt.shelf?.kind === 'local_bookshelf';
    pushToast(
      'warn',
      deps.i18n.t(isNative ? 'toast.nativeDraftStorageFull' : 'toast.draftStorageFull', {
        count: maxEntries,
      }),
      includeManageAction && !isNative
        ? { label: deps.i18n.t('bookshelf.manage'), onClick: () => get().setBookshelfOpen(true) }
        : undefined,
    );
  };

  const hasPendingPatches = () => {
    const gen = get().projectGen;
    if (rt.typoInFlightGen === gen || rt.impInFlightGen === gen) return true;
    for (const queue of rt.typoPendingByVol.values()) {
      for (const entry of queue) {
        if (entry.gen === gen) return true;
      }
    }
    for (const queue of rt.impPendingByVol.values()) {
      if (queue.some((entry) => entry.gen === gen)) return true;
    }
    return false;
  };

  const waitForPendingPatches = async ({ releaseStaged = true } = {}) => {
    // Release only edits already staged. A reopened Options dialog can start a new draft
    // while this one is saving.
    if (releaseStaged) internals.flushImposition();
    while (rt.typoInFlight || rt.impInFlight) {
      if (rt.typoInFlight) {
        await new Promise<void>((resolve) => rt.typoWaiters.push(resolve));
      }
      if (rt.impInFlight) {
        await new Promise<void>((resolve) => rt.impWaiters.push(resolve));
      }
    }
  };

  // Edits can arrive while settings flush, and settings can arrive while an edit saves.
  const waitForOutput = async () => {
    const gen = get().projectGen;
    let pending = pendingBookWrites();
    do {
      if (pending) await pending;
      if (rt.disposed || get().projectGen !== gen) return;
      await waitForPendingPatches();
      pending = pendingBookWrites();
    } while (pending);
  };

  const clearPendingPatches = () => {
    for (const queue of rt.typoPendingByVol.values()) {
      for (const entry of queue) settleTypography(entry, false);
    }
    rt.typoPendingByVol.clear();
    for (const queue of rt.impPendingByVol.values()) {
      for (const entry of queue) {
        for (const resolve of entry.resolvers) resolve(false);
      }
    }
    rt.impPendingByVol.clear();
  };

  // Every settings reply carries a complete volume. A later write may already be on screen by the
  // time it arrives, with its queued edits applied, so an older reply never replaces it.
  const withQueuedOptimistic = (volId: number, base: VolumeSettingsView): VolumeSettingsView => {
    const { projectGen: gen, volumeSettings: live } = get();
    if (live?.volume_id === volId && live.state_version > base.state_version) return live;
    let shown = base;
    const typoQueue = rt.typoPendingByVol.get(volId);
    if (typoQueue) {
      for (const typo of typoQueue) {
        if (typo.gen === gen) shown = applyOptimisticTypography(shown, typo.patch);
      }
    }
    for (const imp of rt.impPendingByVol.get(volId) ?? []) {
      if (imp.gen === gen && !imp.onInvalid) shown = applyOptimisticImposition(shown, imp.patch);
    }
    return shown;
  };

  // Saves and downloads may wait for edits already submitted at the click.
  // A new submission or a failed acknowledgement changes what that click would deliver.
  let writeRevision = 0;
  const invalidateWriteRequests = () => { writeRevision += 1; };
  const captureWriteRequest = () => {
    const revision = writeRevision;
    const gen = get().projectGen;
    return () => !rt.disposed && !get().openingProject && get().projectGen === gen && revision === writeRevision;
  };
  const capturePrintRequest = () => {
    const pick = selection.snapshot();
    const unchanged = captureWriteRequest();
    // Until a structural write settles, even the same volume number can name another book.
    const stable = !rt.bookChanges && !get().openingProject;
    const active = () => !rt.disposed && !get().openingProject && selection.isVolumePickCurrent(pick);
    return { active, current: () => stable && active() && unchanged() };
  };

  // A selection can leave and return to the same volume. An undo can return to
  // saved content. Neither makes an old response valid again.
  let invalidation = 0;
  const captureOutput = () => {
    const pick = selection.snapshot();
    const revision = rt.editRevision;
    const epoch = invalidation;
    return () => !rt.disposed && !get().openingProject &&
      selection.isVolumePickCurrent(pick) && revision === rt.editRevision && epoch === invalidation;
  };

  // Page numbers and paragraph indices both belong to the inspected layout.
  // Keep the way back while retiring its navigation and spacing check.
  const retireInspectorPages = () => {
    const { inspectorPeek, inspectorNudgeState } = get();
    if (inspectorPeek?.items.length || inspectorNudgeState) {
      set({
        inspectorPeek: inspectorPeek ? { items: [], index: 0 } : null,
        inspectorNudgeState: null,
        dryRunSummary: null,
      });
    }
  };

  const invalidateOutput = (volId?: number) => {
    if (volId === undefined || volId === get().activeVolumeId) {
      invalidation += 1;
      retireInspectorPages();
    }
    if (volId === undefined) {
      rt.compiledByVol.clear();
      rt.lastImposedMeta = null;
    } else {
      rt.compiledByVol.delete(volId);
      if (rt.lastImposedMeta?.volumeId === volId) rt.lastImposedMeta = null;
    }
  };

  const isStillActive = (gen: number, volId: number) =>
    get().projectGen === gen && get().activeVolumeId === volId;

  const tutorial = createTutorialSession(set, get, deps.localStorage, () =>
    pushToast('warn', deps.i18n.t('bookshelf.tutorialChanged')));
  const persistence = createDraftPersistence(set, get, rt, deps, {
    tutorial, markSaved, refreshShelfState, notifyDraftStorageFull, pushToast, waitForOutput,
    hasPendingPatches, pendingBookMutations, pendingBookWrites,
  });

  const beginStructureRead = () => rt.structureReadEpoch;

  const markStructureUnknown = (gen: number) => {
    if (rt.disposed || get().projectGen !== gen) return;
    rt.structureReadEpoch += 1;
    rt.structureUnknownGen = gen;
    rt.structureUnknownEpoch = rt.structureReadEpoch;
    if (!persistence.browserAutosaves()) persistence.cancelDraftSnapshot();
  };

  const noteStructureFresh = (
    gen: number,
    report: StructureReport,
    opts: { readEpoch: number; rescheduleIfDirty?: boolean; schedule?: boolean },
  ): boolean => {
    if (rt.disposed || get().projectGen !== gen) return false;
    const wasUnknown = rt.structureUnknownGen === gen;
    if (wasUnknown && opts.readEpoch < rt.structureUnknownEpoch) {
      return false;
    }
    rt.structureUnknownGen = null;
    if (
      opts.schedule !== false &&
      !persistence.browserAutosaves() &&
      (wasUnknown || opts.rescheduleIfDirty) &&
      get().hasUnsavedChanges
    ) {
      persistence.scheduleDraftSnapshot(report.title, report.asset_bytes);
    }
    return true;
  };

  const clearTimers = () => {
    persistence.cancelDraftSnapshot();
    if (rt.imposeTimer !== null) {
      globalThis.clearTimeout(rt.imposeTimer);
      rt.imposeTimer = null;
    }
    internals.cancelQueuedPreview();
    if (rt.spotlightTimer !== null) {
      globalThis.clearTimeout(rt.spotlightTimer);
      rt.spotlightTimer = null;
    }
    for (const timer of rt.toastTimers.values()) {
      globalThis.clearTimeout(timer);
    }
    rt.toastTimers.clear();
    rt.toastDeadlines.clear();
  };

  return {
    ...createWriteRecovery(set, get, rt, internals, deps, reportProblem),
    tutorial,
    textWrites: createTextWrites(set, get, rt),
    withBusy,
    withStructuralLock,
    whileBooksChange,
    booksSettled,
    pendingBookMutations,
    pendingBookWrites,
    waitForOutput,
    runAction,
    pushToast,
    dismissToast,
    setToastsPaused,
    reportProblem,
    reportFieldRefusal: (error, onInvalid, fix) => reportProblem(error, null, undefined, undefined, onInvalid, fix),
    syncDirtyFlag,
    markUnsaved,
    markSaved,
    syncHistoryDirty,
    clearTextDrafts,
    remapChapterTextDrafts,
    ...persistence,
    beginStructureRead,
    markStructureUnknown,
    noteStructureFresh,
    notifyDraftStorageFull,
    refreshShelfState,
    refreshNativeRecoveryDraft,
    hasPendingPatches,
    waitForPendingPatches,
    clearPendingPatches,
    withQueuedOptimistic,
    isStillActive,
    captureWriteRequest,
    capturePrintRequest,
    invalidateWriteRequests,
    captureOutput,
    invalidateOutput,
    retireInspectorPages,
    clearTimers,
  };
}
