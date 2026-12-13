import { humanizeError } from '@/client/humanizeError';
import { sumShelfBytes } from '@/client/shelf';
import type { ChapterView, MemoryProfile, QuireClient, VolumeSettingsView } from '@/client/types';
import type { ToastNotice } from '@/ui';
import {
  applyOptimisticImposition,
  applyOptimisticTypography,
  cacheCompiledVolume,
  ENGINE_MAX_UNDO_DEPTH,
  MAX_PROBLEMS,
  writeStoredProblems,
} from './helpers';
import type {
  BusyKind,
  CachedVolumeCompile,
  StoreGet,
  StoreSet,
  StudioDeps,
  StudioRuntime,
} from './types';

const MIB = 1024 * 1024;
export const COMPILED_PDF_CACHE_BYTE_CAP: Record<MemoryProfile, number> = {
  low_memory: 64 * MIB,
  balanced: 192 * MIB,
  fast: 384 * MIB,
};

/**
 * Stores a compiled volume in `rt.compiledByVol` (respecting the volume-count LRU and
 * low_memory/PDF rules) and evicts the oldest non-current volume entries whenever total
 * cached PDF bytes exceed the active memory profile's heap budget.
 */
export function storeCompiledPdf(
  rt: Pick<StudioRuntime, 'compiledByVol'>,
  volumeId: number,
  entry: CachedVolumeCompile,
  memoryProfile: MemoryProfile,
  isPdfProject = false,
): void {
  cacheCompiledVolume(rt.compiledByVol, volumeId, entry, memoryProfile, isPdfProject);
  const capBytes = COMPILED_PDF_CACHE_BYTE_CAP[memoryProfile] ?? COMPILED_PDF_CACHE_BYTE_CAP.balanced;
  let totalBytes = 0;
  for (const cached of rt.compiledByVol.values()) {
    totalBytes += cached.compiledPdfBytes?.byteLength ?? 0;
  }
  if (totalBytes <= capBytes) return;
  // Map iterates oldest-first; drop oldest non-current volumes until total bytes fit under budget.
  for (const [vid, cached] of rt.compiledByVol) {
    if (totalBytes <= capBytes) break;
    if (vid === volumeId) continue;
    totalBytes -= cached.compiledPdfBytes?.byteLength ?? 0;
    rt.compiledByVol.delete(vid);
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

export interface RuntimeHelpers {
  withBusy: <T>(label: string, fn: () => Promise<T>, kind?: BusyKind) => Promise<T>;
  withStructuralLock: <T>(fn: () => Promise<T>) => Promise<T>;
  whileBooksChange: <T>(fn: () => Promise<T>) => Promise<T>;
  booksSettled: () => Promise<void> | null;
  runAction: <T>(
    fn: (client: QuireClient) => Promise<T>,
    busy?: string,
    kind?: BusyKind,
  ) => Promise<T | null>;
  pushToast: (
    tone: ToastNotice['tone'],
    message: string,
    action?: ToastNotice['action'],
  ) => void;
  dismissToast: (id: number) => void;
  setToastsPaused: (paused: boolean) => void;
  reportProblem: (errOrRaw: unknown, context: string | null, shown?: string) => void;
  syncDirtyFlag: (committedDirty?: boolean) => void;
  markUnsaved: () => void;
  markSaved: (revAtSave: number, undoDepthAtSave: number) => void;
  syncHistoryDirty: (currentUndoDepth: number, historyEvicted?: boolean) => void;
  clearTextDrafts: (nodeIds?: readonly number[]) => void;
  remapChapterTextDrafts: (
    nodeId: number,
    deletedIndices: number[],
    nextChapter?: ChapterView,
  ) => void;
  scheduleDraftSnapshot: (title: string, assetBytes?: number) => void;
  notifyDraftStorageFull: (maxEntries: number, includeManageAction?: boolean) => void;
  refreshShelfState: (opts?: {
    afterOom?: boolean;
    preferredOomDocId?: string | null;
    isCancelled?: () => boolean;
    reportError?: boolean;
  }) => Promise<void>;
  refreshNativeRecoveryDraft: (
    isCancelled?: () => boolean,
    preferredDocId?: string | null,
  ) => Promise<void>;
  hasPendingPatches: () => boolean;
  waitForPendingPatches: () => Promise<void>;
  clearPendingPatches: () => void;
  withQueuedOptimistic: (volId: number, base: VolumeSettingsView) => VolumeSettingsView;
  isStillActive: (gen: number, volId: number) => boolean;
  clearTimers: () => void;
}

export function createRuntimeHelpers(
  set: StoreSet,
  get: StoreGet,
  rt: StudioRuntime,
  deps: StudioDeps,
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

  const dismissToast = (id: number) => {
    const timer = rt.toastTimers.get(id);
    if (timer !== undefined) {
      globalThis.clearTimeout(timer);
      rt.toastTimers.delete(id);
    }
    rt.toastDeadlines.delete(id);
    set((s) => ({ toasts: s.toasts.filter((item) => item.id !== id) }));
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

  const pushToast = (
    tone: ToastNotice['tone'],
    message: string,
    action?: ToastNotice['action'],
  ) => {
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
      const overflow = Math.max(0, deduped.length - 2);
      for (let i = 0; i < overflow; i += 1) {
        removedIds.push(deduped[i].id);
      }
      return {
        lastToast: message,
        toasts: [...deduped.slice(-2), { id, tone, message, action }],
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
    scheduleToastTimer(id, tone === 'danger' || tone === 'warn' ? 7000 : 4500);
  };

  const reportProblem = (errOrRaw: unknown, context: string | null, shown?: string) => {
    const raw = errOrRaw instanceof Error ? errOrRaw.message : String(errOrRaw);
    const now = Date.now();
    if (rt.lastProblem && rt.lastProblem.raw === raw && now - rt.lastProblem.at < 2000) {
      return;
    }
    rt.lastProblem = { raw, at: now };
    const human = humanizeError(errOrRaw, deps.i18n.t);
    const message = shown ?? human.message;
    console.warn(`[quire] ${context ?? 'operation'} failed: ${raw}`);
    set((s) => {
      const next = [
        { id: rt.problemSeq++, at: now, context, message, raw, rawIsCause: human.rawIsCause },
        ...s.problemLog,
      ].slice(0, MAX_PROBLEMS);
      writeStoredProblems(deps.sessionStorage, next);
      return { lastError: raw, lastOversizeError: human.oversize ?? null, problemLog: next };
    });
    pushToast(human.kind === 'oversize' ? 'warn' : 'danger', message, {
      label: deps.i18n.t('diagnostics.toastDetails'),
      onClick: () => get().openDiagnostics(),
    });
  };

  const runAction = async <T>(
    fn: (client: QuireClient) => Promise<T>,
    busy?: string,
    kind: BusyKind = 'structural',
  ): Promise<T | null> => {
    const client = get().client;
    if (!client) return null;
    const exec = async (): Promise<T | null> => {
      try {
        set({ lastError: null, lastOversizeError: null });
        return await fn(client);
      } catch (err) {
        reportProblem(err, busy ?? null);
        return null;
      }
    };
    return busy ? withBusy(busy, exec, kind) : exec();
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
    rt.lastUndoDepth = depth ?? null;
    // Invalidate the saved undo anchor whenever the depth is unknown, the new edit branched at
    // or past the saved depth, the engine hit its undo cap, or a forward edit did not advance
    // undo depth by exactly 1 (text/asset memory-budget eviction shifted older snapshots down).
    if (
      rt.savedUndoDepth !== null &&
      (depth === undefined ||
        depth <= rt.savedUndoDepth ||
        depth >= ENGINE_MAX_UNDO_DEPTH ||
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
    rt.lastUndoDepth = currentUndoDepth;
    if (historyEvicted) {
      rt.savedUndoDepth = null;
    }
    if (rt.savedUndoDepth !== null && currentUndoDepth === rt.savedUndoDepth) {
      rt.savedRevision = rt.editRevision;
      syncDirtyFlag(false);
    } else {
      rt.editRevision += 1;
      syncDirtyFlag(true);
    }
  };

  // Drop drafts and selection globally, or scoped to specific chapter node IDs.
  const clearTextDrafts = (nodeIds?: readonly number[]) => {
    if (!nodeIds) {
      rt.textDraftBases.clear();
      const dirty = rt.editRevision !== rt.savedRevision;
      set({ textDrafts: {}, textBlockErrors: {}, textSelection: null, hasUnsavedChanges: dirty });
      return;
    }
    if (nodeIds.length === 0) return;
    const targetSet = new Set(nodeIds);
    const matchesTarget = (key: string): boolean => {
      const sep = key.indexOf(':');
      if (sep <= 0) return false;
      const parsed = Number(key.slice(0, sep));
      return Number.isInteger(parsed) && targetSet.has(parsed);
    };
    for (const k of Array.from(rt.textDraftBases.keys())) {
      if (matchesTarget(k)) rt.textDraftBases.delete(k);
    }
    set((s) => {
      const nextDrafts: typeof s.textDrafts = {};
      for (const [k, v] of Object.entries(s.textDrafts)) {
        if (!matchesTarget(k)) nextDrafts[k] = v;
      }
      const nextErrors: typeof s.textBlockErrors = {};
      for (const [k, v] of Object.entries(s.textBlockErrors)) {
        if (!matchesTarget(k)) nextErrors[k] = v;
      }
      const nextSel =
        s.textSelection && targetSet.has(s.textSelection.nodeId) ? null : s.textSelection;
      const dirty = rt.editRevision !== rt.savedRevision || Object.keys(nextDrafts).length > 0;
      return {
        textDrafts: nextDrafts,
        textBlockErrors: nextErrors,
        textSelection: nextSel,
        hasUnsavedChanges: dirty,
      };
    });
  };

  // Drop drafts/errors on deleted indices and shift surviving same-chapter drafts down so
  // deleting another block never wipes an unrelated open draft in the same or other chapters.
  // When `nextChapter` is provided, drafts and `activeChapter` swap in one atomic store update
  // so dirty draft editors never flash onto a shifted neighbor block for a frame.
  const remapChapterTextDrafts = (
    nodeId: number,
    deletedIndices: number[],
    nextChapter?: ChapterView,
  ) => {
    const deletedSet = new Set(deletedIndices);
    const sortedDeleted = Array.from(deletedSet).sort((a, b) => a - b);
    const nextBases = new Map<string, { text: string; markup: string | null }>();
    for (const [k, v] of rt.textDraftBases.entries()) {
      const mapped = remapDeletedBlockKey(k, nodeId, sortedDeleted, deletedSet);
      if (mapped !== null) nextBases.set(mapped, v);
    }
    rt.textDraftBases = nextBases;
    set((s) => {
      const nextDrafts: typeof s.textDrafts = {};
      for (const [k, v] of Object.entries(s.textDrafts)) {
        const mapped = remapDeletedBlockKey(k, nodeId, sortedDeleted, deletedSet);
        if (mapped !== null) nextDrafts[mapped] = v;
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
        hasUnsavedChanges: dirty,
        ...(nextChapter !== undefined ? { activeChapter: nextChapter } : {}),
      };
    });
  };

  const refreshShelfState = async (opts?: {
    afterOom?: boolean;
    preferredOomDocId?: string | null;
    isCancelled?: () => boolean;
    reportError?: boolean;
  }): Promise<void> => {
    const shelf = rt.shelf;
    if (!shelf) return;
    const seq = ++rt.shelfRefreshSeq;
    const listed = await shelf.list();
    if (rt.disposed || opts?.isCancelled?.()) return;
    if (listed.kind !== 'ok') {
      if (opts?.reportError) {
        if (shelf.kind === 'browser_storage') {
          pushToast('warn', deps.i18n.t('toast.draftStorageUnavailable'));
        } else {
          throw listed.error ?? new Error(deps.i18n.t('toast.draftStorageUnavailable'));
        }
      }
      return;
    }
    const isLatestList = seq === rt.shelfRefreshSeq;
    if (!isLatestList && !opts?.afterOom) return;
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
  };

  const refreshNativeRecoveryDraft = async (
    isCancelled?: () => boolean,
    preferredDocId?: string | null,
  ): Promise<void> => {
    const seq = ++rt.nativeRecoveryRefreshSeq;
    const res = await deps.browserDraftStore.list();
    if (
      res.kind !== 'ok' ||
      rt.disposed ||
      isCancelled?.() ||
      seq !== rt.nativeRecoveryRefreshSeq
    ) {
      return;
    }
    const preferred = preferredDocId
      ? res.entries.find((e) => e.id === preferredDocId && e.lockState !== 'other_tab')
      : undefined;
    const candidate = preferred ?? res.entries.find((e) => e.lockState !== 'other_tab') ?? null;
    set({ recoveredDraft: candidate });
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

  const scheduleDraftSnapshot = (title: string, assetBytes?: number) => {
    const client = get().client;
    if (!client || !client.info.capabilities.draftRecovery || rt.disposed) return;
    // On Local Native, skip large image-heavy browser IndexedDB snapshots (>= 4 MB) to avoid
    // downloading multi-megabyte archives over HTTP on every edit (use Local Bookshelf instead).
    if (client.info.mode === 'local_native' && (assetBytes ?? 0) >= 4 * 1024 * 1024) {
      return;
    }
    if (rt.draftTimer !== null) {
      globalThis.clearTimeout(rt.draftTimer);
    }
    const scheduledGen = get().projectGen;
    const scheduledDocId = deps.browserDraftStore.getActiveDocId();
    const delayMs = get().memoryProfile === 'low_memory' ? 5000 : 1400;
    rt.draftTimer = globalThis.setTimeout(async () => {
      rt.draftTimer = null;
      if (rt.disposed || scheduledGen !== get().projectGen) return;
      if (rt.draftInFlight) {
        rt.draftPendingReschedule = { gen: scheduledGen, title, assetBytes };
        return;
      }
      rt.draftInFlight = true;
      rt.draftPendingReschedule = null;
      const gen = get().projectGen;
      const writeSeq = rt.draftWriteSeq;
      const stillCurrent = () =>
        gen === get().projectGen && !rt.disposed && writeSeq === rt.draftWriteSeq;
      try {
        const bytes = await client.exportProjectArchive();
        // Drop if project changed, an explicit save/delete occurred meanwhile, or active doc switched.
        if (!stillCurrent()) return;
        let docId = deps.browserDraftStore.getActiveDocId();
        if (scheduledDocId && docId && docId !== scheduledDocId) return;
        if (!docId) {
          docId = await deps.browserDraftStore.startNewDoc(stillCurrent);
          if (!docId) return;
          set({ activeShelfDocId: docId });
        }
        const res = await deps.browserDraftStore.save(
          docId,
          title,
          bytes,
          get().structure?.source_kind,
          { autosave: true },
        );
        if (!stillCurrent()) return;
        if (res.kind === 'saved') {
          rt.draftBlockedByFull = false;
          rt.shelfCapacityFreed = false;
          if (rt.shelf?.kind === 'browser_storage') {
            if (get().shelfUsage !== null) {
              rt.shelfRefreshSeq += 1;
              set((s) => {
                if (s.shelfUsage === null) return s;
                const nextEntries = [
                  ...s.bookshelf.filter((e) => e.id !== res.entry.id),
                  res.entry,
                ].sort((a, b) => b.savedAtUnix - a.savedAtUnix || a.id.localeCompare(b.id));
                return {
                  bookshelf: nextEntries,
                  shelfUsage: {
                    ...s.shelfUsage,
                    count: nextEntries.length,
                    totalBytes: sumShelfBytes(nextEntries),
                  },
                };
              });
            } else {
              await refreshShelfState({ isCancelled: () => gen !== get().projectGen });
            }
          }
        } else if (res.kind === 'full') {
          rt.draftBlockedByFull = true;
          if (get().hasUnsavedChanges && rt.draftFullWarnedGen !== gen) {
            rt.draftFullWarnedGen = gen;
            notifyDraftStorageFull(res.maxEntries, rt.shelf?.kind === 'browser_storage');
          }
        }
      } catch {
        // Best-effort draft save (fatal WASM OOMs still surface via onFatalReset).
      } finally {
        rt.draftInFlight = false;
        const takePending = () => {
          const p = rt.draftPendingReschedule;
          rt.draftPendingReschedule = null;
          return p;
        };
        const pending = takePending();
        if (pending && !rt.disposed && pending.gen === get().projectGen) {
          scheduleDraftSnapshot(pending.title, pending.assetBytes);
        }
      }
    }, delayMs);
  };

  const hasPendingPatches = () => {
    const gen = get().projectGen;
    if (rt.typoInFlightGen === gen || rt.impInFlightGen === gen) return true;
    for (const entry of rt.typoPendingByVol.values()) {
      if (entry.gen === gen) return true;
    }
    for (const entry of rt.impPendingByVol.values()) {
      if (entry.gen === gen) return true;
    }
    return false;
  };

  const waitForPendingPatches = async () => {
    while (
      rt.typoInFlight ||
      rt.typoPendingByVol.size > 0 ||
      rt.impInFlight ||
      rt.impPendingByVol.size > 0
    ) {
      if (rt.typoInFlight) {
        await new Promise<void>((resolve) => rt.typoWaiters.push(resolve));
      }
      if (rt.impInFlight) {
        await new Promise<void>((resolve) => rt.impWaiters.push(resolve));
      }
      if (!rt.typoInFlight && !rt.impInFlight) break;
    }
  };

  const clearPendingPatches = () => {
    for (const entry of rt.typoPendingByVol.values()) {
      for (const resolve of entry.resolvers) resolve(false);
    }
    rt.typoPendingByVol.clear();
    for (const entry of rt.impPendingByVol.values()) {
      for (const resolve of entry.resolvers) resolve(false);
    }
    rt.impPendingByVol.clear();
  };

  const withQueuedOptimistic = (volId: number, base: VolumeSettingsView): VolumeSettingsView => {
    const gen = get().projectGen;
    let shown = base;
    const typo = rt.typoPendingByVol.get(volId);
    if (typo && typo.gen === gen) shown = applyOptimisticTypography(shown, typo.patch);
    const imp = rt.impPendingByVol.get(volId);
    if (imp && imp.gen === gen) shown = applyOptimisticImposition(shown, imp.patch);
    return shown;
  };

  const isStillActive = (gen: number, volId: number) =>
    get().projectGen === gen && get().activeVolumeId === volId;

  const clearTimers = () => {
    if (rt.draftTimer !== null) {
      globalThis.clearTimeout(rt.draftTimer);
      rt.draftTimer = null;
    }
    rt.draftPendingReschedule = null;
    if (rt.imposeTimer !== null) {
      globalThis.clearTimeout(rt.imposeTimer);
      rt.imposeTimer = null;
    }
    if (rt.previewDebounceTimer !== null) {
      globalThis.clearTimeout(rt.previewDebounceTimer);
      rt.previewDebounceTimer = null;
    }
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
    withBusy,
    withStructuralLock,
    whileBooksChange,
    booksSettled,
    runAction,
    pushToast,
    dismissToast,
    setToastsPaused,
    reportProblem,
    syncDirtyFlag,
    markUnsaved,
    markSaved,
    syncHistoryDirty,
    clearTextDrafts,
    remapChapterTextDrafts,
    scheduleDraftSnapshot,
    notifyDraftStorageFull,
    refreshShelfState,
    refreshNativeRecoveryDraft,
    hasPendingPatches,
    waitForPendingPatches,
    clearPendingPatches,
    withQueuedOptimistic,
    isStillActive,
    clearTimers,
  };
}
