import {
  deleteBrowserDictionary, getBrowserDictionary, listBrowserDictionaries, putBrowserDictionary,
  type StoredBrowserDictionary,
} from './browserDictionaryStore';
import { assetBatchCommand, packAssetBatch } from './assetBatch';
import { replaceTextArgs, smartTypographyArgs } from './editArgs';
import { APP_VERSION } from './version';
import {
  loadBrowserAssets,
  type StoredAssetIdentity,
  type UnsavedArtwork,
} from './browserAssetStore';
import {
  abandonedFontOwners,
  abandonOwnerSentinelsInStorage,
  clearAbandonedFontOwners,
  FONT_QUARANTINE_STORAGE_KEY,
  fontQuarantinePolicy,
  acquireCompileOwnerLock,
  createCompileOwnerId,
  queryLiveFontOwners,
  readQuarantinedFontsFromStorage,
  readFontQuarantineSnapshot,
  withQuarantineStateLock,
  writeRawFontQuarantineJson,
} from './fontQuarantine';
import {
  parseErrorDetail,
  QuireError,
  type ActiveFontRef,
  type AcceptedWordsReport,
  type DictionaryArchiveInput,
  type DictionaryArchiveResult,
  type DictionaryInfo,
  type DictionaryPairInput,
  type ListWordOccurrencesArgs,
  type WordOccurrencesReport,
  type WordReviewOptions,
  type WordReviewReport,
  type AppendInput,
  type ApplyReplaceManuscriptArgs,
  type AssetBatchApplyReport,
  type AssetBatchSelection,
  type AssetBatchSelectionReport,
  type AssetBatchStageReport,
  type StructuredWarning,
  type AssetBinary,
  type BookDiagnostics,
  type BootProgress,
  type ChapterBreakReport,
  type ChapterPreview,
  type ChapterView,
  type CombineInput,
  type CraftRegisterResult,
  type EditBlockResult,
  type ExportedArchive,
  type ExportedManuscript,
  type PrintExport,
  type ExportManuscriptInput,
  type ExportPresetArgs,
  type FindChapterBreaksArgs,
  type FontRegisterResult,
  type FontUploadName,
  type FontRemoval,
  type ImageDiagnostic,
  type ImageDpiCapsReport,
  type ImageSpec,
  type ImageSpecPatch,
  type ImposedOutput,
  type ImpositionPatch,
  type SettingResetFields,
  type ImpositionPreviewQuery,
  type ImpositionPreviewResult,
  type ImpositionSpec,
  type LibraryChange,
  type LiteraryMergeResult,
  type LocalAssetListing,
  type MemoryProfile,
  type NodeId,
  type NodeKind,
  type NudgeReport,
  type PhysicalSplitSpec,
  type PresetApplied,
  type PresetExported,
  type PresetInspection,
  type PreviewPageKind,
  type QuarantinedFontEntry,
  type QuireClient,
  type RedoReport,
  type ReplaceManuscriptStageOptions,
  type ReplaceManuscriptStageReport,
  type ReplaceReport,
  type ReplaceTextOptions,
  type SmartTypographyOptions,
  type SplitLiteraryResult,
  type BlockRepairResult,
  type MoveDirection,
  type SplitPoint,
  type SplitPreviewReport,
  type StagedBatchFilePayload,
  type RuntimeInfo,
  type StructurePolicy,
  type StructureReport,
  type TypographyCleanReport,
  type TypographyPatch,
  type TypographyPreviewReport,
  type UndoReport,
  type VolumeEstimate,
  type VolumeSettingsView,
} from './types';
import type { CoreCommand, SetSessionLimitsArgs } from './generated/core';

interface CompileGuard {
  generation: number;
  revision: number;
  sessionEpoch: number;
  ownerId?: string;
}

/** Internal signal thrown before `postMessage` when an intervening mutation invalidated font evidence. */
class StaleFontEvidenceError extends Error {}

const MAX_SENTINEL_RETRIES = 6;

const READ_ONLY_WORKER_METHODS = new Set<string>([
  'init',
  'ping',
  'activeUserFontRefs',
  'previewUserFontRefs',
  'setCompileFontOwnerInFlight',
  'finishCompileFontOwner',
  'recordOomFontOwners',
  'listLocalAssets',
  'getCompiledPdf',
  'compileBook',
  'imposePdf',
  'calibrationSheetPdf',
  'exportAllSignaturesZip',
  'exportTestPrintPdf',
  'exportProjectArchive',
  'exportManuscript',
  'getBookshelfCover',
  'listBookshelf',
  'listDictionaries',
  'listCustomAssets',
]);

const READ_ONLY_CORE_COMMANDS = new Set<string>([
  'inspect_structure',
  'read_chapter',
  'get_volume_settings',
  'preview_chapter',
  'preview_imposition',
  'inspect_images',
  'review_words',
  'list_word_occurrences',
  'list_accepted_words',
  'find_chapter_breaks',
  'export_preset',
  'inspect_preset',
]);

/**
 * Fail-closed check: only explicitly non-mutating worker requests skip bumping
 * `sessionMutationEpoch`, so any project, exclusion, typography, or font change interleaved
 * between a font-ref lookup and a compile/preview invalidates the stale evidence before dispatch.
 */
function isReadOnlyWorkerRequest(method: string, args: unknown[]): boolean {
  if (READ_ONLY_WORKER_METHODS.has(method)) return true;
  if (method !== 'command') return false;
  const cmd = args[0];
  if (typeof cmd !== 'object' || cmd === null) return false;
  const record = cmd as Record<string, unknown>;
  const keys = Object.keys(record);
  if (keys.length !== 1) return false;
  const key = keys[0];
  if (READ_ONLY_CORE_COMMANDS.has(key)) return true;
  if (key === 'set_typography' || key === 'nudge_trailing_pages') {
    const payload = record[key];
    return typeof payload === 'object' && payload !== null && (payload as { dry_run?: boolean }).dry_run === true;
  }
  if (key === 'edit_text') {
    const payload = record[key];
    if (typeof payload !== 'object' || payload === null) return false;
    const inner = payload as { smart_typography?: { dry_run?: boolean }; replace?: { dry_run?: boolean } };
    return inner.smart_typography?.dry_run === true || inner.replace?.dry_run === true;
  }
  return false;
}

interface PendingCall {
  resolve: (value: unknown) => void;
  reject: (err: Error) => void;
  compileOwnerId?: string;
}

function guessImageMimeOptional(filename: string): string {
  const dot = filename.lastIndexOf('.');
  if (dot < 0) return '';
  const ext = filename.slice(dot + 1).toLowerCase();
  switch (ext) {
    case 'svg':
      return 'image/svg+xml';
    case 'jpg':
    case 'jpeg':
      return 'image/jpeg';
    case 'webp':
      return 'image/webp';
    case 'gif':
      return 'image/gif';
    case 'png':
      return 'image/png';
    default:
      return '';
  }
}

function guessImageMime(filename: string): string {
  return guessImageMimeOptional(filename) || 'image/png';
}

/** Result of a core quarantine transition that may change the `quarantined` list. */
interface QuarantineTransition {
  state_json: string;
  quarantined: QuarantinedFontEntry[];
  blocked: string[];
}

function quarantinedDigests(entries: readonly QuarantinedFontEntry[]): string[] {
  return entries.map((e) => e.digest);
}

/** Typography patch fields that name a family the dry run may load beyond the saved settings. */
function patchFontFamilies(patch: TypographyPatch): string[] {
  const families = [
    patch.font_family,
    patch.chapter_heading_font,
    patch.monospace_font,
    patch.drop_cap?.mode === 'typographic' ? patch.drop_cap.font_family : undefined,
  ];
  return families.filter((f): f is string => typeof f === 'string' && f.trim() !== '');
}

const DICTIONARY_REV_STORAGE_KEY = 'quire.dictionaries.rev';

const FATAL_WASM_ERROR_CODES = new Set(['wasm_panic', 'wasm_oom']);
const FATAL_WASM_OOM_RE =
  /WASM out of memory|out of memory|memory access out of bounds|WebAssembly\.Memory|allocation failed/i;
const FATAL_WASM_ERROR_RE =
  /WASM panic:|WASM out of memory|out of memory|memory access out of bounds|WebAssembly\.Memory|allocation failed|RuntimeError:\s*unreachable|^unreachable$|recursive use of an object/i;

