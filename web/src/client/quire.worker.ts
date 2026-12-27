/// <reference lib="webworker" />
import initWasm, {
  WasmQuireSession,
  canonical_dictionary_id,
  contract_import_bounds_json,
  find_colliding_asset_name,
  font_bytes_digest,
  font_mime_for_name,
  font_quarantine_finish_owner,
  font_quarantine_promote_dead_owners,
  font_quarantine_record_oom,
  font_quarantine_reenable,
  font_quarantine_remove,
  font_quarantine_set_owner_in_flight,
  font_upload_name,
  font_upload_targets,
  initial_asset_letters,
  inspect_font_families,
  is_font_zip_upload,
  ornament_upload_id,
  normalized_asset_key,
  quire_version,
  shelf_cover_png,
  validate_font_upload,
} from '../wasm-pkg/quire_wasm.js';
import {
  parseErrorDetail,
  QuireError,
  type AcceptWordsArgs,
  type DictionaryArchiveInput,
  type DictionaryPairInput,
  type ListWordOccurrencesArgs,
  type WordReviewOptions,
  type ActiveFontRef,
  type CraftRegisterResult,
  type PrintExport,
  type QuarantinedFontEntry,
  type QuireErrorDetail,
  type StructureReport,
} from './types';
import type { CoreCommand, FontQuarantineState, FontRemovalTargets } from './generated/core';
import type { StoredBrowserDictionary } from './browserDictionaryStore';
import { createBrowserDraftStore } from './draftStore';
import {
  BrowserAssetConflict,
  replaceBrowserAssets,
  type BrowserAssetCategory,
  type StoredAssetIdentity,
  type StoredBrowserAsset,
  type UnsavedArtwork,
} from './browserAssetStore';

