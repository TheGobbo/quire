/// <reference lib="webworker" />
import initWasm, {
  WasmQuireSession,
  extract_fonts_from_zip,
  font_bytes_digest,
  font_quarantine_finish_owner,
  font_quarantine_promote_dead_owners,
  font_quarantine_record_oom,
  font_quarantine_reenable,
  font_quarantine_remove,
  font_quarantine_set_owner_in_flight,
  inspect_font_families,
  quire_version,
} from '../wasm-pkg/quire_wasm.js';
import {
  extractOversizeErrorDetails,
  QuireError,
  type ActiveFontRef,
  type OversizeErrorDetails,
  type ReplaceTextOptions,
  type SmartTypographyOptions,
} from './types';
import { normalizedAssetKey } from './fontQuarantine';

interface ExtractedFontEntry {
  filename: string;
  bytes: Uint8Array | number[];
}

interface ExtractedFontsZip {
  fonts: ExtractedFontEntry[];
  skipped_variable_count?: number;
}

interface WorkerRequest {
  id: number;
  method: string;
  args: unknown[];
}

interface WorkerResponse {
  id: number;
  ok: boolean;
  result?: unknown;
  error?: string;
  errorCode?: string;
  errorOversize?: OversizeErrorDetails;
}

const DEFAULT_BROWSER_FONTS = [
  '/fonts/LiberationSerif-Regular.ttf',
  '/fonts/LiberationSerif-Italic.ttf',
  '/fonts/LiberationSerif-Bold.ttf',
  '/fonts/LiberationSerif-BoldItalic.ttf',
];

const WASM_BINARY_URL = new URL('../wasm-pkg/quire_wasm_bg.wasm', import.meta.url);

/**
 * Streams the WASM binary through a byte-counting ReadableStream so Browser Mode can report real
 * download progress while still using `WebAssembly.instantiateStreaming`.
 */
async function initWasmWithProgress(): Promise<void> {
  try {
    const resp = await fetch(WASM_BINARY_URL);
    if (!resp.ok || !resp.body) {
      await initWasm({ module_or_path: resp });
      return;
    }
    const contentLength = Number(resp.headers.get('content-length') ?? 0);
    const total = Number.isFinite(contentLength) && contentLength > 0 ? contentLength : 0;
    let loaded = 0;
    let lastPosted = 0;
    const post = (phase: 'downloading' | 'compiling', force = false) => {
      const now = performance.now();
      if (!force && now - lastPosted < 80) return;
      lastPosted = now;
      self.postMessage({
        type: 'boot-progress',
        loaded,
        // Encoded Content-Length can be smaller than decoded bytes under transparent compression.
        total: total > 0 && loaded > total ? 0 : total,
        phase,
      });
    };
    post('downloading', true);

    const reader = resp.body.getReader();
    const meteredStream = new ReadableStream<Uint8Array>({
      async pull(controller) {
        const { done, value } = await reader.read();
        if (done) {
          post('compiling', true);
          controller.close();
          return;
        }
        if (value) {
          loaded += value.byteLength;
          post('downloading');
          controller.enqueue(value);
        }
      },
      cancel(reason) {
        return reader.cancel(reason);
      },
    });

    const headers = new Headers(resp.headers);
    if (!headers.get('Content-Type')?.includes('application/wasm')) {
      headers.set('Content-Type', 'application/wasm');
    }
    const meteredResp = new Response(meteredStream, {
      status: resp.status,
      statusText: resp.statusText,
      headers,
    });
    await initWasm({ module_or_path: meteredResp });
  } catch {
    await initWasm();
  }
}

let session: WasmQuireSession | null = null;

/** Scope ids as the engine's JSON argument; none means the whole book. */
function scopeJson(ids: number[] | undefined): string | undefined {
  return ids && ids.length > 0 ? JSON.stringify(ids) : undefined;
}
let cachedDefaultFonts: Uint8Array[] = [];
/**
 * Registered user font files by filename, each with the family names the core parsed from its
 * bytes, or null when they could not be read. `listLocalAssets` reports both from this one map.
 */
const registeredUserFonts = new Map<string, string[] | null>();
/** Core SHA-256 digest of each registered user font file, keyed like `registeredUserFonts`. */
const registeredUserFontDigests = new Map<string, string>();
/**
 * Digests the host quarantined after a compile crash. A quarantined library font is listed but
 * never handed to the core, so bytes that crash the font parser cannot crash the next boot.
 */
let quarantinedDigests = new Set<string>();

const SHA256_HEX_RE = /^[0-9a-f]{64}$/i;

function applyQuarantinedDigests(s: WasmQuireSession, digests: unknown): void {
  const next = new Set<string>();
  if (Array.isArray(digests)) {
    for (const d of digests) {
      if (typeof d === 'string' && d.trim()) next.add(d.trim().toLowerCase());
    }
  }
  quarantinedDigests = next;
  s.set_quarantined_font_digests(JSON.stringify(Array.from(next)));
}

/**
 * Registers one user font file with the core unless its digest is quarantined. Returns the face
 * count, or `null` when the file was recorded as quarantined without being parsed.
 */
function registerUserFontFile(s: WasmQuireSession, name: string, bytes: Uint8Array): number | null {
  const digest = font_bytes_digest(bytes);
  if (quarantinedDigests.has(digest)) {
    registeredUserFonts.set(name, null);
    registeredUserFontDigests.set(name, digest);
    return null;
  }
  const faces = s.add_user_font_bytes(name, bytes);
  if (faces > 0) {
    registeredUserFonts.set(name, parseFontFamilies(bytes));
    registeredUserFontDigests.set(name, digest);
  }
  return faces;
}