export class WasmWorkerQuireClient implements QuireClient {
  private worker: Worker | null = null;
  private initPromise: Promise<RuntimeInfo> | null = null;
  private initialized = false;
  private memoryProfile: MemoryProfile = 'balanced';
  private maxCompilePagesOverride: number | null = null;
  private seq = 1;
  private pending = new Map<number, PendingCall>();
  private fatalListeners = new Set<(rawError: string, code?: string) => void>();
  private assetStorageFailureListeners = new Set<(reason?: 'quarantine') => void>();
  private libraryListeners = new Set<(bookChanged: boolean) => void>();
  private quarantineWarning = false;
  private observedQuarantine: string | null = '{}';
  private appliedPolicy = '{}';
  private policyRevision = 0;
  /** Monotonic counter bumped synchronously before every mutating worker request. */
  private sessionMutationEpoch = 0;
  /** pagehide, disposal or worker replacement invalidates even an owner
   * still looking up refs or waiting for its liveness lock. */
  private ownerGeneration = 0;
  private blockedDigests: string[] = [];
  /** A failed write or a denied read on respawn must not lose the active refs. */
  private ownerEvidence = new Map<string, { refs: ActiveFontRef[]; armed: boolean }>();
  private loadedUserFonts = new Map<string, Uint8Array>();
  /** Keep preflight, IndexedDB write and registry rebuild together across worker calls. */
  private fontChanges: Promise<unknown> = Promise.resolve();
  // A failed replacement leaves the previous bytes on disk. Worker restart must
  // preserve the session version and check the same prior identity on retry.
  private unsavedFonts = new Map<string, StoredAssetIdentity | undefined>();
  private unsavedArtwork = new Map<string, UnsavedArtwork>();
  private onBootProgress?: (progress: BootProgress) => void;
  /** True while the open book may carry archive-embedded fonts (set by `loadProjectArchive`). */
  private archiveMayHoldFonts = false;
  /** Compile owners whose guarded call is still running, with each owner's liveness lock release. */
  private inFlightCompileOwners = new Map<string, () => void>();
  /** Owners whose guarded call already returned and are only awaiting storage cleanup. */
  private pendingClearOwners = new Map<string, () => void>();
  /** One owner-ID batch per fatal `wasm_oom` event, settled as one core transition on next init. */
  private pendingOomBatches: Array<{ owners: string[]; releases: Array<() => void> }> = [];
  private pendingCrashOwners: string[] = [];
  /** Serializes this tab's read, transition, and write of the stored quarantine state. */
  private quarantineChain: Promise<unknown> = Promise.resolve();
  /** IndexedDB holds whole archives. Keep at most one visible thumbnail read in flight. */
  private coverReads: Promise<void> = Promise.resolve();
  private readonly onPageHide = () => this.abandonCompileOwners();
  private readonly onStorage = (event: StorageEvent) => {
    if (event.key === DICTIONARY_REV_STORAGE_KEY || event.key === null) {
      this.dictionaryRev++;
      this.activeDictionaryInfo = null;
    }
    if (this.initialized && (event.key === FONT_QUARANTINE_STORAGE_KEY || event.key === null)) {
      void this.checkLibrary().catch(() => this.reportStorageFailure('quarantine'));
    }
  };

  constructor(onBootProgress?: (progress: BootProgress) => void) {
    this.onBootProgress = onBootProgress;
    // A deliberate reload or tab close during a preview is not a crash: drop this tab's
    // sentinels so the next boot does not quarantine the fonts that were in use.
    if (typeof window !== 'undefined') {
      window.addEventListener('pagehide', this.onPageHide);
      window.addEventListener('storage', this.onStorage);
    }
  }

  private abandonCompileOwners(): void {
    this.ownerGeneration++;
    const oomOwners = this.pendingOomBatches.flatMap((b) => b.owners);
    const allOwners = [
      ...this.inFlightCompileOwners.keys(),
      ...this.pendingClearOwners.keys(),
      ...oomOwners,
    ];
    if (!abandonOwnerSentinelsInStorage(allOwners)) this.reportStorageFailure('quarantine');
    this.ownerEvidence.clear();
    for (const release of this.inFlightCompileOwners.values()) release();
    this.inFlightCompileOwners.clear();
    for (const release of this.pendingClearOwners.values()) release();
    this.pendingClearOwners.clear();
    for (const batch of this.pendingOomBatches.splice(0)) {
      for (const release of batch.releases) release();
    }
  }

  private async ensureInitialized(): Promise<void> {
    // Wait for an in-flight init or respawn cleanly after an earlier OOM / trap.
    if (!this.worker || !this.initialized) {
      await this.init();
    } else if (this.initPromise) {
      await this.initPromise;
    }
  }

  /** Drain the worker before taking the state lock. A waiting compile never
   * holds up another tab's sentinel or approval. */
  private lockedQuarantine<T>(run: (raw: string) => Promise<T>, allowEmpty = false): Promise<T> {
    const generation = this.ownerGeneration;
    const step = this.quarantineChain.then(async () => {
      if (generation !== this.ownerGeneration) throw this.staleLibrary();
      await this.ensureInitialized();
      if (this.pending.size) await this.rawCall('ping');
      return withQuarantineStateLock(async () => {
        if (generation !== this.ownerGeneration) throw this.staleLibrary();
        const raw = readFontQuarantineSnapshot();
        if (raw === null || !fontQuarantinePolicy(raw)) {
          if (allowEmpty && this.appliedPolicy === '{}') return run('{}');
          throw this.storageError();
        }
        return run(raw);
      });
    });
    this.quarantineChain = step.catch(() => undefined);
    return step;
  }

  private storageError() {
    return new QuireError('Could not update disabled fonts', 'font_quarantine_storage');
  }

  private staleLibrary() {
    return new QuireError('Font library state changed', 'font_library_changed');
  }

  private updateOwner(method: string, ownerId: string, value: ActiveFontRef[] | boolean) {
    return this.lockedQuarantine(async (raw) => {
      const starting = method === 'setCompileFontOwnerInFlight';
      if (starting && fontQuarantinePolicy(raw) !== this.appliedPolicy) {
        if (raw === this.observedQuarantine) throw this.storageError();
        throw this.staleLibrary();
      }
      const result = await this.rawCall<{ state_json: string }>(method, [raw, ownerId, value]);
      // pagehide may have released an owner while its registration was in flight.
      if (starting && !this.inFlightCompileOwners.has(ownerId)) throw this.staleLibrary();
      if (readFontQuarantineSnapshot() !== raw) throw this.staleLibrary();
      if (result.state_json !== raw && !writeRawFontQuarantineJson(result.state_json)) {
        throw this.storageError();
      }
      if (!starting) clearAbandonedFontOwners([ownerId]);
      this.quarantineWarning = false;
    });
  }

  /** Ends `ownerId`'s sentinel after its guarded call has already returned, then releases its lock. */
  private async finishCompileOwner(ownerId: string, clean: boolean): Promise<void> {
    const release = this.inFlightCompileOwners.get(ownerId);
    if (!release) return;
    this.inFlightCompileOwners.delete(ownerId);
    this.pendingClearOwners.set(ownerId, release);
    const evidence = this.ownerEvidence.get(ownerId);
    this.ownerEvidence.delete(ownerId);
    try {
      if (evidence?.armed) await this.updateOwner('finishCompileFontOwner', ownerId, clean);
    } catch {
      // The worker died from a different compile meanwhile; drop this already-finished owner
      // without attributing the unrelated failure to it.
      if (!abandonOwnerSentinelsInStorage([ownerId])) this.reportStorageFailure('quarantine');
    } finally {
      this.pendingClearOwners.get(ownerId)?.();
      this.pendingClearOwners.delete(ownerId);
    }
  }

  /**
   * Runs a compile, preview, or export with the crash-attribution sentinel set for the explicit
   * compile target (`volume` or `preview`), bound to the exact `sessionMutationEpoch` observed at
   * lookup time so an intervening mutation never dispatches against stale font evidence. A
   * `wasm_panic` or `wasm_oom` leaves the sentinel for the next init to settle; any other outcome
   * clears it.
   */
  private async withCompileFontSentinel<T>(
    volumeId: number | null,
    target:
      | { kind: 'volume'; extraFamilies?: string[] }
      | { kind: 'preview'; chapterId?: number; pageKind?: PreviewPageKind; addedPageId?: string },
    run: (guard: CompileGuard) => Promise<T>,
    commitsEdit = false,
  ): Promise<T> {
    for (let attempt = 0; attempt < MAX_SENTINEL_RETRIES; attempt++) {
      const generation = this.ownerGeneration;
      await this.checkLibrary();
      if (generation !== this.ownerGeneration) throw this.staleLibrary();
      const revision = this.policyRevision;
      const finish = async (result: T) => {
        if (commitsEdit) {
          // A completed edit must reach its caller even if a peer invalidated
          // its print while the reply was in flight. Never invite a second edit.
          if (generation === this.ownerGeneration) {
            await this.checkLibrary().catch(() => this.reportStorageFailure('quarantine'));
          }
        } else {
          if (generation !== this.ownerGeneration) throw this.staleLibrary();
          await this.checkLibrary();
          if (revision !== this.policyRevision) throw this.staleLibrary();
        }
        return result;
      };
      const sessionEpoch = this.sessionMutationEpoch;
      const guard: CompileGuard = { generation, revision, sessionEpoch };
      // With no library font and no archive, no non-bundled font can be active.
      if (this.loadedUserFonts.size === 0 && !this.archiveMayHoldFonts) {
        try {
          return await finish(await run(guard));
        } catch (err) {
          if (err instanceof StaleFontEvidenceError) continue;
          throw err;
        }
      }
      let refs: ActiveFontRef[] = [];
      try {
        refs = target.kind === 'volume'
          ? await this.rawCall<ActiveFontRef[]>('activeUserFontRefs', [volumeId, target.extraFamilies ?? []])
          : await this.rawCall<ActiveFontRef[]>(
              'previewUserFontRefs',
              target.addedPageId !== undefined
                ? [volumeId, target.chapterId, target.pageKind, target.addedPageId]
                : target.pageKind !== undefined
                  ? [volumeId, target.chapterId, target.pageKind]
                  : target.chapterId !== undefined
                    ? [volumeId, target.chapterId]
                    : [volumeId],
            );
      } catch (err) {
        // A lookup failure leaves the compile unguarded rather than blocking it; a fatal trap
        // already reset the worker, so report it as the compile's own failure.
        if (err instanceof QuireError && err.code !== undefined && FATAL_WASM_ERROR_CODES.has(err.code)) {
          throw err;
        }
      }
      if (generation !== this.ownerGeneration) throw this.staleLibrary();
      if (this.sessionMutationEpoch !== sessionEpoch) continue;
      if (refs.length === 0) {
        try {
          return await finish(await run(guard));
        } catch (err) {
          if (err instanceof StaleFontEvidenceError) continue;
          throw err;
        }
      }
      const ownerId = createCompileOwnerId();
      const releaseLock = await acquireCompileOwnerLock(ownerId);
      if (generation !== this.ownerGeneration) {
        releaseLock();
        throw this.staleLibrary();
      }
      if (this.sessionMutationEpoch !== sessionEpoch) {
        releaseLock();
        continue;
      }
      this.inFlightCompileOwners.set(ownerId, releaseLock);
      const evidence = { refs, armed: false };
      this.ownerEvidence.set(ownerId, evidence);
      try {
        await this.updateOwner('setCompileFontOwnerInFlight', ownerId, refs);
        evidence.armed = true;
      } catch (err) {
        if (!this.inFlightCompileOwners.has(ownerId) ||
            (err instanceof QuireError && err.code && (FATAL_WASM_ERROR_CODES.has(err.code) ||
              err.code === 'font_library_changed'))) {
          this.inFlightCompileOwners.delete(ownerId);
          this.ownerEvidence.delete(ownerId);
          releaseLock();
          throw err;
        }
        this.reportStorageFailure('quarantine');
      }
      let out: T;
      try {
        out = await run({ ...guard, ownerId });
      } catch (err) {
        if (err instanceof StaleFontEvidenceError) {
          await this.finishCompileOwner(ownerId, true);
          continue;
        }
        await this.finishCompileOwner(ownerId, false);
        throw err;
      }
      await this.finishCompileOwner(ownerId, true);
      return finish(out);
    }
    throw new QuireError('Project state changed during compile', 'stale_state');
  }

