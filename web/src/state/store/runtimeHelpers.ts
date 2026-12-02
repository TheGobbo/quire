import { humanizeError } from '@/client/humanizeError';
import type { ChapterView, QuireClient, VolumeSettingsView } from '@/client/types';
import type { ToastNotice } from '@/ui';
import {
  applyOptimisticImposition,
  applyOptimisticTypography,
  ENGINE_MAX_UNDO_DEPTH,
  MAX_PROBLEMS,
  writeStoredProblems,
} from './helpers';
import type { BusyKind, StoreGet, StoreSet, StudioDeps, StudioRuntime } from './types';

export interface RuntimeHelpers {
  withBusy: <T>(label: string, fn: () => Promise<T>, kind?: BusyKind) => Promise<T>;
  withStructuralLock: <T>(fn: () => Promise<T>) => Promise<T>;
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
  reportProblem: (raw: string, context: string | null, shown?: string) => void;
  syncDirtyFlag: (committedDirty?: boolean) => void;
  markUnsaved: () => void;
  markSaved: (revAtSave: number, undoDepthAtSave: number) => void;
  syncHistoryDirty: (currentUndoDepth: number) => void;
  clearTextDrafts: () => void;
  remapChapterTextDrafts: (
    nodeId: number,
    deletedIndices: number[],
    nextChapter?: ChapterView,
  ) => void;
  scheduleDraftSnapshot: (title: string, assetBytes?: number) => void;
  waitForPendingPatches: () => Promise<void>;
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

  const dismissToast = (id: number) => {
    const timer = rt.toastTimers.get(id);
    if (timer !== undefined) {
      globalThis.clearTimeout(timer);
      rt.toastTimers.delete(id);
    }
    set((s) => ({ toasts: s.toasts.filter((item) => item.id !== id) }));
  };

  const pushToast = (
    tone: ToastNotice['tone'],
    message: string,
    action?: ToastNotice['action'],
  ) => {
    const id = rt.toastSeq++;
    // Stack up to 3 distinct concurrent notices, collapsing identical active toasts.
    set((s) => {
      const deduped = s.toasts.filter((item) => !(item.tone === tone && item.message === message));
      return {
        lastToast: message,
        toasts: [...deduped.slice(-2), { id, tone, message, action }],
      };
    });
    if (!rt.disposed) {
      const timer = globalThis.setTimeout(
        () => {
          rt.toastTimers.delete(id);
          set((s) => ({ toasts: s.toasts.filter((item) => item.id !== id) }));
        },
        tone === 'danger' || tone === 'warn' ? 7000 : 4500,
      );
      rt.toastTimers.set(id, timer);
    }
  };