function forgetRegisteredFont(name: string): void {
  registeredUserFonts.delete(name);
  registeredUserFontDigests.delete(name);
}

function findRegisteredFontName(filename: string): string | undefined {
  if (registeredUserFonts.has(filename)) return filename;
  const key = normalizedAssetKey(filename);
  for (const existing of registeredUserFonts.keys()) {
    if (normalizedAssetKey(existing) === key) return existing;
  }
  return undefined;
}

function findRegisteredCraftAsset(
  category: 'initials' | 'ornaments' | 'pages',
  assetId: string,
): string | undefined {
  if (registeredCustomAssets[category].has(assetId)) return assetId;
  const key = normalizedAssetKey(assetId);
  for (const existing of registeredCustomAssets[category].keys()) {
    if (normalizedAssetKey(existing) === key) return existing;
  }
  return undefined;
}

/** Family names the core parses from font bytes, or null if parsing fails. */
function parseFontFamilies(bytes: Uint8Array): string[] | null {
  try {
    const parsed: unknown = JSON.parse(inspect_font_families(bytes));
    return Array.isArray(parsed) ? parsed.filter((f): f is string => typeof f === 'string') : null;
  } catch {
    return null;
  }
}

function isZipUpload(filename: string, bytes: Uint8Array): boolean {
  return (
    filename.toLowerCase().endsWith('.zip') ||
    (bytes.length >= 4 &&
      bytes[0] === 0x50 &&
      bytes[1] === 0x4b &&
      bytes[2] === 0x03 &&
      bytes[3] === 0x04)
  );
}
const registeredCustomAssets: {
  initials: Map<string, { mime: string; bytes: Uint8Array }>;
  ornaments: Map<string, { mime: string; bytes: Uint8Array }>;
  pages: Map<string, { mime: string; bytes: Uint8Array }>;
} = {
  initials: new Map(),
  ornaments: new Map(),
  pages: new Map(),
};
const CRAFT_CATEGORIES = ['initials', 'ornaments', 'pages'] as const;
/** Craft asset IDs injected from browser storage into the current session (never archive-embedded). */
const libraryCraftIds = new Set<string>();

// mirrors crates/quire-cli/src/host.rs::is_windows_reserved_name
const WINDOWS_RESERVED_NAME_RE =
  /^(?:con|prn|aux|nul|conin\$|conout\$|(?:com|lpt)[0-9\u00B9\u00B2\u00B3])$/i;
const UTF8_ENCODER = new TextEncoder();