interface ExtractedFontEntry {
  filename: string;
  bytes: Uint8Array;
  replaced?: string;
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
let activeDictionaryId: string | null = null;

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
// Bound review stamps to files actually held here. A decision about one
// alias cannot expire the other approved targets in a mixed selection.
const fontProtectionChanged = new Map<string, number>();

function checkFontReview(reviewed: number | undefined, names: Array<string | null | undefined>) {
  if (reviewed !== undefined && (!names.some(Boolean) ||
      names.some((name) => name && (fontProtectionChanged.get(name) ?? 0) > reviewed))) {
    throw new QuireError('Font library state changed', 'font_library_changed');
  }
}
// A session-only replacement may have changed both the name and the bytes. Retain the
// last committed identity under the live name until a later write succeeds.
const storedFonts = new Map<string, StoredAssetIdentity>();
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
function registerUserFontFile(
  s: WasmQuireSession,
  name: string,
  bytes: Uint8Array,
  digest = font_bytes_digest(bytes),
): number | null {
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
  fontProtectionChanged.delete(name);
  registeredUserFonts.delete(name);
  registeredUserFontDigests.delete(name);
  registeredUserFontUploadNames.delete(name);
}

// The same SHA-256 helper identifies the last committed bytes for fonts and artwork.
// A session-only rename may still have its old identity on disk.
async function persistLibraryChange(
  category: BrowserAssetCategory,
  uploads: readonly Pick<StoredBrowserAsset, 'id' | 'mime' | 'bytes'>[],
  removed: readonly string[],
  purgedDigests: readonly string[] = [],
): Promise<boolean> {
  const previous = (id: string) => category === 'fonts'
    ? storedFonts.get(id)
    : registeredCustomAssets[category].get(id)?.stored;
  const keys = new Set(uploads.map(({ id }) => normalized_asset_key(id)));
  if (category === 'fonts') {
    for (const name of removed) keys.add(normalized_asset_key(name));
  }
  const expected = new Map<string, string>();
  const deletes = new Set(removed);
  for (const name of [...removed, ...uploads.map(({ id }) => id)]) {
    const prior = previous(name);
    if (!prior) continue;
    expected.set(prior.id, prior.digest);
    if (prior.id !== name) deletes.add(prior.id);
  }
  const reviewed = new Set(purgedDigests);
  if (category === 'fonts' && uploads.length) {
    for (const digest of expected.values()) {
      if (quarantinedDigests.has(digest)) reviewed.add(digest);
    }
  }
  try {
    return await replaceBrowserAssets(category, uploads, Array.from(deletes), {
      conflictsWithBytes: reviewed.size ? (id, bytes) => {
        const digest = font_bytes_digest(bytes);
        return reviewed.has(digest) &&
          (purgedDigests.includes(digest) || registeredUserFontDigests.get(id) !== digest);
      } : undefined,
      matches: (id, bytes) => {
        const digest = bytes && font_bytes_digest(bytes);
        // A session-only replacement can still have different bytes on disk.
        // A purge must match both the saved identity and the selected content.
        return expected.get(id) === digest && (
          !digest || uploads.length > 0 || !purgedDigests.length || purgedDigests.includes(digest)
        );
      },
      conflictsWithName: (id, other) =>
        (category === 'fonts') === (other === 'fonts') &&
        (other !== category || !previous(id)) &&
        keys.has(normalized_asset_key(id)),
    });
  } catch (err) {
    if (err instanceof BrowserAssetConflict) {
      const code = category === 'fonts' ? 'font_library_changed' : 'asset_library_changed';
      throw new QuireError('Saved assets do not match the reviewed library', code);
    }
    throw err;
  }
}

async function deleteStoredFonts(names: readonly string[], digests: readonly string[]): Promise<void> {
  const persisted = await persistLibraryChange('fonts', [], names, digests);
  if (!persisted && (digests.length || names.some((name) => storedFonts.has(name)))) {
    throw new QuireError('Could not remove fonts from browser storage', 'io_error');
  }
  for (const name of names) {
    storedFonts.delete(name);
    forgetRegisteredFont(name);
  }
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

interface RegisteredCraftAsset {
  mime: string;
  bytes: Uint8Array;
  stored?: StoredAssetIdentity;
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

type LibraryFont = { id: string; bytes: Uint8Array };

function checkLift(s: WasmQuireSession, digest: string, files: LibraryFont[]) {
  const aliases = files.filter(({ id }) => registeredUserFontDigests.get(id) === digest);
  s.check_font_reenable_capacity(
    digest,
    aliases.map((file) => file.id),
    aliases[0]?.bytes ?? new Uint8Array(),
  );
  return aliases;
}

/** New blocks apply first. Each missed approval must fit with every alias,
 * the book's embedded copies and any earlier approvals in the same catch-up. */
function reconcileFontQuarantine(
  s: WasmQuireSession,
  raw: string,
  previous: string,
  files: LibraryFont[],
  revision: number,
) {
  const before = s.archive_font_key();
  const { blocked, lifted, purged } = JSON.parse(s.stage_font_quarantine(raw, previous, Array.from(registeredUserFontDigests.values()))) as {
    blocked: string[]; lifted: string[]; purged: string[];
  };
  const retired = new Set(purged);
  const removed: string[] = [];
  const remaining = files.filter(({ id, bytes }) => {
    if (!retired.has(registeredUserFontDigests.get(id) ?? font_bytes_digest(bytes))) return true;
    storedFonts.delete(id);
    fontProtectionChanged.delete(id);
    removed.push(id);
    return false;
  });
  const after = new Set(blocked);
  for (const { id } of remaining) {
    const digest = registeredUserFontDigests.get(id);
    if (digest && quarantinedDigests.has(digest) !== after.has(digest)) {
      fontProtectionChanged.set(id, revision);
    }
  }
  const staged = new Set([...blocked, ...lifted]);
  const changed = staged.size !== quarantinedDigests.size ||
    Array.from(staged).some((d) => !quarantinedDigests.has(d));
  if (changed || removed.length) {
    applyQuarantinedDigests(s, Array.from(staged));
    rebuildWorkerFonts(s, remaining);
  }
  for (const digest of lifted) {
    const aliases = checkLift(s, digest, remaining);
    staged.delete(digest);
    applyQuarantinedDigests(s, Array.from(staged));
    for (const file of aliases) registerUserFontFile(s, file.id, file.bytes, digest);
  }
  return {
    removed,
    blocked,
    families: JSON.parse(s.font_families()) as string[],
    bookChanged: before !== s.archive_font_key(),
  };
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
    activeDictionaryId = null;
    cachedDefaultFonts = [];
    for (const buf of await fontsPromise) {
      if (!buf) continue;
      cachedDefaultFonts.push(buf);
      session.add_font_bytes(buf);
    }
    return {
      value: {
        version: quire_version(),
        importBounds: JSON.parse(contract_import_bounds_json()),
      },
    };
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
      // A quota-failed upload stays authoritative in this tab across worker restarts.
      // Preserve its prior identity even if a peer changed the spelling in storage.
      const pendingArtwork = new Set<string>();
      for (const item of items) {
        if (item?.sessionOnly && item.category !== 'fonts' && typeof item.id === 'string') {
          pendingArtwork.add(normalized_asset_key(item.id));
        }
      }
      for (const raw of items) {
        if (!raw || typeof raw !== 'object') continue;
        const item = raw as {
          category?: unknown;
          id?: unknown;
          mime?: unknown;
          bytes?: unknown;
          sessionOnly?: boolean;
          prior?: StoredAssetIdentity;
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
          const digest = font_bytes_digest(bytes);
          if (item.prior) storedFonts.set(item.id, item.prior);
          else if (!item.sessionOnly) storedFonts.set(item.id, { id: item.id, digest });
          try {
            registerUserFontFile(s, item.id, bytes, digest);
          } catch {
            // Ignore corrupt persisted fonts.
          }
        } else if (
          item.category === 'initials' ||
          item.category === 'ornaments' ||
          item.category === 'pages'
        ) {
          if (!item.sessionOnly && pendingArtwork.size && pendingArtwork.has(normalized_asset_key(item.id))) {
            continue;
          }
          let blocked = false;
          try {
            s.validate_image_asset(item.mime, bytes);
          } catch (err) {
            const detail = parseErrorDetail((err as { structured?: unknown } | null)?.structured);
            if (detail.reason !== 'image_pixel_limit') continue;
            blocked = true;
          }
          const stored = item.sessionOnly ? item.prior : { id: item.id, digest: font_bytes_digest(bytes) };
          registeredCustomAssets[item.category].set(item.id, { mime: item.mime, bytes, blocked, stored });
        }
      }
      replayCustomAssetsIntoProject(s);
      return { value: undefined };
    }
    case 'canonicalDictionaryId':
      return { value: canonical_dictionary_id(args[0] as string) };
    case 'admitDictionaryArchive':
    case 'admitDictionaryPair': {
      const input = args[0] as DictionaryPairInput | DictionaryArchiveInput;
      const { id, name, language, source, license } = input;
      const value = 'bytes' in input
        ? s.admit_dictionary_archive(id, name, language, source, license, input.preferredStem, input.bytes)
        : s.admit_dictionary_pair(input.id, input.name, language, source, license, input.affBytes, input.dicBytes);
      return { value, transfer: [value.aff_utf8.buffer, value.dic_utf8.buffer] };
    }
    case 'loadActiveDictionary': {
      const { info, aff_utf8, dic_utf8 } = args[0] as StoredBrowserDictionary;
      s.load_active_dictionary(JSON.stringify(info), aff_utf8, dic_utf8);
      activeDictionaryId = info.id;
      return { value: undefined };
    }
    case 'clearActiveDictionary':
      if (!args.length || activeDictionaryId === args[0]) {
        s.clear_active_dictionary();
        activeDictionaryId = null;
      }
      return { value: undefined };
    case 'reviewWords':
      return { value: execute(s, { review_words: args[0] as WordReviewOptions }) };
    case 'listWordOccurrences':
      return { value: execute(s, { list_word_occurrences: args[0] as ListWordOccurrencesArgs }) };
    case 'acceptWords':
      return { value: execute(s, { accept_words: args[0] as AcceptWordsArgs }) };
    case 'removeAcceptedWords':
      return { value: execute(s, { remove_accepted_words: args[0] as AcceptWordsArgs }) };
    case 'listAcceptedWords': {
      const filter = args[0] as string | undefined;
      return { value: execute(s, { list_accepted_words: filter ? { filter } : {} }) };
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
          const export_name = method === 'getAssetBytes' && !category
            ? s.book_asset_export_name(assetId) : undefined;
          return { value: { mime, bytes, export_name }, transfer: [bytes.buffer] };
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
      const [filename, bytes, overwrite = true, policy = '{}', reviewed] = args as [
        string, Uint8Array, boolean?, string?, number?,
      ];
      const existing = [
        ...registeredUserFontDigests.values(),
        ...Array.from(storedFonts.values(), (font) => font.digest),
      ];
      const retries = policy === '{}' ? [] : s.font_reinstall_candidates(policy, existing);
      const retryJson = reviewed === undefined && retries.length ? JSON.stringify(retries) : undefined;
      const names = Array.from(registeredUserFonts.keys());
      const uploadNames = names.map((name) => registeredUserFontUploadNames.get(name) ?? name);
      const zip = is_font_zip_upload(filename, bytes);
      let batch: ExtractedFontsZip;
      if (zip) {
        batch = s.extract_fonts_from_zip(bytes, names, uploadNames, overwrite, retryJson) as ExtractedFontsZip;
      } else {
        const stored = font_upload_name(filename, bytes);
        // An upload picked before the purge is not a fresh installation.
        const digest = font_bytes_digest(bytes);
        if (!quarantinedDigests.has(digest) || (retryJson && retries.includes(digest))) {
          validate_font_upload(bytes);
        }
        const replaced = s.check_font_upload_capacity(stored, bytes, names, uploadNames, overwrite, retryJson);
        batch = { fonts: [{ filename: stored, bytes, replaced }] };
      }
      const reinstalling = retries.length
        ? batch.fonts.map((file) => font_bytes_digest(file.bytes)).filter((d) => retries.includes(d))
        : [];
      if (reviewed !== undefined && reinstalling.length) {
        throw new QuireError('Font library state changed', 'font_library_changed');
      }
      if (overwrite) checkFontReview(reviewed, batch.fonts.map((file) => file.replaced));
      const added: Array<{ filename: string; bytes: Uint8Array; prior?: StoredAssetIdentity }> = [];
      const replacedNames = batch.fonts.flatMap(({ filename, replaced }) =>
        replaced && replaced !== filename ? [replaced] : [],
      );
      const stored = await persistLibraryChange(
        'fonts',
        batch.fonts.map(({ filename: id, bytes }) => ({ id, mime: font_mime_for_name(id), bytes })),
        replacedNames,
        reinstalling,
      );
      const supersededDigests = new Set<string>();
      let replacedCount = 0;
      for (const { filename: name, bytes: owned, replaced } of batch.fonts) {
        const previous = storedFonts.get(replaced ?? name);
        const previousDigest = replaced ? registeredUserFontDigests.get(replaced) : undefined;
        const digest = font_bytes_digest(owned);
        if (replaced) storedFonts.delete(replaced);
        if (stored) storedFonts.set(name, { id: name, digest });
        else if (previous) storedFonts.set(name, previous);
        if (registerUserFontFile(s, name, owned, digest) === 0) continue;
        if (replaced) {
          replacedCount++;
          if (replaced !== name) forgetRegisteredFont(replaced);
          if (previousDigest && previousDigest !== digest) supersededDigests.add(previousDigest);
          if (previous && previous.digest !== digest) supersededDigests.add(previous.digest);
        }
        added.push({ filename: name, bytes: owned, prior: stored ? undefined : previous });
      }
      return {
        value: {
          families: JSON.parse(s.font_families()) as string[],
          filenames: added.map((font) => font.filename),
          previousFontKey,
          skippedVariableCount: batch.skipped_variable_count ?? 0,
          skippedCorruptCount: batch.skipped_corrupt_count ?? 0,
          skippedCorruptNames: batch.skipped_corrupt_names ?? [],
          extracted: added,
          stored,
          replacedNames,
          overwroteExisting: replacedCount > 0,
          replacedCount,
          installedPolicy: stored && policy !== '{}'
            ? s.installed_font_quarantine(
                policy,
                added.map((file) => file.filename),
                added.map((file) => registeredUserFontDigests.get(file.filename)!),
                existing,
              )
            : undefined,
          supersededDigests: stored && supersededDigests.size
            ? s.superseded_font_digests(
                Array.from(supersededDigests),
                Array.from(registeredUserFontDigests.values()),
              )
            : [],
        },
        // Return the exact committed buffers for future rebuilds, including single uploads.
        transfer: added.map((font) => font.bytes.buffer),
      };
    }
    case 'normalizeFontFilename': {
      const [filename, headerBytes] = args as [string, Uint8Array | undefined];
      const bytes = headerBytes ?? new Uint8Array(0);
      if (is_font_zip_upload(filename, bytes)) return { value: { zip: true } };
      const stored_name = font_upload_name(filename, bytes);
      return { value: { zip: false, stored_name, key: normalized_asset_key(stored_name) } };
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
    case 'reconcileFontQuarantine': {
      const [raw, previous, files, revision] = args as [string, string, LibraryFont[], number];
      return { value: reconcileFontQuarantine(s, raw, previous, files, revision) };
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
    case 'previewUserFontRefs': {
      const [volumeId, chapterId, pageKind, addedPageId] = args as [
        number,
        number | undefined,
        string | undefined,
        string | undefined,
      ];
      return {
        value: JSON.parse(
          s.preview_user_font_refs(volumeId, chapterId, pageKind, addedPageId),
        ) as ActiveFontRef[],
      };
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
      const [stateJson, liveOwners, abandoned] = args as [string, string[], string[]?];
      return {
        value: JSON.parse(font_quarantine_promote_dead_owners(
          stateJson, JSON.stringify(liveOwners), JSON.stringify(abandoned),
        )),
      };
    }
    case 'recordOomFontOwners': {
      const [stateJson, ownerIds] = args as [string, string[]];
      return {
        value: JSON.parse(font_quarantine_record_oom(stateJson, JSON.stringify(ownerIds))),
      };
    }
    case 'reenableQuarantinedFont': {
      const [stateJson, query, files] = args as [
        string,
        string,
        Array<{ id: string; bytes: Uint8Array }>,
      ];
      const result = JSON.parse(font_quarantine_reenable(s.review_font_quarantine(stateJson, query), query)) as {
        reenabled: QuarantinedFontEntry | null;
        quarantined: QuarantinedFontEntry[];
        state_json: string;
      };
      const previousFontKey = s.archive_font_key();
      if (result.reenabled) checkLift(s, result.reenabled.digest, files);
      return { value: { ...result, previousFontKey } };
    }
    case 'removeQuarantinedFontRecord': {
      const [stateJson, query] = args as [string, string];
      return { value: JSON.parse(font_quarantine_remove(s.review_font_quarantine(stateJson, query), query)) };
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
      const previous = registeredCustomAssets[category].get(replacedId ?? assetId)?.stored;
      const persisted = await persistLibraryChange(
        category,
        [{ id: assetId, mime: sniffedMime, bytes }],
        replacedId ? [replacedId] : [],
      );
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
      const identity = persisted ? { id: assetId, digest: font_bytes_digest(bytes) } : previous;
      registeredCustomAssets[category].set(assetId, { mime: sniffedMime, bytes, stored: identity });
      return {
        value: {
          replacedId,
          project_changed: projectChanged,
          unsaved: persisted ? undefined : {
            category, id: assetId, mime: sniffedMime, bytes, prior: previous,
          } satisfies UnsavedArtwork,
        },
      };
    }
    case 'removeLocalAsset': {
      if (args[0] === 'fonts') {
        const previousFontKey = s.archive_font_key();
        const [, fontId, extraDigests, storedNames, expectedVersion, reviewed] = args as [
          'fonts', string | string[], string[], string[], number?, number?,
        ];
        const group = Array.isArray(fontId);
        if (group) checkFontReview(reviewed, fontId);
        const { names: removedNames, digests }: FontRemovalTargets = group
          ? { names: fontId, digests: [] }
          : JSON.parse(s.font_removal_targets(
            fontId,
            extraDigests,
            storedNames,
            storedNames.map((name) => registeredUserFontDigests.get(name) ?? storedFonts.get(name)?.digest ?? ''),
          ));
        const removal = group
          ? s.prepare_font_removal(removedNames, expectedVersion === undefined ? undefined : BigInt(expectedVersion))
          : s.prepare_file_removal(removedNames, digests);
        try {
          await deleteStoredFonts(removedNames, digests);
        } catch (error) {
          removal.free();
          throw error;
        }
        s.apply_font_removal(removal);
        let removedArchive = false;
        for (const digest of digests) {
          if (s.remove_archive_font_by_digest(digest)) removedArchive = true;
        }
        return {
          value: {
            previousFontKey,
            removedNames,
            removedDigests: digests,
            removedArchive,
            state_version: Number(s.state_version()),
          },
        };
      }
      const [category, assetId] = args as ['initials' | 'ornaments' | 'pages', string];
      const existing = findRegisteredCraftAsset(category, assetId);
      if (!existing) return { value: null };
      const persisted = await persistLibraryChange(category, [], [existing]);
      // A failed delete must leave a persistent item visible for retry.
      if (!persisted && registeredCustomAssets[category].get(existing)?.stored) return { value: null };
      registeredCustomAssets[category].delete(existing);
      if (s.has_project() && !s.is_pdf() && libraryCraftIds.delete(existing)) {
        s.remove_custom_asset(existing);
      }
      return { value: existing };
    }
    case 'ornamentUploadId':
      return { value: ornament_upload_id(...args as [string, string, string[]]) ?? null };
    case 'identifyInitials':
      return { value: JSON.parse(initial_asset_letters(args[0] as string[])) };
    case 'listLocalAssets': {
      const [raw = '{}'] = args as [string?];
      const state = JSON.parse(s.review_font_quarantine(raw)) as FontQuarantineState;
      // The library only, as native lists its asset folders: an asset embedded in the open book
      // but absent from the library is not listed, since Remove could never delete it.
      const initials = Array.from(registeredCustomAssets.initials.keys()).sort();
      const ornaments = registeredCustomAssets.ornaments.keys();
      const pages = registeredCustomAssets.pages.keys();
      const fontFamilies: Record<string, string[]> = {};
      const fonts = Array.from(registeredUserFonts.keys());
      const aliases = fonts.map((name) => registeredUserFontUploadNames.get(name) ?? name);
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
          quarantined_fonts: state.quarantined ?? [],
          font_digests: Object.fromEntries(registeredUserFontDigests),
          font_upload_targets: JSON.parse(font_upload_targets(fonts, aliases)),
        },
      };
    }
    default:
      throw new Error(`Unknown worker method: ${method}`);
  }
}

// No command may switch books or mutate the session between validation, the
// IndexedDB transaction and the corresponding in-memory update.
let requests = Promise.resolve();
self.onmessage = (event: MessageEvent<WorkerRequest>) => {
  requests = requests.then(() => respond(event));
  return requests;
};

async function respond(event: MessageEvent<WorkerRequest>) {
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
}
