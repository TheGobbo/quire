import { assetBatchCommand, packAssetBatch } from './assetBatch';
import { replaceTextArgs, smartTypographyArgs } from './editArgs';
import {
  BeforeCommandError,
  parseErrorDetail,
  QuireError,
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
  type AssetBinary,
  type BookDiagnostics,
  type BookshelfEntry,
  type ChapterBreakReport,
  type ChapterPreview,
  type ChapterView,
  type CombineInput,
  type CraftRegisterResult,
  type EditBlockResult,
  type ExportedArchive,
  type ExportedManuscript,
  type PrintExport,
  type ExportManuscriptFormat,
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
  type ImportBounds,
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
  type QuireErrorCode,
  type RedoReport,
  type ReplaceManuscriptStageOptions,
  type ReplaceManuscriptStageReport,
  type ReplaceReport,
  type ReplaceTextOptions,
  type SetSessionLimitsArgs,
  type SmartTypographyOptions,
  type SplitLiteraryResult,
  type BlockRepairResult,
  type MoveDirection,
  type SplitPoint,
  type SplitPreviewReport,
  type StagedBatchFilePayload,
  type RuntimeInfo,
  type StructuredWarning,
  type StructurePolicy,
  type StructureReport,
  type TypographyCleanReport,
  type TypographyPatch,
  type TypographyPreviewReport,
  type UndoReport,
  type VolumeEstimate,
  type VolumeSettingsView,
} from './types';
import { APP_VERSION } from './version';

interface StructuredErrorMeta {
  code?: unknown;
  message?: unknown;
}

interface JsonRpcResponse {
  jsonrpc: string;
  id?: number | null;
  result?: {
    content?: Array<{ type: string; text?: string }>;
    isError?: boolean;
    _meta?: { quire_error?: StructuredErrorMeta };
    [key: string]: unknown;
  };
  error?: {
    code: number;
    message: string;
    data?: { quire_error?: StructuredErrorMeta };
  };
}

interface RawApiInfo {
  mode: string;
  version: string;
  can_shutdown?: boolean;
  custom_theme_css_present?: boolean;
  custom_theme_css_path?: string | null;
  local_mcp_url?: string;
  import_bounds?: ImportBounds;
}

// Shutdown is acknowledged before the server drains connections. Allow a slow tunnel,
// but return control to the open book if that immediate reply never arrives.
const SHUTDOWN_TIMEOUT_MS = 10_000;

function encodeBase64(bytes: Uint8Array) {
  // Each non-final chunk must end on a three-byte boundary to avoid padding in the middle.
  const chunk = 3 * 8192;
  let encoded = '';
  for (let i = 0; i < bytes.length; i += chunk) {
    encoded += btoa(String.fromCharCode(...bytes.subarray(i, i + chunk)));
  }
  return encoded;
}

/** `fetch` whose network failures reject with a typed `network_error`. */
async function request(input: string, init?: RequestInit): Promise<Response> {
  try {
    return await fetch(input, init);
  } catch (err) {
    const detail = err instanceof Error ? err.message : String(err);
    throw new QuireError(`Failed to reach Local Native server: ${detail}`, 'network_error');
  }
}

/** Imposition fields that move the typeset page: a Fit page follows the paper, fold and sheet margin. */
const PAGE_MOVING_IMPOSITION_KEYS = [
  'sheet_width_mm', 'sheet_height_mm', 'format', 'sheet_margin_mm', 'page_direction',
] as const;

// A successful HTTP status alone cannot confirm a write. Native JSON routes
// return objects or arrays, with a second JSON document inside MCP tool text.

async function readReply<T>(source: Response | string): Promise<T> {
  let value: unknown;
  try {
    value = typeof source === 'string' ? JSON.parse(source) : await source.json();
  } catch (error) {
    throw new QuireError(error instanceof Error ? error.message : String(error), 'invalid_response');
  }
  // An empty list is valid. No tool acknowledges a write with an empty object.
  if (value === null || typeof value !== 'object' ||
      (typeof source === 'string' && !Array.isArray(value) && !Object.keys(value).length)) {
    throw new QuireError('Missing or invalid Local Quire payload', 'invalid_response');
  }
  return value as T;
}

const SESSION_EXPIRED = Symbol('session expired');
type SessionReply<T> =
  | { response: T; sessionExpired?: false }
  | { sessionExpired: true; expiredSessionId: string | null };

class SessionRequests {
  private readonly waiting: Array<() => void> = [];

  constructor(private available: number) {}

  async run<T>(send: () => Promise<T>): Promise<T> {
    if (this.available) this.available -= 1;
    else await new Promise<void>((resolve) => this.waiting.push(resolve));
    try {
      return await send();
    } finally {
      const next = this.waiting.shift();
      if (next) next();
      else this.available += 1;
    }
  }
}

const SESSION_EXPIRED_MESSAGE = 'Local Quire session expired or server restarted';

export function isSessionExpiredError(status: number, bodyText: string): boolean {
  if (status !== 404) return false;
  try {
    return (JSON.parse(bodyText) as { code?: unknown })?.code === 'session_expired';
  } catch {
    return false;
  }
}

const STATELESS_RECOVERABLE_TOOLS = new Set([
  'list_bookshelf',
  'open_from_bookshelf',
  'delete_from_bookshelf',
  'list_local_assets',
  'remove_local_asset',
  'reenable_font',
  'generate_calibration_sheet',
  'get_traces',
]);

function carriesUploadToken(value: unknown): boolean {
  if (Array.isArray(value)) return value.some(carriesUploadToken);
  if (value === null || typeof value !== 'object') return false;
  return Object.entries(value).some(
    ([key, v]) =>
      ((key === 'upload_id' || key === 'bundle_upload_id') && typeof v === 'string' && v !== '') ||
      carriesUploadToken(v),
  );
}

function isRecoverableTool(name: string, args: Record<string, unknown>): boolean {
  // Upload tokens are session-scoped and revoked when a session expires, so retrying a call that
  // carries one, at any depth, on a fresh session can never succeed.
  return STATELESS_RECOVERABLE_TOOLS.has(name) && !carriesUploadToken(args);
}

function buildQuireError(fallbackMessage: string, meta?: StructuredErrorMeta): Error {
  const code = typeof meta?.code === 'string' && meta.code ? meta.code : undefined;
  const metaMsg = typeof meta?.message === 'string' ? meta.message.trim() : '';
  const message = fallbackMessage || metaMsg;
  return code ? new QuireError(message, code, parseErrorDetail(meta)) : new Error(message);
}

function buildHttpQuireError(
  raw: string,
  fallback: string,
  messagePrefix?: string,
  status?: number,
  fallbackCode?: QuireErrorCode,
): Error {
  const defaultCode =
    fallbackCode ?? (status !== undefined && status >= 500 ? 'internal' : undefined);
  const trimmed = raw.trim();
  if (trimmed) {
    try {
      const parsed = JSON.parse(trimmed) as { error?: unknown; code?: unknown };
      const detail =
        typeof parsed?.error === 'string' && parsed.error.trim() ? parsed.error.trim() : fallback;
      const message = messagePrefix ? `${messagePrefix}${detail}` : detail;
      const code = typeof parsed?.code === 'string' && parsed.code ? parsed.code : defaultCode;
      return code ? new QuireError(message, code, parseErrorDetail(parsed)) : new Error(message);
    } catch {
      // Plain-text response body.
    }
    const message = messagePrefix ? `${messagePrefix}${trimmed}` : trimmed;
    return defaultCode ? new QuireError(message, defaultCode) : new Error(message);
  }
  const message = messagePrefix ? `${messagePrefix}${fallback}` : fallback;
  return defaultCode ? new QuireError(message, defaultCode) : new Error(message);
}

const ZIP_CRC32_TABLE = (() => {
  const table = new Uint32Array(256);
  for (let i = 0; i < 256; i++) {
    let c = i;
    for (let k = 0; k < 8; k++) {
      c = (c & 1) !== 0 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    }
    table[i] = c >>> 0;
  }
  return table;
})();

function zipCrc32(bytes: Uint8Array): number {
  let c = 0xffffffff;
  for (let i = 0; i < bytes.length; i++) {
    c = ZIP_CRC32_TABLE[(c ^ bytes[i]!) & 0xff]! ^ (c >>> 8);
  }
  return (c ^ 0xffffffff) >>> 0;
}

/** Packs the Combine manifest and its manuscripts into one uncompressed UTF-8 ZIP. */
export function buildStoredZip(
  entries: ReadonlyArray<{ name: string; bytes: Uint8Array }>,
): Uint8Array {
  const encoder = new TextEncoder();
  const prepared = entries.map((entry) => ({
    nameBytes: encoder.encode(entry.name),
    bytes: entry.bytes,
    crc: zipCrc32(entry.bytes),
  }));
  let localSize = 0;
  let cdSize = 0;
  for (const item of prepared) {
    localSize += 30 + item.nameBytes.length + item.bytes.length;
    cdSize += 46 + item.nameBytes.length;
  }
  const out = new Uint8Array(localSize + cdSize + 22);
  const view = new DataView(out.buffer);
  const offsets: number[] = [];
  let pos = 0;

  for (const item of prepared) {
    offsets.push(pos);
    view.setUint32(pos, 0x04034b50, true);
    view.setUint16(pos + 4, 20, true);
    view.setUint16(pos + 6, 0x0800, true);
    view.setUint16(pos + 8, 0, true);
    view.setUint16(pos + 10, 0, true);
    view.setUint16(pos + 12, 0x0021, true);
    view.setUint32(pos + 14, item.crc, true);
    view.setUint32(pos + 18, item.bytes.length, true);
    view.setUint32(pos + 22, item.bytes.length, true);
    view.setUint16(pos + 26, item.nameBytes.length, true);
    view.setUint16(pos + 28, 0, true);
    pos += 30;
    out.set(item.nameBytes, pos);
    pos += item.nameBytes.length;
    out.set(item.bytes, pos);
    pos += item.bytes.length;
  }

  const cdOffset = pos;
  for (let i = 0; i < prepared.length; i++) {
    const item = prepared[i]!;
    view.setUint32(pos, 0x02014b50, true);
    view.setUint16(pos + 4, 20, true);
    view.setUint16(pos + 6, 20, true);
    view.setUint16(pos + 8, 0x0800, true);
    view.setUint16(pos + 10, 0, true);
    view.setUint16(pos + 12, 0, true);
    view.setUint16(pos + 14, 0x0021, true);
    view.setUint32(pos + 16, item.crc, true);
    view.setUint32(pos + 20, item.bytes.length, true);
    view.setUint32(pos + 24, item.bytes.length, true);
    view.setUint16(pos + 28, item.nameBytes.length, true);
    view.setUint16(pos + 30, 0, true);
    view.setUint16(pos + 32, 0, true);
    view.setUint16(pos + 34, 0, true);
    view.setUint16(pos + 36, 0, true);
    view.setUint32(pos + 38, 0, true);
    view.setUint32(pos + 42, offsets[i]!, true);
    pos += 46;
    out.set(item.nameBytes, pos);
    pos += item.nameBytes.length;
  }

  view.setUint32(pos, 0x06054b50, true);
  view.setUint16(pos + 4, 0, true);
  view.setUint16(pos + 6, 0, true);
  view.setUint16(pos + 8, prepared.length, true);
  view.setUint16(pos + 10, prepared.length, true);
  view.setUint32(pos + 12, cdSize, true);
  view.setUint32(pos + 16, cdOffset, true);
  view.setUint16(pos + 20, 0, true);
  return out;
}