// mirrors crates/quire-cli/src/host.rs::validate_safe_path_segment + crates/quire-cli/src/assets/mod.rs
function validateBrowserAssetId(assetId: string): void {
  const trimmed = assetId.trim();
  const baseStem = trimmed.split('.')[0]?.replace(/ +$/, '') ?? '';
  let hasControl = false;
  for (let i = 0; i < trimmed.length; i += 1) {
    const code = trimmed.charCodeAt(i);
    if (code <= 0x1f || (code >= 0x7f && code <= 0x9f)) {
      hasControl = true;
      break;
    }
  }
  if (
    trimmed.length === 0 ||
    trimmed !== assetId ||
    UTF8_ENCODER.encode(trimmed).byteLength > 80 ||
    trimmed.startsWith('-') ||
    trimmed.startsWith('.') ||
    trimmed.endsWith('.') ||
    trimmed.includes('..') ||
    /[<>:"/\\|?*]/.test(trimmed) ||
    hasControl ||
    WINDOWS_RESERVED_NAME_RE.test(baseStem)
  ) {
    throw new QuireError(
      "asset_id must be 1..=80 characters without leading '-' or '.', trailing '.', spaces at ends, Windows-illegal or reserved filename characters, path separators, '..', or control characters",
      'invalid_input',
    );
  }
  if (trimmed.includes('.')) {
    // mirrors crates/quire-cli/src/assets/mod.rs
    throw new QuireError(
      "asset_id for initials/ornaments/pages should be an identifier without a file extension (e.g. 'fleuron', not 'fleuron.png')",
      'invalid_input',
    );
  }
}

function requireSession(): WasmQuireSession {
  if (!session) {
    throw new Error('WASM session is not initialized');
  }
  return session;
}

function replayCustomAssetsIntoProject(s: WasmQuireSession): void {
  libraryCraftIds.clear();
  if (!s.has_project() || s.is_pdf()) return;
  for (const map of [
    registeredCustomAssets.initials,
    registeredCustomAssets.ornaments,
    registeredCustomAssets.pages,
  ]) {
    for (const [assetId, entry] of map.entries()) {
      try {
        if (s.ensure_custom_asset(assetId, entry.mime, entry.bytes)) {
          libraryCraftIds.add(assetId);
        }
      } catch {
        // Ignore invalid persisted entries rather than failing project load.
      }
    }
  }
}

function rebuildWorkerFonts(
  s: WasmQuireSession,
  userFonts: Array<{ id: string; bytes: Uint8Array }>,
): void {
  s.clear_fonts();
  registeredUserFonts.clear();
  registeredUserFontDigests.clear();
  for (const buf of cachedDefaultFonts) {
    s.add_font_bytes(buf);
  }
  for (const font of userFonts) {
    registerUserFontFile(s, font.id, font.bytes);
  }
}

async function handleCall(
  method: string,
  args: unknown[],
): Promise<{ value: unknown; transfer?: Transferable[] }> {
  if (method === 'init') {
    const origin = typeof self.location?.origin === 'string' ? self.location.origin : '';
    // Fetch default fonts in parallel with WASM streaming/compilation to cut mobile boot latency.
    const fontsPromise = Promise.all(
      DEFAULT_BROWSER_FONTS.map(async (fontPath) => {
        try {
          const resp = await fetch(`${origin}${fontPath}`);
          return resp.ok ? new Uint8Array(await resp.arrayBuffer()) : null;
        } catch {
          return null;
        }
      }),
    );
    await initWasmWithProgress();
    session = new WasmQuireSession();
    cachedDefaultFonts = [];
    for (const buf of await fontsPromise) {
      if (!buf) continue;
      cachedDefaultFonts.push(buf);
      session.add_font_bytes(buf);
    }
    return { value: { version: quire_version() } };
  }

  const s = requireSession();

  switch (method) {
    case 'hydrateBrowserAssets': {
      const [items, initialQuarantinedDigests] = args;
      if (initialQuarantinedDigests !== undefined) {
        applyQuarantinedDigests(s, initialQuarantinedDigests);
      }
      if (!Array.isArray(items)) {
        return { value: undefined };
      }
      for (const raw of items) {
        if (!raw || typeof raw !== 'object') continue;
        const item = raw as {
          category?: unknown;
          id?: unknown;
          mime?: unknown;
          bytes?: unknown;
        };
        if (
          typeof item.id !== 'string' ||
          item.id.trim().length === 0 ||
          typeof item.mime !== 'string'
        ) {
          continue;
        }
        const bytes =
          item.bytes instanceof Uint8Array
            ? item.bytes
            : item.bytes instanceof ArrayBuffer
              ? new Uint8Array(item.bytes)
              : null;
        if (!bytes || bytes.byteLength === 0) continue;
        try {
          if (item.category === 'fonts') {
            registerUserFontFile(s, item.id, bytes);
          } else if (
            item.category === 'initials' ||
            item.category === 'ornaments' ||
            item.category === 'pages'
          ) {
            s.validate_image_asset(item.mime, bytes);
            registeredCustomAssets[item.category].set(item.id, {
              mime: item.mime,
              bytes,
            });
          }
        } catch {
          // Ignore corrupt persisted entries.
        }
      }
      replayCustomAssetsIntoProject(s);
      return { value: undefined };
    }
    case 'closeProject': {
      libraryCraftIds.clear();
      s.close_project();
      return { value: undefined };
    }
    case 'importManuscript': {
      const [filename, bytes, structurePolicy] = args as [string, Uint8Array, string | undefined];
      const report = JSON.parse(
        s.import_source_named(
          filename,
          bytes,
          structurePolicy ? JSON.stringify(structurePolicy) : undefined,
        ),
      );
      replayCustomAssetsIntoProject(s);
      return { value: report };
    }
    case 'importManuscripts': {
      const [manifestJson, concatenatedBytes, options] = args as [string, Uint8Array, unknown];
      const report = JSON.parse(
        s.import_manuscripts(manifestJson, concatenatedBytes, JSON.stringify(options ?? {})),
      );
      replayCustomAssetsIntoProject(s);
      return { value: report };
    }
    case 'appendManuscript': {
      const [filename, bytes, options] = args as [string, Uint8Array, unknown];
      const report = JSON.parse(
        s.append_manuscript_named(filename, bytes, JSON.stringify(options ?? {})),
      );
      return { value: report };
    }
    case 'importPdf': {
      const [filename, bytes] = args as [string, Uint8Array];
      libraryCraftIds.clear();
      const report = JSON.parse(s.import_source_named(filename, bytes));
      return { value: report };
    }
    case 'inspectStructure': {
      const [offset = 0, limit = 200] = args as [number?, number?];
      return { value: JSON.parse(s.inspect_structure(offset, limit)) };
    }
    case 'getVolumeSettings': {
      const [volumeId] = args as [number];
      return { value: JSON.parse(s.get_volume_settings(volumeId)) };
    }
    case 'organizeLiteraryGroup': {
      const [kind, title, memberIds] = args as [string, string, number[]];
      return {
        value: s.organize_literary_group(JSON.stringify(kind), title, JSON.stringify(memberIds)),
      };
    }
    case 'ungroupLiterary': {
      const [containerId] = args as [number];
      return { value: s.ungroup_literary(containerId) };
    }
    case 'mergeLiteraryWithPrevious': {
      const [nodeId] = args as [number];
      return { value: JSON.parse(s.merge_literary_with_previous(nodeId)) };
    }
    case 'splitLiteraryAtHeading': {
      const [nodeId, blockIndex] = args as [number, number];
      return { value: JSON.parse(s.split_literary_at_heading(nodeId, blockIndex)) };
    }
    case 'updateNode': {
      const [nodeId, title, kind] = args as [number, string | undefined, string | undefined];
      s.update_node(
        nodeId,
        title ?? undefined,
        kind !== undefined ? JSON.stringify(kind) : undefined,
      );
      return { value: undefined };
    }
    case 'setPhysicalSplits': {
      const [specs, opts] = args as [
        unknown,
        { subtitlePattern?: string; expectedStateVersion?: number } | undefined,
      ];
      return {
        value: JSON.parse(
          s.set_physical_splits(
            JSON.stringify(specs),
            opts?.subtitlePattern || undefined,
            opts?.expectedStateVersion,
          ),
        ),
      };
    }
    case 'previewPhysicalSplits': {
      const [specs, opts] = args as [unknown, { subtitlePattern?: string } | undefined];
      return {
        value: JSON.parse(
          s.preview_physical_splits(JSON.stringify(specs), opts?.subtitlePattern || undefined),
        ),
      };
    }
    case 'autoSplitVolumes': {
      const [opts] = args as [
        {
          nodeIds?: number[];
          targetPages: number;
          titlePrefix?: string;
          subtitlePattern?: string;
          respectContainers: boolean;
          expectedStateVersion?: number;
        },
      ];
      return {
        value: JSON.parse(
          s.auto_split_volumes(
            opts.nodeIds && opts.nodeIds.length > 0 ? JSON.stringify(opts.nodeIds) : undefined,
            opts.targetPages,
            opts.titlePrefix || undefined,
            opts.subtitlePattern || undefined,
            opts.respectContainers,
            opts.expectedStateVersion,
          ),
        ),
      };
    }
    case 'previewAutoSplits': {
      const [opts] = args as [
        {
          nodeIds?: number[];
          targetPages: number;
          titlePrefix?: string;
          subtitlePattern?: string;
          respectContainers: boolean;
        },
      ];
      return {
        value: JSON.parse(
          s.preview_auto_splits(
            opts.nodeIds && opts.nodeIds.length > 0 ? JSON.stringify(opts.nodeIds) : undefined,
            opts.targetPages,
            opts.titlePrefix || undefined,
            opts.subtitlePattern || undefined,
            opts.respectContainers,
          ),
        ),
      };
    }
    case 'readChapter': {
      const [nodeId, offset = 0, limit = 80, format, includeInlines] = args as [
        number,
        number?,
        number?,
        string?,
        boolean?,
      ];
      return { value: JSON.parse(s.read_chapter(nodeId, offset, limit, format, includeInlines)) };
    }
    case 'editBlock': {
      const [nodeId, blockIndex, newText, format, align] = args as [
        number,
        number,
        string | undefined,
        string | undefined,
        string | undefined,
      ];
      return { value: JSON.parse(s.edit_block(nodeId, blockIndex, newText, format, align)) };
    }
    case 'deleteBlock': {
      const [nodeId, blockIndex] = args as [number, number];
      s.delete_block(nodeId, blockIndex);
      return { value: undefined };
    }
    case 'deleteBlocks': {
      const [nodeId, indices] = args as [number, number[]];
      return { value: s.delete_blocks(nodeId, JSON.stringify(indices)) };
    }
    case 'replaceText': {
      const [opts] = args as [ReplaceTextOptions];
      const extra =
        opts.wholeWord ||
        opts.samples ||
        opts.skip ||
        opts.only ||
        opts.expectedStateVersion !== undefined
          ? JSON.stringify({
              whole_word: Boolean(opts.wholeWord),
              samples: opts.samples,
              skip: opts.skip,
              only: opts.only,
              expected_state_version: opts.expectedStateVersion,
            })
          : undefined;
      return {
        value: JSON.parse(
          s.replace_text(
            scopeJson(opts.scopeNodeIds),
            opts.find,
            opts.replace,
            opts.caseSensitive,
            opts.dryRun,
            opts.includeTitles,
            extra,
          ),
        ),
      };
    }
    case 'applySmartTypography': {
      const [opts] = args as [SmartTypographyOptions];
      const extra =
        opts.rules ||
        opts.samples ||
        opts.skip ||
        opts.only ||
        opts.expectedStateVersion !== undefined
          ? JSON.stringify({
              rules: opts.rules,
              samples: opts.samples,
              skip: opts.skip,
              only: opts.only,
              expected_state_version: opts.expectedStateVersion,
            })
          : undefined;
      return {
        value: JSON.parse(s.apply_smart_typography(scopeJson(opts.scopeNodeIds), opts.dryRun, extra)),
      };
    }
    case 'undo': {
      return { value: JSON.parse(s.undo()) };
    }
    case 'redo': {
      return { value: JSON.parse(s.redo()) };
    }
    case 'inspectImages': {
      const [volumeId] = args as [number];
      return { value: JSON.parse(s.inspect_images(volumeId)) };
    }
    case 'configureImage': {
      const [assetId, patch] = args as [string, unknown];
      s.configure_image(assetId, JSON.stringify(patch));
      return { value: undefined };
    }
    case 'replaceBookAsset': {
      const [assetId, mime, bytes, volumeId] = args as [
        string,
        string,
        Uint8Array,
        number | undefined,
      ];
      return { value: JSON.parse(s.replace_book_asset(assetId, mime, bytes, volumeId ?? undefined)) };
    }
    case 'stageBookAssetBatchZip': {
      const [filename, bytes, volumeId] = args as [string, Uint8Array, number | undefined];
      return {
        value: JSON.parse(s.stage_book_asset_batch_zip(filename, bytes, volumeId ?? undefined)),
      };
    }
    case 'stageBookAssetBatchFiles': {
      const [manifest, packedBytes, volumeId] = args as [
        unknown[],
        Uint8Array,
        number | undefined,
      ];
      return {
        value: JSON.parse(
          s.stage_book_asset_batch_files(
            JSON.stringify(manifest),
            packedBytes,
            volumeId ?? undefined,
          ),
        ),
      };
    }
    case 'applyBookAssetBatch': {
      const [batchId, opts] = args as [
        string,
        { selectedAssetIds?: string[]; expectedStateVersion?: number } | undefined,
      ];
      return {
        value: JSON.parse(
          s.apply_book_asset_batch(
            batchId,
            opts?.selectedAssetIds ? JSON.stringify(opts.selectedAssetIds) : undefined,
            opts?.expectedStateVersion,
          ),
        ),
      };
    }
    case 'discardBookAssetBatch': {
      const [batchId] = args as [string | undefined];
      return { value: s.discard_book_asset_batch(batchId ?? undefined) };
    }
    case 'exportBookAssetsZip': {
      const zipBytes = s.export_book_assets_zip();
      return { value: zipBytes, transfer: [zipBytes.buffer] };
    }
    case 'setMemoryProfile': {
      const [profile] = args as [string];
      s.set_memory_profile(profile);
      return { value: undefined };
    }
    case 'setMaxCompilePagesOverride': {
      const [maxPages] = args as [number | null];
      s.set_max_compile_pages_override(maxPages === null ? undefined : maxPages);
      return { value: undefined };
    }
    case 'toggleNodeExcluded': {
      const [nodeId] = args as [number];
      return { value: s.toggle_node_excluded(nodeId) };
    }
    case 'getAssetBytes': {
      const [assetId, category] = args as [string, ('initials' | 'ornaments' | 'pages')?];
      if (s.has_project()) {
        try {
          const mime = s.get_asset_mime(assetId);
          const bytes = s.get_asset_bytes(assetId);
          return { value: { mime, bytes }, transfer: [bytes.buffer] };
        } catch {
          // Fall through to persistent browser craft assets (e.g. uploaded before project load).
        }
      }
      const entry =
        category === 'initials'
          ? registeredCustomAssets.initials.get(assetId)
          : category === 'ornaments'
            ? registeredCustomAssets.ornaments.get(assetId)
            : category === 'pages'
              ? registeredCustomAssets.pages.get(assetId)
              : (registeredCustomAssets.initials.get(assetId) ??
                registeredCustomAssets.ornaments.get(assetId) ??
                registeredCustomAssets.pages.get(assetId));
      if (!entry) {
        throw new QuireError(`Asset '${assetId}' not found`, 'asset_not_found');
      }
      const copy = new Uint8Array(entry.bytes);
      return { value: { mime: entry.mime, bytes: copy }, transfer: [copy.buffer] };
    }
    case 'setTypography': {
      const [volumeId, patch, opts] = args as [
        number,
        unknown,
        { expectedStateVersion?: number } | undefined,
      ];
      return {
        value: JSON.parse(
          s.set_typography(volumeId, JSON.stringify(patch), opts?.expectedStateVersion),
        ),
      };
    }
    case 'previewTypographyImpact': {
      const [volumeId, patch, opts] = args as [
        number,
        unknown,
        { expectedStateVersion?: number } | undefined,
      ];
      return {
        value: JSON.parse(
          s.preview_typography_impact(volumeId, JSON.stringify(patch), opts?.expectedStateVersion),
        ),
      };
    }
    case 'setImposition': {
      const [volumeId, patch] = args as [number, unknown];
      return { value: JSON.parse(s.set_imposition(volumeId, JSON.stringify(patch))) };
    }
    case 'previewImposition': {
      const [spec, query] = args as [unknown, unknown];
      return { value: JSON.parse(s.preview_imposition(JSON.stringify(spec), JSON.stringify(query))) };
    }
    case 'nudgeTrailingPages': {
      const [opts] = args as [
        {
          volumeId: number;
          maxLeadingDeltaPt: number;
          maxTrackingEm: number;
          dryRun: boolean;
          expectedStateVersion?: number;
        },
      ];
      return {
        value: JSON.parse(
          s.nudge_trailing_pages(
            opts.volumeId,
            opts.maxLeadingDeltaPt,
            opts.maxTrackingEm,
            opts.dryRun,
            opts.expectedStateVersion,
          ),
        ),
      };
    }
    case 'previewChapterSvg': {
      const [
        volumeId,
        nodeId,
        maxPages = 4,
        pageOffset = 0,
        allowUnassigned = false,
        pageKind,
        addedPageId,
      ] = args as [number, number | undefined, number?, number?, boolean?, string?, string?];
      return {
        value: JSON.parse(
          s.preview_chapter_svg_window(
            volumeId,
            nodeId,
            maxPages,
            pageOffset,
            allowUnassigned,
            pageKind,
            addedPageId,
          ),
        ),
      };
    }
    case 'compileBook': {
      const [volumeId] = args as [number];
      const diagnostics = JSON.parse(s.compile_book(volumeId));
      const pdfBytes = s.compiled_pdf(volumeId);
      return { value: { diagnostics, pdfBytes }, transfer: [pdfBytes.buffer] };
    }
    case 'getCompiledPdf': {
      const [volumeId] = args as [number];
      const pdfBytes = s.compiled_pdf(volumeId);
      return { value: pdfBytes, transfer: [pdfBytes.buffer] };
    }
    case 'imposePdf': {
      const [volumeId, signatureIndex] = args as [number, number | undefined];
      const meta = JSON.parse(
        signatureIndex !== undefined
          ? s.impose_volume_signature(volumeId, signatureIndex)
          : s.impose_volume(volumeId),
      ) as {
        output_pdf_pages: number;
        scale_factor: number;
        warnings: string[];
        structured_warnings?: unknown;
        plan: unknown;
      };
      const pdfBytes = s.last_imposed_pdf(volumeId);
      return {
        value: {
          pdfBytes,
          outputPdfPages: meta.output_pdf_pages,
          scaleFactor: meta.scale_factor,
          warnings: meta.warnings ?? [],
          structured_warnings: meta.structured_warnings,
          plan: meta.plan,
        },
        transfer: [pdfBytes.buffer],
      };
    }
    case 'calibrationSheetPdf': {
      const [volumeId] = args as [number | undefined];
      const pdfBytes = s.calibration_sheet_pdf(volumeId);
      return { value: pdfBytes, transfer: [pdfBytes.buffer] };
    }
    case 'exportAllSignaturesZip': {
      const [volumeId] = args as [number];
      const zipBytes = s.export_all_signatures_zip(volumeId);
      return { value: zipBytes, transfer: [zipBytes.buffer] };
    }
    case 'exportTestPrintPdf': {
      const [volumeId, nodeId, page, imposedSheet] = args as [
        number,
        number | undefined,
        number,
        boolean,
      ];
      const pdfBytes = s.export_test_print_pdf(volumeId, nodeId, page, imposedSheet);
      return { value: pdfBytes, transfer: [pdfBytes.buffer] };
    }
    case 'exportProjectArchive': {
      const bytes = s.export_project_archive();
      return { value: bytes, transfer: [bytes.buffer] };
    }
    case 'exportManuscript': {
      const [options] = args as [Record<string, unknown>];
      const result = s.export_manuscript(JSON.stringify(options ?? {})) as {
        bytes: Uint8Array;
        [key: string]: unknown;
      };
      return { value: result, transfer: [result.bytes.buffer] };
    }
    case 'exportPreset': {
      const [options] = args as [Record<string, unknown>];
      return { value: JSON.parse(s.export_preset(JSON.stringify(options ?? {}))) };
    }
    case 'applyPreset': {
      const [presetJson, options] = args as [string, Record<string, unknown>];
      return { value: JSON.parse(s.apply_preset(presetJson, JSON.stringify(options ?? {}))) };
    }
    case 'stageReplaceManuscript': {
      const [filename, bytes, options] = args as [string, Uint8Array, Record<string, unknown>];
      return {
        value: JSON.parse(
          s.stage_replace_manuscript(filename, bytes, JSON.stringify(options ?? {})),
        ),
      };
    }
    case 'applyReplaceManuscript': {
      const [applyArgs] = args as [Record<string, unknown>];
      return { value: JSON.parse(s.apply_replace_manuscript(JSON.stringify(applyArgs))) };
    }
    case 'discardReplaceManuscript': {
      const [stageId] = args as [string | undefined];
      return { value: s.discard_replace_manuscript(stageId ?? undefined) };
    }
    case 'loadProjectArchive': {
      const [bytes] = args as [Uint8Array];
      const report = JSON.parse(s.load_project_archive(bytes));
      replayCustomAssetsIntoProject(s);
      return { value: report };
    }
    case 'registerUserFont': {
      const [filename, bytes, overwrite = true] = args as [string, Uint8Array, boolean?];
      if (isZipUpload(filename, bytes)) {
        const extracted = extract_fonts_from_zip(bytes) as ExtractedFontsZip;
        const rawFonts = Array.isArray(extracted?.fonts) ? extracted.fonts : [];
        const skippedVariableCount =
          typeof extracted?.skipped_variable_count === 'number'
            ? extracted.skipped_variable_count
            : 0;
        if (rawFonts.length === 0) {
          throw new Error('No valid TTF/OTF/TTC font faces found in ZIP archive');
        }
        if (!overwrite) {
          const conflicts: string[] = [];
          for (const item of rawFonts) {
            if (findRegisteredFontName(item.filename)) {
              conflicts.push(item.filename);
            }
          }
          if (conflicts.length === 1) {
            // mirrors crates/quire-cli/src/assets/mod.rs
            throw new QuireError(
              `font '${conflicts[0]}' already exists in local library; pass overwrite: true or remove it first`,
              'asset_exists',
            );
          }
          if (conflicts.length > 1) {
            // mirrors crates/quire-cli/src/assets/mod.rs
            throw new QuireError(
              `fonts (${conflicts.join(', ')}) already exist in local library; pass overwrite: true or remove them first`,
              'asset_exists',
            );
          }
        }
        const added: Array<{ filename: string; bytes: Uint8Array }> = [];
        const replacedNames: string[] = [];
        const supersededDigests: string[] = [];
        let overwroteExisting = false;
        for (const item of rawFonts) {
          const rawBytes =
            item.bytes instanceof Uint8Array ? item.bytes : new Uint8Array(item.bytes);
          // Copy into a dedicated buffer so transferring back to the main thread never touches WASM memory.
          const owned = new Uint8Array(rawBytes);
          const existing = findRegisteredFontName(item.filename);
          const previousDigest = existing ? registeredUserFontDigests.get(existing) : undefined;
          const faces = registerUserFontFile(s, item.filename, owned);
          if (faces === null || faces > 0) {
            if (existing) {
              overwroteExisting = true;
              if (existing !== item.filename) {
                forgetRegisteredFont(existing);
                replacedNames.push(existing);
              }
              const nextDigest = registeredUserFontDigests.get(item.filename);
              if (previousDigest && previousDigest !== nextDigest) {
                supersededDigests.push(previousDigest);
              }
            }
            added.push({ filename: item.filename, bytes: owned });
          }
        }
        if (added.length === 0) {
          throw new Error('No valid TTF/OTF/TTC font faces found in ZIP archive');
        }
        return {
          value: {
            families: JSON.parse(s.font_families()) as string[],
            filenames: added.map((f) => f.filename),
            skippedVariableCount,
            extracted: added,
            replacedNames,
            overwroteExisting,
            supersededDigests,
          },
          transfer: added.map((f) => f.bytes.buffer),
        };
      }

      const existing = findRegisteredFontName(filename);
      if (!overwrite && existing) {
        // mirrors crates/quire-cli/src/assets/mod.rs
        throw new QuireError(
          `font '${existing}' already exists in local library; pass overwrite: true or remove it first`,
          'asset_exists',
        );
      }
      const previousDigest = existing ? registeredUserFontDigests.get(existing) : undefined;
      const faces = registerUserFontFile(s, filename, bytes);
      if (faces === 0) {
        throw new Error('No valid TTF/OTF/TTC font faces found in file');
      }
      const replacedNames: string[] = [];
      const overwroteExisting = existing !== undefined;
      if (existing && existing !== filename) {
        forgetRegisteredFont(existing);
        replacedNames.push(existing);
      }
      const nextDigest = registeredUserFontDigests.get(filename);
      return {
        value: {
          families: JSON.parse(s.font_families()) as string[],
          filenames: [filename],
          skippedVariableCount: 0,
          replacedNames,
          overwroteExisting,
          supersededDigests:
            previousDigest && previousDigest !== nextDigest ? [previousDigest] : [],
        },
      };
    }
    case 'rebuildUserFonts': {
      const [remainingFonts] = args as [Array<{ id: string; bytes: Uint8Array }>];
      rebuildWorkerFonts(s, remainingFonts);
      return { value: JSON.parse(s.font_families()) as string[] };
    }
    case 'setQuarantinedFontDigests': {
      // With `userFonts`, the library is rebuilt so a re-enabled font is handed to the core again.
      const [digests, userFonts] = args as [
        string[],
        Array<{ id: string; bytes: Uint8Array }> | undefined,
      ];
      applyQuarantinedDigests(s, digests);
      if (Array.isArray(userFonts)) {
        rebuildWorkerFonts(s, userFonts);
      }
      return { value: JSON.parse(s.font_families()) as string[] };
    }
    case 'ping': {
      return { value: true };
    }
    case 'activeUserFontRefs': {
      // Runs in worker FIFO order after every earlier message, so the refs match the state the
      // compile will see without holding the cross-tab quarantine state lock while queued.
      const [volumeId, extraFamilies] = args as [number | null, string[]];
      const refsJson = s.active_user_font_refs(
        volumeId ?? undefined,
        extraFamilies.length > 0 ? JSON.stringify(extraFamilies) : undefined,
      );
      return { value: JSON.parse(refsJson) as ActiveFontRef[] };
    }
    case 'setCompileFontOwnerInFlight': {
      const [stateJson, ownerId, refs] = args as [string, string, ActiveFontRef[]];
      return {
        value: {
          state_json: font_quarantine_set_owner_in_flight(stateJson, ownerId, JSON.stringify(refs)),
        },
      };
    }
    case 'finishCompileFontOwner': {
      const [stateJson, ownerId, clearOom] = args as [string, string, boolean];
      return { value: { state_json: font_quarantine_finish_owner(stateJson, ownerId, clearOom) } };
    }
    case 'promoteDeadFontOwners': {
      const [stateJson, liveOwners] = args as [string, string[]];
      return {
        value: JSON.parse(font_quarantine_promote_dead_owners(stateJson, JSON.stringify(liveOwners))),
      };
    }
    case 'recordOomFontOwners': {
      const [stateJson, ownerIds] = args as [string, string[]];
      return {
        value: JSON.parse(font_quarantine_record_oom(stateJson, JSON.stringify(ownerIds))),
      };
    }
    case 'reenableQuarantinedFont': {
      const [stateJson, query] = args as [string, string];
      return { value: JSON.parse(font_quarantine_reenable(stateJson, query)) };
    }
    case 'removeQuarantinedFontRecord': {
      const [stateJson, query] = args as [string, string];
      return { value: JSON.parse(font_quarantine_remove(stateJson, query)) };
    }
    case 'registerCraftAsset': {
      const [category, assetId, mime, bytes, overwrite = true] = args as [
        'initials' | 'ornaments' | 'pages',
        string,
        string,
        Uint8Array,
        boolean?,
      ];
      validateBrowserAssetId(assetId);
      for (const otherCat of CRAFT_CATEGORIES) {
        if (otherCat !== category) {
          const otherExisting = findRegisteredCraftAsset(otherCat, assetId);
          if (otherExisting) {
            // mirrors crates/quire-cli/src/assets/mod.rs
            throw new QuireError(
              `asset '${otherExisting}' already exists in ${otherCat}; craft asset IDs share one namespace across initials, ornaments, and pages. Remove it from ${otherCat} first`,
              'invalid_input',
            );
          }
        }
      }
      const existingInCat = findRegisteredCraftAsset(category, assetId);
      if (!overwrite && existingInCat) {
        // mirrors crates/quire-cli/src/assets/mod.rs
        throw new QuireError(
          `asset '${existingInCat}' already exists in ${category}; pass overwrite: true or remove it first`,
          'asset_exists',
        );
      }
      if (!overwrite && s.has_project() && !s.is_pdf() && s.has_custom_asset(assetId)) {
        // mirrors crates/quire-cli/src/assets/mod.rs
        throw new QuireError(
          `asset '${assetId}' already exists in the open book; pass overwrite: true or remove it first`,
          'asset_exists',
        );
      }
      // Validate image upfront even before a book is open (matches Native local_assets).
      s.validate_image_asset(mime, bytes);
      const replacedId = existingInCat && existingInCat !== assetId ? existingInCat : null;
      if (replacedId) {
        registeredCustomAssets[category].delete(replacedId);
        if (s.has_project() && !s.is_pdf() && libraryCraftIds.delete(replacedId)) {
          s.remove_custom_asset(replacedId);
        }
      }
      if (s.has_project() && !s.is_pdf()) {
        s.add_custom_asset(assetId, mime, bytes);
        libraryCraftIds.add(assetId);
      }
      registeredCustomAssets[category].set(assetId, { mime, bytes });
      return { value: replacedId };
    }
    case 'removeLocalAsset': {
      if (args[0] === 'fonts') {
        // Font files live in the client's library; the worker drops its records and any
        // archive-embedded font with a matching digest. The client rebuilds the library after.
        const [, fontId, extraDigests] = args as ['fonts', string, string[] | undefined];
        const key = normalizedAssetKey(fontId);
        const digests = new Set<string>(
          (extraDigests ?? []).map((d) => d.toLowerCase()),
        );
        if (SHA256_HEX_RE.test(fontId)) digests.add(fontId.toLowerCase());
        const removedNames: string[] = [];
        for (const [name, digest] of registeredUserFontDigests) {
          if (name === fontId || normalizedAssetKey(name) === key || digests.has(digest)) {
            removedNames.push(name);
          }
        }
        for (const name of removedNames) {
          const digest = registeredUserFontDigests.get(name);
          if (digest) digests.add(digest);
          forgetRegisteredFont(name);
        }
        let removedArchive = false;
        for (const digest of digests) {
          if (s.remove_archive_font_by_digest(digest)) removedArchive = true;
        }
        return {
          value: { removedNames, removedDigests: Array.from(digests), removedArchive },
        };
      }
      const [category, assetId] = args as ['initials' | 'ornaments' | 'pages', string];
      const existing = findRegisteredCraftAsset(category, assetId);
      const removedLocal = existing !== undefined && registeredCustomAssets[category].delete(existing);
      if (removedLocal && existing && s.has_project() && !s.is_pdf() && libraryCraftIds.delete(existing)) {
        s.remove_custom_asset(existing);
      }
      return { value: removedLocal ? existing : null };
    }
    case 'listLocalAssets': {
      // The library only, as native lists its asset folders: an asset embedded in the open book
      // but absent from the library is not listed, since Remove could never delete it.
      const initials = registeredCustomAssets.initials.keys();
      const ornaments = registeredCustomAssets.ornaments.keys();
      const pages = registeredCustomAssets.pages.keys();
      const fontFamilies: Record<string, string[]> = {};
      for (const [filename, families] of registeredUserFonts) {
        if (families) fontFamilies[filename] = families;
      }
      return {
        value: {
          fonts: Array.from(registeredUserFonts.keys()).sort(),
          initials: Array.from(initials).sort(),
          ornaments: Array.from(ornaments).sort(),
          pages: Array.from(pages).sort(),
          loaded_font_families: JSON.parse(s.font_families()),
          font_families: fontFamilies,
          font_digests: Object.fromEntries(registeredUserFontDigests),
        },
      };
    }
    case 'getTraces': {
      const [clear = false] = args as [boolean?];
      const traces = JSON.parse(s.get_traces());
      if (clear) s.clear_traces();
      return { value: traces };
    }
    default:
      throw new Error(`Unknown worker method: ${method}`);
  }
}

self.onmessage = async (event: MessageEvent<WorkerRequest>) => {
  const { id, method, args } = event.data;
  const g = globalThis as { __quireLastPanic?: string };
  g.__quireLastPanic = undefined;
  try {
    const { value, transfer } = await handleCall(method, args);
    const response: WorkerResponse = { id, ok: true, result: value };
    if (transfer && transfer.length > 0) {
      self.postMessage(response, transfer);
    } else {
      self.postMessage(response);
    }
  } catch (err) {
    const recordedPanic = g.__quireLastPanic;
    g.__quireLastPanic = undefined;
    const rawMsg =
      err instanceof Error
        ? err.name &&
          err.name !== 'Error' &&
          err.name !== 'QuireError' &&
          err.message &&
          !err.message.startsWith(err.name)
          ? `${err.name}: ${err.message}`
          : err.message || err.name
        : String(err);
    let message = rawMsg;
    let fatalCode: 'wasm_panic' | 'wasm_oom' | undefined;
    if (recordedPanic) {
      message = `WASM panic: ${recordedPanic}`;
      fatalCode = 'wasm_panic';
    } else if (/^(?:RuntimeError:\s*)?unreachable$/i.test(rawMsg.trim())) {
      // On wasm32, Rust's allocation failure handler aborts directly with an `unreachable` trap
      // without running the panic hook. No recorded panic + bare `unreachable` => real OOM.
      message = 'WASM out of memory (allocation aborted)';
      fatalCode = 'wasm_oom';
    }
    const rawCode =
      !fatalCode && err && typeof err === 'object'
        ? (err as { code?: unknown }).code
        : undefined;
    const errorCode =
      fatalCode ?? (typeof rawCode === 'string' && rawCode ? rawCode : undefined);
    const errorOversize =
      !fatalCode && err && typeof err === 'object'
        ? extractOversizeErrorDetails((err as { oversize?: unknown }).oversize)
        : undefined;
    const response: WorkerResponse = {
      id,
      ok: false,
      error: message,
      ...(errorCode ? { errorCode } : {}),
      ...(errorOversize ? { errorOversize } : {}),
    };
    self.postMessage(response);
  }
};