  public info: RuntimeInfo = {
    mode: 'browser_wasm',
    version: APP_VERSION,
    capabilities: {
      bookshelf: false,
      localAssets: false,
      localMcp: false,
      customThemeCss: false,
      canShutdown: false,
      draftRecovery: true,
    },
  };

  onFatalReset(listener: (rawError: string, code?: string) => void): () => void {
    this.fatalListeners.add(listener);
    return () => {
      this.fatalListeners.delete(listener);
    };
  }

  onAssetStorageFailure(listener: (reason?: 'quarantine') => void): () => void {
    this.assetStorageFailureListeners.add(listener);
    if (this.quarantineWarning) listener('quarantine');
    return () => { this.assetStorageFailureListeners.delete(listener); };
  }

  private reportStorageFailure(reason?: 'quarantine'): void {
    if (reason) {
      if (this.quarantineWarning) return;
      this.quarantineWarning = true;
    }
    for (const listener of this.assetStorageFailureListeners) {
      try {
        listener(reason);
      } catch {
        // A failed notification cannot roll back a completed storage operation.
      }
    }
  }

  private resetBrokenWorker(
    reason: Error,
    failure?: { knownCall: boolean; failedOwnerId?: string },
  ) {
    this.ownerGeneration++;
    const code = reason instanceof QuireError ? reason.code : undefined;
    // Drop owners whose call already returned cleanly so an unrelated failure never blames them.
    if (this.pendingClearOwners.size > 0) {
      abandonOwnerSentinelsInStorage(Array.from(this.pendingClearOwners.keys()));
      for (const release of this.pendingClearOwners.values()) release();
      this.pendingClearOwners.clear();
    }
    // The next init settles still-executing owners in the core: a panic blames only the exact
    // failing worker call's owner when known (dropping queued later compiles' sentinels), while
    // one OOM event is settled as ONE batch across all simultaneously executing owners so
    // overlapping calls never double-count a single abort.
    const inFlightEntries = Array.from(this.inFlightCompileOwners.entries());
    this.inFlightCompileOwners.clear();
    if (code === 'wasm_oom' && inFlightEntries.length > 0) {
      // Keep the OOM owners' Web Locks held until the fresh worker settles this batch via
      // `recordOomFontOwners`, so a sibling tab booting in the respawn window never mistakes a
      // first OOM for a dead tab and promotes prematurely.
      this.pendingOomBatches.push({
        owners: inFlightEntries.map(([ownerId]) => ownerId),
        releases: inFlightEntries.map(([, release]) => release),
      });
    } else if (code === 'wasm_panic') {
      const blamedOwners: string[] = [];
      const innocentOwners: string[] = [];
      for (const [ownerId] of inFlightEntries) {
        if (failure?.knownCall) {
          if (ownerId === failure.failedOwnerId) blamedOwners.push(ownerId);
          else innocentOwners.push(ownerId);
        } else {
          blamedOwners.push(ownerId);
        }
      }
      if (innocentOwners.length > 0) {
        abandonOwnerSentinelsInStorage(innocentOwners);
        for (const id of innocentOwners) this.ownerEvidence.delete(id);
      }
      for (const [, release] of inFlightEntries) release();
      if (blamedOwners.length > 0) {
        this.pendingCrashOwners.push(...blamedOwners);
      }
    } else {
      if (inFlightEntries.length > 0) {
        abandonOwnerSentinelsInStorage(inFlightEntries.map(([ownerId]) => ownerId));
        for (const [id] of inFlightEntries) this.ownerEvidence.delete(id);
      }
      for (const [, release] of inFlightEntries) release();
    }
    this.worker?.terminate();
    this.worker = null;
    this.initPromise = null;
    this.initialized = false;
    this.archiveMayHoldFonts = false;
    this.activeDictionaryInfo = null;
    this.workerMayHaveDictionary = false;
    this.dictionaryRev++;
    for (const entry of this.pending.values()) {
      entry.reject(reason);
    }
    this.pending.clear();
    for (const listener of this.fatalListeners) {
      try {
        listener(reason.message, code);
      } catch {
        // Never allow a UI listener failure to break worker cleanup.
      }
    }
  }

  private spawnWorker() {
    this.worker = new Worker(new URL('./quire.worker.ts', import.meta.url), {
      type: 'module',
    });
    this.worker.onmessage = (
      event: MessageEvent<
        | ({ type: 'boot-progress' } & BootProgress)
        | {
            id: number;
            ok: boolean;
            result?: unknown;
            error?: string;
            errorCode?: string;
            errorDetail?: unknown;
          }
      >,
    ) => {
      const data = event.data;
      if (data && 'type' in data) {
        if (data.type === 'boot-progress') {
          this.onBootProgress?.({
            loaded: data.loaded,
            total: data.total,
            phase: data.phase,
          });
        }
        return;
      }
      const { id, ok, result, error, errorCode, errorDetail } = data;
      const entry = this.pending.get(id);
      if (!entry) return;
      this.pending.delete(id);
      if (ok) {
        entry.resolve(result);
      } else {
        const msg = error || 'WASM worker call failed';
        let err = errorCode
          ? new QuireError(msg, errorCode, parseErrorDetail(errorDetail))
          : new Error(msg);
        const isTypedFatal =
          err instanceof QuireError && err.code !== undefined && FATAL_WASM_ERROR_CODES.has(err.code);
        if (isTypedFatal || FATAL_WASM_ERROR_RE.test(msg)) {
          if (!isTypedFatal) {
            const inferredCode =
              !/WASM panic:/i.test(msg) && FATAL_WASM_OOM_RE.test(msg) ? 'wasm_oom' : 'wasm_panic';
            err = new QuireError(msg, inferredCode);
          }
          // A WASM memory trap leaves linear memory / borrow state poisoned; recycle cleanly.
          entry.reject(err);
          this.resetBrokenWorker(err, { knownCall: true, failedOwnerId: entry.compileOwnerId });
        } else {
          entry.reject(err);
        }
      }
    };
    this.worker.onerror = (event) => {
      const msg = event.message || 'WASM worker crashed unexpectedly';
      const inferredCode =
        !/WASM panic:/i.test(msg) && FATAL_WASM_OOM_RE.test(msg) ? 'wasm_oom' : 'wasm_panic';
      const err = new QuireError(msg, inferredCode);
      this.resetBrokenWorker(err, { knownCall: false });
    };
  }

  async init(): Promise<RuntimeInfo> {
    if (this.initPromise) {
      return this.initPromise;
    }
    this.initPromise = (async () => {
      if (!this.worker) {
        this.spawnWorker();
      }
      const [res, saved] = await Promise.all([
        this.rawCall<{ version: string; importBounds?: RuntimeInfo['importBounds'] }>('init'),
        loadBrowserAssets().catch(() => []),
      ]);
      this.info = {
        ...this.info,
        version: res.version,
        ...(res.importBounds ? { importBounds: res.importBounds } : {}),
      };
      if (this.memoryProfile !== 'balanced' || this.maxCompilePagesOverride !== null) {
        const limits: SetSessionLimitsArgs = {
          memory_profile: this.memoryProfile,
          max_compile_pages: this.maxCompilePagesOverride,
        };
        await this.rawCall('command', [{ set_session_limits: limits }]).catch(() => {
          // The worker refused the limits as a whole and kept its defaults.
          this.memoryProfile = 'balanced';
          this.maxCompilePagesOverride = null;
        });
      }
      const items: Array<{
        category: 'fonts' | 'initials' | 'ornaments' | 'pages';
        id: string;
        mime: string;
        bytes: Uint8Array;
        sessionOnly?: boolean;
        prior?: StoredAssetIdentity;
      }> = [];
      const hidden = new Set(this.unsavedFonts.keys());
      for (const prior of this.unsavedFonts.values()) if (prior) hidden.add(prior.id);
      const hydratedFontIds = new Set<string>();
      for (const a of saved) {
        if (a.category === 'fonts') {
          if (hidden.has(a.id)) continue;
          // Keep an owned in-memory copy before transferring the IndexedDB buffer to the worker.
          this.loadedUserFonts.set(a.id, new Uint8Array(a.bytes));
          hydratedFontIds.add(a.id);
        }
        items.push({
          category: a.category,
          id: a.id,
          mime: a.mime,
          bytes: a.bytes,
        });
      }
      for (const [id, fontBytes] of this.loadedUserFonts.entries()) {
        if (hydratedFontIds.has(id)) continue;
        items.push({
          category: 'fonts',
          id,
          mime: '',
          bytes: new Uint8Array(fontBytes),
          sessionOnly: true,
          prior: this.unsavedFonts.get(id),
        });
      }
      for (const item of this.unsavedArtwork.values()) {
        items.push({ ...item, bytes: new Uint8Array(item.bytes), sessionOnly: true });
      }
      const quarantined = await this.settleFontSentinelsOnBoot();
      if (items.length > 0) {
        await this.rawCall(
          'hydrateBrowserAssets',
          quarantined.length > 0 ? [items, quarantined] : [items],
          items.map((c) => c.bytes.buffer),
        );
      } else if (quarantined.length > 0) {
        await this.rawCall('setQuarantinedFontDigests', [quarantined]);
      }
      this.initialized = true;
      return this.info;
    })().catch((err) => {
      this.initPromise = null;
      this.initialized = false;
      this.worker?.terminate();
      this.worker = null;
      throw err;
    });
    return this.initPromise;
  }