export class LocalHttpQuireClient implements QuireClient {
  // Native counts both MCP and assets until the response body is written. Keep bulk
  // thumbnails off the interactive queue and leave room for /api/close to run immediately.
  private readonly commands = new SessionRequests(2);
  private readonly previews = new SessionRequests(1);
  private sessionId: string | null = null;
  private initSessionPromise: Promise<void> | null = null;
  private memoryProfile: MemoryProfile = 'balanced';
  private maxCompilePagesOverride: number | null = null;
  private compiledPdfUrls = new Map<number, string>();
  private compiledPdfGeneration = 0;
  private closeGen = 0;
  private sessionLostListeners = new Set<(rawError: string) => void>();
  private libraryListeners = new Set<(bookChanged: boolean) => void>();
  private libraryRevision = 0;
  private lastNotifiedExpiredSid: string | null | undefined = undefined;
  private rpcSeq = 1;
  private readonly baseUrl: string;
  private readonly hasInitialInfo: boolean;
  public info: RuntimeInfo;

  constructor(baseUrl = '', initialInfo?: RawApiInfo) {
    this.baseUrl = baseUrl.replace(/\/$/, '');
    this.hasInitialInfo = initialInfo !== undefined;
    this.info = this.mapRuntimeInfo(initialInfo);
  }

  onSessionLost(listener: (rawError: string) => void): () => void {
    this.sessionLostListeners.add(listener);
    return () => {
      this.sessionLostListeners.delete(listener);
    };
  }

  onLibraryChange(listener: (bookChanged: boolean) => void): () => void {
    this.libraryListeners.add(listener);
    return () => this.libraryListeners.delete(listener);
  }

  async checkLibrary(): Promise<void> {
    // Every native tool synchronizes the library. An empty limits patch is a
    // read of the current session, independent of manuscript and library size.
    await this.callTool('set_session_limits', {});
  }

  private observeLibrary(response: Response): void {
    if (!this.sessionId || response.headers.get('Mcp-Session-Id') !== this.sessionId) return;
    const revision = Number(response.headers.get('X-Quire-Library-Revision'));
    if (!Number.isSafeInteger(revision) || revision <= this.libraryRevision) return;
    const bookChanged = Number(response.headers.get('X-Quire-Book-Asset-Revision')) > this.libraryRevision;
    this.libraryRevision = revision;
    this.invalidateCompiledUrls();
    for (const listener of this.libraryListeners) listener(bookChanged);
  }

  /** Tells listeners the session is gone once per session id, and returns the error to throw. */
  private sessionLost(expiredSid: string | null): QuireError {
    if (expiredSid === null || this.lastNotifiedExpiredSid !== expiredSid) {
      this.lastNotifiedExpiredSid = expiredSid;
      for (const listener of this.sessionLostListeners) {
        try {
          listener(SESSION_EXPIRED_MESSAGE);
        } catch {
          // Never allow a UI listener failure to break HTTP client recovery.
        }
      }
    }
    return new QuireError(SESSION_EXPIRED_MESSAGE, 'session_expired');
  }

  private mapRuntimeInfo(raw?: RawApiInfo): RuntimeInfo {
    return {
      mode: 'local_native',
      version: raw?.version ?? APP_VERSION,
      capabilities: {
        bookshelf: true,
        localAssets: true,
        localMcp: true,
        customThemeCss: true,
        canShutdown: raw?.can_shutdown ?? true,
        draftRecovery: true,
      },
      localMcpUrl:
        raw?.local_mcp_url ??
        `${typeof window !== 'undefined' ? window.location.origin : this.baseUrl}/mcp`,
      customThemeCssPresent: Boolean(raw?.custom_theme_css_present),
      customThemeCssPath: raw?.custom_theme_css_path ?? null,
      ...(raw?.import_bounds ? { importBounds: raw.import_bounds } : {}),
    };
  }

  private headers(extra?: Record<string, string>): Record<string, string> {
    const out: Record<string, string> = { ...extra };
    if (this.sessionId) {
      out['Mcp-Session-Id'] = this.sessionId;
    }
    return out;
  }

  private initializeSession(expectedExpiredSid?: string | null): Promise<void> {
    if (this.initSessionPromise) {
      return this.initSessionPromise;
    }
    if (expectedExpiredSid !== undefined && this.sessionId !== expectedExpiredSid) {
      // Another in-flight request already recovered a fresh session after our request expired.
      return Promise.resolve();
    }
    const run = (async () => {
      this.sessionId = null;
      this.libraryRevision = 0;
      this.invalidateCompiledUrls();
      await this.rpc('initialize', {
        protocolVersion: '2025-03-26',
        capabilities: {},
        clientInfo: { name: 'quire-web-ui', version: this.info.version },
      });
      if (this.memoryProfile !== 'balanced' || this.maxCompilePagesOverride !== null) {
        const limits: SetSessionLimitsArgs = {
          memory_profile: this.memoryProfile,
          max_compile_pages: this.maxCompilePagesOverride,
        };
        await this.applySessionLimits(limits, false).catch(() => {
          // The server refused the limits as a whole and kept its defaults.
          this.memoryProfile = 'balanced';
          this.maxCompilePagesOverride = null;
        });
      }
    })();
    const tracked = run.finally(() => {
      if (this.initSessionPromise === tracked) {
        this.initSessionPromise = null;
      }
    });
    this.initSessionPromise = tracked;
    return tracked;
  }

  private async waitForSessionReady(): Promise<void> {
    if (this.initSessionPromise) {
      await this.initSessionPromise;
    }
  }

  /**
   * `allowRetry=false` runs inside `initializeSession`, so it must not wait for
   * `initSessionPromise` (that promise is the caller and would never settle).
   */
  private async applySessionLimits(
    limits: SetSessionLimitsArgs,
    allowRetry = true,
  ): Promise<void> {
    if (allowRetry) await this.waitForSessionReady();
    if (!this.sessionId) return;
    const outcome = await this.rpc(
      'tools/call',
      { name: 'set_session_limits', arguments: limits },
      false,
    );
    if (outcome.sessionExpired) {
      if (!allowRetry) throw this.sessionLost(outcome.expiredSessionId);
      await this.initializeSession(outcome.expiredSessionId);
      return this.applySessionLimits(limits, false);
    }
    await this.readToolResult('set_session_limits', outcome.response);
    this.invalidateCompiledUrlsForTool('set_session_limits', limits as Record<string, unknown>);
  }

  async setMaxCompilePagesOverride(maxPages: number | null): Promise<void> {
    // Remember the override only once the server accepted it, so a session re-init never
    // re-sends a limit the server already refused.
    await this.applySessionLimits({ max_compile_pages: maxPages });
    this.maxCompilePagesOverride = maxPages;
  }

  async setMemoryProfile(profile: MemoryProfile): Promise<void> {
    await this.applySessionLimits({ memory_profile: profile });
    this.memoryProfile = profile;
  }

  async init(): Promise<RuntimeInfo> {
    if (!this.hasInitialInfo) {
      const infoResp = await request(`${this.baseUrl}/api/info`, { headers: this.headers() });
      if (!infoResp.ok) {
        const raw = await infoResp.text().catch(() => infoResp.statusText);
        throw buildHttpQuireError(
          raw,
          `Failed to reach Local Native server (/api/info: ${infoResp.status})`,
          undefined,
          infoResp.status,
        );
      }
      const rawInfo = await readReply<RawApiInfo>(infoResp);
      this.info = this.mapRuntimeInfo(rawInfo);
    }

    await this.initializeSession();
    return this.info;
  }

  async closeProject(): Promise<void> {
    this.closeGen += 1;
    this.invalidateCompiledUrls();
    if (!this.sessionId) return;
    const resp = await request(`${this.baseUrl}/api/close`, {
      method: 'POST',
      headers: this.headers(),
    });
    if (!resp.ok && resp.status !== 404) {
      const raw = await resp.text().catch(() => resp.statusText);
      throw buildHttpQuireError(raw, resp.statusText, `Close project failed (${resp.status}): `);
    }
  }

  async dispose(): Promise<void> {
    this.closeGen += 1;
    this.invalidateCompiledUrls();
    this.sessionLostListeners.clear();
    this.libraryListeners.clear();
    // A replacement session may already be opening. Dispose its ID too.
    if (!this.sessionId) await this.initSessionPromise?.catch(() => undefined);
    if (!this.sessionId) return;
    const sid = this.sessionId;
    this.sessionId = null;
    try {
      await request(`${this.baseUrl}/mcp`, {
        method: 'DELETE',
        keepalive: true,
        headers: this.headers({ 'Mcp-Session-Id': sid }),
      });
    } catch {
      // Best-effort cleanup on unload.
    }
  }

