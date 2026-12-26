import { QuireError, type DictionaryInfo } from './types';
import { QUIRE_SITE_URL } from './version';

export interface StarterDictionaryEntry {
  id: string;
  name: string;
  language: string;
  file: string;
  bytes: number;
  sha256: string;
  source: string;
  license: string;
  licenseUrl?: string;
}

type CatalogRuntime = 'wasm' | 'native';
const catalogs = new Map<CatalogRuntime, Promise<StarterDictionaryEntry[]>>();

function validEntry(raw: unknown): raw is StarterDictionaryEntry {
  if (!raw || typeof raw !== 'object') return false;
  const e = raw as StarterDictionaryEntry;
  return [e.id, e.name, e.language, e.source, e.license].every((v) => typeof v === 'string' && v.trim()) &&
    typeof e.file === 'string' && /^packs\/[A-Za-z0-9._-]+\.zip$/.test(e.file) &&
    typeof e.sha256 === 'string' && /^[0-9a-f]{64}$/.test(e.sha256) &&
    // A download budget for this small catalog. The largest published pack is 1.32 MiB.
    Number.isSafeInteger(e.bytes) && e.bytes > 0 && e.bytes <= 4 * 1024 * 1024;
}

export function parseDictionaryCatalog(raw: unknown): StarterDictionaryEntry[] {
  if (raw && typeof raw === 'object' && 'version' in raw && raw.version === 1 &&
      'dictionaries' in raw && Array.isArray(raw.dictionaries) && raw.dictionaries.every(validEntry) &&
      new Set(raw.dictionaries.map((e) => e.id)).size === raw.dictionaries.length) return raw.dictionaries;
  throw new QuireError('Invalid starter dictionary catalog', 'invalid_response');
}

async function fetchFile(runtime: CatalogRuntime, file: string, limit: number) {
  const base = runtime === 'native' ? QUIRE_SITE_URL : '';
  try {
    const response = await fetch(`${base}/dictionaries/${file}`, {
      credentials: 'omit', redirect: 'error', signal: AbortSignal.timeout(30000),
    });
    if (!response.ok || !response.body) throw new QuireError(`HTTP ${response.status}`, 'network_error');
    const reader = response.body.getReader();
    const bytes = new Uint8Array(limit);
    let offset = 0;
    for (;;) {
      const { done, value } = await reader.read();
      if (done) return bytes.subarray(0, offset);
      if (offset + value.length > limit) {
        void reader.cancel().catch(() => {});
        throw new QuireError('Dictionary download too large', 'invalid_response');
      }
      bytes.set(value, offset);
      offset += value.length;
    }
  } catch (error) {
    if (error instanceof QuireError) throw error;
    throw new QuireError('Dictionary download unavailable', 'network_error');
  }
}

export function loadDictionaryCatalog(runtime: CatalogRuntime) {
  const cached = catalogs.get(runtime);
  if (cached) return cached;
  const request = fetchFile(runtime, 'manifest.json', 64 * 1024)
    .then((bytes) => parseDictionaryCatalog(JSON.parse(new TextDecoder().decode(bytes))))
    .catch((error) => {
      catalogs.delete(runtime);
      if (error instanceof QuireError) throw error;
      throw new QuireError('Invalid starter dictionary catalog', 'invalid_response');
    });
  catalogs.set(runtime, request);
  return request;
}

export async function downloadStarterDictionary(runtime: CatalogRuntime, entry: StarterDictionaryEntry) {
  if (!validEntry(entry)) throw new QuireError('Invalid dictionary entry', 'invalid_response');
  const bytes = await fetchFile(runtime, entry.file, entry.bytes);
  const digest = await crypto.subtle.digest('SHA-256', bytes);
  const hex = Array.from(new Uint8Array(digest), (b) => b.toString(16).padStart(2, '0')).join('');
  if (bytes.length !== entry.bytes || hex !== entry.sha256) {
    throw new QuireError('Dictionary checksum mismatch', 'dictionary_checksum');
  }
  return bytes;
}

/** Prefer an exact regional spelling. Never silently download a pack in place of a local match. */
export function matchDictionaryForLanguage(
  bookLanguage: string | null | undefined,
  installed: DictionaryInfo[],
  starterCatalog: StarterDictionaryEntry[],
) {
  const tag = bookLanguage?.toLowerCase().replaceAll('_', '-');
  const primary = tag?.split('-')[0];
  const match = <T extends { language?: string | null }>(list: T[]) => !primary ? undefined :
    list.find((d) => d.language?.toLowerCase() === tag) ??
    list.find((d) => d.language?.toLowerCase().split(/[-_]/)[0] === primary);
  const local = match(installed);
  const starter = match(starterCatalog);
  return {
    installed: local,
    starter: starter && !installed.some((d) => d.id === starter.id) &&
      (!local || (starter.language.toLowerCase() === tag && local.language?.toLowerCase() !== tag))
      ? starter : undefined,
  };
}