  /**
   * Settles sentinels before the worker loads any user font: an out-of-memory owner of this tab
   * is recorded, then every owner without a live lock (a crashed tab or this tab's panicked
   * compile) is promoted to `quarantined`. Returns the quarantined digests.
   */
  private async settleFontSentinelsOnBoot(): Promise<string[]> {
    return withQuarantineStateLock(async () => {
      const source = readFontQuarantineSnapshot();
      const policy = source && fontQuarantinePolicy(source);
      const unavailable = !policy || (policy === '{}' && this.appliedPolicy !== '{}');
      let raw = unavailable ? this.appliedPolicy : source!;
      let result: QuarantineTransition | undefined;
      try {
        for (const [owner, { refs, armed }] of this.ownerEvidence) {
          if (armed && !unavailable && source !== '{}') continue;
          const res = await this.rawCall<{ state_json: string }>(
            'setCompileFontOwnerInFlight', [raw, owner, refs],
          );
          raw = res.state_json;
        }
        for (const batch of this.pendingOomBatches) {
          result = await this.rawCall<QuarantineTransition>('recordOomFontOwners', [raw, batch.owners]);
          raw = result.state_json;
        }
        const live = await queryLiveFontOwners(new Set(this.pendingCrashOwners));
        const abandoned = unavailable ? [] : abandonedFontOwners(raw);
        if (raw !== '{}' || this.pendingCrashOwners.length) {
          result = await this.rawCall<QuarantineTransition>('promoteDeadFontOwners', [raw, live, abandoned]);
          raw = result.state_json;
        }
        const saved = !unavailable && source === readFontQuarantineSnapshot() &&
          (source === raw || writeRawFontQuarantineJson(raw));
        this.rememberPolicy(raw, saved ? raw : source, result?.blocked ?? []);
        if (!saved) {
          if (raw !== '{}' || this.pendingCrashOwners.length || this.pendingOomBatches.length) {
            this.reportStorageFailure('quarantine');
          }
          return this.blockedDigests;
        }
        this.pendingCrashOwners.length = 0;
        this.ownerEvidence.clear();
        for (const batch of this.pendingOomBatches.splice(0)) {
          for (const release of batch.releases) release();
        }
        clearAbandonedFontOwners(abandoned);
        this.quarantineWarning = false;
      } catch (err) {
        if (err instanceof QuireError && err.code && FATAL_WASM_ERROR_CODES.has(err.code)) throw err;
        // Preserve applied evidence on a warm respawn. Cold legacy stores can
        // still have usable rows alongside an unreadable record.
        if (this.appliedPolicy === '{}') {
          const quarantined = readQuarantinedFontsFromStorage();
          if (quarantined.length) {
            this.rememberPolicy(JSON.stringify({ quarantined }), source, quarantinedDigests(quarantined));
          }
        }
        if (raw !== '{}') this.reportStorageFailure('quarantine');
      }
      return this.blockedDigests;
    });
  }

  async closeProject(): Promise<void> {
    await this.fontChanges;
    if (!this.worker || !this.initialized) return;
    await this.rawCall('closeProject');
    this.archiveMayHoldFonts = false;
  }

  async dispose(): Promise<void> {
    if (typeof window !== 'undefined') {
      window.removeEventListener('pagehide', this.onPageHide);
      window.removeEventListener('storage', this.onStorage);
    }
    this.abandonCompileOwners();
    this.worker?.terminate();
    this.worker = null;
    this.initPromise = null;
    this.initialized = false;
    this.activeDictionaryInfo = null;
    this.workerMayHaveDictionary = false;
    this.dictionaryRev++;
    this.loadedUserFonts.clear();
    this.unsavedFonts.clear();
    this.unsavedArtwork.clear();
    const err = new Error('WASM worker disposed');
    for (const entry of this.pending.values()) {
      entry.reject(err);
    }
    this.pending.clear();
    this.fatalListeners.clear();
    this.assetStorageFailureListeners.clear();
    this.libraryListeners.clear();
  }

  private rawCall<T>(
    method: string,
    args: unknown[] = [],
    transfer: Transferable[] = [],
    compileOwnerId?: string,
  ): Promise<T> {
    if (!this.worker) {
      return Promise.reject(new Error('WASM worker not started'));
    }
    if (!isReadOnlyWorkerRequest(method, args)) {
      this.sessionMutationEpoch += 1;
    }
    const id = this.seq++;
    return new Promise<T>((resolve, reject) => {
      this.pending.set(id, {
        resolve: resolve as (v: unknown) => void,
        reject,
        compileOwnerId,
      });
      if (transfer.length > 0) {
        this.worker!.postMessage({ id, method, args }, transfer);
      } else {
        this.worker!.postMessage({ id, method, args });
      }
    });
  }

  onLibraryChange(listener: (bookChanged: boolean) => void): () => void {
    this.libraryListeners.add(listener);
    return () => this.libraryListeners.delete(listener);
  }

  private rememberPolicy(raw: string, observed: string | null, blocked: string[]) {
    const policy = fontQuarantinePolicy(raw)!;
    if (this.appliedPolicy !== policy) this.policyRevision++;
    this.appliedPolicy = policy;
    this.observedQuarantine = observed;
    this.blockedDigests = blocked;
  }

  /** Only policy changes cross the worker boundary. Owner churn never
   * enumerates the library or invalidates an otherwise current print. */
  private async syncFontPolicy(origin: 'peer' | 'write' | 'local' = 'peer'): Promise<string[] | undefined> {
    let families: string[] | undefined;
    for (;;) {
      const raw = readFontQuarantineSnapshot();
      if (raw === this.observedQuarantine) return families;
      const policy = raw && fontQuarantinePolicy(raw);
      if (!raw || !policy || (policy === '{}' && this.appliedPolicy !== '{}')) {
        // A checked action reports its own rejection. Only a background
        // failure needs a separate storage notice.
        if (this.appliedPolicy !== '{}' && origin !== 'write') this.reportStorageFailure('quarantine');
        this.observedQuarantine = raw;
        return families;
      }
      if (policy === this.appliedPolicy) {
        this.observedQuarantine = raw;
        return families;
      }
      const files = this.collectLibraryFonts();
      const result = await this.rawCall<{
        removed: string[]; families: string[]; bookChanged: boolean; blocked: string[];
      }>('reconcileFontQuarantine', [
        raw, this.appliedPolicy, files, this.policyRevision + 1,
      ], files.map((file) => file.bytes.buffer)).catch((err) => {
        if (origin === 'write' || !(err instanceof QuireError) || err.code !== 'font_quarantine_storage') throw err;
        this.observedQuarantine = raw;
        this.reportStorageFailure('quarantine');
        return null;
      });
      if (!result) return families;
      this.forgetFonts(result.removed);
      this.rememberPolicy(raw, raw, result.blocked);
      this.quarantineWarning = false;
      families = result.families;
      if (origin !== 'local') for (const listener of this.libraryListeners) listener(result.bookChanged);
      origin = 'peer';
    }
  }

  async checkLibrary(): Promise<void> {
    const generation = this.ownerGeneration;
    await this.fontChanges;
    if (generation !== this.ownerGeneration) throw this.staleLibrary();
    await this.ensureInitialized();
    if (readFontQuarantineSnapshot() === this.observedQuarantine) return;
    const next = this.fontChanges.then(() => this.syncFontPolicy());
    this.fontChanges = next.catch(() => undefined);
    await next;
  }

  private async call<T>(
    method: string,
    args: unknown[] = [],
    transfer: Transferable[] = [],
    guard?: CompileGuard,
  ): Promise<T> {
    await this.checkLibrary();
    const revision = this.policyRevision;
    if (guard && (guard.generation !== this.ownerGeneration || guard.revision !== revision ||
        (guard.ownerId && !this.inFlightCompileOwners.has(guard.ownerId)))) throw this.staleLibrary();
    if (guard && guard.sessionEpoch !== this.sessionMutationEpoch) {
      throw new StaleFontEvidenceError();
    }
    if (method === 'listLocalAssets') args = [this.appliedPolicy];
    const result = await this.rawCall<T>(method, args, transfer, guard?.ownerId);
    if (method === 'getCompiledPdf' || method === 'exportManuscript' ||
        method === 'exportProjectArchive' || method === 'listLocalAssets') {
      await this.checkLibrary();
      if (this.policyRevision !== revision) throw this.staleLibrary();
    }
    return result;
  }

  /** Runs one `CoreCommand` through the worker's JSON dispatcher. */
  private command<T>(cmd: CoreCommand, guard?: CompileGuard): Promise<T> {
    return this.call<T>('command', [cmd], [], guard);
  }

