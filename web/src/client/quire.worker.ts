/// <reference lib="webworker" />
import initWasm, {
  WasmQuireSession,
  check_font_conflicts,
  extract_fonts_from_zip,
  find_colliding_asset_name,
  font_bytes_digest,
  font_quarantine_finish_owner,
  font_quarantine_promote_dead_owners,
  font_quarantine_record_oom,
  font_quarantine_reenable,
  font_quarantine_remove,
  font_quarantine_set_owner_in_flight,
  font_upload_name,
  initial_asset_letters,
  inspect_font_families,
  normalized_asset_key,
  quire_version,
  shelf_cover_png,
  validate_font_upload,
} from '../wasm-pkg/quire_wasm.js';
import {
  parseErrorDetail,
  QuireError,
  type ActiveFontRef,
  type CraftRegisterResult,
  type PrintExport,
  type QuireErrorDetail,
  type StructureReport,
} from './types';
import type { CoreCommand } from './generated/core';
import { createBrowserDraftStore } from './draftStore';

interface ExtractedFontEntry {
  filename: string;
  bytes: Uint8Array | number[];
}

interface ExtractedFontsZip {
  fonts: ExtractedFontEntry[];
  skipped_variable_count?: number;
  skipped_corrupt_count?: number;
  skipped_corrupt_names?: string[];
}

interface CraftUploadSessionExt {
  prepare_craft_upload?: (
    category: string,
    assetId: string,
    mime: string,
    bytes: Uint8Array,
    overwrite: boolean,
    storedJson: string,
  ) => string;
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
  errorDetail?: QuireErrorDetail;
}

const DEFAULT_BROWSER_FONTS = [
  '/fonts/LiberationSerif-Regular.ttf',
  '/fonts/LiberationSerif-Italic.ttf',
  '/fonts/LiberationSerif-Bold.ttf',
  '/fonts/LiberationSerif-BoldItalic.ttf',
];

const WASM_BINARY_URL = new URL('../wasm-pkg/quire_wasm_bg.wasm', import.meta.url);

function isWasmResponse(resp: Response): boolean {
  return (resp.headers.get('content-type') ?? '').toLowerCase().includes('application/wasm');
}

function responseContentLength(resp: Response): number {
  const contentLength = Number(resp.headers.get('content-length') ?? 0);
  return Number.isFinite(contentLength) && contentLength > 0 ? contentLength : 0;
}

async function evictCachedWasm(): Promise<void> {
  if (typeof self.caches === 'undefined') return;
  try {
    const names = await self.caches.keys();
    await Promise.all(
      names.map(async (name) => {
        try {
          const cache = await self.caches.open(name);
          await cache.delete(WASM_BINARY_URL.href);
        } catch {
          // Best-effort cache eviction.
        }
      }),
    );
  } catch {
    // Ignore Cache Storage unavailability.
  }
}

async function instantiateStreamingResponse(resp: Response): Promise<void> {
  const total = responseContentLength(resp);
  self.postMessage({
    type: 'boot-progress',
    loaded: total,
    total,
    phase: 'compiling',
  });
  await initWasm({ module_or_path: resp });
}

/**
 * Streams the WASM binary directly into `WebAssembly.instantiateStreaming` using an unmodified
 * Cache Storage or network `Response` (never teeing or cloning the stream) so Blink's zero-copy
 * streaming compiler and V8's persistent compiled-code cache stay active. If a cached or initial
 * response has an invalid MIME type or fails compilation, evicts Cache Storage and retries once
 * bypassing HTTP cache before falling back to ArrayBuffer compilation.
 */
async function initWasmWithProgress(): Promise<void> {
  if (typeof self.caches !== 'undefined') {
    const cached = await self.caches.match(WASM_BINARY_URL.href).catch(() => undefined);
    if (cached) {
      if (cached.ok && isWasmResponse(cached)) {
        try {
          await instantiateStreamingResponse(cached);
          return;
        } catch {
          await evictCachedWasm();
        }
      } else {
        await evictCachedWasm();
      }
    }
  }

  self.postMessage({
    type: 'boot-progress',
    loaded: 0,
    total: 0,
    phase: 'downloading',
  });
  try {
    const resp = await fetch(WASM_BINARY_URL);
    if (resp.ok && isWasmResponse(resp)) {
      await instantiateStreamingResponse(resp);
      return;
    }
  } catch {
    // Fall through to cache eviction and reload retry below.
  }

  await evictCachedWasm();
  const fresh = await fetch(WASM_BINARY_URL, { cache: 'reload' });
  if (!fresh.ok) {
    throw new Error(`Failed to fetch WASM binary (HTTP ${fresh.status})`);
  }
  const total = responseContentLength(fresh);
  self.postMessage({
    type: 'boot-progress',
    loaded: total,
    total,
    phase: 'compiling',
  });
  if (isWasmResponse(fresh)) {
    await initWasm({ module_or_path: fresh });
    return;
  }
  await initWasm({ module_or_path: await fresh.arrayBuffer() });
}

