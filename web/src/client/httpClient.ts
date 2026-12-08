import {
  extractOversizeErrorDetails,
  QuireError,
  type AppendInput,
  type ApplyReplaceManuscriptArgs,
  type AssetBatchApplyReport,
  type AssetBatchStageReport,
  type AssetBinary,
  type BookDiagnostics,
  type BookshelfEntry,
  type ChapterPreview,
  type ChapterView,
  type CombineInput,
  type EditBlockResult,
  type ExportedArchive,
  type ExportedManuscript,
  type ExportManuscriptFormat,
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
  oversize?: unknown;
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
}

const SESSION_EXPIRED_MESSAGE = 'Local Quire session expired or server restarted';

export function isSessionExpiredError(status: number, bodyText: string): boolean {
  if (status !== 404) return false;
  const trimmed = bodyText.trim();
  if (trimmed.startsWith('{')) {
    try {
      const parsed = JSON.parse(trimmed) as { code?: unknown; error?: unknown };
      if (parsed?.code === 'session_expired') return true;
      if (typeof parsed?.code === 'string' && parsed.code.length > 0) return false;
      if (typeof parsed?.error === 'string') return /session/i.test(parsed.error);
    } catch {
      // Fall through to plain-text fallback below.
    }
  }
  return /session/i.test(bodyText);
}

const STATELESS_RECOVERABLE_TOOLS = new Set([
  'import_source',
  'bookshelf',
  'local_assets',
  'generate_calibration_sheet',
  'get_traces',
]);

function isRecoverableTool(name: string, args: Record<string, unknown>): boolean {
  // Upload tokens are session-scoped and revoked when a session expires, so blindly retrying a
  // tool call with a stale `upload_id` on a fresh session can never succeed.
  if (typeof args.upload_id === 'string' && args.upload_id.length > 0) return false;
  if (name === 'bookshelf' && args.action === 'save') return false;
  if (STATELESS_RECOVERABLE_TOOLS.has(name)) return true;
  if (name === 'project_archive' && args.action === 'load') return true;
  return false;
}

function buildQuireError(fallbackMessage: string, meta?: StructuredErrorMeta): Error {
  const code = typeof meta?.code === 'string' && meta.code ? meta.code : undefined;
  const metaMsg = typeof meta?.message === 'string' ? meta.message.trim() : '';
  const message = fallbackMessage || metaMsg;
  const oversize = extractOversizeErrorDetails(meta?.oversize);
  return code ? new QuireError(message, code, oversize) : new Error(message);
}