  /** Runs a call that replaces the open project, updating archive font tracking only on success. */
  private async replacingProject<T>(run: () => Promise<T>, archive = false): Promise<T> {
    const res = await run();
    this.archiveMayHoldFonts = archive;
    return res;
  }

  importManuscript(
    filename: string,
    bytes: Uint8Array,
    structurePolicy?: StructurePolicy,
  ): Promise<StructureReport> {
    const copy = new Uint8Array(bytes);
    return this.replacingProject(() =>
      this.call('importManuscript', [filename, copy, structurePolicy], [copy.buffer]),
    );
  }

  private async readFileForWorker(file: File): Promise<Uint8Array> {
    try {
      return new Uint8Array(await file.arrayBuffer());
    } catch (err) {
      throw new QuireError(err instanceof Error ? err.message : String(err), 'file_read_failed');
    }
  }

  async importManuscriptFile(
    file: File,
    structurePolicy?: StructurePolicy,
  ): Promise<StructureReport> {
    const bytes = await this.readFileForWorker(file);
    return this.replacingProject(() =>
      this.call('importManuscript', [file.name, bytes, structurePolicy], [bytes.buffer]),
    );
  }

  importManuscripts(
    files: ReadonlyArray<{ filename: string; bytes: Uint8Array }>,
    options?: CombineInput,
  ): Promise<StructureReport> {
    let totalBytes = 0;
    for (const f of files) {
      totalBytes += f.bytes.byteLength;
    }
    const concatenated = new Uint8Array(totalBytes);
    const manifest: Array<{ filename: string; byte_offset: number; byte_len: number }> = [];
    let offset = 0;
    for (const f of files) {
      concatenated.set(f.bytes, offset);
      manifest.push({
        filename: f.filename,
        byte_offset: offset,
        byte_len: f.bytes.byteLength,
      });
      offset += f.bytes.byteLength;
    }
    return this.replacingProject(() =>
      this.call(
        'importManuscripts',
        [JSON.stringify(manifest), concatenated, options ?? {}],
        [concatenated.buffer],
      ),
    );
  }

  appendManuscript(
    filename: string,
    bytes: Uint8Array,
    options?: AppendInput,
  ): Promise<StructureReport> {
    const copy = new Uint8Array(bytes);
    return this.call('appendManuscript', [filename, copy, options ?? {}], [copy.buffer]);
  }

  importPdf(filename: string, bytes: Uint8Array): Promise<StructureReport> {
    const copy = new Uint8Array(bytes);
    return this.replacingProject(() => this.call('importPdf', [filename, copy], [copy.buffer]));
  }

  async importPdfFile(file: File): Promise<StructureReport> {
    const bytes = await this.readFileForWorker(file);
    return this.replacingProject(() => this.call('importPdf', [file.name, bytes], [bytes.buffer]));
  }

  inspectStructure(offset = 0, limit = 200): Promise<StructureReport> {
    return this.command({ inspect_structure: { tree_offset: offset, tree_limit: limit } });
  }

  getVolumeSettings(volumeId: number): Promise<VolumeSettingsView> {
    return this.command({ get_volume_settings: { volume_id: volumeId } });
  }

  async organizeLiteraryGroup(
    kind: Extract<NodeKind, 'part' | 'volume' | 'book'>,
    title: string,
    memberIds: number[],
  ): Promise<number> {
    const res = await this.command<{ created_node_id: number }>({
      organize_literary: { group: { kind, title, member_ids: memberIds } },
    });
    return res.created_node_id;
  }

  async ungroupLiterary(
    containerId: number,
    onWarnings?: (warnings: StructuredWarning[]) => void,
  ): Promise<number> {
    const res = await this.command<{
      restored_children: number;
      structured_warnings?: StructuredWarning[];
    }>({
      organize_literary: { ungroup: { node_id: containerId } },
    });
    if (res.structured_warnings?.length) onWarnings?.(res.structured_warnings);
    return res.restored_children;
  }

  async updateNode(
    nodeId: number,
    title?: string,
    kind?: NodeKind,
    excluded?: boolean,
  ): Promise<void> {
    await this.command({
      organize_literary: { update: { node_id: nodeId, title, kind, excluded } },
    });
  }

  async setNodesExcluded(nodeIds: number[], excluded: boolean, expectedStateVersion?: number): Promise<number> {
    const { updated } = await this.command<{ updated: number }>({
      set_nodes_excluded: { node_ids: nodeIds, excluded, expected_state_version: expectedStateVersion },
    });
    return updated;
  }

  mergeLiteraryWithPrevious(nodeId: NodeId): Promise<LiteraryMergeResult> {
    return this.command({ organize_literary: { merge_with_previous: { node_id: nodeId } } });
  }

  splitAt(
    points: SplitPoint[],
    expectedStateVersion?: number,
    dryRun = false,
  ): Promise<SplitLiteraryResult> {
    return this.command({
      organize_literary: {
        split_at: {
          points,
          expected_state_version: expectedStateVersion,
          ...(dryRun ? { dry_run: true } : {}),
        },
      },
    });
  }

  findChapterBreaks(args: FindChapterBreaksArgs): Promise<ChapterBreakReport> {
    return this.command({ find_chapter_breaks: args });
  }

  setPhysicalSplits(
    specs: PhysicalSplitSpec[],
    opts?: { subtitlePattern?: string; expectedStateVersion?: number },
  ): Promise<VolumeEstimate[]> {
    return this.command({
      set_physical_splits: {
        explicit: {
          splits: specs,
          subtitle_pattern: opts?.subtitlePattern || undefined,
          dry_run: false,
          expected_state_version: opts?.expectedStateVersion,
        },
      },
    });
  }

  previewPhysicalSplits(
    specs: PhysicalSplitSpec[],
    opts?: { subtitlePattern?: string },
  ): Promise<SplitPreviewReport> {
    return this.command({
      set_physical_splits: {
        explicit: {
          splits: specs,
          subtitle_pattern: opts?.subtitlePattern || undefined,
          dry_run: true,
        },
      },
    });
  }

  private autoSplit<T>(
    opts: {
      nodeIds?: number[];
      targetPages: number;
      titlePrefix?: string;
      subtitlePattern?: string;
      respectContainers: boolean;
      expectedStateVersion?: number;
    },
    dryRun: boolean,
  ): Promise<T> {
    return this.command({
      set_physical_splits: {
        auto: {
          node_ids: opts.nodeIds && opts.nodeIds.length > 0 ? opts.nodeIds : undefined,
          target_pages: opts.targetPages,
          title_prefix: opts.titlePrefix || undefined,
          subtitle_pattern: opts.subtitlePattern || undefined,
          respect_containers: opts.respectContainers,
          dry_run: dryRun,
          expected_state_version: opts.expectedStateVersion,
        },
      },
    });
  }

  autoSplitVolumes(opts: {
    nodeIds?: number[];
    targetPages: number;
    titlePrefix?: string;
    subtitlePattern?: string;
    respectContainers: boolean;
    expectedStateVersion?: number;
  }): Promise<VolumeEstimate[]> {
    return this.autoSplit(opts, false);
  }

  previewAutoSplits(opts: {
    nodeIds?: number[];
    targetPages: number;
    titlePrefix?: string;
    subtitlePattern?: string;
    respectContainers: boolean;
  }): Promise<SplitPreviewReport> {
    return this.autoSplit(opts, true);
  }

  readChapter(
    nodeId: number,
    offset = 0,
    limit = 80,
    options?: import('./types').ReadChapterOptions,
  ): Promise<ChapterView> {
    return this.command({
      read_chapter: {
        node_id: nodeId,
        offset,
        limit,
        format: options?.format,
        include_inlines: options?.includeInlines,
        include_neighbors: options?.includeNeighbors ?? true,
      },
    });
  }

  editBlock(
    nodeId: number,
    blockIndex: number,
    patch: string | import('./types').EditBlockOptions,
  ): Promise<EditBlockResult> {
    const opts = typeof patch === 'string' ? { newText: patch } : patch;
    return this.command({
      edit_text: {
        edit_block: {
          node_id: nodeId,
          block_index: blockIndex,
          new_text: opts.newText,
          format: opts.format,
          align: opts.align,
          expected_state_version: opts.expectedStateVersion,
        },
      },
    });
  }

  splitParagraph(nodeId: number, blockIndex: number, charOffset: number, expectedStateVersion?: number): Promise<BlockRepairResult> {
    return this.command({ split_paragraph: { node_id: nodeId, block_index: blockIndex, char_offset: charOffset, expected_state_version: expectedStateVersion } });
  }

  joinParagraph(nodeId: number, blockIndex: number, expectedStateVersion?: number): Promise<BlockRepairResult> {
    return this.command({ join_paragraph: { node_id: nodeId, block_index: blockIndex, expected_state_version: expectedStateVersion } });
  }

  moveFigure(nodeId: number, blockIndex: number, direction: MoveDirection, expectedStateVersion?: number): Promise<BlockRepairResult> {
    return this.command({ move_figure: { node_id: nodeId, block_index: blockIndex, direction, expected_state_version: expectedStateVersion } });
  }

  async deleteBlock(
    nodeId: number,
    blockIndex: number,
    expectedStateVersion?: number,
    onWarnings?: (warnings: StructuredWarning[]) => void,
  ): Promise<void> {
    await this.deleteBlocks(nodeId, [blockIndex], expectedStateVersion, onWarnings);
  }

