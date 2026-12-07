import { APP_VERSION } from './version';
import {
  deleteBrowserAsset,
  loadBrowserAssets,
  saveBrowserAsset,
} from './browserAssetStore';
import {
  extractOversizeErrorDetails,
  QuireError,
  type AppendOptions,
  type ApplyReplaceManuscriptArgs,
  type AssetBatchApplyReport,
  type AssetBatchStageReport,
  type AssetBinary,
  type BookDiagnostics,
  type BootProgress,
  type ChapterPreview,
  type ChapterView,
  type CombineOptions,
  type EditBlockResult,
  type ExportedArchive,
  type ExportedManuscript,
  type ExportManuscriptInput,
  type ExportPresetArgs,
  type FontRegisterResult,
  type ImageDiagnostic,
  type ImageSpecPatch,
  type ImposedOutput,
  type ImpositionPatch,
  type ImpositionPreviewQuery,
  type ImpositionPreviewResult,
  type ImpositionSpec,
  type LocalAssetListing,
  type MemoryProfile,
  type NodeKind,
  type NudgeReport,
  type OversizeErrorDetails,
  type PhysicalSplitSpec,
  type PresetApplied,
  type PresetExported,
  type PreviewPageKind,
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
  type StructureReport,
  type TypographyCleanReport,
  type TypographyPatch,
  type TypographyPreviewReport,
  type UndoReport,
  type VolumeEstimate,
  type VolumeSettingsView,
} from './types';

interface PendingCall {
  resolve: (value: unknown) => void;
  reject: (err: Error) => void;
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
  private loadedUserFonts = new Map<string, Uint8Array>();
  private onBootProgress?: (progress: BootProgress) => void;