function buildHttpQuireError(
  raw: string,
  fallback: string,
  messagePrefix?: string,
  status?: number,
): Error {
  const defaultCode = status !== undefined && status >= 500 ? 'internal' : undefined;
  const trimmed = raw.trim();
  if (trimmed) {
    try {
      const parsed = JSON.parse(trimmed) as {
        error?: unknown;
        code?: unknown;
        oversize?: unknown;
      };
      const detail =
        typeof parsed?.error === 'string' && parsed.error.trim() ? parsed.error.trim() : fallback;
      const message = messagePrefix ? `${messagePrefix}${detail}` : detail;
      const code =
        typeof parsed?.code === 'string' && parsed.code ? parsed.code : defaultCode;
      const oversize = extractOversizeErrorDetails(parsed?.oversize);
      return code ? new QuireError(message, code, oversize) : new Error(message);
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

function looksLikeZipBytes(bytes: Uint8Array): boolean {
  return (
    bytes.length >= 4 &&
    bytes[0] === 0x50 &&
    bytes[1] === 0x4b &&
    ((bytes[2] === 0x03 && bytes[3] === 0x04) || (bytes[2] === 0x05 && bytes[3] === 0x06))
  );
}

function hasControlChar(s: string): boolean {
  for (let i = 0; i < s.length; i++) {
    const code = s.charCodeAt(i);
    if (code <= 0x1f || (code >= 0x7f && code <= 0x9f)) return true;
  }
  return false;
}

/**
 * Normalizes a loose batch filename into a safe ZIP entry path prefixed with its index so
 * duplicate basenames never collide, `__MACOSX/` metadata remains detectable, and `batch_zip.rs`
 * recovers the exact original basename. Returns `null` for paths with control characters or
 * traversal/empty basenames that should be passed as individual entries instead.
 */
function safeBatchZipEntryName(rawFilename: string, index: number): string | null {
  const normalized = rawFilename.replace(/\\/g, '/');
  if (!normalized || hasControlChar(normalized)) return null;
  if (normalized.startsWith('/') || /^[A-Za-z]:/.test(normalized)) return null;
  const segments = normalized.split('/');
  const base = segments[segments.length - 1] ?? '';
  if (!base || base === '.' || base === '..') return null;
  if (segments.some((seg) => seg === '..')) return null;
  return `f${index}/${normalized}`;
}

/**
 * Packs named byte buffers into a single uncompressed (Stored, method 0, UTF-8) ZIP archive.
 * Used by `LocalHttpQuireClient.stageBookAssetBatchFiles` so batches up to `MAX_BATCH_FILES` (500)
 * consume a single `/api/upload` slot instead of hitting the 256-file temporary store limit.
 */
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
  private sessionId: string | null = null;
  private initSessionPromise: Promise<void> | null = null;
  private memoryProfile: MemoryProfile = 'balanced';
  private maxCompilePagesOverride: number | null = null;
  private compiledPdfUrls = new Map<number, string>();
  private sessionLostListeners = new Set<(rawError: string) => void>();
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

  private notifySessionLost(expiredSid: string | null, reason: string): void {
    if (expiredSid !== null && this.lastNotifiedExpiredSid === expiredSid) {
      return;
    }
    this.lastNotifiedExpiredSid = expiredSid;
    for (const listener of this.sessionLostListeners) {
      try {
        listener(reason);
      } catch {
        // Never allow a UI listener failure to break HTTP client recovery.
      }
    }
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
      this.compiledPdfUrls.clear();
      await this.rpc('initialize', {
        protocolVersion: '2025-03-26',
        capabilities: {},
        clientInfo: { name: 'quire-web-ui', version: this.info.version },
      });
      if (this.memoryProfile !== 'balanced') {
        await this.applyMemoryProfile(this.memoryProfile, false).catch(() => {
          // Older servers may not expose /api/memory-profile.
        });
      }
      if (this.maxCompilePagesOverride !== null) {
        await this.applyCompileLimit(this.maxCompilePagesOverride, false).catch(() => {
          // The server refused the override: fall back to its default.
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

  private async applyCompileLimit(maxPages: number | null, allowRetry = true): Promise<void> {
    if (allowRetry) await this.waitForSessionReady();
    if (!this.sessionId) return;
    const sentSid = this.sessionId;
    const resp = await fetch(`${this.baseUrl}/api/compile-limit`, {
      method: 'POST',
      headers: this.headers({ 'Content-Type': 'application/json' }),
      body: JSON.stringify({ max_pages: maxPages }),
    });
    if (!resp.ok) {
      const raw = await resp.text().catch(() => resp.statusText);
      if (isSessionExpiredError(resp.status, raw) && allowRetry) {
        await this.initializeSession(sentSid);
        return this.applyCompileLimit(maxPages, false);
      }
      if (resp.status === 404) return;
      throw buildHttpQuireError(
        raw,
        resp.statusText,
        `Compile limit update failed (${resp.status}): `,
      );
    }
  }

  async setMaxCompilePagesOverride(maxPages: number | null): Promise<void> {
    // Remember the override only once the server accepted it, so a session re-init never
    // re-sends a limit the server already refused.
    await this.applyCompileLimit(maxPages);
    this.maxCompilePagesOverride = maxPages;
  }

  private async applyMemoryProfile(profile: MemoryProfile, allowRetry = true): Promise<void> {
    if (allowRetry) await this.waitForSessionReady();
    if (!this.sessionId) return;
    const sentSid = this.sessionId;
    const resp = await fetch(`${this.baseUrl}/api/memory-profile`, {
      method: 'POST',
      headers: this.headers({ 'Content-Type': 'application/json' }),
      body: JSON.stringify({ profile }),
    });
    if (!resp.ok) {
      const msg = await resp.text().catch(() => resp.statusText);
      if (isSessionExpiredError(resp.status, msg) && allowRetry) {
        await this.initializeSession(sentSid);
        return this.applyMemoryProfile(profile, false);
      }
      if (resp.status === 404) return;
      throw buildHttpQuireError(
        msg,
        resp.statusText,
        `Memory profile update failed (${resp.status}): `,
      );
    }
  }

  async setMemoryProfile(profile: MemoryProfile): Promise<void> {
    this.memoryProfile = profile;
    await this.applyMemoryProfile(profile);
  }

  async init(): Promise<RuntimeInfo> {
    if (!this.hasInitialInfo) {
      let infoResp: Response;
      try {
        infoResp = await fetch(`${this.baseUrl}/api/info`, {
          headers: this.headers(),
        });
      } catch (err) {
        const detail = err instanceof Error ? err.message : String(err);
        throw new QuireError(
          `Failed to reach Local Native server (/api/info): ${detail}`,
          'network_error',
        );
      }
      if (!infoResp.ok) {
        const raw = await infoResp.text().catch(() => infoResp.statusText);
        throw buildHttpQuireError(
          raw,
          `Failed to reach Local Native server (/api/info: ${infoResp.status})`,
          undefined,
          infoResp.status,
        );
      }
      const rawInfo = (await infoResp.json()) as RawApiInfo;
      this.info = this.mapRuntimeInfo(rawInfo);
    }

    await this.initializeSession();
    return this.info;
  }

  async closeProject(): Promise<void> {
    this.compiledPdfUrls.clear();
    if (!this.sessionId) return;
    const resp = await fetch(`${this.baseUrl}/api/close`, {
      method: 'POST',
      headers: this.headers(),
    });
    if (!resp.ok && resp.status !== 404) {
      const raw = await resp.text().catch(() => resp.statusText);
      throw buildHttpQuireError(raw, resp.statusText, `Close project failed (${resp.status}): `);
    }
  }

  async dispose(): Promise<void> {
    this.compiledPdfUrls.clear();
    this.sessionLostListeners.clear();
    if (!this.sessionId) return;
    const sid = this.sessionId;
    this.sessionId = null;
    try {
      await fetch(`${this.baseUrl}/mcp`, {
        method: 'DELETE',
        keepalive: true,
        headers: this.headers({ 'Mcp-Session-Id': sid }),
      });
    } catch {
      // Best-effort cleanup on unload.
    }
  }

  private async rpc(
    method: string,
    params?: Record<string, unknown>,
  ): Promise<
    | { response: JsonRpcResponse; sessionExpired?: false }
    | { sessionExpired: true; expiredSessionId: string | null }
  > {
    if (method !== 'initialize') {
      await this.waitForSessionReady();
    }
    const sentSid = this.sessionId;
    const id = this.rpcSeq++;
    const resp = await fetch(`${this.baseUrl}/mcp`, {
      method: 'POST',
      headers: this.headers({ 'Content-Type': 'application/json' }),
      body: JSON.stringify({ jsonrpc: '2.0', id, method, params }),
    });
    const sid = resp.headers.get('Mcp-Session-Id');
    if (sid && (method === 'initialize' || this.sessionId === null)) {
      this.sessionId = sid;
    }
    if (!resp.ok) {
      const errText = await resp.text().catch(() => '');
      if (isSessionExpiredError(resp.status, errText) && method !== 'initialize') {
        return { sessionExpired: true, expiredSessionId: sentSid };
      }
      throw buildHttpQuireError(errText, resp.statusText, `HTTP ${resp.status}: `, resp.status);
    }
    const data = (await resp.json()) as JsonRpcResponse;
    if (data.error) {
      throw buildQuireError(data.error.message, data.error.data?.quire_error);
    }
    return { response: data };
  }

  private invalidateCompiledUrlsForTool(name: string, args: Record<string, unknown>): void {
    switch (name) {
      case 'import_source':
      case 'append_manuscript':
      case 'organize_literary':
      case 'set_physical_splits':
      case 'undo':
      case 'redo':
      case 'configure_image':
      case 'replace_book_asset':
        this.compiledPdfUrls.clear();
        break;
      case 'project_archive':
        if (args.action === 'load') this.compiledPdfUrls.clear();
        break;
      case 'bookshelf':
        if (args.action === 'open') this.compiledPdfUrls.clear();
        break;
      case 'edit_text':
        if (!args.dry_run) this.compiledPdfUrls.clear();
        break;
      case 'local_assets':
        if (args.action !== 'list') this.compiledPdfUrls.clear();
        break;
      case 'set_typography': {
        const volId = typeof args.volume_id === 'number' ? args.volume_id : null;
        if (volId !== null) this.compiledPdfUrls.delete(volId);
        else this.compiledPdfUrls.clear();
        break;
      }
      case 'set_imposition': {
        const patch = args.patch as Record<string, unknown> | undefined;
        if (patch && patch.page_direction !== undefined) {
          const volId = typeof args.volume_id === 'number' ? args.volume_id : null;
          if (volId !== null) this.compiledPdfUrls.delete(volId);
          else this.compiledPdfUrls.clear();
        }
        break;
      }
      case 'nudge_trailing_pages': {
        if (!args.dry_run) {
          const volId = typeof args.volume_id === 'number' ? args.volume_id : null;
          if (volId !== null) this.compiledPdfUrls.delete(volId);
          else this.compiledPdfUrls.clear();
        }
        break;
      }
      default:
        break;
    }
  }

  private async callTool<T>(name: string, args: Record<string, unknown> = {}): Promise<T> {
    let outcome = await this.rpc('tools/call', { name, arguments: args });
    if (outcome.sessionExpired) {
      const expiredSid = outcome.expiredSessionId;
      // Re-establish a clean MCP session immediately so this tab never stays wedged on HTTP 404.
      await this.initializeSession(expiredSid);
      if (isRecoverableTool(name, args)) {
        outcome = await this.rpc('tools/call', { name, arguments: args });
        if (outcome.sessionExpired) {
          this.notifySessionLost(outcome.expiredSessionId, SESSION_EXPIRED_MESSAGE);
          throw new Error(SESSION_EXPIRED_MESSAGE);
        }
      } else {
        this.notifySessionLost(expiredSid, SESSION_EXPIRED_MESSAGE);
        throw new Error(SESSION_EXPIRED_MESSAGE);
      }
    }
    const resp = outcome.response;
    const text = resp.result?.content?.[0]?.text ?? '';
    if (resp.result?.isError) {
      throw buildQuireError(
        text || `Tool '${name}' failed`,
        resp.result._meta?.quire_error,
      );
    }
    this.invalidateCompiledUrlsForTool(name, args);
    if (!text) return undefined as T;
    return JSON.parse(text) as T;
  }

  private async uploadFile(filename: string, bytes: Uint8Array, allowRetry = true): Promise<string> {
    if (allowRetry) await this.waitForSessionReady();
    if (!this.sessionId) {
      await this.initializeSession();
    }
    const sentSid = this.sessionId;
    const safeName = filename.replace(/[\r\n]+/g, ' ').trim() || 'upload.bin';
    const q = encodeURIComponent(safeName);
    const body: BodyInit =
      bytes.buffer instanceof ArrayBuffer &&
      bytes.byteOffset === 0 &&
      bytes.byteLength === bytes.buffer.byteLength
        ? bytes.buffer
        : new Uint8Array(bytes);
    const resp = await fetch(`${this.baseUrl}/api/upload?filename=${q}`, {
      method: 'POST',
      headers: this.headers({
        'Content-Type': 'application/octet-stream',
      }),
      body,
    });
    if (!resp.ok) {
      const raw = await resp.text().catch(() => resp.statusText);
      if (isSessionExpiredError(resp.status, raw) && allowRetry) {
        await this.initializeSession(sentSid);
        return this.uploadFile(filename, bytes, false);
      }
      throw buildHttpQuireError(raw, resp.statusText, `Upload failed (${resp.status}): `);
    }
    const json = (await resp.json()) as { upload_id: string };
    return json.upload_id;
  }

  private async fetchBinary(url: string): Promise<Uint8Array> {
    await this.waitForSessionReady();
    const sentSid = this.sessionId;
    const target = url.startsWith('http') ? url : `${this.baseUrl}${url}`;
    const resp = await fetch(target, { headers: this.headers() });
    if (!resp.ok) {
      const raw = await resp.text().catch(() => '');
      if (isSessionExpiredError(resp.status, raw)) {
        await this.initializeSession(sentSid);
        this.notifySessionLost(sentSid, SESSION_EXPIRED_MESSAGE);
        throw new Error(SESSION_EXPIRED_MESSAGE);
      }
      throw new Error(`Download failed (${resp.status})`);
    }
    return new Uint8Array(await resp.arrayBuffer());
  }

  async importManuscript(
    filename: string,
    bytes: Uint8Array,
    structurePolicy?: StructurePolicy,
  ): Promise<StructureReport> {
    const uploadId = await this.uploadFile(filename, bytes);
    const args: Record<string, unknown> = { upload_id: uploadId, filename };
    if (structurePolicy) args.structure_policy = structurePolicy;
    return this.callTool<StructureReport>('import_source', args);
  }

  async importPdf(filename: string, bytes: Uint8Array): Promise<StructureReport> {
    const uploadId = await this.uploadFile(filename, bytes);
    return this.callTool<StructureReport>('import_source', { upload_id: uploadId, filename });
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
      const bundleUploadId = await this.uploadFile('combine-batch.zip', bundleZip);
      args.bundle_upload_id = bundleUploadId;
    } else {
      const uploaded: Array<{ upload_id: string; filename: string }> = [];
      for (const f of files) {
        const uploadId = await this.uploadFile(f.filename, f.bytes);
        uploaded.push({ upload_id: uploadId, filename: f.filename });
      }
      args.files = uploaded;
    }
    return this.callTool<StructureReport>('import_source', args);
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
    const res = await this.callTool<{ created_node_id: number }>('organize_literary', {
      action: 'group',
      kind,
      title,
      member_ids: memberIds,
    });
    return res.created_node_id;
  }

  async ungroupLiterary(containerId: number): Promise<number> {
    const res = await this.callTool<{ restored_children: number }>('organize_literary', {
      action: 'ungroup',
      node_id: containerId,
    });
    return res.restored_children;
  }

  async updateNode(nodeId: number, title?: string, kind?: NodeKind): Promise<void> {
    const args: Record<string, unknown> = { action: 'update', node_id: nodeId };
    if (title !== undefined) args.title = title;
    if (kind !== undefined) args.kind = kind;
    await this.callTool('organize_literary', args);
  }

  async mergeLiteraryWithPrevious(nodeId: NodeId): Promise<LiteraryMergeResult> {
    return this.callTool<LiteraryMergeResult>('organize_literary', {
      action: 'merge_with_previous',
      node_id: nodeId,
    });
  }

  async splitLiteraryAtHeading(nodeId: NodeId, blockIndex: number): Promise<LiterarySplitResult> {
    return this.callTool<LiterarySplitResult>('organize_literary', {
      action: 'split_at_heading',
      node_id: nodeId,
      block_index: blockIndex,
    });
  }

  async setPhysicalSplits(
    specs: PhysicalSplitSpec[],
    opts?: { subtitlePattern?: string; expectedStateVersion?: number },
  ): Promise<VolumeEstimate[]> {
    const args: Record<string, unknown> = {
      mode: 'explicit',
      splits: specs,
    };
    if (opts?.subtitlePattern) args.subtitle_pattern = opts.subtitlePattern;
    if (opts?.expectedStateVersion !== undefined) {
      args.expected_state_version = opts.expectedStateVersion;
    }
    return this.callTool<VolumeEstimate[]>('set_physical_splits', args);
  }

  async previewPhysicalSplits(
    specs: PhysicalSplitSpec[],
    opts?: { subtitlePattern?: string },
  ): Promise<SplitPreviewReport> {
    const args: Record<string, unknown> = {
      mode: 'explicit',
      splits: specs,
      dry_run: true,
    };
    if (opts?.subtitlePattern) args.subtitle_pattern = opts.subtitlePattern;
    return this.callTool<SplitPreviewReport>('set_physical_splits', args);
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
      mode: 'auto',
      target_pages: opts.targetPages,
      respect_containers: opts.respectContainers,
    };
    if (opts.nodeIds && opts.nodeIds.length > 0) args.node_ids = opts.nodeIds;
    if (opts.titlePrefix) args.title_prefix = opts.titlePrefix;
    if (opts.subtitlePattern) args.subtitle_pattern = opts.subtitlePattern;
    if (opts.expectedStateVersion !== undefined) {
      args.expected_state_version = opts.expectedStateVersion;
    }
    return this.callTool<VolumeEstimate[]>('set_physical_splits', args);
  }

  async previewAutoSplits(opts: {
    nodeIds?: number[];
    targetPages: number;
    titlePrefix?: string;
    subtitlePattern?: string;
    respectContainers: boolean;
  }): Promise<SplitPreviewReport> {
    const args: Record<string, unknown> = {
      mode: 'auto',
      target_pages: opts.targetPages,
      respect_containers: opts.respectContainers,
      dry_run: true,
    };
    if (opts.nodeIds && opts.nodeIds.length > 0) args.node_ids = opts.nodeIds;
    if (opts.titlePrefix) args.title_prefix = opts.titlePrefix;
    if (opts.subtitlePattern) args.subtitle_pattern = opts.subtitlePattern;
    return this.callTool<SplitPreviewReport>('set_physical_splits', args);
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
    return this.callTool<ChapterView>('read_chapter', args);
  }

  async editBlock(
    nodeId: number,
    blockIndex: number,
    patch: string | import('./types').EditBlockOptions,
  ): Promise<EditBlockResult> {
    const opts = typeof patch === 'string' ? { newText: patch } : patch;
    const args: Record<string, unknown> = {
      action: 'edit_block',
      node_id: nodeId,
      block_index: blockIndex,
    };
    if (opts.newText !== undefined) args.new_text = opts.newText;
    if (opts.format !== undefined) args.format = opts.format;
    if (opts.align !== undefined) args.align = opts.align;
    return this.callTool<EditBlockResult>('edit_text', args);
  }

  async deleteBlock(nodeId: number, blockIndex: number): Promise<void> {
    await this.callTool('edit_text', {
      action: 'delete_block',
      node_id: nodeId,
      block_index: blockIndex,
    });
  }

  async deleteBlocks(nodeId: number, blockIndices: number[]): Promise<number> {
    const res = await this.callTool<{ deleted: number }>('edit_text', {
      action: 'delete_blocks',
      node_id: nodeId,
      block_indices: blockIndices,
    });
    return res.deleted;
  }

  async replaceText(opts: ReplaceTextOptions): Promise<ReplaceReport> {
    const args: Record<string, unknown> = {
      action: 'replace',
      find: opts.find,
      replace: opts.replace,
      case_sensitive: opts.caseSensitive,
      dry_run: opts.dryRun,
      include_titles: opts.includeTitles,
    };
    if (opts.scopeNodeIds && opts.scopeNodeIds.length > 0) {
      args.scope_node_ids = opts.scopeNodeIds;
    }
    if (opts.wholeWord) args.whole_word = true;
    if (opts.samples) args.samples = opts.samples;
    if (opts.skip) args.skip = opts.skip;
    if (opts.only) args.only = opts.only;
    if (opts.expectedStateVersion !== undefined) {
      args.expected_state_version = opts.expectedStateVersion;
    }
    return this.callTool<ReplaceReport>('edit_text', args);
  }

  async applySmartTypography(opts: SmartTypographyOptions): Promise<TypographyCleanReport> {
    const args: Record<string, unknown> = {
      action: 'smart_typography',
      dry_run: opts.dryRun,
    };
    if (opts.scopeNodeIds && opts.scopeNodeIds.length > 0) {
      args.scope_node_ids = opts.scopeNodeIds;
    }
    if (opts.rules) args.rules = opts.rules;
    if (opts.samples) args.samples = opts.samples;
    if (opts.skip) args.skip = opts.skip;
    if (opts.only) args.only = opts.only;
    if (opts.expectedStateVersion !== undefined) {
      args.expected_state_version = opts.expectedStateVersion;
    }
    return this.callTool<TypographyCleanReport>('edit_text', args);
  }

  async undo(): Promise<UndoReport> {
    return this.callTool<UndoReport>('undo');
  }

  async redo(): Promise<RedoReport> {
    return this.callTool<RedoReport>('redo');
  }

  async inspectImages(volumeId: number): Promise<ImageDiagnostic[]> {
    return this.callTool<ImageDiagnostic[]>('inspect_images', { volume_id: volumeId });
  }

  async configureImage(assetId: string, patch: ImageSpecPatch): Promise<void> {
    await this.callTool('configure_image', { asset_id: assetId, spec: patch });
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
      batch_action: 'stage',
      upload_id: uploadId,
      filename,
    };
    if (volumeId !== undefined) args.volume_id = volumeId;
    return this.callTool<AssetBatchStageReport>('replace_book_asset', args);
  }

  async stageBookAssetBatchFiles(
    files: StagedBatchFilePayload[],
    volumeId?: number,
  ): Promise<AssetBatchStageReport> {
    const hasUserZip = files.some((f) => f.bytes !== undefined && looksLikeZipBytes(f.bytes));
    if (files.length === 0 || hasUserZip) {
      const wireFiles: Array<Record<string, unknown>> = [];
      for (const file of files) {
        const entry: Record<string, unknown> = { filename: file.filename };
        if (file.mime?.trim()) entry.mime = file.mime.trim();
        if (file.declaredSizeBytes !== undefined) {
          entry.declared_size_bytes = file.declaredSizeBytes;
        }
        if (file.bytes !== undefined) {
          entry.upload_id = await this.uploadFile(file.filename, file.bytes);
        }
        wireFiles.push(entry);
      }
      const args: Record<string, unknown> = {
        batch_action: 'stage',
        files: wireFiles,
      };
      if (volumeId !== undefined) args.volume_id = volumeId;
      return this.callTool<AssetBatchStageReport>('replace_book_asset', args);
    }

    const zipEntries: Array<{ name: string; bytes: Uint8Array }> = [];
    const leftoverFiles: StagedBatchFilePayload[] = [];
    for (let i = 0; i < files.length; i++) {
      const file = files[i]!;
      if (file.bytes !== undefined) {
        const entryName = safeBatchZipEntryName(file.filename, i);
        if (entryName !== null) {
          zipEntries.push({ name: entryName, bytes: file.bytes });
          continue;
        }
      }
      leftoverFiles.push(file);
    }

    if (zipEntries.length > 0 && leftoverFiles.length === 0) {
      const zipBytes = buildStoredZip(zipEntries);
      const uploadId = await this.uploadFile('batch.zip', zipBytes);
      const args: Record<string, unknown> = {
        batch_action: 'stage',
        upload_id: uploadId,
        filename: 'batch.zip',
      };
      if (volumeId !== undefined) args.volume_id = volumeId;
      return this.callTool<AssetBatchStageReport>('replace_book_asset', args);
    }

    const wireFiles: Array<Record<string, unknown>> = [];
    if (zipEntries.length > 0) {
      const zipBytes = buildStoredZip(zipEntries);
      const uploadId = await this.uploadFile('batch.zip', zipBytes);
      wireFiles.push({ filename: 'batch.zip', upload_id: uploadId });
    }
    for (const file of leftoverFiles) {
      const entry: Record<string, unknown> = { filename: file.filename };
      if (file.mime?.trim()) entry.mime = file.mime.trim();
      if (file.declaredSizeBytes !== undefined) {
        entry.declared_size_bytes = file.declaredSizeBytes;
      }
      if (file.bytes !== undefined) {
        entry.upload_id = await this.uploadFile(file.filename, file.bytes);
      }
      wireFiles.push(entry);
    }
    const args: Record<string, unknown> = {
      batch_action: 'stage',
      files: wireFiles,
    };
    if (volumeId !== undefined) args.volume_id = volumeId;
    return this.callTool<AssetBatchStageReport>('replace_book_asset', args);
  }

  async applyBookAssetBatch(
    batchId: string,
    opts?: { selectedAssetIds?: string[]; expectedStateVersion?: number },
  ): Promise<AssetBatchApplyReport> {
    const args: Record<string, unknown> = {
      batch_action: 'apply',
      batch_id: batchId,
    };
    if (opts?.selectedAssetIds) args.selected_asset_ids = opts.selectedAssetIds;
    if (opts?.expectedStateVersion !== undefined) {
      args.expected_state_version = opts.expectedStateVersion;
    }
    return this.callTool<AssetBatchApplyReport>('replace_book_asset', args);
  }

  async discardBookAssetBatch(batchId?: string): Promise<boolean> {
    const args: Record<string, unknown> = { batch_action: 'discard' };
    if (batchId !== undefined) args.batch_id = batchId;
    const res = await this.callTool<{ discarded?: boolean }>('replace_book_asset', args);
    return Boolean(res.discarded);
  }

  async exportBookAssetsZip(): Promise<Uint8Array> {
    const res = await this.callTool<{ download_url?: string }>('export_book_assets_zip');
    if (!res.download_url) {
      throw new Error('Server did not return illustrations ZIP download_url');
    }
    return this.fetchBinary(res.download_url);
  }

  private async fetchAssetBytes(
    assetId: string,
    category: 'initials' | 'ornaments' | 'pages' | undefined,
    allowRetry: boolean,
  ): Promise<AssetBinary> {
    await this.waitForSessionReady();
    const sentSid = this.sessionId;
    const catQuery = category ? `&category=${encodeURIComponent(category)}` : '';
    const resp = await fetch(
      `${this.baseUrl}/api/asset?id=${encodeURIComponent(assetId)}${catQuery}`,
      {
        cache: 'no-store',
        headers: this.headers(),
      },
    );
    if (!resp.ok) {
      const raw = await resp.text().catch(() => '');
      if (isSessionExpiredError(resp.status, raw)) {
        await this.initializeSession(sentSid);
        if (category !== undefined && allowRetry) {
          return this.fetchAssetBytes(assetId, category, false);
        }
        this.notifySessionLost(sentSid, SESSION_EXPIRED_MESSAGE);
        throw new Error(SESSION_EXPIRED_MESSAGE);
      }
      throw new Error(`Asset '${assetId}' unavailable (${resp.status})`);
    }
    const mime = resp.headers.get('Content-Type') ?? 'application/octet-stream';
    return { mime, bytes: new Uint8Array(await resp.arrayBuffer()) };
  }

  async getAssetBytes(
    assetId: string,
    category?: 'initials' | 'ornaments' | 'pages',
  ): Promise<AssetBinary> {
    return this.fetchAssetBytes(assetId, category, true);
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

  async previewImposition(
    spec: ImpositionSpec,
    query: ImpositionPreviewQuery,
  ): Promise<ImpositionPreviewResult> {
    await this.waitForSessionReady();
    const resp = await fetch(`${this.baseUrl}/api/impose/preview`, {
      method: 'POST',
      headers: this.headers({ 'Content-Type': 'application/json' }),
      body: JSON.stringify({ spec, query }),
    });
    if (!resp.ok) {
      const raw = await resp.text().catch(() => resp.statusText);
      throw buildHttpQuireError(raw, `Imposition preview failed (${resp.status})`);
    }
    return (await resp.json()) as ImpositionPreviewResult;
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
  ): Promise<{ diagnostics: BookDiagnostics; pdfBytes: Uint8Array }> {
    const diag = await this.callTool<BookDiagnostics>('compile_book', { volume_id: volumeId });
    if (!diag.download_url) {
      throw new Error('Server did not return compile_book download_url');
    }
    this.compiledPdfUrls.set(volumeId, diag.download_url);
    const pdfBytes = await this.fetchBinary(diag.download_url);
    return { diagnostics: diag, pdfBytes };
  }

  async getCompiledPdf(volumeId: number): Promise<Uint8Array> {
    const cachedUrl = this.compiledPdfUrls.get(volumeId);
    if (cachedUrl) {
      try {
        return await this.fetchBinary(cachedUrl);
      } catch {
        this.compiledPdfUrls.delete(volumeId);
      }
    }
    const { pdfBytes } = await this.compileBook(volumeId);
    return pdfBytes;
  }

  async imposePdf(volumeId: number, signatureIndex?: number): Promise<ImposedOutput> {
    const args: Record<string, unknown> = { volume_id: volumeId };
    if (signatureIndex !== undefined) {
      args.signature_index = signatureIndex;
    }
    const res = await this.callTool<{
      download_url?: string;
      output_pdf_pages: number;
      scale_factor: number;
      warnings: string[];
      structured_warnings?: StructuredWarning[];
      plan: ImposedOutput['plan'];
    }>('impose_pdf', args);
    if (!res.download_url) {
      throw new Error('Server did not return imposed PDF download_url');
    }
    const pdfBytes = await this.fetchBinary(res.download_url);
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
    const args: Record<string, unknown> = {};
    if (volumeId !== undefined) args.volume_id = volumeId;
    const res = await this.callTool<{ download_url?: string }>(
      'generate_calibration_sheet',
      args,
    );
    if (!res.download_url) {
      throw new Error('Server did not return calibration download_url');
    }
    return this.fetchBinary(res.download_url);
  }

  async exportAllSignaturesZip(volumeId: number): Promise<Uint8Array> {
    const res = await this.callTool<{ download_url?: string }>('impose_pdf', {
      volume_id: volumeId,
      all_signatures_zip: true,
    });
    if (!res.download_url) {
      throw new Error('Server did not return signatures ZIP download_url');
    }
    return this.fetchBinary(res.download_url);
  }

  async toggleNodeExcluded(nodeId: number): Promise<boolean> {
    await this.waitForSessionReady();
    const sentSid = this.sessionId;
    const resp = await fetch(`${this.baseUrl}/api/structure/toggle-exclude`, {
      method: 'POST',
      headers: this.headers({ 'Content-Type': 'application/json' }),
      body: JSON.stringify({ node_id: nodeId }),
    });
    const text = await resp.text();
    if (isSessionExpiredError(resp.status, text)) {
      await this.initializeSession(sentSid);
      this.notifySessionLost(sentSid, SESSION_EXPIRED_MESSAGE);
      throw new Error(SESSION_EXPIRED_MESSAGE);
    }
    if (!resp.ok) {
      throw buildHttpQuireError(text, `HTTP ${resp.status}`);
    }
    let payload: { excluded?: boolean } = {};
    try {
      payload = JSON.parse(text) as { excluded?: boolean };
    } catch {
      // handled below
    }
    this.compiledPdfUrls.clear();
    return Boolean(payload.excluded);
  }

  async exportTestPrintPdf(
    volumeId: number,
    opts: { nodeId?: number; page: number; imposedSheet: boolean },
  ): Promise<Uint8Array> {
    await this.waitForSessionReady();
    const sentSid = this.sessionId;
    const resp = await fetch(`${this.baseUrl}/api/test-print`, {
      method: 'POST',
      headers: this.headers({ 'Content-Type': 'application/json' }),
      body: JSON.stringify({
        volume_id: volumeId,
        node_id: opts.nodeId,
        page: opts.page,
        imposed_sheet: opts.imposedSheet,
      }),
    });
    if (!resp.ok) {
      const raw = await resp.text().catch(() => resp.statusText);
      if (isSessionExpiredError(resp.status, raw)) {
        await this.initializeSession(sentSid);
        this.notifySessionLost(sentSid, SESSION_EXPIRED_MESSAGE);
        throw new Error(SESSION_EXPIRED_MESSAGE);
      }
      throw buildHttpQuireError(raw, `Test print failed (${resp.status})`);
    }
    return new Uint8Array(await resp.arrayBuffer());
  }

  async exportProjectArchiveWithReport(): Promise<ExportedArchive> {
    const res = await this.callTool<{
      download_url?: string;
      warnings?: string[];
      structured_warnings?: StructuredWarning[];
    }>('project_archive', {
      action: 'save',
      include_system_fonts: true,
    });
    if (!res.download_url) {
      throw new Error('Server did not return archive download_url');
    }
    const bytes = await this.fetchBinary(res.download_url);
    return {
      bytes,
      warnings: res.warnings ?? [],
      structured_warnings: res.structured_warnings ?? [],
    };
  }

  async exportProjectArchive(): Promise<Uint8Array> {
    // Local browser draft snapshots stay on the same machine where OS fonts are installed;
    // omit OS system fonts so background autosaves stay lightweight.
    const res = await this.callTool<{ download_url?: string }>('project_archive', {
      action: 'save',
      include_system_fonts: false,
    });
    if (!res.download_url) {
      throw new Error('Server did not return archive download_url');
    }
    return this.fetchBinary(res.download_url);
  }

  async exportManuscript(args: ExportManuscriptInput): Promise<ExportedManuscript> {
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
    if (!res.download_url) {
      throw new Error('Server did not return manuscript export download_url');
    }
    const bytes = await this.fetchBinary(res.download_url);
    return {
      format: res.format ?? args.format,
      filename: res.filename,
      filename_ext: res.filename_ext,
      mime_type: res.mime_type,
      byte_length: res.bytes ?? bytes.byteLength,
      hidden_images_omitted: res.hidden_images_omitted ?? 0,
      warnings: res.warnings ?? [],
      structured_warnings: res.structured_warnings ?? [],
      bytes,
    };
  }

  async exportPreset(args?: Partial<ExportPresetArgs>): Promise<PresetExported> {
    const payload: Record<string, unknown> = { action: 'export' };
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
    }>('craft_preset', payload);
    return {
      name: res.name,
      preset_json: res.preset_json,
      byte_length: res.bytes ?? new TextEncoder().encode(res.preset_json).byteLength,
      warnings: res.warnings ?? [],
      structured_warnings: res.structured_warnings ?? [],
    };
  }

  async applyPreset(
    presetJson: string,
    opts?: { volumeId?: number | null; applyDirection?: boolean },
  ): Promise<PresetApplied> {
    const payload: Record<string, unknown> = {
      action: 'apply',
      preset_json: presetJson,
    };
    if (opts?.volumeId !== undefined && opts.volumeId !== null) {
      payload.volume_id = opts.volumeId;
    }
    if (opts?.applyDirection !== undefined) {
      payload.apply_direction = opts.applyDirection;
    }
    return this.callTool<PresetApplied>('craft_preset', payload);
  }

  async stageReplaceManuscript(
    filename: string,
    bytes: Uint8Array,
    options?: Partial<ReplaceManuscriptStageOptions>,
  ): Promise<ReplaceManuscriptStageReport> {
    const uploadId = await this.uploadFile(filename, bytes);
    const payload: Record<string, unknown> = {
      action: 'stage',
      upload_id: uploadId,
      filename,
    };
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
    return this.callTool<ReplaceManuscriptStageReport>('replace_manuscript_source', payload);
  }

  async applyReplaceManuscript(args: ApplyReplaceManuscriptArgs): Promise<StructureReport> {
    return this.callTool<StructureReport>('replace_manuscript_source', {
      action: 'apply',
      stage_id: args.stage_id,
      expected_state_version: args.expected_state_version,
      source_digest: args.source_digest,
    });
  }

  async discardReplaceManuscript(stageId?: string): Promise<boolean> {
    const args: Record<string, unknown> = { action: 'discard' };
    if (stageId !== undefined) args.stage_id = stageId;
    const res = await this.callTool<{ discarded?: boolean }>('replace_manuscript_source', args);
    return Boolean(res.discarded);
  }

  async loadProjectArchive(filename: string, bytes: Uint8Array): Promise<StructureReport> {
    const uploadId = await this.uploadFile(filename, bytes);
    return this.callTool<StructureReport>('project_archive', {
      action: 'load',
      upload_id: uploadId,
    });
  }

  async registerUserFont(
    filename: string,
    bytes: Uint8Array,
    overwrite = true,
  ): Promise<FontRegisterResult> {
    const uploadId = await this.uploadFile(filename, bytes);
    const res = await this.callTool<{
      saved_path?: string | null;
      filename?: string | null;
      filenames?: string[];
      faces_added?: number;
      skipped_variable_count?: number;
      loaded_font_families: string[];
    }>('local_assets', {
      action: 'register_font',
      upload_id: uploadId,
      overwrite,
    });
    const filenames =
      Array.isArray(res.filenames) && res.filenames.length > 0
        ? res.filenames
        : [res.filename ?? filename];
    return {
      families: res.loaded_font_families ?? [],
      filenames,
      skippedVariableCount: res.skipped_variable_count ?? 0,
    };
  }

  async registerCraftAsset(
    category: 'initials' | 'ornaments' | 'pages',
    assetId: string,
    filename: string,
    bytes: Uint8Array,
    overwrite = true,
  ): Promise<void> {
    const uploadId = await this.uploadFile(filename, bytes);
    await this.callTool('local_assets', {
      action: 'register_asset',
      category,
      asset_id: assetId,
      upload_id: uploadId,
      overwrite,
    });
  }

  async listLocalAssets(): Promise<LocalAssetListing> {
    const res = await this.callTool<{
      library: {
        fonts: string[];
        font_families?: Record<string, string[]>;
        font_digests?: Record<string, string>;
        initials: string[];
        ornaments: string[];
        pages?: string[];
        quarantined_fonts?: QuarantinedFontEntry[];
      };
      loaded_font_families: string[];
    }>('local_assets', { action: 'list' });
    return {
      fonts: res.library.fonts ?? [],
      initials: res.library.initials ?? [],
      ornaments: res.library.ornaments ?? [],
      pages: res.library.pages ?? [],
      loaded_font_families: res.loaded_font_families ?? [],
      font_families: res.library.font_families ?? {},
      font_digests: res.library.font_digests ?? {},
      quarantined_fonts: res.library.quarantined_fonts ?? [],
    };
  }

  async reenableQuarantinedFont(idOrDigest: string): Promise<boolean> {
    const res = await this.callTool<{ reenabled?: boolean }>('local_assets', {
      action: 'reenable_font',
      asset_id: idOrDigest,
    });
    return Boolean(res.reenabled);
  }

  async removeLocalAsset(
    category: 'fonts' | 'initials' | 'ornaments' | 'pages',
    assetId: string,
  ): Promise<boolean> {
    const res = await this.callTool<{ removed: boolean }>('local_assets', {
      action: 'remove',
      category,
      asset_id: assetId,
    });
    return res.removed;
  }

  async saveCustomThemeCss(
    cssText: string,
  ): Promise<{ custom_theme_css_present: boolean; custom_theme_css_path?: string }> {
    const resp = await fetch(`${this.baseUrl}/api/theme.css`, {
      method: 'POST',
      headers: this.headers({ 'Content-Type': 'text/css; charset=utf-8' }),
      body: cssText,
    });
    const raw = await resp.text().catch(() => '');
    if (!resp.ok) {
      throw buildHttpQuireError(raw, `Failed to save theme.css (${resp.status})`);
    }
    const data = (raw ? JSON.parse(raw) : {}) as {
      custom_theme_css_present?: boolean;
      custom_theme_css_path?: string;
    };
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
    const resp = await fetch(`${this.baseUrl}/api/theme.css`, {
      method: 'DELETE',
      headers: this.headers(),
    });
    const raw = await resp.text().catch(() => '');
    if (!resp.ok) {
      throw buildHttpQuireError(raw, `Failed to reset theme.css (${resp.status})`);
    }
    const data = (raw ? JSON.parse(raw) : {}) as { removed?: boolean };
    this.info = {
      ...this.info,
      customThemeCssPresent: false,
    };
    return Boolean(data.removed);
  }

  async listBookshelf(): Promise<BookshelfEntry[]> {
    const res = await this.callTool<{ projects: BookshelfEntry[] }>('bookshelf', {
      action: 'list',
    });
    return res.projects ?? [];
  }

  async saveToBookshelf(projectId?: string, label?: string): Promise<BookshelfEntry> {
    const args: Record<string, unknown> = { action: 'save' };
    if (projectId) args.project_id = projectId;
    if (label) args.label = label;
    return this.callTool<BookshelfEntry>('bookshelf', args);
  }

  async openFromBookshelf(projectId: string, checkpoint?: string): Promise<StructureReport> {
    const args: Record<string, unknown> = { action: 'open', project_id: projectId };
    if (checkpoint) args.checkpoint = checkpoint;
    return this.callTool<StructureReport>('bookshelf', args);
  }

  async deleteFromBookshelf(projectId: string): Promise<boolean> {
    const res = await this.callTool<{ deleted: boolean }>('bookshelf', {
      action: 'delete',
      project_id: projectId,
    });
    return res.deleted;
  }

  async getTraces(clear = false): Promise<unknown> {
    return this.callTool<unknown>('get_traces', { clear });
  }

  async shutdownServer(): Promise<void> {
    const resp = await fetch(`${this.baseUrl}/api/shutdown`, {
      method: 'POST',
      headers: this.headers(),
    });
    if (!resp.ok) {
      const raw = await resp.text().catch(() => resp.statusText);
      throw buildHttpQuireError(raw, resp.statusText, `Shutdown refused (${resp.status}): `);
    }
  }
}