  private async sessionRequest<T>(
    queue: SessionRequests,
    send: () => Promise<T | typeof SESSION_EXPIRED>,
    manageSession = true,
  ): Promise<SessionReply<T>> {
    const gen = this.closeGen;
    if (manageSession && this.initSessionPromise) await this.initSessionPromise;
    const sid = this.sessionId;
    let recovery: Promise<void> | undefined;
    const result = await queue.run<SessionReply<T>>(async () => {
      if (manageSession && gen !== this.closeGen) throw new QuireError('Project closed', 'no_project');
      const response = sid === this.sessionId ? await send() : SESSION_EXPIRED;
      if (response !== SESSION_EXPIRED) return { response };
      if (gen !== this.closeGen) throw new QuireError('Project closed', 'no_project');
      // Retire the ID before waking another waiter. Only await recovery outside the
      // queue: initializing the session and restoring its limits both need slots.
      if (manageSession) recovery = this.initializeSession(sid);
      return { sessionExpired: true, expiredSessionId: sid };
    });
    if (recovery) {
      await recovery;
      if (gen !== this.closeGen) throw new QuireError('Project closed', 'no_project');
    }
    return result;
  }

  private rpc(
    method: string,
    params?: Record<string, unknown>,
    manageSession = method !== 'initialize',
    extraHeaders?: Record<string, string>,
  ): Promise<SessionReply<JsonRpcResponse>> {
    return this.sessionRequest<JsonRpcResponse>(this.commands, async () => {
      const id = this.rpcSeq++;
      const resp = await request(`${this.baseUrl}/mcp`, {
        method: 'POST',
        headers: this.headers({ 'Content-Type': 'application/json', ...extraHeaders }),
        body: JSON.stringify({ jsonrpc: '2.0', id, method, params }),
      });
      if (!resp.ok) {
        const errText = await resp.text().catch(() => '');
        if (isSessionExpiredError(resp.status, errText) && method !== 'initialize') {
          return SESSION_EXPIRED;
        }
        throw buildHttpQuireError(errText, resp.statusText, `HTTP ${resp.status}: `, resp.status);
      }
      this.observeLibrary(resp);
      const data = await readReply<JsonRpcResponse>(resp);
      if (data.error) {
        throw buildQuireError(data.error.message, data.error.data?.quire_error);
      }
      const sid = resp.headers.get('Mcp-Session-Id');
      if (!data.result || (data.id !== undefined && data.id !== id) || (method === 'initialize' && !sid)) {
        throw new QuireError('Incomplete or mismatched Local Quire reply', 'invalid_response');
      }
      if (sid && method === 'initialize') this.sessionId = sid;
      return data;
    }, manageSession);
  }

  private invalidateCompiledUrls(volumeId?: unknown): void {
    // A compile started before an edit can deliver its URL after the edit's reply.
    this.compiledPdfGeneration += 1;
    if (typeof volumeId === 'number') this.compiledPdfUrls.delete(volumeId);
    else this.compiledPdfUrls.clear();
  }

  private invalidateCompiledUrlsForTool(name: string, args: Record<string, unknown>): void {
    switch (name) {
      case 'import_source':
      case 'import_manuscripts':
      case 'append_manuscript':
      case 'group_nodes':
      case 'ungroup_node':
      case 'update_node':
      case 'merge_with_previous':
      case 'undo':
      case 'redo':
      case 'configure_image':
      case 'replace_book_asset':
      case 'apply_replace_manuscript':
      case 'apply_preset':
      case 'load_project_archive':
      case 'open_from_bookshelf':
      case 'edit_block':
      case 'delete_blocks':
      case 'register_font':
      case 'register_local_asset':
      case 'remove_local_asset':
      case 'remove_fonts':
      case 'reenable_font':
        this.invalidateCompiledUrls();
        break;
      case 'set_explicit_splits':
      case 'apply_asset_batch':
      case 'auto_split_books':
        if (!args.dry_run) this.invalidateCompiledUrls();
        break;
      case 'set_typography':
      case 'nudge_trailing_pages':
        if (!args.dry_run) this.invalidateCompiledUrls(args.volume_id);
        break;
      case 'set_session_limits':
        if (args.memory_profile === 'low_memory') this.invalidateCompiledUrls();
        break;
      case 'set_imposition': {
        // These change the typeset book like a page size or margin edit.
        const patch = args.patch as Record<string, unknown> | undefined;
        if (PAGE_MOVING_IMPOSITION_KEYS.some((k) => patch?.[k] !== undefined)) {
          this.invalidateCompiledUrls(args.volume_id);
        }
        break;
      }
      case 'reset_settings': {
        const typography = args.typography as readonly string[] | undefined;
        const imposition = args.imposition as readonly string[] | undefined;
        const movesPage = Boolean(typography?.length) ||
          PAGE_MOVING_IMPOSITION_KEYS.some((k) => imposition?.includes(k));
        if (movesPage) this.invalidateCompiledUrls(args.volume_id);
        break;
      }
      default:
        break;
    }
  }

  private readToolResult<T>(name: string, resp: JsonRpcResponse): Promise<T> {
    const text = resp.result?.content?.[0]?.text;
    const meta = resp.result?._meta?.quire_error;
    if (resp.result?.isError || meta) {
      const fallback = typeof meta?.message === 'string' ? meta.message : `Tool '${name}' failed`;
      throw buildQuireError(typeof text === 'string' && text ? text : fallback, meta);
    }
    if (typeof text !== 'string' || !text) {
      throw new QuireError(`Missing result for '${name}'`, 'invalid_response');
    }
    return readReply<T>(text);
  }

  private async callTool<T>(
    name: string,
    args: Record<string, unknown> = {},
    extraHeaders?: Record<string, string>,
  ): Promise<T> {
    let outcome = await this.rpc('tools/call', { name, arguments: args }, true, extraHeaders);
    if (outcome.sessionExpired) {
      const expiredSid = outcome.expiredSessionId;
      if (isRecoverableTool(name, args)) {
        outcome = await this.rpc('tools/call', { name, arguments: args }, true, extraHeaders);
        if (outcome.sessionExpired) {
          throw this.sessionLost(outcome.expiredSessionId);
        }
      } else {
        throw this.sessionLost(expiredSid);
      }
    }
    const result = await this.readToolResult<T>(name, outcome.response);
    this.invalidateCompiledUrlsForTool(name, args);
    return result;
  }

  /**
   * `opensProject` marks an upload whose command opens a new project, which a fresh session can
   * take after the old one expired. Every other upload belongs to the open project, which went
   * with the expired session: it reports the loss like any other call instead of landing in an
   * empty session.
   */
  private async uploadFile(
    filename: string,
    data: Uint8Array | Blob,
    opensProject = false,
  ): Promise<string> {
    try {
      return await this.sendUpload(filename, data, opensProject);
    } catch (error) {
      throw new BeforeCommandError(error);
    }
  }

  private async sendUpload(
    filename: string,
    data: Uint8Array | Blob,
    opensProject: boolean,
    allowRetry = true,
  ): Promise<string> {
    if (allowRetry) await this.waitForSessionReady();
    if (!this.sessionId) {
      await this.initializeSession();
    }
    const sentSid = this.sessionId;
    const safeName = filename.replace(/[\r\n]+/g, ' ').trim() || 'upload.bin';
    const q = encodeURIComponent(safeName);
    const body: BodyInit =
      data instanceof Blob
        ? data
        : data.buffer instanceof ArrayBuffer &&
            data.byteOffset === 0 &&
            data.byteLength === data.buffer.byteLength
          ? data.buffer
          : new Uint8Array(data);
    const resp = await request(`${this.baseUrl}/api/upload?filename=${q}`, {
      method: 'POST',
      headers: this.headers({
        'Content-Type': 'application/octet-stream',
      }),
      body,
    });
    if (!resp.ok) {
      const raw = await resp.text().catch(() => resp.statusText);
      if (isSessionExpiredError(resp.status, raw)) {
        await this.initializeSession(sentSid);
        if (opensProject && allowRetry) return this.sendUpload(filename, data, opensProject, false);
        throw this.sessionLost(sentSid);
      }
      throw buildHttpQuireError(
        raw,
        resp.statusText,
        `Upload failed (${resp.status}): `,
        resp.status,
      );
    }
    const json = await readReply<{ upload_id: string }>(resp);
    if (typeof json.upload_id !== 'string' || !json.upload_id) {
      throw new QuireError('Missing Local Quire upload ID', 'invalid_response');
    }
    return json.upload_id;
  }

  private async fetchBinary(url: string, expectedCloseGen?: number): Promise<Uint8Array> {
    if (expectedCloseGen !== undefined && this.closeGen !== expectedCloseGen) {
      throw new QuireError('Project closed', 'no_project');
    }
    await this.waitForSessionReady();
    if (expectedCloseGen !== undefined && this.closeGen !== expectedCloseGen) {
      throw new QuireError('Project closed', 'no_project');
    }
    const sentSid = this.sessionId;
    const target = url.startsWith('http') ? url : `${this.baseUrl}${url}`;
    const resp = await request(target, { headers: this.headers() });
    if (!resp.ok) {
      const raw = await resp.text().catch(() => '');
      if (isSessionExpiredError(resp.status, raw)) {
        await this.initializeSession(sentSid);
        throw this.sessionLost(sentSid);
      }
      if (expectedCloseGen !== undefined && this.closeGen !== expectedCloseGen) {
        throw new QuireError('Project closed', 'no_project');
      }
      throw buildHttpQuireError(
        raw,
        `Download failed (${resp.status})`,
        undefined,
        resp.status,
        resp.status === 404 ? 'asset_not_found' : resp.status >= 500 ? 'internal' : 'io_error',
      );
    }
    return new Uint8Array(await resp.arrayBuffer());
  }

  private async probeReadableFile(file: File): Promise<void> {
    try {
      // Probe a 1-byte slice before streaming to `/api/upload` so moved or unreadable files
      // surface `file_read_failed` instead of looking like a network/server failure.
      if (file.size > 0) {
        await file.slice(0, 1).arrayBuffer();
      }
    } catch (err) {
      throw new QuireError(err instanceof Error ? err.message : String(err), 'file_read_failed');
    }
  }

  private async importSourceData(
    filename: string,
    data: Uint8Array | Blob,
    structurePolicy?: StructurePolicy,
  ): Promise<StructureReport> {
    const uploadId = await this.uploadFile(filename, data, true);
    const args: Record<string, unknown> = { upload_id: uploadId, filename };
    if (structurePolicy) args.structure_policy = structurePolicy;
    return this.callTool<StructureReport>('import_source', args);
  }