  constructor(onBootProgress?: (progress: BootProgress) => void) {
    this.onBootProgress = onBootProgress;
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

  private resetBrokenWorker(reason: Error) {
    this.worker?.terminate();
    this.worker = null;
    this.initPromise = null;
    this.initialized = false;
    for (const entry of this.pending.values()) {
      entry.reject(reason);
    }
    this.pending.clear();
    const code = reason instanceof QuireError ? reason.code : undefined;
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
            errorOversize?: OversizeErrorDetails;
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
      const { id, ok, result, error, errorCode, errorOversize } = data;
      const entry = this.pending.get(id);
      if (!entry) return;
      this.pending.delete(id);
      if (ok) {
        entry.resolve(result);
      } else {
        const msg = error || 'WASM worker call failed';
        let err = errorCode
          ? new QuireError(msg, errorCode, extractOversizeErrorDetails(errorOversize))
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
          this.resetBrokenWorker(err);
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
      this.resetBrokenWorker(err);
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
      const res = await this.rawCall<{ version: string }>('init');
      this.info = { ...this.info, version: res.version };
      if (this.memoryProfile !== 'balanced') {
        await this.rawCall('setMemoryProfile', [this.memoryProfile]);
      }
      if (this.maxCompilePagesOverride !== null) {
        await this.rawCall('setMaxCompilePagesOverride', [this.maxCompilePagesOverride]);
      }
      const saved = await loadBrowserAssets().catch(() => []);
      const items: Array<{
        category: 'fonts' | 'initials' | 'ornaments' | 'pages';
        id: string;
        mime: string;
        bytes: Uint8Array;
      }> = [];
      const hydratedFontIds = new Set<string>();
      for (const a of saved) {
        if (a.category === 'fonts') {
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
      if (items.length > 0) {
        await this.rawCall(
          'hydrateBrowserAssets',
          [items],
          items.map((c) => c.bytes.buffer),
        );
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

  async closeProject(): Promise<void> {
    if (!this.worker || !this.initialized) return;
    await this.rawCall('closeProject');
  }

  async dispose(): Promise<void> {
    this.worker?.terminate();
    this.worker = null;
    this.initPromise = null;
    this.initialized = false;
    this.loadedUserFonts.clear();
    const err = new Error('WASM worker disposed');
    for (const entry of this.pending.values()) {
      entry.reject(err);
    }
    this.pending.clear();
    this.fatalListeners.clear();
  }

  private rawCall<T>(
    method: string,
    args: unknown[] = [],
    transfer: Transferable[] = [],
  ): Promise<T> {
    if (!this.worker) {
      return Promise.reject(new Error('WASM worker not started'));
    }
    const id = this.seq++;
    return new Promise<T>((resolve, reject) => {
      this.pending.set(id, {
        resolve: resolve as (v: unknown) => void,
        reject,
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
  ): Promise<T> {
    // Wait for an in-flight init or respawn cleanly after an earlier OOM / trap.
    if (!this.worker || !this.initialized) {
      await this.init();
    } else if (this.initPromise) {
      await this.initPromise;
    }
    return this.rawCall<T>(method, args, transfer);
  }

  importManuscript(filename: string, bytes: Uint8Array): Promise<StructureReport> {
    const copy = new Uint8Array(bytes);
    return this.call('importManuscript', [filename, copy], [copy.buffer]);
  }

  importManuscripts(
    files: ReadonlyArray<{ filename: string; bytes: Uint8Array }>,
    options?: CombineOptions,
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
    return this.call(
      'importManuscripts',
      [JSON.stringify(manifest), concatenated, options ?? {}],
      [concatenated.buffer],
    );
  }

  appendManuscript(
    filename: string,
    bytes: Uint8Array,
    options?: AppendOptions,
  ): Promise<StructureReport> {
    const copy = new Uint8Array(bytes);
    return this.call('appendManuscript', [filename, copy, options ?? {}], [copy.buffer]);
  }

  importPdf(filename: string, bytes: Uint8Array): Promise<StructureReport> {
    const copy = new Uint8Array(bytes);
    return this.call('importPdf', [filename, copy], [copy.buffer]);
  }

  inspectStructure(offset = 0, limit = 200): Promise<StructureReport> {
    return this.call('inspectStructure', [offset, limit]);
  }

  getVolumeSettings(volumeId: number): Promise<VolumeSettingsView> {
    return this.call('getVolumeSettings', [volumeId]);
  }

  organizeLiteraryGroup(
    kind: Extract<NodeKind, 'part' | 'volume' | 'book'>,
    title: string,
    memberIds: number[],
  ): Promise<number> {
    return this.call('organizeLiteraryGroup', [kind, title, memberIds]);
  }

  ungroupLiterary(containerId: number): Promise<number> {
    return this.call('ungroupLiterary', [containerId]);
  }

  updateNode(nodeId: number, title?: string, kind?: NodeKind): Promise<void> {
    return this.call('updateNode', [nodeId, title, kind]);
  }

  setPhysicalSplits(
    specs: PhysicalSplitSpec[],
    opts?: { subtitlePattern?: string; expectedStateVersion?: number },
  ): Promise<VolumeEstimate[]> {
    return this.call('setPhysicalSplits', [specs, opts]);
  }

  previewPhysicalSplits(
    specs: PhysicalSplitSpec[],
    opts?: { subtitlePattern?: string },
  ): Promise<SplitPreviewReport> {
    return this.call('previewPhysicalSplits', [specs, opts]);
  }

  autoSplitVolumes(opts: {
    nodeIds?: number[];
    targetPages: number;
    titlePrefix?: string;
    subtitlePattern?: string;
    respectContainers: boolean;
    expectedStateVersion?: number;
  }): Promise<VolumeEstimate[]> {
    return this.call('autoSplitVolumes', [opts]);
  }

  previewAutoSplits(opts: {
    nodeIds?: number[];
    targetPages: number;
    titlePrefix?: string;
    subtitlePattern?: string;
    respectContainers: boolean;
  }): Promise<SplitPreviewReport> {
    return this.call('previewAutoSplits', [opts]);
  }

  readChapter(
    nodeId: number,
    offset = 0,
    limit = 80,
    options?: import('./types').ReadChapterOptions,
  ): Promise<ChapterView> {
    return this.call('readChapter', [
      nodeId,
      offset,
      limit,
      options?.format,
      options?.includeInlines,
    ]);
  }

  editBlock(
    nodeId: number,
    blockIndex: number,
    patch: string | import('./types').EditBlockOptions,
  ): Promise<EditBlockResult> {
    const opts = typeof patch === 'string' ? { newText: patch } : patch;
    return this.call('editBlock', [nodeId, blockIndex, opts.newText, opts.format, opts.align]);
  }

  deleteBlock(nodeId: number, blockIndex: number): Promise<void> {
    return this.call('deleteBlock', [nodeId, blockIndex]);
  }

  deleteBlocks(nodeId: number, blockIndices: number[]): Promise<number> {
    return this.call('deleteBlocks', [nodeId, blockIndices]);
  }

  replaceText(opts: ReplaceTextOptions): Promise<ReplaceReport> {
    return this.call('replaceText', [opts]);
  }

  applySmartTypography(opts: SmartTypographyOptions): Promise<TypographyCleanReport> {
    return this.call('applySmartTypography', [opts]);
  }

  undo(): Promise<UndoReport> {
    return this.call('undo');
  }

  redo(): Promise<RedoReport> {
    return this.call('redo');
  }

  inspectImages(volumeId: number): Promise<ImageDiagnostic[]> {
    return this.call('inspectImages', [volumeId]);
  }

  configureImage(assetId: string, patch: ImageSpecPatch): Promise<void> {
    return this.call('configureImage', [assetId, patch]);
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

  applyBookAssetBatch(
    batchId: string,
    opts?: { selectedAssetIds?: string[]; expectedStateVersion?: number },
  ): Promise<AssetBatchApplyReport> {
    return this.call('applyBookAssetBatch', [batchId, opts]);
  }

  discardBookAssetBatch(batchId?: string): Promise<boolean> {
    return this.call('discardBookAssetBatch', [batchId]);
  }

  exportBookAssetsZip(): Promise<Uint8Array> {
    return this.call('exportBookAssetsZip');
  }

  getAssetBytes(assetId: string, category?: 'initials' | 'ornaments' | 'pages'): Promise<AssetBinary> {
    return this.call('getAssetBytes', [assetId, category]);
  }

  async setMemoryProfile(profile: MemoryProfile): Promise<void> {
    this.memoryProfile = profile;
    if (this.worker) {
      await this.call('setMemoryProfile', [profile]);
    }
  }

  async setMaxCompilePagesOverride(maxPages: number | null): Promise<void> {
    this.maxCompilePagesOverride = maxPages;
    if (this.worker) {
      await this.call('setMaxCompilePagesOverride', [maxPages]);
    }
  }

  toggleNodeExcluded(nodeId: number): Promise<boolean> {
    return this.call('toggleNodeExcluded', [nodeId]);
  }

  setTypography(
    volumeId: number,
    patch: TypographyPatch,
    opts?: { expectedStateVersion?: number },
  ): Promise<VolumeSettingsView> {
    return this.call('setTypography', [volumeId, patch, opts]);
  }

  previewTypographyImpact(
    volumeId: number,
    patch: TypographyPatch,
    opts?: { expectedStateVersion?: number },
  ): Promise<TypographyPreviewReport> {
    return this.call('previewTypographyImpact', [volumeId, patch, opts]);
  }

  setImposition(volumeId: number, patch: ImpositionPatch): Promise<VolumeSettingsView> {
    return this.call('setImposition', [volumeId, patch]);
  }

  previewImposition(
    spec: ImpositionSpec,
    query: ImpositionPreviewQuery,
  ): Promise<ImpositionPreviewResult> {
    return this.call('previewImposition', [spec, query]);
  }

  nudgeTrailingPages(opts: {
    volumeId: number;
    maxLeadingDeltaPt: number;
    maxTrackingEm: number;
    dryRun: boolean;
    expectedStateVersion?: number;
  }): Promise<NudgeReport> {
    return this.call('nudgeTrailingPages', [opts]);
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
    const args: unknown[] = [volumeId, nodeId, maxPages, pageOffset, allowUnassigned, pageKind];
    if (addedPageId !== undefined) args.push(addedPageId);
    return this.call('previewChapterSvg', args);
  }

  compileBook(
    volumeId: number,
  ): Promise<{ diagnostics: BookDiagnostics; pdfBytes: Uint8Array }> {
    return this.call('compileBook', [volumeId]);
  }

  getCompiledPdf(volumeId: number): Promise<Uint8Array> {
    return this.call('getCompiledPdf', [volumeId]);
  }

  imposePdf(volumeId: number, signatureIndex?: number): Promise<ImposedOutput> {
    return this.call('imposePdf', [volumeId, signatureIndex]);
  }

  calibrationSheetPdf(volumeId?: number): Promise<Uint8Array> {
    return this.call('calibrationSheetPdf', [volumeId]);
  }

  exportAllSignaturesZip(volumeId: number): Promise<Uint8Array> {
    return this.call('exportAllSignaturesZip', [volumeId]);
  }

  exportTestPrintPdf(
    volumeId: number,
    opts: { nodeId?: number; page: number; imposedSheet: boolean },
  ): Promise<Uint8Array> {
    return this.call('exportTestPrintPdf', [volumeId, opts.nodeId, opts.page, opts.imposedSheet]);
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
    return this.call('exportPreset', [args ?? {}]);
  }

  applyPreset(
    presetJson: string,
    opts?: { volumeId?: number | null; applyDirection?: boolean },
  ): Promise<PresetApplied> {
    const payload: Record<string, unknown> = {};
    if (opts?.volumeId !== undefined && opts.volumeId !== null) {
      payload.volume_id = opts.volumeId;
    }
    if (opts?.applyDirection !== undefined) {
      payload.apply_direction = opts.applyDirection;
    }
    return this.call('applyPreset', [presetJson, payload]);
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
    return this.call('applyReplaceManuscript', [args]);
  }

  discardReplaceManuscript(stageId?: string): Promise<boolean> {
    return this.call('discardReplaceManuscript', [stageId]);
  }

  loadProjectArchive(_filename: string, bytes: Uint8Array): Promise<StructureReport> {
    const copy = new Uint8Array(bytes);
    return this.call('loadProjectArchive', [copy], [copy.buffer]);
  }

  async registerUserFont(
    filename: string,
    bytes: Uint8Array,
    overwrite = true,
  ): Promise<FontRegisterResult> {
    const copy = new Uint8Array(bytes);
    const res = await this.call<
      FontRegisterResult & {
        extracted?: Array<{ filename: string; bytes: Uint8Array }>;
        replacedNames?: string[];
        overwroteExisting?: boolean;
      }
    >('registerUserFont', [filename, copy, overwrite], [copy.buffer]);
    for (const oldName of res.replacedNames ?? []) {
      this.loadedUserFonts.delete(oldName);
      await deleteBrowserAsset('fonts', oldName);
    }
    if (res.extracted && res.extracted.length > 0) {
      for (const item of res.extracted) {
        this.loadedUserFonts.set(item.filename, new Uint8Array(item.bytes));
        await saveBrowserAsset('fonts', item.filename, mimeForFont(item.filename), item.bytes);
      }
    } else {
      this.loadedUserFonts.set(filename, new Uint8Array(bytes));
      await saveBrowserAsset('fonts', filename, mimeForFont(filename), bytes);
    }
    let families = res.families;
    if (res.overwroteExisting || (res.replacedNames?.length ?? 0) > 0) {
      const rebuilt = await this.rebuildWorkerFonts();
      if (rebuilt) families = rebuilt;
    }
    return {
      families,
      filenames: res.filenames,
      skippedVariableCount: res.skippedVariableCount,
    };
  }

  private async rebuildWorkerFonts(excludeNorm?: string): Promise<string[] | null> {
    const merged = new Map<string, Uint8Array>();
    try {
      for (const a of await loadBrowserAssets()) {
        if (
          a.category === 'fonts' &&
          (!excludeNorm || a.id.normalize('NFC').toLowerCase().normalize('NFC') !== excludeNorm)
        ) {
          merged.set(a.id, a.bytes);
        }
      }
    } catch {
      // IndexedDB unavailable or evicted: preserve surviving in-memory fonts.
    }
    for (const [id, fontBytes] of this.loadedUserFonts.entries()) {
      // Copy buffers before transferring to the worker so in-memory copies stay intact.
      merged.set(id, new Uint8Array(fontBytes));
    }
    const remaining = Array.from(merged.entries()).map(([id, bytes]) => ({
      id,
      bytes,
    }));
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
  ): Promise<void> {
    const mime = guessImageMime(filename);
    const copy = new Uint8Array(bytes);
    const replacedId = await this.call<string | null>(
      'registerCraftAsset',
      [category, assetId, mime, copy, overwrite],
      [copy.buffer],
    );
    // Save the replacement before deleting any superseded case/NFC variant so a failed write
    // never drops the previously stored asset.
    await saveBrowserAsset(category, assetId, mime, bytes);
    if (replacedId) {
      try {
        await deleteBrowserAsset(category, replacedId);
      } catch {
        // Best-effort IndexedDB cleanup for superseded case/NFC variant.
      }
    }
  }

  listLocalAssets(): Promise<LocalAssetListing> {
    return this.call('listLocalAssets');
  }

  async removeLocalAsset(
    category: 'fonts' | 'initials' | 'ornaments' | 'pages',
    assetId: string,
  ): Promise<boolean> {
    if (category === 'fonts') {
      const normTarget = assetId.normalize('NFC').toLowerCase().normalize('NFC');
      let removed = false;
      const removedKeys: string[] = [];
      for (const existingKey of Array.from(this.loadedUserFonts.keys())) {
        if (
          existingKey === assetId ||
          existingKey.normalize('NFC').toLowerCase().normalize('NFC') === normTarget
        ) {
          this.loadedUserFonts.delete(existingKey);
          removedKeys.push(existingKey);
          removed = true;
        }
      }
      for (const key of removedKeys.length > 0 ? removedKeys : [assetId]) {
        try {
          await deleteBrowserAsset(category, key);
        } catch {
          // Best-effort IndexedDB cleanup; in-memory font tracking stays authoritative.
        }
      }
      await this.rebuildWorkerFonts(normTarget);
      return removed;
    }
    const removedId = await this.call<string | null>('removeLocalAsset', [category, assetId]);
    try {
      await deleteBrowserAsset(category, removedId ?? assetId);
    } catch {
      // Best-effort IndexedDB cleanup; worker asset tracking stays authoritative.
    }
    return removedId !== null;
  }

  getTraces(clear = false): Promise<unknown> {
    return this.call('getTraces', [clear]);
  }
}