let session: WasmQuireSession | null = null;

function execute(s: WasmQuireSession, cmd: CoreCommand): unknown {
  return JSON.parse(s.execute_command(JSON.stringify(cmd)));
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
 * The name the core upload rule gives each registered font file, keyed like
 * `registeredUserFonts`. A font stored by an earlier version keeps its raw name; a new upload
 * collides with it under this name.
 */
const registeredUserFontUploadNames = new Map<string, string>();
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
    recordUploadName(name, bytes);
    return null;
  }
  const faces = s.add_user_font_bytes(name, bytes);
  if (faces > 0) {
    registeredUserFonts.set(name, parseFontFamilies(bytes));
    registeredUserFontDigests.set(name, digest);
    recordUploadName(name, bytes);
  }
  return faces;
}

function recordUploadName(name: string, bytes: Uint8Array): void {
  try {
    registeredUserFontUploadNames.set(name, font_upload_name(name, bytes));
  } catch {
    registeredUserFontUploadNames.delete(name);
  }
}

function forgetRegisteredFont(name: string): void {
  registeredUserFonts.delete(name);
  registeredUserFontDigests.delete(name);
  registeredUserFontUploadNames.delete(name);
}

function findRegisteredFontName(filename: string): string | undefined {
  const names = Array.from(registeredUserFonts.keys());
  const found = find_colliding_asset_name(names, filename);
  if (found !== undefined) return found;
  const uploadNames = names.map((name) => registeredUserFontUploadNames.get(name) ?? name);
  const ruled = find_colliding_asset_name(uploadNames, filename);
  return ruled === undefined ? undefined : names[uploadNames.indexOf(ruled)];
}