  async deleteBlocks(
    nodeId: number,
    blockIndices: number[],
    expectedStateVersion?: number,
    onWarnings?: (warnings: StructuredWarning[]) => void,
  ): Promise<number> {
    const res = await this.command<{
      deleted: number;
      structured_warnings?: StructuredWarning[];
    }>({
      edit_text: {
        delete_blocks: {
          node_id: nodeId,
          block_indices: blockIndices,
          expected_state_version: expectedStateVersion,
        },
      },
    });
    if (res.structured_warnings?.length) onWarnings?.(res.structured_warnings);
    return res.deleted;
  }

  replaceText(opts: ReplaceTextOptions): Promise<ReplaceReport> {
    return this.command({ edit_text: { replace: replaceTextArgs(opts) } });
  }

  applySmartTypography(opts: SmartTypographyOptions): Promise<TypographyCleanReport> {
    return this.command({ edit_text: { smart_typography: smartTypographyArgs(opts) } });
  }

  // The session owns a single parsed dictionary. Keep activation and its scan indivisible
  // even while another request is waiting for storage or removing the same pack.
  private dictionaryQueue: Promise<unknown> = Promise.resolve();
  /** Verified cache of the currently active worker dictionary; null when invalidated or unloaded. */
  private activeDictionaryInfo: DictionaryInfo | null = null;
  /** True whenever the worker session may still hold a loaded dictionary (even if cache was invalidated). */
  private workerMayHaveDictionary = false;
  /** Monotonic revision incremented on local or cross-tab dictionary mutations to guard async loads. */
  private dictionaryRev = 0;

  private bumpDictionaryRevision(): void {
    this.dictionaryRev++;
    try {
      window.localStorage.setItem(DICTIONARY_REV_STORAGE_KEY, `${Date.now()}:${this.seq}`);
    } catch {
      // Best-effort cross-tab cache invalidation.
    }
  }

  private withDictionary<T>(run: () => Promise<T>): Promise<T> {
    const result = this.dictionaryQueue.then(run);
    this.dictionaryQueue = result.catch(() => undefined);
    return result;
  }

  listDictionaries(): Promise<DictionaryInfo[]> {
    return this.withDictionary(listBrowserDictionaries);
  }

  private installDictionary(
    method: 'admitDictionaryPair' | 'admitDictionaryArchive',
    input: DictionaryArchiveInput | DictionaryPairInput,
  ): Promise<DictionaryArchiveResult> {
    return this.withDictionary(async () => {
      const { info, aff_utf8, dic_utf8, available_stems } = await this.call<
        Omit<StoredBrowserDictionary, 'id'> & { available_stems: string[] }
      >(method, [input]);
      await putBrowserDictionary({ id: info.id, info, aff_utf8, dic_utf8 });
      if (this.activeDictionaryInfo?.id === info.id) this.activeDictionaryInfo = null;
      this.bumpDictionaryRevision();
      return { dictionary: info, available_stems };
    });
  }

  installDictionaryArchive(input: DictionaryArchiveInput) {
    return this.installDictionary('admitDictionaryArchive', input);
  }

  async installDictionaryPair(input: DictionaryPairInput) {
    const { dictionary } = await this.installDictionary('admitDictionaryPair', input);
    return { dictionary };
  }

  removeDictionary(raw: string) {
    return this.withDictionary(async () => {
      const id = await this.call<string>('canonicalDictionaryId', [raw]);
      const removed = await deleteBrowserDictionary(id);
      if (this.activeDictionaryInfo?.id === id) this.activeDictionaryInfo = null;
      await this.call('clearActiveDictionary', [id]);
      this.bumpDictionaryRevision();
      return { removed, id };
    });
  }

  private async activateDictionary(raw?: string | null) {
    if (!raw?.trim()) {
      if (this.workerMayHaveDictionary || this.activeDictionaryInfo !== null) {
        this.activeDictionaryInfo = null;
        this.workerMayHaveDictionary = false;
        await this.call('clearActiveDictionary');
      }
      return;
    }
    const id = await this.call<string>('canonicalDictionaryId', [raw]);
    if (this.activeDictionaryInfo?.id === id) return;
    const rev = this.dictionaryRev;
    const row = await getBrowserDictionary(id);
    if (!row) throw new QuireError('Dictionary not found', 'asset_not_found');
    await this.call('loadActiveDictionary', [row], [row.aff_utf8.buffer, row.dic_utf8.buffer]);
    this.workerMayHaveDictionary = true;
    this.activeDictionaryInfo = this.dictionaryRev === rev ? row.info : null;
  }

  reviewWords(options: WordReviewOptions, dictionaryId?: string | null): Promise<WordReviewReport> {
    return this.withDictionary(async () => {
      await this.activateDictionary(dictionaryId);
      return this.call('reviewWords', [options]);
    });
  }

  listWordOccurrences(args: ListWordOccurrencesArgs, dictionaryId?: string | null): Promise<WordOccurrencesReport> {
    return this.withDictionary(async () => {
      await this.activateDictionary(dictionaryId);
      return this.call('listWordOccurrences', [args]);
    });
  }

  acceptWords(words: string[], expectedStateVersion?: number): Promise<AcceptedWordsReport> {
    return this.call('acceptWords', [{ words, expected_state_version: expectedStateVersion }]);
  }

  removeAcceptedWords(words: string[], expectedStateVersion?: number): Promise<AcceptedWordsReport> {
    return this.call('removeAcceptedWords', [{ words, expected_state_version: expectedStateVersion }]);
  }

  listAcceptedWords(filter?: string): Promise<AcceptedWordsReport> {
    return this.call('listAcceptedWords', filter !== undefined ? [filter] : []);
  }

  undo(expectedStateVersion?: number): Promise<UndoReport> {
    return this.command(expectedStateVersion === undefined ? 'undo' : { undo_at: expectedStateVersion });
  }

  redo(expectedStateVersion?: number): Promise<RedoReport> {
    return this.command(expectedStateVersion === undefined ? 'redo' : { redo_at: expectedStateVersion });
  }

  inspectImages(volumeId: number): Promise<ImageDiagnostic[]> {
    return this.command({ inspect_images: { volume_id: volumeId } });
  }

  async configureImage(assetId: string, patch: ImageSpecPatch): Promise<ImageSpec> {
    const { spec } = await this.command<{ spec: ImageSpec }>({ configure_image: { asset_id: assetId, spec: patch } });
    return spec;
  }

  setImageDpiCaps(enabled: boolean): Promise<ImageDpiCapsReport> {
    return this.command({ set_image_dpi_caps: { enabled } });
  }

  replaceBookAsset(
    assetId: string,
    filename: string,
    bytes: Uint8Array,
    mime?: string,
    volumeId?: number,
  ): Promise<ImageDiagnostic> {
    const resolvedMime = mime?.trim() || guessImageMimeOptional(filename);
    const copy = new Uint8Array(bytes);
    return this.call('replaceBookAsset', [assetId, resolvedMime, copy, volumeId], [copy.buffer]);
  }

  stageBookAssetBatchZip(
    filename: string,
    bytes: Uint8Array,
    volumeId?: number,
  ): Promise<AssetBatchStageReport> {
    const copy = new Uint8Array(bytes);
    return this.call('stageBookAssetBatchZip', [filename, copy, volumeId], [copy.buffer]);
  }

  async stageBookAssetBatchFiles(
    files: StagedBatchFilePayload[],
    volumeId?: number,
  ): Promise<AssetBatchStageReport> {
    const { manifest, packed } = packAssetBatch(files);
    return this.call(
      'stageBookAssetBatchFiles',
      [manifest, packed, volumeId],
      [packed.buffer],
    );
  }

  previewBookAssetBatch(batchId: string, selection: AssetBatchSelection): Promise<AssetBatchSelectionReport> {
    return this.command({ apply_book_asset_batch: assetBatchCommand(batchId, selection, true) });
  }

  applyBookAssetBatch(
    batchId: string,
    opts?: Partial<AssetBatchSelection>,
  ): Promise<AssetBatchApplyReport> {
    return this.command({ apply_book_asset_batch: assetBatchCommand(batchId, opts) });
  }

  async discardBookAssetBatch(batchId?: string): Promise<boolean> {
    const res = await this.command<{ discarded: boolean }>({
      discard_book_asset_batch: { batch_id: batchId },
    });
    return res.discarded;
  }

  exportBookAssetsZip(): Promise<Uint8Array> {
    return this.call('exportBookAssetsZip');
  }

  getAssetBytes(assetId: string, category?: 'initials' | 'ornaments' | 'pages'): Promise<AssetBinary> {
    return this.call('getAssetBytes', [assetId, category]);
  }

  getAssetPreview(
    assetId: string,
    category?: 'initials' | 'ornaments' | 'pages',
  ): Promise<AssetBinary | null> {
    return this.call('getAssetPreview', [assetId, category]);
  }

  async setMemoryProfile(profile: MemoryProfile): Promise<void> {
    if (this.worker) {
      await this.command({ set_session_limits: { memory_profile: profile } });
    }
    this.memoryProfile = profile;
  }

  async setMaxCompilePagesOverride(maxPages: number | null): Promise<void> {
    if (this.worker) {
      await this.command({ set_session_limits: { max_compile_pages: maxPages } });
    }
    this.maxCompilePagesOverride = maxPages;
  }

  async setNodeExcluded(nodeId: number, excluded: boolean): Promise<boolean> {
    const res = await this.command<{ excluded?: boolean }>({
      organize_literary: { update: { node_id: nodeId, excluded } },
    });
    return res.excluded ?? excluded;
  }

  setTypography(
    volumeId: number,
    patch: TypographyPatch,
    opts?: { expectedStateVersion?: number },
  ): Promise<VolumeSettingsView> {
    return this.command({
      set_typography: {
        volume_id: volumeId,
        patch,
        dry_run: false,
        expected_state_version: opts?.expectedStateVersion,
      },
    });
  }