  const reportProblem = (raw: string, context: string | null, shown?: string) => {
    const now = Date.now();
    if (rt.lastProblem && rt.lastProblem.raw === raw && now - rt.lastProblem.at < 2000) {
      return;
    }
    rt.lastProblem = { raw, at: now };
    const human = humanizeError(raw, deps.i18n.t);
    const message = shown ?? human.message;
    console.warn(`[quire] ${context ?? 'operation'} failed: ${raw}`);
    set((s) => {
      const next = [
        { id: rt.problemSeq++, at: now, context, message, raw },
        ...s.problemLog,
      ].slice(0, MAX_PROBLEMS);
      writeStoredProblems(deps.sessionStorage, next);
      return { lastError: raw, problemLog: next };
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
        set({ lastError: null });
        return await fn(client);
      } catch (err) {
        reportProblem(err instanceof Error ? err.message : String(err), busy ?? null);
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
    // Only invalidate the saved undo anchor if the new edit branched past it (depth <= saved)
    // or hit the engine's undo cap (where older states may have been evicted).
    const depth = get().structure?.undo_depth;
    if (
      rt.savedUndoDepth !== null &&
      (depth === undefined || depth <= rt.savedUndoDepth || depth >= ENGINE_MAX_UNDO_DEPTH)
    ) {
      rt.savedUndoDepth = null;
    }
    syncDirtyFlag(true);
  };

  const markSaved = (revAtSave: number, undoDepthAtSave: number) => {
    if (revAtSave !== rt.editRevision) return;
    rt.savedRevision = revAtSave;
    rt.savedUndoDepth = undoDepthAtSave;
    syncDirtyFlag(false);
  };

  const syncHistoryDirty = (currentUndoDepth: number) => {
    if (rt.savedUndoDepth !== null && currentUndoDepth === rt.savedUndoDepth) {
      rt.savedRevision = rt.editRevision;
      syncDirtyFlag(false);
    } else {
      rt.editRevision += 1;
      syncDirtyFlag(true);
    }
  };

  // Drop drafts and selection whenever block indices can shift globally (e.g. undo/redo/close).
  const clearTextDrafts = () => {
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
    nextChapter?: ChapterView,
  ) => {
    const prefix = `${nodeId}:`;
    const deletedSet = new Set(deletedIndices);
    const sortedDeleted = Array.from(deletedSet).sort((a, b) => a - b);
    const remapKey = (key: string): string | null => {
      if (!key.startsWith(prefix)) return key;
      const idx = Number(key.slice(prefix.length));
      if (!Number.isInteger(idx) || idx < 0) return null;
      if (deletedSet.has(idx)) return null;
      let shift = 0;
      for (const d of sortedDeleted) {
        if (d < idx) shift += 1;
        else break;
      }
      return `${nodeId}:${idx - shift}`;
    };
    set((s) => {
      const nextDrafts: typeof s.textDrafts = {};
      for (const [k, v] of Object.entries(s.textDrafts)) {
        const mapped = remapKey(k);
        if (mapped !== null) nextDrafts[mapped] = v;
      }
      const nextErrors: typeof s.textBlockErrors = {};
      for (const [k, v] of Object.entries(s.textBlockErrors)) {
        const mapped = remapKey(k);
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
    const delayMs = get().memoryProfile === 'low_memory' ? 5000 : 1400;
    rt.draftTimer = globalThis.setTimeout(async () => {
      rt.draftTimer = null;
      if (rt.draftInFlight || rt.disposed) return;
      rt.draftInFlight = true;
      const gen = get().projectGen;
      try {
        const bytes = await client.exportProjectArchive();
        // A book closed or replaced meanwhile must not leave its draft behind.
        if (gen !== get().projectGen || rt.disposed) return;
        await deps.draftStore.saveDraft(title, bytes);
      } catch {
        // Best-effort draft save (fatal WASM OOMs still surface via onFatalReset).
      } finally {
        rt.draftInFlight = false;
      }
    }, delayMs);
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

  const withQueuedOptimistic = (volId: number, base: VolumeSettingsView): VolumeSettingsView => {
    let shown = base;
    const typo = rt.typoPendingByVol.get(volId);
    if (typo) shown = applyOptimisticTypography(shown, typo.patch);
    const imp = rt.impPendingByVol.get(volId);
    if (imp) shown = applyOptimisticImposition(shown, imp.patch);
    return shown;
  };

  const isStillActive = (gen: number, volId: number) =>
    get().projectGen === gen && get().activeVolumeId === volId;

  const clearTimers = () => {
    if (rt.draftTimer !== null) {
      globalThis.clearTimeout(rt.draftTimer);
      rt.draftTimer = null;
    }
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
  };

  return {
    withBusy,
    withStructuralLock,
    runAction,
    pushToast,
    dismissToast,
    reportProblem,
    syncDirtyFlag,
    markUnsaved,
    markSaved,
    syncHistoryDirty,
    clearTextDrafts,
    remapChapterTextDrafts,
    scheduleDraftSnapshot,
    waitForPendingPatches,
    withQueuedOptimistic,
    isStillActive,
    clearTimers,
  };
}