function findRegisteredCraftAsset(
  category: 'initials' | 'ornaments' | 'pages',
  assetId: string,
): string | undefined {
  return find_colliding_asset_name(Array.from(registeredCustomAssets[category].keys()), assetId);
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
interface RegisteredCraftAsset {
  mime: string;
  bytes: Uint8Array;
  /** Retain legacy originals for download, removal and name conflicts only. */
  blocked?: boolean;
}

const CRAFT_CATEGORIES = ['initials', 'ornaments', 'pages'] as const;
const registeredCustomAssets: Record<
  (typeof CRAFT_CATEGORIES)[number],
  Map<string, RegisteredCraftAsset>
> = {
  initials: new Map(),
  ornaments: new Map(),
  pages: new Map(),
};
/** Craft asset IDs injected from browser storage into the current session (never archive-embedded). */
const libraryCraftIds = new Set<string>();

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
      if (entry.blocked) continue;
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

function finishProjectOpen(s: WasmQuireSession, report: StructureReport) {
  replayCustomAssetsIntoProject(s);
  // Replaying library assets can advance the session beyond the imported report.
  report.state_version = Number(s.state_version());
  return { value: report };
}

function rebuildWorkerFonts(
  s: WasmQuireSession,
  userFonts: Array<{ id: string; bytes: Uint8Array }>,
): void {
  s.clear_fonts();
  registeredUserFonts.clear();
  registeredUserFontDigests.clear();
  registeredUserFontUploadNames.clear();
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
        if (item.category === 'fonts') {
          try {
            registerUserFontFile(s, item.id, bytes);
          } catch {
            // Ignore corrupt persisted fonts.
          }
        } else if (
          item.category === 'initials' ||
          item.category === 'ornaments' ||
          item.category === 'pages'
        ) {
          let blocked = false;
          try {
            s.validate_image_asset(item.mime, bytes);
          } catch (err) {
            const detail = parseErrorDetail((err as { structured?: unknown } | null)?.structured);
            if (detail.reason !== 'image_pixel_limit') continue;
            blocked = true;
          }
          registeredCustomAssets[item.category].set(item.id, { mime: item.mime, bytes, blocked });
        }
      }
      replayCustomAssetsIntoProject(s);
      return { value: undefined };
    }
    case 'command': {
      const [cmd] = args as [CoreCommand];
      return { value: execute(s, cmd) };
    }
    case 'closeProject': {
      libraryCraftIds.clear();
      execute(s, 'close_project');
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
      return finishProjectOpen(s, report);
    }
    case 'importManuscripts': {
      const [manifestJson, concatenatedBytes, options] = args as [string, Uint8Array, unknown];
      const report = JSON.parse(
        s.import_manuscripts(manifestJson, concatenatedBytes, JSON.stringify(options ?? {})),
      );
      return finishProjectOpen(s, report);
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
    case 'exportBookAssetsZip': {
      const zipBytes = s.export_book_assets_zip();
      return { value: zipBytes, transfer: [zipBytes.buffer] };
    }
    case 'getAssetPreview':
    case 'getAssetBytes': {
      const [assetId, category] = args as [string, ('initials' | 'ornaments' | 'pages')?];
      if (s.has_project()) {
        try {
          const mime = s.get_asset_mime(assetId);
          const bytes = s.get_asset_bytes(assetId, method === 'getAssetPreview');
          if (!bytes) return { value: null };
          return { value: { mime, bytes }, transfer: [bytes.buffer] };
        } catch (err) {
          if (!(err instanceof Error && 'code' in err && err.code === 'asset_not_found')) throw err;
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
        if (method === 'getAssetPreview') return { value: null };
        throw new QuireError(`Asset '${assetId}' not found`, 'asset_not_found');
      }
      if (method === 'getAssetPreview' && entry.blocked) return { value: null };
      const copy = new Uint8Array(entry.bytes);
      return { value: { mime: entry.mime, bytes: copy }, transfer: [copy.buffer] };
    }
    case 'compileBook': {
      const [volumeId, fetchPdf = true] = args as [number, boolean?];
      const diagnostics = execute(s, { compile_book: { volume_id: volumeId } });
      if (!fetchPdf) {
        return { value: { diagnostics, pdfBytes: null } };
      }
      const pdfBytes = s.compiled_pdf(volumeId);
      return { value: { diagnostics, pdfBytes }, transfer: [pdfBytes.buffer] };
    }
    case 'getCompiledPdf': {
      const [volumeId] = args as [number];
      if (!s.has_project()) {
        throw new QuireError('No project is currently loaded', 'no_project');
      }
      const pdfBytes = s.compiled_pdf(volumeId);
      return { value: pdfBytes, transfer: [pdfBytes.buffer] };
    }
    case 'imposePdf': {
      const [volumeId, signatureIndex] = args as [number, number | undefined];
      const meta = execute(s, {
        impose_pdf: {
          volume_id: volumeId,
          signature_index: signatureIndex,
          all_signatures_zip: false,
        },
      }) as {
        output_pdf_pages: number;
        scale_factor: number;
        warnings: string[];
        structured_warnings?: unknown;
        plan: unknown;
      };
      const pdfBytes = s.last_imposed_pdf();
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
      const result: PrintExport = s.export_all_signatures_zip(volumeId);
      return { value: result, transfer: [result.bytes.buffer] };
    }
    case 'exportTestPrintPdf': {
      const [volumeId, nodeId, page, imposedSheet] = args as [
        number,
        number | undefined,
        number,
        boolean,
      ];
      const result: PrintExport = s.export_test_print_pdf(volumeId, nodeId, page, imposedSheet);
      return { value: result, transfer: [result.bytes.buffer] };
    }
    case 'getBookshelfCover': {
      // Read IndexedDB inside the worker so archive bytes never cross the UI thread.
      const [projectId] = args as [string];
      const draft = await createBrowserDraftStore().read(projectId);
      const png = draft.kind === 'ok' ? shelf_cover_png(draft.bytes) : null;
      return png ? { value: png, transfer: [png.buffer] } : { value: null };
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
    case 'stageReplaceManuscript': {
      const [filename, bytes, options] = args as [string, Uint8Array, Record<string, unknown>];
      return {
        value: JSON.parse(
          s.stage_replace_manuscript(filename, bytes, JSON.stringify(options ?? {})),
        ),
      };
    }
    case 'loadProjectArchive': {
      const [bytes] = args as [Uint8Array];
      const report = JSON.parse(s.load_project_archive(bytes));
      return finishProjectOpen(s, report);
    }
    case 'archiveFontKey':
      return { value: s.archive_font_key() };
    case 'registerUserFont': {
      const previousFontKey = s.archive_font_key();
      const [filename, bytes, overwrite = true] = args as [string, Uint8Array, boolean?];
      if (isZipUpload(filename, bytes)) {
        // The core validated every extracted font and named it by the upload rule, so conflicts
        // are all that is left to check.
        const extracted = extract_fonts_from_zip(bytes) as ExtractedFontsZip;
        const rawFonts = Array.isArray(extracted?.fonts) ? extracted.fonts : [];
        const skippedVariableCount =
          typeof extracted?.skipped_variable_count === 'number'
            ? extracted.skipped_variable_count
            : 0;
        const skippedCorruptCount =
          typeof extracted?.skipped_corrupt_count === 'number'
            ? extracted.skipped_corrupt_count
            : 0;
        const skippedCorruptNames = Array.isArray(extracted?.skipped_corrupt_names)
          ? extracted.skipped_corrupt_names.filter((n): n is string => typeof n === 'string')
          : [];
        check_font_conflicts(
          rawFonts.flatMap((item) => findRegisteredFontName(item.filename) ?? []),
          overwrite,
        );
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
        return {
          value: {
            families: JSON.parse(s.font_families()) as string[],
            filenames: added.map((f) => f.filename),
            previousFontKey,
            skippedVariableCount,
            skippedCorruptCount,
            skippedCorruptNames,
            extracted: added,
            replacedNames,
            overwroteExisting,
            supersededDigests,
          },
          transfer: added.map((f) => f.bytes.buffer),
        };
      }

      const storedName = font_upload_name(filename, bytes);
      // Quarantined bytes crashed a compile once; never parse them again (`DA-11`).
      if (!quarantinedDigests.has(font_bytes_digest(bytes))) validate_font_upload(bytes);
      const existing = findRegisteredFontName(storedName);
      check_font_conflicts(existing ? [existing] : [], overwrite);
      const previousDigest = existing ? registeredUserFontDigests.get(existing) : undefined;
      registerUserFontFile(s, storedName, bytes);
      const replacedNames: string[] = [];
      const overwroteExisting = existing !== undefined;
      if (existing && existing !== storedName) {
        forgetRegisteredFont(existing);
        replacedNames.push(existing);
      }
      const nextDigest = registeredUserFontDigests.get(storedName);
      return {
        value: {
          families: JSON.parse(s.font_families()) as string[],
          filenames: [storedName],
          previousFontKey,
          skippedVariableCount: 0,
          skippedCorruptCount: 0,
          skippedCorruptNames: [],
          replacedNames,
          overwroteExisting,
          supersededDigests:
            previousDigest && previousDigest !== nextDigest ? [previousDigest] : [],
        },
      };
    }
    case 'normalizeFontFilename': {
      const [filename, headerBytes] = args as [string, Uint8Array | undefined];
      return { value: font_upload_name(filename, headerBytes ?? new Uint8Array(0)) };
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
      const result = JSON.parse(font_quarantine_reenable(stateJson, query));
      return { value: { ...result, previousFontKey: s.archive_font_key() } };
    }
    case 'removeQuarantinedFontRecord': {
      const [stateJson, query] = args as [string, string];
      return { value: JSON.parse(font_quarantine_remove(stateJson, query)) };
    }
    case 'registerCraftAsset': {
      const [category, assetId, mimeHint, bytes, overwrite = true] = args as [
        'initials' | 'ornaments' | 'pages',
        string,
        string,
        Uint8Array,
        boolean?,
      ];
      const stored = Object.fromEntries(
        CRAFT_CATEGORIES.map((c) => [c, Array.from(registeredCustomAssets[c].keys())]),
      );
      const storedJson = JSON.stringify(stored);
      const ext = s as unknown as CraftUploadSessionExt;
      let replacedId: string | null;
      let sniffedMime = mimeHint;
      let projectChanged: boolean | undefined;
      if (typeof ext.prepare_craft_upload === 'function') {
        const prepared = JSON.parse(
          ext.prepare_craft_upload(category, assetId, mimeHint, bytes, overwrite, storedJson),
        ) as CraftRegisterResult & { replaced_id?: string | null; mime?: string };
        replacedId = prepared.replaced_id ?? null;
        projectChanged = prepared.project_changed;
        if (typeof prepared.mime === 'string' && prepared.mime.length > 0) {
          sniffedMime = prepared.mime;
        }
      } else {
        replacedId =
          s.check_craft_upload(category, assetId, mimeHint, bytes, overwrite, storedJson) ?? null;
      }
      const existingEntry =
        replacedId && replacedId !== assetId && libraryCraftIds.has(replacedId)
          ? registeredCustomAssets[category].get(replacedId)
          : undefined;
      if (s.has_project() && !s.is_pdf()) {
        if (replacedId && existingEntry) {
          s.remove_custom_asset(replacedId);
          try {
            s.add_custom_asset(assetId, sniffedMime, bytes);
            libraryCraftIds.delete(replacedId);
            libraryCraftIds.add(assetId);
          } catch (err) {
            if (!s.is_pdf()) s.add_custom_asset(replacedId, existingEntry.mime, existingEntry.bytes);
            throw err;
          }
        } else if (!s.is_pdf()) {
          s.add_custom_asset(assetId, sniffedMime, bytes);
          libraryCraftIds.add(assetId);
        }
      }
      if (replacedId && replacedId !== assetId) {
        registeredCustomAssets[category].delete(replacedId);
      }
      registeredCustomAssets[category].set(assetId, { mime: sniffedMime, bytes });
      return { value: { replacedId, mime: sniffedMime, project_changed: projectChanged } };
    }
    case 'removeLocalAsset': {
      if (args[0] === 'fonts') {
        const previousFontKey = s.archive_font_key();
        // Font files live in the client's library; the worker drops its records and any
        // archive-embedded font with a matching digest, and names the client's stored files
        // (`storedNames`) that collide with a removed name or an `aliasNames` entry. The client
        // deletes those and rebuilds the library after.
        const [, fontId, extraDigests, aliasNames, storedNames] = args as [
          'fonts',
          string,
          string[] | undefined,
          string[] | undefined,
          string[] | undefined,
        ];
        const key = normalized_asset_key(fontId);
        const digests = new Set<string>((extraDigests ?? []).map((d) => d.toLowerCase()));
        if (SHA256_HEX_RE.test(fontId)) digests.add(fontId.toLowerCase());
        const removedNames: string[] = [];
        for (const [name, digest] of registeredUserFontDigests) {
          if (name === fontId || normalized_asset_key(name) === key || digests.has(digest)) {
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
        const targets = new Set(
          [fontId, ...removedNames, ...(aliasNames ?? [])].map(normalized_asset_key),
        );
        const matchedStored = (storedNames ?? []).filter(
          (name) => name === fontId || targets.has(normalized_asset_key(name)),
        );
        return {
          value: {
            previousFontKey,
            removedNames,
            removedDigests: Array.from(digests),
            removedArchive,
            matchedStored,
          },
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
    case 'identifyInitials':
      return { value: JSON.parse(initial_asset_letters(args[0] as string[])) };
    case 'listLocalAssets': {
      // The library only, as native lists its asset folders: an asset embedded in the open book
      // but absent from the library is not listed, since Remove could never delete it.
      const initials = Array.from(registeredCustomAssets.initials.keys()).sort();
      const ornaments = registeredCustomAssets.ornaments.keys();
      const pages = registeredCustomAssets.pages.keys();
      const fontFamilies: Record<string, string[]> = {};
      for (const [filename, families] of registeredUserFonts) {
        if (families) fontFamilies[filename] = families;
      }
      return {
        value: {
          fonts: Array.from(registeredUserFonts.keys()).sort(),
          initials,
          initial_letters: JSON.parse(initial_asset_letters(initials)),
          ornaments: Array.from(ornaments).sort(),
          pages: Array.from(pages).sort(),
          loaded_font_families: JSON.parse(s.font_families()),
          font_families: fontFamilies,
          font_digests: Object.fromEntries(registeredUserFontDigests),
        },
      };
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
      !fatalCode && err && typeof err === 'object' ? (err as { code?: unknown }).code : undefined;
    const errorCode = fatalCode ?? (typeof rawCode === 'string' && rawCode ? rawCode : undefined);
    const errorDetail = fatalCode
      ? undefined
      : err instanceof QuireError
        ? err.detail
        : parseErrorDetail((err as { structured?: unknown } | null)?.structured);
    const response: WorkerResponse = {
      id,
      ok: false,
      error: message,
      ...(errorCode ? { errorCode } : {}),
      ...(errorDetail ? { errorDetail } : {}),
    };
    self.postMessage(response);
  }
};