  importManuscript(
    filename: string,
    bytes: Uint8Array,
    structurePolicy?: StructurePolicy,
  ): Promise<StructureReport> {
    return this.importSourceData(filename, bytes, structurePolicy);
  }

  async importManuscriptFile(
    file: File,
    structurePolicy?: StructurePolicy,
  ): Promise<StructureReport> {
    await this.probeReadableFile(file);
    return this.importSourceData(file.name, file, structurePolicy);
  }

  importPdf(filename: string, bytes: Uint8Array): Promise<StructureReport> {
    return this.importSourceData(filename, bytes);
  }

  async importPdfFile(file: File): Promise<StructureReport> {
    await this.probeReadableFile(file);
    return this.importSourceData(file.name, file);
  }

  async importManuscripts(
    files: ReadonlyArray<{ filename: string; bytes: Uint8Array }>,
    options?: CombineInput,
  ): Promise<StructureReport> {
    const args: Record<string, unknown> = {};
    if (options?.mode) args.combine_mode = options.mode;
    if (options?.title?.trim()) args.title = options.title.trim();
    if (options?.structure_policy) args.structure_policy = options.structure_policy;

    if (files.length > 8) {
      const manifestEntries: Array<{ entry: string; filename: string }> = [];
      const zipEntries: Array<{ name: string; bytes: Uint8Array }> = [];
      for (let i = 0; i < files.length; i += 1) {
        const f = files[i]!;
        const entry = `f${String(i).padStart(3, '0')}.bin`;
        manifestEntries.push({ entry, filename: f.filename });
        zipEntries.push({ name: entry, bytes: f.bytes });
      }
      const manifestBytes = new TextEncoder().encode(JSON.stringify({ files: manifestEntries }));
      zipEntries.unshift({ name: '0000-manifest.json', bytes: manifestBytes });
      const bundleZip = buildStoredZip(zipEntries);
      const bundleUploadId = await this.uploadFile('combine-batch.zip', bundleZip, true);
      args.bundle_upload_id = bundleUploadId;
    } else {
      const uploaded: Array<{ upload_id: string; filename: string }> = [];
      for (const f of files) {
        // The files uploaded before an expiry went with that session, so only the first may retry.
        const uploadId = await this.uploadFile(f.filename, f.bytes, uploaded.length === 0);
        uploaded.push({ upload_id: uploadId, filename: f.filename });
      }
      args.files = uploaded;
    }
    return this.callTool<StructureReport>('import_manuscripts', args);
  }

  async appendManuscript(
    filename: string,
    bytes: Uint8Array,
    options?: AppendInput,
  ): Promise<StructureReport> {
    const uploadId = await this.uploadFile(filename, bytes);
    const args: Record<string, unknown> = { upload_id: uploadId, filename };
    if (options?.mode) args.combine_mode = options.mode;
    if (options?.structure_policy) args.structure_policy = options.structure_policy;
    if (options?.target_volume_id != null) args.target_volume_id = options.target_volume_id;
    if (options?.new_volume_title?.trim()) args.new_volume_title = options.new_volume_title.trim();
    return this.callTool<StructureReport>('append_manuscript', args);
  }

  async inspectStructure(offset = 0, limit = 200): Promise<StructureReport> {
    return this.callTool<StructureReport>('inspect_structure', {
      tree_offset: offset,
      tree_limit: limit,
    });
  }

  async getVolumeSettings(volumeId: number): Promise<VolumeSettingsView> {
    return this.callTool<VolumeSettingsView>('get_volume_settings', { volume_id: volumeId });
  }

  async organizeLiteraryGroup(
    kind: Extract<NodeKind, 'part' | 'volume' | 'book'>,
    title: string,
    memberIds: number[],
  ): Promise<number> {
    const res = await this.callTool<{ created_node_id: number }>('group_nodes', {
      kind,
      title,
      member_ids: memberIds,
    });
    return res.created_node_id;
  }