  previewTypographyImpact(
    volumeId: number,
    patch: TypographyPatch,
    opts?: { expectedStateVersion?: number },
  ): Promise<TypographyPreviewReport> {
    return this.withCompileFontSentinel(
      volumeId,
      { kind: 'volume', extraFamilies: patchFontFamilies(patch) },
      (ownerId) =>
        this.command(
          {
            set_typography: {
              volume_id: volumeId,
              patch,
              dry_run: true,
              expected_state_version: opts?.expectedStateVersion,
            },
          },
          ownerId,
        ),
    );
  }

  setImposition(volumeId: number, patch: ImpositionPatch): Promise<VolumeSettingsView> {
    return this.command({ set_imposition: { volume_id: volumeId, patch } });
  }

  resetSettings(volumeId: number, fields: SettingResetFields): Promise<VolumeSettingsView> {
    return this.command({
      reset_settings: {
        volume_id: volumeId,
        typography: [...(fields.typography ?? [])],
        imposition: [...(fields.imposition ?? [])],
      },
    });
  }

  previewImposition(
    spec: ImpositionSpec,
    query: ImpositionPreviewQuery,
    sourceVolumeId?: number,
  ): Promise<ImpositionPreviewResult> {
    return this.command({ preview_imposition: { spec, query, source_volume_id: sourceVolumeId } });
  }

  nudgeTrailingPages(opts: {
    volumeId: number;
    maxLeadingDeltaPt: number;
    maxTrackingEm: number;
    dryRun: boolean;
    expectedStateVersion?: number;
  }): Promise<NudgeReport> {
    return this.withCompileFontSentinel(
      opts.volumeId,
      { kind: 'volume' },
      (ownerId) =>
        this.command(
          {
            nudge_trailing_pages: {
              volume_id: opts.volumeId,
              max_leading_delta_pt: opts.maxLeadingDeltaPt,
              max_tracking_em: opts.maxTrackingEm,
              dry_run: opts.dryRun,
              expected_state_version: opts.expectedStateVersion,
            },
          },
          ownerId,
        ),
      !opts.dryRun,
    );
  }

  previewChapterSvg(
    volumeId: number,
    nodeId?: number,
    maxPages = 4,
    pageOffset = 0,
    allowUnassigned = false,
    pageKind?: PreviewPageKind,
    addedPageId?: string,
  ): Promise<ChapterPreview> {
    return this.withCompileFontSentinel(
      volumeId,
      { kind: 'preview', chapterId: nodeId, pageKind, addedPageId },
      (ownerId) =>
        this.command(
          {
            preview_chapter: {
              volume_id: volumeId,
              node_id: nodeId,
              max_pages: maxPages,
              page_offset: pageOffset,
              allow_unassigned: allowUnassigned,
              format: 'svg',
              page_kind: pageKind,
              added_page_id: addedPageId,
            },
          },
          ownerId,
        ),
    );
  }

  compileBook(
    volumeId: number,
    opts?: { fetchPdf?: boolean },
  ): Promise<{ diagnostics: BookDiagnostics; pdfBytes: Uint8Array | null }> {
    const fetchPdf = opts?.fetchPdf ?? true;
    return this.withCompileFontSentinel(volumeId, { kind: 'volume' }, (ownerId) =>
      this.call('compileBook', [volumeId, fetchPdf], [], ownerId),
    );
  }

  async getCompiledPdf(volumeId: number): Promise<Uint8Array> {
    try {
      return await this.call<Uint8Array>('getCompiledPdf', [volumeId]);
    } catch (err) {
      if (
        err instanceof QuireError &&
        err.code !== undefined &&
        (FATAL_WASM_ERROR_CODES.has(err.code) || err.code === 'no_project' || err.code === 'font_library_changed')
      ) {
        throw err;
      }
      if (!this.worker || !this.initialized) {
        throw err;
      }
    }
    const { pdfBytes } = await this.compileBook(volumeId);
    if (!pdfBytes) {
      throw new QuireError('WASM worker did not return compiled PDF bytes', 'internal');
    }
    return pdfBytes;
  }

  imposePdf(volumeId: number, signatureIndex?: number): Promise<ImposedOutput> {
    return this.withCompileFontSentinel(volumeId, { kind: 'volume' }, (ownerId) =>
      this.call('imposePdf', [volumeId, signatureIndex], [], ownerId),
    );
  }

  calibrationSheetPdf(volumeId?: number): Promise<Uint8Array> {
    return this.call('calibrationSheetPdf', [volumeId]);
  }

  exportAllSignaturesZip(volumeId: number): Promise<PrintExport> {
    return this.withCompileFontSentinel(volumeId, { kind: 'volume' }, (ownerId) =>
      this.call('exportAllSignaturesZip', [volumeId], [], ownerId),
    );
  }

  exportTestPrintPdf(
    volumeId: number,
    opts: { nodeId?: number; page: number; imposedSheet: boolean },
  ): Promise<PrintExport> {
    return this.withCompileFontSentinel(
      volumeId,
      opts.nodeId !== undefined ? { kind: 'preview', chapterId: opts.nodeId } : { kind: 'volume' },
      (ownerId) =>
        this.call(
          'exportTestPrintPdf',
          [volumeId, opts.nodeId, opts.page, opts.imposedSheet],
          [],
          ownerId,
        ),
    );
  }

  getBookshelfCover(projectId: string, signal?: AbortSignal): Promise<Uint8Array | null> {
    const read = this.coverReads.then(() =>
      signal?.aborted ? null : this.call<Uint8Array | null>('getBookshelfCover', [projectId]),
    );
    this.coverReads = read.then(() => undefined, () => undefined);
    return read;
  }

  exportProjectArchive(): Promise<Uint8Array> {
    return this.call('exportProjectArchive');
  }

  async exportProjectArchiveWithReport(): Promise<ExportedArchive> {
    const bytes = await this.exportProjectArchive();
    return { bytes, warnings: [], structured_warnings: [] };
  }

  exportManuscript(args: ExportManuscriptInput): Promise<ExportedManuscript> {
    const modifiedUtc =
      args.modified_utc ?? new Date().toISOString().replace(/\.\d{3}Z$/, 'Z');
    return this.call('exportManuscript', [
      {
        ...args,
        modified_utc: modifiedUtc,
      },
    ]);
  }

  exportPreset(args?: Partial<ExportPresetArgs>): Promise<PresetExported> {
    return this.command({ export_preset: args ?? {} });
  }

  inspectPreset(presetJson: string): Promise<PresetInspection> {
    return this.command({ inspect_preset: { preset_json: presetJson } });
  }

  applyPreset(
    presetJson: string,
    opts?: { volumeId?: number | null; applyDirection?: boolean },
  ): Promise<PresetApplied> {
    return this.command({
      apply_preset: {
        preset_json: presetJson,
        volume_id: opts?.volumeId ?? undefined,
        apply_direction: opts?.applyDirection,
      },
    });
  }

  stageReplaceManuscript(
    filename: string,
    bytes: Uint8Array,
    options?: Partial<ReplaceManuscriptStageOptions>,
  ): Promise<ReplaceManuscriptStageReport> {
    const copy = new Uint8Array(bytes);
    return this.call('stageReplaceManuscript', [filename, copy, options ?? {}], [copy.buffer]);
  }

  applyReplaceManuscript(args: ApplyReplaceManuscriptArgs): Promise<StructureReport> {
    return this.command({ apply_replace_manuscript: args });
  }

  async discardReplaceManuscript(stageId?: string): Promise<boolean> {
    const res = await this.command<{ discarded: boolean }>({
      discard_replace_manuscript: { stage_id: stageId },
    });
    return res.discarded;
  }

  loadProjectArchive(_filename: string, bytes: Uint8Array): Promise<StructureReport> {
    const copy = new Uint8Array(bytes);
    return this.replacingProject(
      () => this.call('loadProjectArchive', [copy], [copy.buffer]),
      true,
    );
  }

  async loadProjectArchiveFile(file: File): Promise<StructureReport> {
    const bytes = await this.readFileForWorker(file);
    return this.replacingProject(
      () => this.call('loadProjectArchive', [bytes], [bytes.buffer]),
      true,
    );
  }

  private changeFonts<T>(run: () => Promise<T>): Promise<T> {
    const next = this.fontChanges.then(async () => {
      await this.ensureInitialized();
      await this.syncFontPolicy('write');
      return run();
    });
    this.fontChanges = next.catch(() => undefined);
    return next;
  }

  // A replacement may rebuild the registry after updating browser storage. Only
  // the final selection tells us which files the open book would save.
  private async projectFontsChanged(previous?: string): Promise<boolean | undefined> {
    if (previous === undefined) return undefined;
    return previous !== await this.rawCall<string>('archiveFontKey');
  }

  private reviewedFontWrite<T>(
    expected: string | undefined,
    run: (raw: string, reviewed?: number) => Promise<T>,
    target: 'quarantine' | 'files' = 'quarantine',
  ) {
    return this.changeFonts(async () => {
      let reviewed: number | undefined;
      if (expected !== undefined && expected !== String(this.policyRevision)) {
        reviewed = Number(expected);
        if (target === 'quarantine' || !Number.isSafeInteger(reviewed) ||
            reviewed < 0 || reviewed >= this.policyRevision) throw this.staleLibrary();
      }
      const result = await this.lockedQuarantine(async (raw) => {
        if (fontQuarantinePolicy(raw) !== this.appliedPolicy &&
            !(raw === '{}' && this.observedQuarantine === raw)) throw this.staleLibrary();
        return run(raw, reviewed);
      }, target === 'files' || this.appliedPolicy === '{}');
      // A committed file operation remains committed if the peer won a
      // lockless race. Reconcile before the next command can see those bytes.
      await this.syncFontPolicy().catch(() => this.reportStorageFailure('quarantine'));
      return result;
    });
  }

