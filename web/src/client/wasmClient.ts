import { APP_VERSION } from './version';
import {
  deleteBrowserAsset,
  loadBrowserAssets,
  replaceBrowserAssets,
} from './browserAssetStore';
import {
  abandonOwnerSentinelsInStorage,
  acquireCompileOwnerLock,
  createCompileOwnerId,
  queryLiveFontOwners,
  readQuarantinedFontsFromStorage,
  readRawFontQuarantineJson,
  withQuarantineStateLock,
  writeRawFontQuarantineJson,
} from './fontQuarantine';
import {
  assetBatchCommand,
  parseErrorDetail,
  QuireError,
  type ActiveFontRef,
  type AppendInput,
  type ApplyReplaceManuscriptArgs,
  type AssetBatchApplyReport,
  type AssetBatchSelection,
  type AssetBatchSelectionReport,
  type AssetBatchStageReport,
  type AssetBinary,
  type BookDiagnostics,
  type BootProgress,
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
  type FontRegisterResult,
  type ImageDiagnostic,
  type ImageDpiCapsReport,
  type ImageSpec,
  type ImageSpecPatch,
  type ImposedOutput,
  type ImpositionPatch,
  type ImpositionPreviewQuery,
  type ImpositionPreviewResult,
  type ImpositionSpec,
  type LibraryChange,
  type LiteraryMergeResult,
  type LiterarySplitResult,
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

function mimeForFont(filename: string): string {
  const dot = filename.lastIndexOf('.');
  if (dot < 0) return 'font/ttf';
  switch (filename.slice(dot + 1).toLowerCase()) {
    case 'otf':
      return 'font/otf';
    case 'ttc':
      return 'font/collection';
    case 'ttf':
    default:
      return 'font/ttf';
  }
}

/** Result of a core quarantine transition that may change the `quarantined` list. */
interface QuarantineTransition {
  state_json: string;
  quarantined: QuarantinedFontEntry[];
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

/** Scope ids for an edit command; none means the whole book. */
function scopeIds(ids: number[] | undefined): number[] | undefined {
  return ids && ids.length > 0 ? ids : undefined;
}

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
  private assetStorageFailureListeners = new Set<() => void>();
  private loadedUserFonts = new Map<string, Uint8Array>();
  // A failed replacement leaves the previous bytes on disk. Keep the session's
  // version when rebuilding the worker or merging other library changes.
  private unsavedFontNames = new Set<string>();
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

  constructor(onBootProgress?: (progress: BootProgress) => void) {
    this.onBootProgress = onBootProgress;
    // A deliberate reload or tab close during a preview is not a crash: drop this tab's
    // sentinels so the next boot does not quarantine the fonts that were in use.
    if (typeof window !== 'undefined') {
      window.addEventListener('pagehide', this.onPageHide);
    }
  }

  private abandonCompileOwners(): void {
    const oomOwners = this.pendingOomBatches.flatMap((b) => b.owners);
    const allOwners = [
      ...this.inFlightCompileOwners.keys(),
      ...this.pendingClearOwners.keys(),
      ...oomOwners,
    ];
    abandonOwnerSentinelsInStorage(allOwners);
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

  /**
   * Runs one core quarantine transition on the stored state and stores the result. Drains any
   * prior queued worker work via `ping` BEFORE acquiring the cross-tab Web Lock so a busy compile
   * worker never holds the cross-tab lock across a long compile.
   * With `skipWhenEmpty`, an empty stored state resolves to `null` without a worker call.
   */
  private quarantineTransition<R extends { state_json: string }>(
    method: string,
    args: unknown[],
    skipWhenEmpty = false,
    transfer: Transferable[] = [],
  ): Promise<R | null> {
    const step = this.quarantineChain.then(async () => {
      await this.ensureInitialized();
      if (skipWhenEmpty && readRawFontQuarantineJson() === '{}') return null;
      await this.rawCall('ping');
      return withQuarantineStateLock(async () => {
        const raw = readRawFontQuarantineJson();
        if (skipWhenEmpty && raw === '{}') return null;
        const res = await this.rawCall<R>(method, [raw, ...args], transfer);
        if (res.state_json !== raw) writeRawFontQuarantineJson(res.state_json);
        return res;
      });
    });
    this.quarantineChain = step.catch(() => undefined);
    return step;
  }

  /** Ends `ownerId`'s sentinel after its guarded call has already returned, then releases its lock. */
  private async finishCompileOwner(ownerId: string, clean: boolean): Promise<void> {
    const release = this.inFlightCompileOwners.get(ownerId);
    if (!release) return;
    this.inFlightCompileOwners.delete(ownerId);
    this.pendingClearOwners.set(ownerId, release);
    try {
      await this.quarantineTransition('finishCompileFontOwner', [ownerId, clean]);
    } catch {
      // The worker died from a different compile meanwhile; drop this already-finished owner
      // without attributing the unrelated failure to it.
      abandonOwnerSentinelsInStorage([ownerId]);
    } finally {
      this.pendingClearOwners.get(ownerId)?.();
      this.pendingClearOwners.delete(ownerId);
    }
  }

  /**
   * Runs a compile, preview, or export with the crash-attribution sentinel set for the
   * non-bundled fonts of `volumeId` plus the dry-run `extraFamilies`. A `wasm_panic` or
   * `wasm_oom` leaves the sentinel for the next init to settle; any other outcome clears it.
   */
  private async withCompileFontSentinel<T>(
    volumeId: number | null,
    extraFamilies: string[],
    run: (ownerId?: string) => Promise<T>,
  ): Promise<T> {
    await this.ensureInitialized();
    // With no library font and no archive, no non-bundled font can be active.
    if (this.loadedUserFonts.size === 0 && !this.archiveMayHoldFonts) return run();
    let refs: ActiveFontRef[] = [];
    try {
      refs = await this.rawCall<ActiveFontRef[]>('activeUserFontRefs', [volumeId, extraFamilies]);
    } catch (err) {
      // A lookup failure leaves the compile unguarded rather than blocking it; a fatal trap
      // already reset the worker, so report it as the compile's own failure.
      if (err instanceof QuireError && err.code !== undefined && FATAL_WASM_ERROR_CODES.has(err.code)) {
        throw err;
      }
    }
    if (refs.length === 0) return run();
    const ownerId = createCompileOwnerId();
    const releaseLock = await acquireCompileOwnerLock(ownerId);
    this.inFlightCompileOwners.set(ownerId, releaseLock);
    try {
      await this.quarantineTransition('setCompileFontOwnerInFlight', [ownerId, refs]);
    } catch (err) {
      this.inFlightCompileOwners.delete(ownerId);
      releaseLock();
      if (err instanceof QuireError && err.code !== undefined && FATAL_WASM_ERROR_CODES.has(err.code)) {
        throw err;
      }
      return run();
    }
    let out: T;
    try {
      out = await run(ownerId);
    } catch (err) {
      await this.finishCompileOwner(ownerId, false);
      throw err;
    }
    await this.finishCompileOwner(ownerId, true);
    return out;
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

  onAssetStorageFailure(listener: () => void): () => void {
    this.assetStorageFailureListeners.add(listener);
    return () => { this.assetStorageFailureListeners.delete(listener); };
  }

  private async persistAssets(...args: Parameters<typeof replaceBrowserAssets>): Promise<boolean> {
    const stored = await replaceBrowserAssets(...args);
    if (!stored) {
      for (const listener of this.assetStorageFailureListeners) {
        try {
          listener();
        } catch {
          // The worker has already accepted the upload.
        }
      }
    }
    return stored;
  }

  private resetBrokenWorker(
    reason: Error,
    failure?: { knownCall: boolean; failedOwnerId?: string },
  ) {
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
      for (const [ownerId, release] of inFlightEntries) {
        release();
        if (failure?.knownCall) {
          if (ownerId === failure.failedOwnerId) blamedOwners.push(ownerId);
          else innocentOwners.push(ownerId);
        } else {
          blamedOwners.push(ownerId);
        }
      }
      if (innocentOwners.length > 0) {
        abandonOwnerSentinelsInStorage(innocentOwners);
      }
      if (blamedOwners.length > 0) {
        this.pendingCrashOwners.push(...blamedOwners);
      }
    } else {
      if (inFlightEntries.length > 0) {
        abandonOwnerSentinelsInStorage(inFlightEntries.map(([ownerId]) => ownerId));
      }
      for (const [, release] of inFlightEntries) release();
    }
    this.worker?.terminate();
    this.worker = null;
    this.initPromise = null;
    this.initialized = false;
    this.archiveMayHoldFonts = false;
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
        this.rawCall<{ version: string }>('init'),
        loadBrowserAssets().catch(() => []),
      ]);
      this.info = { ...this.info, version: res.version };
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
      }> = [];
      const hydratedFontIds = new Set<string>();
      for (const a of saved) {
        if (a.category === 'fonts') {
          if (this.unsavedFontNames.has(a.id)) continue;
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
          mime: mimeForFont(id),
          bytes: new Uint8Array(fontBytes),
        });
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
      let raw = readRawFontQuarantineJson();
      let quarantined: QuarantinedFontEntry[] | null = null;
      try {
        while (this.pendingOomBatches.length > 0) {
          const batch = this.pendingOomBatches[0]!;
          const res = await this.rawCall<QuarantineTransition>('recordOomFontOwners', [
            raw,
            batch.owners,
          ]);
          raw = res.state_json;
          quarantined = res.quarantined;
          writeRawFontQuarantineJson(raw);
          // Only drop a pending OOM batch and release its Web Locks once recorded in storage.
          this.pendingOomBatches.shift();
          for (const release of batch.releases) release();
        }
        const excluded = new Set(this.pendingCrashOwners);
        if (raw !== '{}' || excluded.size > 0) {
          const liveOwners = await queryLiveFontOwners(excluded);
          const res = await this.rawCall<QuarantineTransition>('promoteDeadFontOwners', [
            raw,
            liveOwners,
          ]);
          if (res.state_json !== raw) writeRawFontQuarantineJson(res.state_json);
          quarantined = res.quarantined;
        }
        this.pendingCrashOwners.length = 0;
      } catch (err) {
        // A failed transition must not block boot; the stored quarantine still applies and any
        // unsettled OOM batches retain their Web Locks until a later boot settles them.
        if (
          err instanceof QuireError &&
          err.code !== undefined &&
          FATAL_WASM_ERROR_CODES.has(err.code)
        ) {
          throw err;
        }
        quarantined = null;
      }
      return quarantinedDigests(quarantined ?? readQuarantinedFontsFromStorage());
    });
  }

  async closeProject(): Promise<void> {
    if (!this.worker || !this.initialized) return;
    await this.rawCall('closeProject');
    this.archiveMayHoldFonts = false;
  }

  async dispose(): Promise<void> {
    if (typeof window !== 'undefined') {
      window.removeEventListener('pagehide', this.onPageHide);
    }
    this.abandonCompileOwners();
    this.worker?.terminate();
    this.worker = null;
    this.initPromise = null;
    this.initialized = false;
    this.loadedUserFonts.clear();
    this.unsavedFontNames.clear();
    const err = new Error('WASM worker disposed');
    for (const entry of this.pending.values()) {
      entry.reject(err);
    }
    this.pending.clear();
    this.fatalListeners.clear();
    this.assetStorageFailureListeners.clear();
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

  private async call<T>(
    method: string,
    args: unknown[] = [],
    transfer: Transferable[] = [],
    compileOwnerId?: string,
  ): Promise<T> {
    await this.ensureInitialized();
    return this.rawCall<T>(method, args, transfer, compileOwnerId);
  }

  /** Runs one `CoreCommand` through the worker's JSON dispatcher. */
  private command<T>(cmd: CoreCommand, compileOwnerId?: string): Promise<T> {
    return this.call<T>('command', [cmd], [], compileOwnerId);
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

  async ungroupLiterary(containerId: number): Promise<number> {
    const res = await this.command<{ restored_children: number }>({
      organize_literary: { ungroup: { node_id: containerId } },
    });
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

  mergeLiteraryWithPrevious(nodeId: NodeId): Promise<LiteraryMergeResult> {
    return this.command({ organize_literary: { merge_with_previous: { node_id: nodeId } } });
  }

  splitLiteraryAtHeading(nodeId: NodeId, blockIndex: number): Promise<LiterarySplitResult> {
    return this.command({
      organize_literary: { split_at_heading: { node_id: nodeId, block_index: blockIndex } },
    });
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

  async deleteBlock(nodeId: number, blockIndex: number, expectedStateVersion?: number): Promise<void> {
    await this.deleteBlocks(nodeId, [blockIndex], expectedStateVersion);
  }

  async deleteBlocks(nodeId: number, blockIndices: number[], expectedStateVersion?: number): Promise<number> {
    const res = await this.command<{ deleted: number }>({
      edit_text: {
        delete_blocks: {
          node_id: nodeId,
          block_indices: blockIndices,
          expected_state_version: expectedStateVersion,
        },
      },
    });
    return res.deleted;
  }

  replaceText(opts: ReplaceTextOptions): Promise<ReplaceReport> {
    return this.command({
      edit_text: {
        replace: {
          scope_node_ids: scopeIds(opts.scopeNodeIds),
          find: opts.find,
          replace: opts.replace,
          options: {
            case_sensitive: opts.caseSensitive,
            include_titles: opts.includeTitles,
            caption_placements: opts.captionPlacements,
            whole_word: opts.wholeWord,
            samples: opts.samples,
            skip: opts.skip,
            only: opts.only,
          },
          dry_run: opts.dryRun,
          expected_state_version: opts.expectedStateVersion,
        },
      },
    });
  }

  applySmartTypography(opts: SmartTypographyOptions): Promise<TypographyCleanReport> {
    return this.command({
      edit_text: {
        smart_typography: {
          scope_node_ids: scopeIds(opts.scopeNodeIds),
          options: {
            rules: opts.rules,
            caption_placements: opts.captionPlacements,
            samples: opts.samples,
            skip: opts.skip,
            only: opts.only,
          },
          dry_run: opts.dryRun,
          expected_state_version: opts.expectedStateVersion,
        },
      },
    });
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

  stageBookAssetBatchFiles(
    files: StagedBatchFilePayload[],
    volumeId?: number,
  ): Promise<AssetBatchStageReport> {
    let totalBytes = 0;
    for (const f of files) {
      if (f.bytes) totalBytes += f.bytes.byteLength;
    }
    const packed = new Uint8Array(totalBytes);
    const manifest: Array<{
      filename: string;
      mime?: string;
      byte_offset: number;
      byte_len: number;
      declared_size_bytes?: number;
    }> = [];
    let offset = 0;
    for (const f of files) {
      const byteLen = f.bytes ? f.bytes.byteLength : 0;
      if (f.bytes && byteLen > 0) {
        packed.set(f.bytes, offset);
      }
      const entry: {
        filename: string;
        mime?: string;
        byte_offset: number;
        byte_len: number;
        declared_size_bytes?: number;
      } = {
        filename: f.filename,
        byte_offset: offset,
        byte_len: byteLen,
      };
      const resolvedMime = f.mime?.trim() || guessImageMimeOptional(f.filename);
      if (resolvedMime) entry.mime = resolvedMime;
      if (f.declaredSizeBytes !== undefined) entry.declared_size_bytes = f.declaredSizeBytes;
      manifest.push(entry);
      offset += byteLen;
    }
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
    this.memoryProfile = profile;
    if (this.worker) {
      await this.command({ set_session_limits: { memory_profile: profile } });
    }
  }

  async setMaxCompilePagesOverride(maxPages: number | null): Promise<void> {
    this.maxCompilePagesOverride = maxPages;
    if (this.worker) {
      await this.command({ set_session_limits: { max_compile_pages: maxPages } });
    }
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
    return this.withCompileFontSentinel(volumeId, patchFontFamilies(patch), (ownerId) =>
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
    return this.withCompileFontSentinel(opts.volumeId, [], (ownerId) =>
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
    return this.withCompileFontSentinel(volumeId, [], (ownerId) =>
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
    return this.withCompileFontSentinel(volumeId, [], (ownerId) =>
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
        (FATAL_WASM_ERROR_CODES.has(err.code) || err.code === 'no_project')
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
    return this.withCompileFontSentinel(volumeId, [], (ownerId) =>
      this.call('imposePdf', [volumeId, signatureIndex], [], ownerId),
    );
  }

  calibrationSheetPdf(volumeId?: number): Promise<Uint8Array> {
    return this.call('calibrationSheetPdf', [volumeId]);
  }

  exportAllSignaturesZip(volumeId: number): Promise<PrintExport> {
    return this.withCompileFontSentinel(volumeId, [], (ownerId) =>
      this.call('exportAllSignaturesZip', [volumeId], [], ownerId),
    );
  }

  exportTestPrintPdf(
    volumeId: number,
    opts: { nodeId?: number; page: number; imposedSheet: boolean },
  ): Promise<PrintExport> {
    return this.withCompileFontSentinel(volumeId, [], (ownerId) =>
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

  // A replacement may rebuild the registry after updating browser storage. Only
  // the final selection tells us which files the open book would save.
  private async projectFontsChanged(previous?: string): Promise<boolean | undefined> {
    if (previous === undefined) return undefined;
    return previous !== await this.call<string>('archiveFontKey');
  }

  async registerUserFont(
    filename: string,
    bytes: Uint8Array,
    overwrite = true,
  ): Promise<FontRegisterResult> {
    const copy = new Uint8Array(bytes);
    const res = await this.call<
      FontRegisterResult & {
        previousFontKey?: string;
        extracted?: Array<{ filename: string; bytes: Uint8Array }>;
        replacedNames?: string[];
        overwroteExisting?: boolean;
        supersededDigests?: string[];
      }
    >('registerUserFont', [filename, copy, overwrite], [copy.buffer]);
    const fonts = res.extracted ?? res.filenames.map((name) => ({ filename: name, bytes }));
    const stored = fonts.length > 0 && await this.persistAssets(
      'fonts',
      fonts.map((font) => ({ id: font.filename, mime: mimeForFont(font.filename), bytes: font.bytes })),
      res.replacedNames,
    );
    for (const oldName of res.replacedNames ?? []) this.loadedUserFonts.delete(oldName);
    for (const font of fonts) this.loadedUserFonts.set(font.filename, new Uint8Array(font.bytes));
    for (const name of [...(res.replacedNames ?? []), ...res.filenames]) {
      if (stored) this.unsavedFontNames.delete(name);
      else this.unsavedFontNames.add(name);
    }
    // Failed storage leaves the old bytes on disk. Never lift their quarantine on reload.
    if (stored) {
      let lifted: QuarantinedFontEntry[] | null = null;
      for (const digest of res.supersededDigests ?? []) {
        const removal = await this.removeQuarantineRecord(digest);
        if (removal && removal.removed.length > 0) lifted = removal.quarantined;
      }
      if (lifted) {
        await this.call('setQuarantinedFontDigests', [quarantinedDigests(lifted)]);
      }
    }
    let families = res.families;
    if (res.overwroteExisting || (res.replacedNames?.length ?? 0) > 0) {
      const rebuilt = await this.rebuildWorkerFonts();
      if (rebuilt) families = rebuilt;
    }
    return {
      families,
      filenames: res.filenames,
      project_changed: await this.projectFontsChanged(res.previousFontKey),
      skippedVariableCount: res.skippedVariableCount,
      skippedCorruptCount: res.skippedCorruptCount ?? 0,
      skippedCorruptNames: Array.isArray(res.skippedCorruptNames) ? res.skippedCorruptNames : [],
    };
  }

  normalizeFontFilename(filename: string, headerBytes?: Uint8Array): Promise<string> {
    if (headerBytes && headerBytes.byteLength > 0) {
      const copy = new Uint8Array(headerBytes.subarray(0, Math.min(headerBytes.byteLength, 16)));
      return this.call('normalizeFontFilename', [filename, copy], [copy.buffer]);
    }
    return this.call('normalizeFontFilename', [filename]);
  }

  /** Every library font from IndexedDB and memory, as fresh buffers safe to transfer. */
  private async collectLibraryFonts(): Promise<Array<{ id: string; bytes: Uint8Array }>> {
    const merged = new Map<string, Uint8Array>();
    try {
      for (const a of await loadBrowserAssets()) {
        if (a.category === 'fonts' && !this.unsavedFontNames.has(a.id)) merged.set(a.id, a.bytes);
      }
    } catch {
      // IndexedDB unavailable or evicted: preserve surviving in-memory fonts.
    }
    for (const [id, fontBytes] of this.loadedUserFonts.entries()) {
      // Copy buffers before transferring to the worker so in-memory copies stay intact.
      merged.set(id, new Uint8Array(fontBytes));
    }
    return Array.from(merged.entries()).map(([id, bytes]) => ({ id, bytes }));
  }

  private async rebuildWorkerFonts(
    fonts?: Array<{ id: string; bytes: Uint8Array }>,
  ): Promise<string[] | null> {
    const remaining = fonts ?? (await this.collectLibraryFonts());
    const res = await this.call<unknown>(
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
    type CraftReply = CraftRegisterResult & { replacedId: string | null; mime: string };
    const res = await this.call<CraftReply | string | null>(
      'registerCraftAsset',
      [category, assetId, mimeHint, copy, overwrite],
      [copy.buffer],
    );
    const replacedId = typeof res === 'string' || res === null ? res : res.replacedId;
    const persistedMime =
      res && typeof res === 'object' && typeof res.mime === 'string' && res.mime.length > 0
        ? res.mime
        : mimeHint;
    await this.persistAssets(
      category,
      [{ id: assetId, mime: persistedMime, bytes }],
      replacedId && replacedId !== assetId ? [replacedId] : [],
    );
    return { project_changed: typeof res === 'object' ? res?.project_changed : undefined };
  }

  identifyInitials(names: string[]): Promise<Record<string, string>> {
    return this.call('identifyInitials', [names]);
  }

  async listLocalAssets(): Promise<LocalAssetListing> {
    // Through `call`, so a worker reset settles the sentinels before the quarantine is read.
    const listing = await this.call<LocalAssetListing>('listLocalAssets');
    return { ...listing, quarantined_fonts: readQuarantinedFontsFromStorage() };
  }

  async reenableQuarantinedFont(idOrDigest: string): Promise<LibraryChange> {
    await this.ensureInitialized();
    if (readRawFontQuarantineJson() === '{}') return { changed: false };
    // Re-enable and check the recovered files in the same worker call, before
    // publishing the quarantine transition to other tabs.
    const fonts = await this.collectLibraryFonts();
    const res = await this.quarantineTransition<
      QuarantineTransition & { reenabled: QuarantinedFontEntry | null; previousFontKey?: string }
    >('reenableQuarantinedFont', [idOrDigest, fonts], true, fonts.map((f) => f.bytes.buffer));
    if (!res?.reenabled) return { changed: false };
    return { changed: true, project_changed: await this.projectFontsChanged(res.previousFontKey) };
  }

  /** Deletes the quarantine entries matching `query`, or resolves `null` when none are stored. */
  private removeQuarantineRecord(
    query: string,
  ): Promise<(QuarantineTransition & { removed: QuarantinedFontEntry[] }) | null> {
    return this.quarantineTransition('removeQuarantinedFontRecord', [query], true);
  }

  /**
   * Removes a font by filename or digest: the library file, any archive-embedded copy, and its
   * quarantine entry. Reports whether any of the three was removed.
   */
  private async removeFont(assetId: string): Promise<LibraryChange> {
    await this.ensureInitialized();
    const library = await this.collectLibraryFonts();
    // Resolve aliases without updating storage until the worker has accepted the removal.
    const raw = readRawFontQuarantineJson();
    const preview = raw === '{}' ? null : await this.call<{ removed: QuarantinedFontEntry[] }>(
      'removeQuarantinedFontRecord',
      [raw, assetId],
    );
    const quarantineRemoved = preview?.removed ?? [];
    const res = await this.call<unknown>('removeLocalAsset', [
      'fonts',
      assetId,
      quarantineRemoved.map((e) => e.digest),
      quarantineRemoved.flatMap((e) => (e.name ? [e.name] : [])),
      library.map((f) => f.id),
    ]);
    const report =
      res && typeof res === 'object'
        ? (res as {
            previousFontKey?: string;
            removedNames?: unknown;
            removedDigests?: unknown;
            removedArchive?: unknown;
            matchedStored?: unknown;
          })
        : {};
    const strings = (v: unknown) =>
      Array.isArray(v) ? v.filter((x): x is string => typeof x === 'string') : [];
    const workerNames = strings(report.removedNames);
    const removedDigests = strings(report.removedDigests);
    const firstRemoval = await this.removeQuarantineRecord(assetId);
    let quarantinedAfter = firstRemoval?.quarantined ?? null;
    let removedQuarantine = (firstRemoval?.removed.length ?? 0) > 0;
    for (const digest of removedDigests) {
      const removal = await this.removeQuarantineRecord(digest);
      if (removal && removal.removed.length > 0) {
        removedQuarantine = true;
        quarantinedAfter = removal.quarantined;
      }
    }

    const gone = new Set([assetId, ...workerNames, ...strings(report.matchedStored)]);
    let removedLocal = false;
    for (const key of gone) {
      if (this.loadedUserFonts.delete(key)) removedLocal = true;
    }
    for (const key of gone) {
      try {
        await deleteBrowserAsset('fonts', key);
      } catch {
        // Best-effort IndexedDB cleanup; in-memory font tracking stays authoritative.
      }
    }
    if (removedQuarantine) {
      await this.call('setQuarantinedFontDigests', [quarantinedDigests(quarantinedAfter ?? [])]);
    }
    await this.rebuildWorkerFonts(library.filter((f) => !gone.has(f.id)));
    return {
      changed: removedLocal || removedQuarantine || report.removedArchive === true,
      project_changed: await this.projectFontsChanged(report.previousFontKey),
    };
  }

  async removeLocalAsset(
    category: 'fonts' | 'initials' | 'ornaments' | 'pages',
    assetId: string,
  ): Promise<LibraryChange> {
    if (category === 'fonts') {
      return this.removeFont(assetId);
    }
    const removedId = await this.call<string | null>('removeLocalAsset', [category, assetId]);
    try {
      await deleteBrowserAsset(category, removedId ?? assetId);
    } catch {
      // Best-effort IndexedDB cleanup; worker asset tracking stays authoritative.
    }
    return { changed: removedId !== null };
  }

  getTraces(clear = false): Promise<unknown> {
    return this.command({ get_traces: { clear } });
  }
}