  async ungroupLiterary(
    containerId: number,
    onWarnings?: (warnings: StructuredWarning[]) => void,
  ): Promise<number> {
    const res = await this.callTool<{
      restored_children: number;
      structured_warnings?: StructuredWarning[];
    }>('ungroup_node', {
      node_id: containerId,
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
    const args: Record<string, unknown> = { node_id: nodeId };
    if (title !== undefined) args.title = title;
    if (kind !== undefined) args.kind = kind;
    if (excluded !== undefined) args.excluded = excluded;
    await this.callTool('update_node', args);
  }

  async setNodeExcluded(nodeId: number, excluded: boolean): Promise<boolean> {
    const res = await this.callTool<{ excluded?: boolean }>('update_node', {
      node_id: nodeId,
      excluded,
    });
    return res.excluded ?? excluded;
  }

  async setNodesExcluded(nodeIds: number[], excluded: boolean, expectedStateVersion?: number): Promise<number> {
    const { updated } = await this.sessionCommand<{ updated: number }>(
      'set-nodes-excluded', { node_ids: nodeIds, excluded, expected_state_version: expectedStateVersion }, 'Print selection failed',
    );
    this.invalidateCompiledUrls();
    return updated;
  }

  async mergeLiteraryWithPrevious(nodeId: NodeId): Promise<LiteraryMergeResult> {
    return this.callTool<LiteraryMergeResult>('merge_with_previous', {
      node_id: nodeId,
    });
  }

  async splitAt(
    points: SplitPoint[],
    expectedStateVersion?: number,
    dryRun = false,
  ): Promise<SplitLiteraryResult> {
    const result = await this.sessionCommand<SplitLiteraryResult>(
      'split-at',
      {
        points,
        expected_state_version: expectedStateVersion,
        ...(dryRun ? { dry_run: true } : {}),
      },
      'Chapter split failed',
    );
    if (!dryRun) this.invalidateCompiledUrls();
    return result;
  }

  async findChapterBreaks(args: FindChapterBreaksArgs): Promise<ChapterBreakReport> {
    return this.sessionCommand<ChapterBreakReport>(
      'chapter-breaks',
      args,
      'Chapter break search failed',
    );
  }

  /** Dedicated session routes share the command queue and recovery with tool calls. */
  private async sessionCommand<T>(
    path: string, body: unknown, failure: string, method = 'POST',
  ): Promise<T> {
    const outcome = await this.sessionRequest<T>(this.commands, async () => {
      const binary = body instanceof Uint8Array;
      const resp = await request(`${this.baseUrl}/api/${path}`, {
        method,
        headers: this.headers({ 'Content-Type': binary ? 'application/zip' : 'application/json' }),
        body: binary ? new Uint8Array(body) : JSON.stringify(body),
      });
      if (!resp.ok) {
        const raw = await resp.text().catch(() => resp.statusText);
        if (isSessionExpiredError(resp.status, raw)) return SESSION_EXPIRED;
        throw buildHttpQuireError(raw, `${failure} (${resp.status})`, undefined, resp.status);
      }
      this.observeLibrary(resp);
      return readReply<T>(resp);
    });
    if (outcome.sessionExpired) throw this.sessionLost(outcome.expiredSessionId);
    return outcome.response;
  }

  async setPhysicalSplits(
    specs: PhysicalSplitSpec[],
    opts?: { subtitlePattern?: string; expectedStateVersion?: number },
  ): Promise<VolumeEstimate[]> {
    const args: Record<string, unknown> = { splits: specs };
    if (opts?.subtitlePattern) args.subtitle_pattern = opts.subtitlePattern;
    if (opts?.expectedStateVersion !== undefined) {
      args.expected_state_version = opts.expectedStateVersion;
    }
    return this.callTool<VolumeEstimate[]>('set_explicit_splits', args);
  }

  async previewPhysicalSplits(
    specs: PhysicalSplitSpec[],
    opts?: { subtitlePattern?: string },
  ): Promise<SplitPreviewReport> {
    const args: Record<string, unknown> = { splits: specs, dry_run: true };
    if (opts?.subtitlePattern) args.subtitle_pattern = opts.subtitlePattern;
    return this.callTool<SplitPreviewReport>('set_explicit_splits', args);
  }

  async autoSplitVolumes(opts: {
    nodeIds?: number[];
    targetPages: number;
    titlePrefix?: string;
    subtitlePattern?: string;
    respectContainers: boolean;
    expectedStateVersion?: number;
  }): Promise<VolumeEstimate[]> {
    const args: Record<string, unknown> = {
      target_pages: opts.targetPages,
      respect_containers: opts.respectContainers,
    };
    if (opts.nodeIds && opts.nodeIds.length > 0) args.node_ids = opts.nodeIds;
    if (opts.titlePrefix) args.title_prefix = opts.titlePrefix;
    if (opts.subtitlePattern) args.subtitle_pattern = opts.subtitlePattern;
    if (opts.expectedStateVersion !== undefined) {
      args.expected_state_version = opts.expectedStateVersion;
    }
    return this.callTool<VolumeEstimate[]>('auto_split_books', args);
  }

  async previewAutoSplits(opts: {
    nodeIds?: number[];
    targetPages: number;
    titlePrefix?: string;
    subtitlePattern?: string;
    respectContainers: boolean;
  }): Promise<SplitPreviewReport> {
    const args: Record<string, unknown> = {
      target_pages: opts.targetPages,
      respect_containers: opts.respectContainers,
      dry_run: true,
    };
    if (opts.nodeIds && opts.nodeIds.length > 0) args.node_ids = opts.nodeIds;
    if (opts.titlePrefix) args.title_prefix = opts.titlePrefix;
    if (opts.subtitlePattern) args.subtitle_pattern = opts.subtitlePattern;
    return this.callTool<SplitPreviewReport>('auto_split_books', args);
  }

  async readChapter(
    nodeId: number,
    offset = 0,
    limit = 80,
    options?: import('./types').ReadChapterOptions,
  ): Promise<ChapterView> {
    const args: Record<string, unknown> = { node_id: nodeId, offset, limit };
    if (options?.format) args.format = options.format;
    if (options?.includeInlines !== undefined) args.include_inlines = options.includeInlines;
    args.include_neighbors = options?.includeNeighbors ?? true;
    return this.callTool<ChapterView>('read_chapter', args);
  }

  async editBlock(
    nodeId: number,
    blockIndex: number,
    patch: string | import('./types').EditBlockOptions,
  ): Promise<EditBlockResult> {
    const opts = typeof patch === 'string' ? { newText: patch } : patch;
    const args: Record<string, unknown> = { node_id: nodeId, block_index: blockIndex };
    if (opts.newText !== undefined) args.new_text = opts.newText;
    if (opts.format !== undefined) args.format = opts.format;
    if (opts.align !== undefined) args.align = opts.align;
    if (opts.expectedStateVersion !== undefined) args.expected_state_version = opts.expectedStateVersion;
    return this.callTool<EditBlockResult>('edit_block', args);
  }

  async splitParagraph(nodeId: number, blockIndex: number, charOffset: number, expectedStateVersion?: number): Promise<BlockRepairResult> {
    const result = await this.sessionCommand<BlockRepairResult>(
      'split-paragraph', { node_id: nodeId, block_index: blockIndex, char_offset: charOffset, expected_state_version: expectedStateVersion }, 'Block repair failed',
    );
    this.invalidateCompiledUrls();
    return result;
  }

  async joinParagraph(nodeId: number, blockIndex: number, expectedStateVersion?: number): Promise<BlockRepairResult> {
    const result = await this.sessionCommand<BlockRepairResult>(
      'join-paragraph', { node_id: nodeId, block_index: blockIndex, expected_state_version: expectedStateVersion }, 'Block repair failed',
    );
    this.invalidateCompiledUrls();
    return result;
  }

  async moveFigure(nodeId: number, blockIndex: number, direction: MoveDirection, expectedStateVersion?: number): Promise<BlockRepairResult> {
    const result = await this.sessionCommand<BlockRepairResult>(
      'move-figure', { node_id: nodeId, block_index: blockIndex, direction, expected_state_version: expectedStateVersion }, 'Block repair failed',
    );
    this.invalidateCompiledUrls();
    return result;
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
    const res = await this.callTool<{
      deleted: number;
      structured_warnings?: StructuredWarning[];
    }>('delete_blocks', {
      node_id: nodeId,
      block_indices: blockIndices,
      expected_state_version: expectedStateVersion,
    });
    if (res.structured_warnings?.length) onWarnings?.(res.structured_warnings);
    return res.deleted;
  }

  async replaceText(opts: ReplaceTextOptions): Promise<ReplaceReport> {
    const report = await this.sessionCommand<ReplaceReport>(
      'replace-text', replaceTextArgs(opts), 'Find and replace failed',
    );
    // A replacement that puts back what it found leaves the compiled book as it is.
    if (!opts.dryRun && report.replacements > 0) this.invalidateCompiledUrls();
    return report;
  }

  async applySmartTypography(opts: SmartTypographyOptions): Promise<TypographyCleanReport> {
    const report = await this.sessionCommand<TypographyCleanReport>(
      'smart-typography', smartTypographyArgs(opts), 'Smart typography failed',
    );
    if (!opts.dryRun && report.substitutions > 0) this.invalidateCompiledUrls();
    return report;
  }

  async listDictionaries(): Promise<DictionaryInfo[]> {
    const { dictionaries } = await this.sessionCommand<{ dictionaries: DictionaryInfo[] }>(
      'dictionaries', undefined, 'Could not list dictionaries', 'GET',
    );
    return dictionaries;
  }

  installDictionaryArchive({ bytes, preferredStem, ...meta }: DictionaryArchiveInput): Promise<DictionaryArchiveResult> {
    const query = new URLSearchParams({ format: 'zip' });
    for (const [key, value] of Object.entries({ ...meta, stem: preferredStem })) {
      if (value !== undefined) query.set(key, value);
    }
    // Native query strings are percent-decoded without form encoding's special treatment of '+'.
    return this.sessionCommand('dictionaries?' + query.toString().replaceAll('+', '%20'), bytes, 'Could not install dictionary');
  }

  installDictionaryPair({ affBytes, dicBytes, ...meta }: DictionaryPairInput): Promise<{ dictionary: DictionaryInfo }> {
    return this.sessionCommand('dictionaries', {
      ...meta, aff_b64: encodeBase64(affBytes), dic_b64: encodeBase64(dicBytes),
    }, 'Could not install dictionary');
  }

  removeDictionary(id: string): Promise<{ removed: boolean; id: string }> {
    return this.sessionCommand('dictionaries?id=' + encodeURIComponent(id), undefined, 'Could not remove dictionary', 'DELETE');
  }

  reviewWords(options: WordReviewOptions, dictionaryId?: string | null): Promise<WordReviewReport> {
    return this.sessionCommand('review-words', { ...options, dictionary_id: dictionaryId }, 'Word review failed');
  }

  listWordOccurrences(args: ListWordOccurrencesArgs, dictionaryId?: string | null): Promise<WordOccurrencesReport> {
    return this.sessionCommand('word-occurrences', { ...args, dictionary_id: dictionaryId }, 'Word search failed');
  }

  acceptWords(words: string[], expectedStateVersion?: number): Promise<AcceptedWordsReport> {
    return this.sessionCommand('accepted-words', { words, expected_state_version: expectedStateVersion }, 'Could not accept words');
  }

  removeAcceptedWords(words: string[], expectedStateVersion?: number): Promise<AcceptedWordsReport> {
    return this.sessionCommand('accepted-words', { words, expected_state_version: expectedStateVersion }, 'Could not restore words', 'DELETE');
  }

  listAcceptedWords(filter?: string): Promise<AcceptedWordsReport> {
    if (filter !== undefined && filter.length > 0) {
      return this.sessionCommand('list-accepted-words', { filter }, 'Could not list accepted words', 'POST');
    }
    return this.sessionCommand('accepted-words', undefined, 'Could not list accepted words', 'GET');
  }

  async undo(expectedStateVersion?: number): Promise<UndoReport> {
    return this.callTool<UndoReport>('undo', { expected_state_version: expectedStateVersion });
  }

  async redo(expectedStateVersion?: number): Promise<RedoReport> {
    return this.callTool<RedoReport>('redo', { expected_state_version: expectedStateVersion });
  }

  async inspectImages(volumeId: number): Promise<ImageDiagnostic[]> {
    return this.callTool<ImageDiagnostic[]>('inspect_images', { volume_id: volumeId });
  }

  async configureImage(assetId: string, patch: ImageSpecPatch): Promise<ImageSpec> {
    const { spec } = await this.callTool<{ spec: ImageSpec }>('configure_image', { asset_id: assetId, spec: patch });
    return spec;
  }

  async setImageDpiCaps(enabled: boolean): Promise<ImageDpiCapsReport> {
    const result = await this.callTool<ImageDpiCapsReport>('set_image_dpi_caps', { enabled });
    if (result.changed > 0) this.invalidateCompiledUrls();
    return result;
  }

  async replaceBookAsset(
    assetId: string,
    filename: string,
    bytes: Uint8Array,
    mime?: string,
    volumeId?: number,
  ): Promise<ImageDiagnostic> {
    const uploadId = await this.uploadFile(filename, bytes);
    const args: Record<string, unknown> = {
      asset_id: assetId,
      upload_id: uploadId,
      filename,
    };
    if (mime?.trim()) args.mime = mime.trim();
    if (volumeId !== undefined) args.volume_id = volumeId;
    return this.callTool<ImageDiagnostic>('replace_book_asset', args);
  }

  async stageBookAssetBatchZip(
    filename: string,
    bytes: Uint8Array,
    volumeId?: number,
  ): Promise<AssetBatchStageReport> {
    const uploadId = await this.uploadFile(filename, bytes);
    const args: Record<string, unknown> = {
      upload_id: uploadId,
      filename,
    };
    if (volumeId !== undefined) args.volume_id = volumeId;
    return this.callTool<AssetBatchStageReport>('stage_asset_batch', args);
  }

  async stageBookAssetBatchFiles(
    files: StagedBatchFilePayload[],
    volumeId?: number,
  ): Promise<AssetBatchStageReport> {
    const { manifest, packed } = packAssetBatch(files);
    const args: Record<string, unknown> = { files: manifest };
    if (packed.length) args.bundle_upload_id = await this.uploadFile('images.bin', packed);
    if (volumeId !== undefined) args.volume_id = volumeId;
    return this.callTool<AssetBatchStageReport>('stage_asset_batch', args);
  }

  previewBookAssetBatch(batchId: string, selection: AssetBatchSelection): Promise<AssetBatchSelectionReport> {
    return this.callTool('apply_asset_batch', assetBatchCommand(batchId, selection, true));
  }

  applyBookAssetBatch(
    batchId: string,
    opts?: Partial<AssetBatchSelection>,
  ): Promise<AssetBatchApplyReport> {
    return this.callTool('apply_asset_batch', assetBatchCommand(batchId, opts));
  }

  async discardBookAssetBatch(batchId?: string): Promise<boolean> {
    const args: Record<string, unknown> = { kind: 'asset_batch' };
    if (batchId !== undefined) args.id = batchId;
    const res = await this.callTool<{ discarded?: boolean }>('discard_staged', args);
    return Boolean(res.discarded);
  }

  async exportBookAssetsZip(): Promise<Uint8Array> {
    const gen = this.closeGen;
    const res = await this.callTool<{ download_url?: string }>('export_book_assets_zip');
    if (this.closeGen !== gen) {
      throw new QuireError('Project closed', 'no_project');
    }
    if (!res.download_url) {
      throw new QuireError('Server did not return illustrations ZIP download_url', 'internal');
    }
    return this.fetchBinary(res.download_url, gen);
  }

  private async fetchAssetBytes(
    assetId: string,
    category: 'initials' | 'ornaments' | 'pages' | undefined,
    purpose: 'preview' | 'download',
    signal?: AbortSignal,
    allowRetry = true,
  ): Promise<AssetBinary | null> {
    const queue = purpose === 'preview' ? this.previews : this.commands;
    const outcome = await this.sessionRequest<AssetBinary | null>(queue, async () => {
      // Skip retired thumbnails before dispatch. Aborting fetch after dispatch can free
      // the client slot while the native handler is still using its session slot.
      if (signal?.aborted) return null;
      const catQuery = category ? `&category=${encodeURIComponent(category)}` : '';
      const mode = purpose === 'preview' ? '&preview=1' : category ? '' : '&download=1';
      const resp = await request(
        `${this.baseUrl}/api/asset?id=${encodeURIComponent(assetId)}${catQuery}${mode}`,
        { cache: 'no-store', headers: this.headers() },
      );
      if (!resp.ok) {
        const raw = await resp.text().catch(() => '');
        if (isSessionExpiredError(resp.status, raw)) return SESSION_EXPIRED;
        throw buildHttpQuireError(
          raw,
          `Asset '${assetId}' unavailable (${resp.status})`,
          undefined,
          resp.status,
          resp.status === 404 ? 'asset_not_found' : resp.status >= 500 ? 'internal' : 'io_error',
        );
      }
      this.observeLibrary(resp);
      if (resp.status === 204) return null;
      const mime = resp.headers.get('Content-Type') ?? 'application/octet-stream';
      const disposition = resp.headers.get('Content-Disposition');
      const encoded = disposition?.match(/filename\*=UTF-8''([^;]+)$/i)?.[1];
      const export_name = encoded ? decodeURIComponent(encoded) : disposition?.match(/filename="([^"]+)"/i)?.[1];
      return { mime, bytes: new Uint8Array(await resp.arrayBuffer()), export_name };
    });
    if (signal?.aborted) return null;
    if (!outcome.sessionExpired) return outcome.response;
    if (category !== undefined && allowRetry) {
      return this.fetchAssetBytes(assetId, category, purpose, signal, false);
    }
    throw this.sessionLost(outcome.expiredSessionId);
  }

  async getAssetBytes(
    assetId: string,
    category?: 'initials' | 'ornaments' | 'pages',
  ): Promise<AssetBinary> {
    const asset = await this.fetchAssetBytes(assetId, category, 'download');
    if (!asset) throw new QuireError(`Asset '${assetId}' unavailable`, 'asset_not_found');
    return asset;
  }

  getAssetPreview(
    assetId: string,
    category?: 'initials' | 'ornaments' | 'pages',
    signal?: AbortSignal,
  ): Promise<AssetBinary | null> {
    return this.fetchAssetBytes(assetId, category, 'preview', signal);
  }

  async setTypography(
    volumeId: number,
    patch: TypographyPatch,
    opts?: { expectedStateVersion?: number },
  ): Promise<VolumeSettingsView> {
    const args: Record<string, unknown> = { volume_id: volumeId, patch };
    if (opts?.expectedStateVersion !== undefined) {
      args.expected_state_version = opts.expectedStateVersion;
    }
    return this.callTool<VolumeSettingsView>('set_typography', args);
  }

  async previewTypographyImpact(
    volumeId: number,
    patch: TypographyPatch,
    opts?: { expectedStateVersion?: number },
  ): Promise<TypographyPreviewReport> {
    const args: Record<string, unknown> = { volume_id: volumeId, patch, dry_run: true };
    if (opts?.expectedStateVersion !== undefined) {
      args.expected_state_version = opts.expectedStateVersion;
    }
    return this.callTool<TypographyPreviewReport>('set_typography', args);
  }

  async setImposition(volumeId: number, patch: ImpositionPatch): Promise<VolumeSettingsView> {
    return this.callTool<VolumeSettingsView>('set_imposition', { volume_id: volumeId, patch });
  }

  async resetSettings(volumeId: number, fields: SettingResetFields): Promise<VolumeSettingsView> {
    return this.callTool<VolumeSettingsView>('reset_settings', {
      volume_id: volumeId,
      typography: [...(fields.typography ?? [])],
      imposition: [...(fields.imposition ?? [])],
    });
  }

  async previewImposition(
    spec: ImpositionSpec,
    query: ImpositionPreviewQuery,
    sourceVolumeId?: number,
  ): Promise<ImpositionPreviewResult> {
    const outcome = await this.sessionRequest<ImpositionPreviewResult>(this.previews, async () => {
      const resp = await request(`${this.baseUrl}/api/impose/preview`, {
        method: 'POST',
        headers: this.headers({ 'Content-Type': 'application/json' }),
        body: JSON.stringify({ spec, query, source_volume_id: sourceVolumeId }),
      });
      if (!resp.ok) {
        const raw = await resp.text().catch(() => resp.statusText);
        if (isSessionExpiredError(resp.status, raw)) return SESSION_EXPIRED;
        throw buildHttpQuireError(raw, `Imposition preview failed (${resp.status})`, undefined, resp.status);
      }
      return readReply<ImpositionPreviewResult>(resp);
    });
    if (outcome.sessionExpired) throw this.sessionLost(outcome.expiredSessionId);
    return outcome.response;
  }

  async nudgeTrailingPages(opts: {
    volumeId: number;
    maxLeadingDeltaPt: number;
    maxTrackingEm: number;
    dryRun: boolean;
    expectedStateVersion?: number;
  }): Promise<NudgeReport> {
    const args: Record<string, unknown> = {
      volume_id: opts.volumeId,
      max_leading_delta_pt: opts.maxLeadingDeltaPt,
      max_tracking_em: opts.maxTrackingEm,
      dry_run: opts.dryRun,
    };
    if (opts.expectedStateVersion !== undefined) {
      args.expected_state_version = opts.expectedStateVersion;
    }
    return this.callTool<NudgeReport>('nudge_trailing_pages', args);
  }

  async previewChapterSvg(
    volumeId: number,
    nodeId?: number,
    maxPages = 4,
    pageOffset = 0,
    allowUnassigned = false,
    pageKind?: PreviewPageKind,
    addedPageId?: string,
  ): Promise<ChapterPreview> {
    const args: Record<string, unknown> = {
      volume_id: volumeId,
      max_pages: maxPages,
      format: 'svg',
      inline_svg: true,
    };
    if (nodeId !== undefined) args.node_id = nodeId;
    if (pageOffset > 0) args.page_offset = pageOffset;
    if (allowUnassigned) args.allow_unassigned = true;
    if (pageKind !== undefined) args.page_kind = pageKind;
    if (addedPageId !== undefined) args.added_page_id = addedPageId;
    return this.callTool<ChapterPreview>('preview_chapter', args);
  }

  async compileBook(
    volumeId: number,
    opts?: { fetchPdf?: boolean },
  ): Promise<{ diagnostics: BookDiagnostics; pdfBytes: Uint8Array | null }> {
    const gen = this.closeGen;
    const generation = this.compiledPdfGeneration;
    const skipFileOutput = opts?.fetchPdf === false;
    const diag = await this.callTool<BookDiagnostics>(
      'compile_book',
      { volume_id: volumeId, proof: true },
      skipFileOutput ? { 'X-Quire-Skip-File-Output': '1' } : undefined,
    );
    if (this.closeGen !== gen) {
      throw new QuireError('Project closed', 'no_project');
    }
    if (this.compiledPdfGeneration === generation) {
      if (diag.download_url) this.compiledPdfUrls.set(volumeId, diag.download_url);
      else this.compiledPdfUrls.delete(volumeId);
    }
    if (skipFileOutput) {
      return { diagnostics: diag, pdfBytes: null };
    }
    if (!diag.download_url) {
      throw new QuireError('Server did not return compile_book download_url', 'internal');
    }
    const pdfBytes = await this.fetchBinary(diag.download_url, gen);
    return { diagnostics: diag, pdfBytes };
  }

  async getCompiledPdf(volumeId: number): Promise<Uint8Array> {
    const gen = this.closeGen;
    const cachedUrl = this.compiledPdfUrls.get(volumeId);
    if (cachedUrl) {
      try {
        return await this.fetchBinary(cachedUrl, gen);
      } catch (err) {
        if (this.closeGen !== gen) {
          throw new QuireError('Project closed', 'no_project');
        }
        if (
          err instanceof QuireError &&
          (err.code === 'session_expired' ||
            err.code === 'network_error' ||
            err.code === 'no_project')
        ) {
          throw err;
        }
        this.compiledPdfUrls.delete(volumeId);
      }
    }
    if (this.closeGen !== gen) {
      throw new QuireError('Project closed', 'no_project');
    }
    const { pdfBytes } = await this.compileBook(volumeId);
    if (!pdfBytes) {
      throw new QuireError('Server did not return compiled PDF bytes', 'internal');
    }
    return pdfBytes;
  }

  async imposePdf(volumeId: number, signatureIndex?: number): Promise<ImposedOutput> {
    const gen = this.closeGen;
    // Studio shows the full sheets before preflight can decide whether to offer a download.
    const args = signatureIndex === undefined
      ? { volume_id: volumeId, proof: true }
      : { volume_id: volumeId, signature_index: signatureIndex };
    const res = await this.callTool<{
      download_url?: string;
      output_pdf_pages: number;
      scale_factor: number;
      warnings: string[];
      structured_warnings?: StructuredWarning[];
      plan: ImposedOutput['plan'];
    }>('impose_pdf', args);
    if (this.closeGen !== gen) {
      throw new QuireError('Project closed', 'no_project');
    }
    if (!res.download_url) {
      throw new QuireError('Server did not return imposed PDF download_url', 'internal');
    }
    const pdfBytes = await this.fetchBinary(res.download_url, gen);
    return {
      pdfBytes,
      outputPdfPages: res.output_pdf_pages,
      scaleFactor: res.scale_factor,
      warnings: res.warnings ?? [],
      structured_warnings: res.structured_warnings,
      plan: res.plan,
    };
  }

  async calibrationSheetPdf(volumeId?: number): Promise<Uint8Array> {
    const gen = this.closeGen;
    const args: Record<string, unknown> = {};
    if (volumeId !== undefined) args.volume_id = volumeId;
    const res = await this.callTool<{ download_url?: string }>(
      'generate_calibration_sheet',
      args,
    );
    if (this.closeGen !== gen) {
      throw new QuireError('Project closed', 'no_project');
    }
    if (!res.download_url) {
      throw new QuireError('Server did not return calibration download_url', 'internal');
    }
    return this.fetchBinary(res.download_url, gen);
  }

  async exportAllSignaturesZip(volumeId: number): Promise<PrintExport> {
    const gen = this.closeGen;
    const res = await this.callTool<{ download_url?: string; structured_warnings?: StructuredWarning[] }>('impose_pdf', {
      volume_id: volumeId,
      all_signatures_zip: true,
    });
    if (this.closeGen !== gen) {
      throw new QuireError('Project closed', 'no_project');
    }
    if (!res.download_url) {
      throw new QuireError('Server did not return signatures ZIP download_url', 'internal');
    }
    return {
      bytes: await this.fetchBinary(res.download_url, gen),
      structured_warnings: res.structured_warnings ?? [],
    };
  }

  async exportTestPrintPdf(
    volumeId: number,
    opts: { nodeId?: number; page: number; imposedSheet: boolean },
  ): Promise<PrintExport> {
    const gen = this.closeGen;
    const args: Record<string, unknown> = {
      volume_id: volumeId,
      page: opts.page,
      imposed_sheet: opts.imposedSheet,
    };
    if (opts.nodeId !== undefined) args.node_id = opts.nodeId;
    const res = await this.callTool<{
      download_url?: string;
      structured_warnings?: StructuredWarning[];
    }>('export_test_print', args);
    if (this.closeGen !== gen) {
      throw new QuireError('Project closed', 'no_project');
    }
    if (!res.download_url) {
      throw new QuireError('Server did not return test print download_url', 'internal');
    }
    const bytes = await this.fetchBinary(res.download_url, gen);
    return { bytes, structured_warnings: res.structured_warnings ?? [] };
  }

  async exportProjectArchiveWithReport(): Promise<ExportedArchive> {
    const gen = this.closeGen;
    const res = await this.callTool<{
      download_url?: string;
      warnings?: string[];
      structured_warnings?: StructuredWarning[];
    }>('save_project_archive', { include_system_fonts: true });
    if (this.closeGen !== gen) {
      throw new QuireError('Project closed', 'no_project');
    }
    if (!res.download_url) {
      throw new QuireError('Server did not return archive download_url', 'internal');
    }
    const bytes = await this.fetchBinary(res.download_url, gen);
    return {
      bytes,
      warnings: res.warnings ?? [],
      structured_warnings: res.structured_warnings ?? [],
    };
  }

  async exportProjectArchive(): Promise<Uint8Array> {
    // Local browser draft snapshots stay on the same machine where OS fonts are installed;
    // omit OS system fonts so background autosaves stay lightweight.
    const gen = this.closeGen;
    const res = await this.callTool<{ download_url?: string }>('save_project_archive', {
      include_system_fonts: false,
    });
    if (this.closeGen !== gen) {
      throw new QuireError('Project closed', 'no_project');
    }
    if (!res.download_url) {
      throw new QuireError('Server did not return archive download_url', 'internal');
    }
    return this.fetchBinary(res.download_url, gen);
  }

  async exportManuscript(args: ExportManuscriptInput): Promise<ExportedManuscript> {
    const gen = this.closeGen;
    const payload: Record<string, unknown> = { format: args.format };
    if (args.scope !== undefined) payload.scope = args.scope;
    if (args.volume_id !== undefined && args.volume_id !== null) payload.volume_id = args.volume_id;
    if (args.include_excluded !== undefined) payload.include_excluded = args.include_excluded;
    if (args.bundle_images !== undefined) payload.bundle_images = args.bundle_images;
    if (args.include_system_fonts !== undefined) {
      payload.include_system_fonts = args.include_system_fonts;
    }
    if (args.include_hidden_images !== undefined) {
      payload.include_hidden_images = args.include_hidden_images;
    }
    if (args.include_book_layout !== undefined) {
      payload.include_book_layout = args.include_book_layout;
    }
    if (args.modified_utc !== undefined && args.modified_utc !== null) {
      payload.modified_utc = args.modified_utc;
    }
    const res = await this.callTool<{
      format: ExportManuscriptFormat;
      filename?: string;
      filename_ext: string;
      mime_type: string;
      bytes?: number;
      hidden_images_omitted?: number;
      download_url?: string;
      warnings?: string[];
      structured_warnings?: StructuredWarning[];
    }>('export_manuscript', payload);
    if (this.closeGen !== gen) {
      throw new QuireError('Project closed', 'no_project');
    }
    if (!res.download_url) {
      throw new QuireError('Server did not return manuscript export download_url', 'internal');
    }
    const bytes = await this.fetchBinary(res.download_url, gen);
    return {
      format: res.format ?? args.format,
      filename: res.filename,
      filename_ext: res.filename_ext,
      mime_type: res.mime_type,
      hidden_images_omitted: res.hidden_images_omitted ?? 0,
      warnings: res.warnings ?? [],
      structured_warnings: res.structured_warnings ?? [],
      bytes,
    };
  }

  async exportPreset(args?: Partial<ExportPresetArgs>): Promise<PresetExported> {
    const payload: Record<string, unknown> = {};
    if (args?.volume_id !== undefined && args.volume_id !== null) {
      payload.volume_id = args.volume_id;
    }
    if (args?.name !== undefined && args.name !== null) {
      payload.name = args.name;
    }
    if (args?.description !== undefined && args.description !== null) {
      payload.description = args.description;
    }
    if (args?.include_direction !== undefined) {
      payload.include_direction = args.include_direction;
    }
    const res = await this.callTool<{
      name: string;
      preset_json: string;
      bytes?: number;
      warnings?: string[];
      structured_warnings?: StructuredWarning[];
    }>('export_preset', payload);
    return {
      name: res.name,
      preset_json: res.preset_json,
      bytes: res.bytes ?? new TextEncoder().encode(res.preset_json).byteLength,
      warnings: res.warnings ?? [],
      structured_warnings: res.structured_warnings ?? [],
    };
  }

  inspectPreset(presetJson: string): Promise<PresetInspection> {
    return this.callTool<PresetInspection>('inspect_preset', { preset_json: presetJson });
  }

  async applyPreset(
    presetJson: string,
    opts?: { volumeId?: number | null; applyDirection?: boolean },
  ): Promise<PresetApplied> {
    const payload: Record<string, unknown> = { preset_json: presetJson };
    if (opts?.volumeId !== undefined && opts.volumeId !== null) {
      payload.volume_id = opts.volumeId;
    }
    if (opts?.applyDirection !== undefined) {
      payload.apply_direction = opts.applyDirection;
    }
    return this.callTool<PresetApplied>('apply_preset', payload);
  }

  async stageReplaceManuscript(
    filename: string,
    bytes: Uint8Array,
    options?: Partial<ReplaceManuscriptStageOptions>,
  ): Promise<ReplaceManuscriptStageReport> {
    const uploadId = await this.uploadFile(filename, bytes);
    const payload: Record<string, unknown> = { upload_id: uploadId, filename };
    if (options?.preserve_nudges !== undefined) {
      payload.preserve_nudges = options.preserve_nudges;
    }
    if (options?.image_conflict_policy !== undefined) {
      payload.image_conflict_policy = options.image_conflict_policy;
    }
    if (options?.chrome_asset_policy !== undefined) {
      payload.chrome_asset_policy = options.chrome_asset_policy;
    }
    if (options?.structure_policy !== undefined) {
      payload.structure_policy = options.structure_policy;
    }
    if (options?.match_overrides && Object.keys(options.match_overrides).length > 0) {
      payload.match_overrides = options.match_overrides;
    }
    return this.callTool<ReplaceManuscriptStageReport>('stage_replace_manuscript', payload);
  }

  async applyReplaceManuscript(args: ApplyReplaceManuscriptArgs): Promise<StructureReport> {
    return this.callTool<StructureReport>('apply_replace_manuscript', {
      stage_id: args.stage_id,
      expected_state_version: args.expected_state_version,
      source_digest: args.source_digest,
    });
  }

  async discardReplaceManuscript(stageId?: string): Promise<boolean> {
    const args: Record<string, unknown> = { kind: 'manuscript' };
    if (stageId !== undefined) args.id = stageId;
    const res = await this.callTool<{ discarded?: boolean }>('discard_staged', args);
    return Boolean(res.discarded);
  }

  async loadProjectArchive(filename: string, bytes: Uint8Array): Promise<StructureReport> {
    const uploadId = await this.uploadFile(filename, bytes, true);
    return this.callTool<StructureReport>('load_project_archive', { upload_id: uploadId });
  }

  async loadProjectArchiveFile(file: File): Promise<StructureReport> {
    await this.probeReadableFile(file);
    const uploadId = await this.uploadFile(file.name, file, true);
    return this.callTool<StructureReport>('load_project_archive', { upload_id: uploadId });
  }

  async registerUserFont(
    filename: string,
    bytes: Uint8Array,
    overwrite = true,
    expectedLibraryRevision?: string,
  ): Promise<FontRegisterResult> {
    const uploadId = await this.uploadFile(filename, bytes);
    const res = await this.callTool<{
      filenames?: string[];
      project_changed?: boolean;
      faces_added?: number;
      skipped_variable_count?: number;
      replaced_count?: number;
      skipped_corrupt_count?: number;
      skipped_corrupt_names?: string[];
      loaded_font_families: string[];
    }>('register_font', {
      upload_id: uploadId, overwrite, expected_library_revision: expectedLibraryRevision,
    });
    const filenames =
      Array.isArray(res.filenames) && res.filenames.length > 0 ? res.filenames : [filename];
    return {
      families: res.loaded_font_families ?? [],
      filenames,
      project_changed: res.project_changed,
      skippedVariableCount: res.skipped_variable_count ?? 0,
      replacedCount: res.replaced_count,
      skippedCorruptCount: res.skipped_corrupt_count ?? 0,
      skippedCorruptNames: Array.isArray(res.skipped_corrupt_names)
        ? res.skipped_corrupt_names.filter((n): n is string => typeof n === 'string')
        : [],
    };
  }

  async normalizeFontFilename(filename: string, headerBytes?: Uint8Array): Promise<FontUploadName> {
    const payload: { filename: string; header_base64?: string } = { filename };
    if (headerBytes) {
      const slice = headerBytes.subarray(0, Math.min(headerBytes.byteLength, 16));
      let bin = '';
      for (let i = 0; i < slice.length; i += 1) {
        bin += String.fromCharCode(slice[i]!);
      }
      payload.header_base64 = btoa(bin);
    }
    const resp = await request(`${this.baseUrl}/api/font-name`, {
      method: 'POST',
      headers: this.headers({ 'Content-Type': 'application/json' }),
      body: JSON.stringify(payload),
    });
    if (!resp.ok) {
      const raw = await resp.text().catch(() => resp.statusText);
      throw buildHttpQuireError(
        raw,
        `Font filename check failed (${resp.status})`,
        undefined,
        resp.status,
        resp.status >= 500 ? 'internal' : 'invalid_input',
      );
    }
    const data = await readReply<{
      stored_name?: string | null;
      key?: string;
      zip?: boolean;
      error?: string;
      code?: string;
    }>(resp);
    if (data.zip) return { zip: true };
    if (typeof data.stored_name !== 'string' || typeof data.key !== 'string') {
      throw new QuireError(
        data.error || 'Font filename check failed',
        data.code || 'invalid_input',
      );
    }
    return { zip: false, stored_name: data.stored_name, key: data.key };
  }

  async registerCraftAsset(
    category: 'initials' | 'ornaments' | 'pages',
    assetId: string,
    filename: string,
    bytes: Uint8Array,
    overwrite = true,
    expectedLibraryRevision?: string,
  ): Promise<CraftRegisterResult> {
    const uploadId = await this.uploadFile(filename, bytes);
    return this.callTool<CraftRegisterResult>('register_local_asset', {
      category,
      asset_id: assetId,
      upload_id: uploadId,
      overwrite,
      expected_library_revision: expectedLibraryRevision,
    });
  }

  async ornamentUploadId(filename: string, typed: string, existing: string[]): Promise<string | null> {
    const { id } = await this.assetName<{ id: string | null }>('ornament-name', { filename, typed, existing });
    if (id !== null && typeof id !== 'string') {
      throw new QuireError('Missing or invalid ornament name', 'invalid_response');
    }
    return id;
  }

  identifyInitials(names: string[]): Promise<Record<string, string>> {
    return this.assetName('initial-letters', names);
  }

  private async assetName<T>(path: string, input: unknown): Promise<T> {
    const resp = await request(`${this.baseUrl}/api/${path}`, {
      method: 'POST',
      headers: this.headers({ 'Content-Type': 'application/json' }),
      body: JSON.stringify(input),
    });
    if (!resp.ok) {
      const raw = await resp.text().catch(() => resp.statusText);
      throw buildHttpQuireError(raw, resp.statusText, undefined, resp.status);
    }
    return readReply<T>(resp);
  }

  async listLocalAssets(): Promise<LocalAssetListing> {
    const res = await this.callTool<{
      library: {
        library_revision?: string;
        fonts: string[];
        font_families?: Record<string, string[]>;
        font_digests?: Record<string, string>;
        font_upload_targets?: Record<string, string | null>;
        initials: string[];
        initial_letters?: Record<string, string>;
        ornaments: string[];
        pages?: string[];
        quarantined_fonts?: QuarantinedFontEntry[];
      };
      loaded_font_families: string[];
    }>('list_local_assets');
    return {
      library_revision: res.library.library_revision,
      fonts: res.library.fonts ?? [],
      initials: res.library.initials ?? [],
      initial_letters: res.library.initial_letters ?? {},
      ornaments: res.library.ornaments ?? [],
      pages: res.library.pages ?? [],
      loaded_font_families: res.loaded_font_families ?? [],
      font_families: res.library.font_families ?? {},
      font_digests: res.library.font_digests ?? {},
      font_upload_targets: res.library.font_upload_targets,
      quarantined_fonts: res.library.quarantined_fonts ?? [],
    };
  }

  async reenableQuarantinedFont(idOrDigest: string, expectedLibraryRevision?: string): Promise<LibraryChange> {
    const res = await this.callTool<{ reenabled?: boolean; project_changed?: boolean }>('reenable_font', {
      asset_id: idOrDigest,
      expected_library_revision: expectedLibraryRevision,
    });
    return { changed: Boolean(res.reenabled), project_changed: res.project_changed };
  }

  async removeFonts(
    filenames: readonly string[],
    expectedLibraryRevision?: string,
    expectedStateVersion?: number,
  ): Promise<FontRemoval> {
    const res = await this.callTool<{ removed: boolean; project_changed: boolean; state_version: number }>(
      'remove_fonts',
      {
        filenames,
        expected_library_revision: expectedLibraryRevision,
        expected_state_version: expectedStateVersion,
      },
    );
    if (typeof res.removed !== 'boolean' || typeof res.project_changed !== 'boolean' ||
        !Number.isSafeInteger(res.state_version)) {
      throw new QuireError('Incomplete font removal reply', 'invalid_response');
    }
    return { changed: res.removed, project_changed: res.project_changed, state_version: res.state_version };
  }

  async removeLocalAsset(
    category: 'fonts' | 'initials' | 'ornaments' | 'pages',
    assetId: string,
    expectedLibraryRevision?: string,
  ): Promise<LibraryChange> {
    const res = await this.callTool<{ removed: boolean; project_changed?: boolean }>('remove_local_asset', {
      category,
      asset_id: assetId,
      expected_library_revision: expectedLibraryRevision,
    });
    return { changed: res.removed, project_changed: res.project_changed };
  }

  async saveCustomThemeCss(
    cssText: string,
  ): Promise<{ custom_theme_css_present: boolean; custom_theme_css_path?: string }> {
    const resp = await request(`${this.baseUrl}/api/theme.css`, {
      method: 'POST',
      headers: this.headers({ 'Content-Type': 'text/css; charset=utf-8' }),
      body: cssText,
    });
    if (!resp.ok) {
      const raw = await resp.text().catch(() => '');
      throw buildHttpQuireError(raw, `Failed to save theme.css (${resp.status})`);
    }
    const data = await readReply<{
      custom_theme_css_present?: boolean;
      custom_theme_css_path?: string;
    }>(resp);
    this.info = {
      ...this.info,
      customThemeCssPresent: true,
      customThemeCssPath: data.custom_theme_css_path ?? this.info.customThemeCssPath,
    };
    return {
      custom_theme_css_present: Boolean(data.custom_theme_css_present ?? true),
      custom_theme_css_path: data.custom_theme_css_path,
    };
  }

  async deleteCustomThemeCss(): Promise<boolean> {
    const resp = await request(`${this.baseUrl}/api/theme.css`, {
      method: 'DELETE',
      headers: this.headers(),
    });
    if (!resp.ok) {
      const raw = await resp.text().catch(() => '');
      throw buildHttpQuireError(raw, `Failed to reset theme.css (${resp.status})`);
    }
    const data = await readReply<{ removed?: boolean }>(resp);
    this.info = {
      ...this.info,
      customThemeCssPresent: false,
    };
    return Boolean(data.removed);
  }

  async listBookshelf(): Promise<BookshelfEntry[]> {
    const res = await this.callTool<{ projects: BookshelfEntry[] }>('list_bookshelf');
    return res.projects ?? [];
  }

  async saveToBookshelf(projectId?: string, label?: string): Promise<BookshelfEntry> {
    const args: Record<string, unknown> = {};
    if (projectId) args.project_id = projectId;
    if (label) args.label = label;
    return this.callTool<BookshelfEntry>('save_to_bookshelf', args);
  }

  async openFromBookshelf(projectId: string, checkpoint?: string, bookKey?: string): Promise<StructureReport> {
    const args: Record<string, unknown> = { project_id: projectId };
    if (checkpoint) args.checkpoint = checkpoint;
    if (bookKey) args.book_key = bookKey;
    return this.callTool<StructureReport>('open_from_bookshelf', args);
  }

  async downloadBookshelfArchive(projectId: string, checkpoint?: string, bookKey?: string): Promise<Uint8Array> {
    return this.fetchBookshelfFile('download', projectId, { checkpoint, bookKey });
  }

  async getBookshelfCover(projectId: string, signal?: AbortSignal, bookKey?: string): Promise<Uint8Array | null> {
    const png = await this.fetchBookshelfFile('cover', projectId, { signal, bookKey });
    return png.length ? png : null;
  }

  private async fetchBookshelfFile(
    kind: 'download' | 'cover',
    projectId: string,
    options: { checkpoint?: string; signal?: AbortSignal; bookKey?: string },
    allowRetry = true,
  ): Promise<Uint8Array> {
    const { checkpoint, signal, bookKey } = options;
    await this.waitForSessionReady();
    if (!this.sessionId) {
      await this.initializeSession();
    }
    const sentSid = this.sessionId;
    const query = new URLSearchParams({ id: projectId });
    if (checkpoint) query.set('checkpoint', checkpoint);
    if (bookKey) query.set('book_key', bookKey);
    const resp = await request(
      `${this.baseUrl}/api/bookshelf/${kind}?${query}`,
      {
        signal,
        cache: 'no-store',
        headers: this.headers(),
      },
    );
    if (!resp.ok) {
      const raw = await resp.text().catch(() => '');
      if (isSessionExpiredError(resp.status, raw)) {
        await this.initializeSession(sentSid);
        if (allowRetry) {
          return this.fetchBookshelfFile(kind, projectId, options, false);
        }
        throw this.sessionLost(sentSid);
      }
      throw buildHttpQuireError(
        raw,
        `Bookshelf download failed (${resp.status})`,
        undefined,
        resp.status,
        resp.status === 404 ? 'asset_not_found' : resp.status >= 500 ? 'internal' : 'io_error',
      );
    }
    return new Uint8Array(await resp.arrayBuffer());
  }

  async deleteFromBookshelf(projectId: string, bookKey?: string): Promise<boolean> {
    const res = await this.callTool<{ deleted: boolean }>('delete_from_bookshelf', {
      project_id: projectId,
      book_key: bookKey,
    });
    return res.deleted;
  }

  async getTraces(clear = false): Promise<unknown> {
    return this.callTool<unknown>('get_traces', { clear });
  }

  async shutdownServer(): Promise<void> {
    const controller = new AbortController();
    const timer = setTimeout(() => controller.abort(), SHUTDOWN_TIMEOUT_MS);
    try {
      const resp = await request(`${this.baseUrl}/api/shutdown`, {
        method: 'POST',
        headers: this.headers(),
        signal: controller.signal,
      });
      if (!resp.ok) {
        const raw = await resp.text().catch(() => resp.statusText);
        throw buildHttpQuireError(raw, resp.statusText, `Shutdown refused (${resp.status}): `, resp.status);
      }
      const reply = await readReply<{ shutting_down?: boolean }>(resp);
      if (reply.shutting_down !== true) {
        throw new QuireError('Unconfirmed Local Quire shutdown', 'invalid_response');
      }
    } finally {
      clearTimeout(timer);
    }
  }
}