  private async publishPolicy(raw: string, next: string, committed: boolean) {
    if (fontQuarantinePolicy(next) === this.appliedPolicy) return;
    if (readFontQuarantineSnapshot() !== raw || !writeRawFontQuarantineJson(next)) {
      if (committed) throw new QuireError('Font update could not be confirmed', 'write_unconfirmed');
      throw this.storageError();
    }
    return this.syncFontPolicy('local');
  }

  registerUserFont(
    filename: string,
    bytes: Uint8Array,
    overwrite = true,
    expectedLibraryRevision?: string,
  ): Promise<FontRegisterResult> {
    const copy = new Uint8Array(bytes);
    return this.reviewedFontWrite(expectedLibraryRevision, (raw, reviewed) =>
      this.installFonts(filename, copy, overwrite, raw, reviewed), 'files');
  }

  private async installFonts(
    filename: string,
    bytes: Uint8Array,
    overwrite: boolean,
    raw: string,
    reviewed?: number,
  ): Promise<FontRegisterResult> {
    const res = await this.rawCall<
      FontRegisterResult & {
        previousFontKey?: string;
        stored: boolean;
        extracted: Array<{ filename: string; bytes: Uint8Array; prior?: StoredAssetIdentity }>;
        replacedNames?: string[];
        overwroteExisting?: boolean;
        supersededDigests?: string[];
        installedPolicy?: string;
      }
    >('registerUserFont', [filename, bytes, overwrite, raw, reviewed], [bytes.buffer]);
    const { extracted: fonts, stored } = res;
    if (fonts.length && !stored) this.reportStorageFailure();
    this.forgetFonts(res.replacedNames ?? []);
    for (const font of fonts) {
      this.loadedUserFonts.set(font.filename, font.bytes);
      if (stored) this.unsavedFonts.delete(font.filename);
      else this.unsavedFonts.set(font.filename, font.prior);
    }
    let families = res.families;
    if (res.overwroteExisting || (res.replacedNames?.length ?? 0) > 0) {
      const rebuilt = await this.rebuildWorkerFonts();
      if (rebuilt) families = rebuilt;
    }
    // A refused IndexedDB write cannot lift a block on the old bytes.
    if (stored && raw !== '{}') {
      let next = res.installedPolicy ?? raw;
      for (const digest of res.supersededDigests ?? []) {
        const removal = await this.rawCall<QuarantineTransition>('removeQuarantinedFontRecord', [next, digest]);
        next = removal.state_json;
      }
      families = await this.publishPolicy(raw, next, true) ?? families;
    }
    return {
      families,
      filenames: res.filenames,
      project_changed: await this.projectFontsChanged(res.previousFontKey),
      skippedVariableCount: res.skippedVariableCount,
      replacedCount: res.replacedCount,
      skippedCorruptCount: res.skippedCorruptCount ?? 0,
      skippedCorruptNames: Array.isArray(res.skippedCorruptNames) ? res.skippedCorruptNames : [],
    };
  }

  normalizeFontFilename(filename: string, headerBytes?: Uint8Array): Promise<FontUploadName> {
    if (headerBytes) {
      const copy = new Uint8Array(headerBytes.subarray(0, Math.min(headerBytes.byteLength, 16)));
      return this.call('normalizeFontFilename', [filename, copy], [copy.buffer]);
    }
    return this.call('normalizeFontFilename', [filename]);
  }

  ornamentUploadId(filename: string, typed: string, existing: string[]): Promise<string | null> {
    return this.call('ornamentUploadId', [filename, typed, existing]);
  }

  /** Rebuild exactly the preflighted snapshot, without activating other tabs' uploads. */
  private collectLibraryFonts(): Array<{ id: string; bytes: Uint8Array }> {
    return Array.from(this.loadedUserFonts, ([id, bytes]) => ({ id, bytes: new Uint8Array(bytes) }));
  }

  private async rebuildWorkerFonts(): Promise<string[] | null> {
    const remaining = this.collectLibraryFonts();
    const res = await this.rawCall<unknown>(
      'rebuildUserFonts',
      [remaining],
      remaining.map((f) => f.bytes.buffer),
    );
    return Array.isArray(res) ? res.filter((f): f is string => typeof f === 'string') : null;
  }

  async registerCraftAsset(
    category: 'initials' | 'ornaments' | 'pages',
    assetId: string,
    filename: string,
    bytes: Uint8Array,
    overwrite = true,
  ): Promise<CraftRegisterResult> {
    const mimeHint = guessImageMime(filename);
    const copy = new Uint8Array(bytes);
    const result = await this.call<CraftRegisterResult & {
      replacedId: string | null;
      unsaved?: UnsavedArtwork;
    }>('registerCraftAsset', [category, assetId, mimeHint, copy, overwrite], [copy.buffer]);
    if (result.replacedId) this.unsavedArtwork.delete(result.replacedId);
    if (result.unsaved) {
      this.unsavedArtwork.set(assetId, result.unsaved);
      this.reportStorageFailure();
    } else {
      this.unsavedArtwork.delete(assetId);
    }
    return { project_changed: result.project_changed };
  }

  identifyInitials(names: string[]): Promise<Record<string, string>> {
    return this.call('identifyInitials', [names]);
  }

  async listLocalAssets(): Promise<LocalAssetListing> {
    const listing = await this.call<LocalAssetListing>('listLocalAssets');
    return { ...listing, library_revision: String(this.policyRevision) };
  }

  reenableQuarantinedFont(idOrDigest: string, expectedLibraryRevision?: string): Promise<LibraryChange> {
    return this.reviewedFontWrite(expectedLibraryRevision, async (raw) => {
      if (this.appliedPolicy === '{}') return { changed: false };
      const fonts = this.collectLibraryFonts();
      const seed = raw === '{}' ? this.appliedPolicy : raw;
      const res = await this.rawCall<
        QuarantineTransition & { reenabled: QuarantinedFontEntry | null; previousFontKey?: string }
      >('reenableQuarantinedFont', [seed, idOrDigest, fonts], fonts.map((f) => f.bytes.buffer));
      if (!res.reenabled) return { changed: false };
      await this.publishPolicy(raw, res.state_json, false);
      return { changed: true, project_changed: await this.projectFontsChanged(res.previousFontKey) };
    });
  }

  removeFonts(
    filenames: readonly string[],
    expectedLibraryRevision?: string,
    expectedStateVersion?: number,
  ): Promise<FontRemoval> {
    return this.reviewedFontWrite(expectedLibraryRevision, async (_raw, reviewed) => {
      // The worker commits the whole group and updates the active registry together.
      // Rebuilding here could discard a face the book or its undo history still needs.
      const report = await this.rawCall<{
        previousFontKey: string;
        removedNames: string[];
        state_version: number;
      }>('removeLocalAsset', [
        'fonts', filenames, [], Array.from(this.loadedUserFonts.keys()), expectedStateVersion, reviewed,
      ]);
      if (!Number.isSafeInteger(report.state_version) ||
          report.removedNames.length !== filenames.length ||
          report.removedNames.some((name, index) => name !== filenames[index])) {
        throw new QuireError('Incomplete font removal reply', 'invalid_response');
      }
      this.forgetFonts(report.removedNames);
      return {
        changed: report.removedNames.length > 0,
        project_changed: await this.projectFontsChanged(report.previousFontKey),
        state_version: report.state_version,
      };
    }, 'files');
  }

  private forgetFonts(names: readonly string[]) {
    for (const name of names) {
      this.loadedUserFonts.delete(name);
      this.unsavedFonts.delete(name);
    }
  }

  /**
   * Only confirmed quarantine digests can purge matching archive copies and records.
   * Removing an ordinary library filename leaves embedded fonts intact.
   */
  private async removeFont(assetId: string, raw: string): Promise<LibraryChange> {
    // Resolve quarantined digests without changing their records until the worker commits.
    const seed = raw === '{}' ? this.appliedPolicy : raw;
    const preview = seed === '{}' ? null : await this.rawCall<
      QuarantineTransition & { removed: QuarantinedFontEntry[] }
    >('removeQuarantinedFontRecord', [seed, assetId]);
    const report = await this.rawCall<{
      previousFontKey: string;
      removedNames: string[];
      removedDigests: string[];
      removedArchive: boolean;
    }>('removeLocalAsset', [
      'fonts',
      assetId,
      preview?.removed.map((e) => e.digest) ?? [],
      Array.from(this.loadedUserFonts.keys()),
    ]);
    this.forgetFonts(report.removedNames);
    if (report.removedNames.length) await this.rebuildWorkerFonts();
    const purged = report.removedDigests.length > 0;
    if (purged && preview) await this.publishPolicy(raw, preview.state_json, true);
    return {
      changed: report.removedNames.length > 0 || purged || report.removedArchive,
      project_changed: await this.projectFontsChanged(report.previousFontKey),
    };
  }

  async removeLocalAsset(
    category: 'fonts' | 'initials' | 'ornaments' | 'pages',
    assetId: string,
    expectedLibraryRevision?: string,
  ): Promise<LibraryChange> {
    if (category === 'fonts') {
      return this.reviewedFontWrite(expectedLibraryRevision, (raw) => this.removeFont(assetId, raw));
    }
    const removedId = await this.call<string | null>('removeLocalAsset', [category, assetId]);
    if (removedId !== null) this.unsavedArtwork.delete(removedId);
    return { changed: removedId !== null };
  }

  getTraces(clear = false): Promise<unknown> {
    return this.command({ get_traces: { clear } });
  }
}
