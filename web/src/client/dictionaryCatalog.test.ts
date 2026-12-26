import { readFileSync } from 'node:fs';
import { afterEach, expect, it, vi } from 'vitest';
import {
  downloadStarterDictionary, loadDictionaryCatalog, matchDictionaryForLanguage, parseDictionaryCatalog,
} from './dictionaryCatalog';
import { QuireError } from './types';

const manifest = JSON.parse(readFileSync('public/dictionaries/manifest.json', 'utf8'));
const catalog = parseDictionaryCatalog(manifest);
const entry = catalog[0];
const pack = () => new Response(readFileSync('public/dictionaries/' + entry.file));
afterEach(() => vi.unstubAllGlobals());

it('rejects unsafe paths, unbounded lengths, duplicate IDs and malformed hashes before networking', async () => {
  const fetch = vi.fn();
  vi.stubGlobal('fetch', fetch);
  for (const patch of [
    ...['packs/../a.zip', '/packs/a.zip', 'packs/a.zip?b', 'https://host/a.zip', 'packs/a\\b.zip', 'packs/%2e.zip']
      .map((file) => ({ file })),
    { sha256: 'a'.repeat(63) }, { sha256: 'A'.repeat(64) }, { bytes: 0 }, { bytes: 1.2 },
    { bytes: Number.MAX_SAFE_INTEGER }, { name: '' },
  ]) {
    const bad = { ...entry, ...patch };
    expect(() => parseDictionaryCatalog({ version: 1, dictionaries: [bad] })).toThrow(QuireError);
    await expect(downloadStarterDictionary('wasm', bad)).rejects.toBeInstanceOf(QuireError);
  }
  expect(() => parseDictionaryCatalog({ version: 1, dictionaries: [entry, entry] })).toThrow(QuireError);
  expect(() => parseDictionaryCatalog({ ...manifest, version: 2 })).toThrow(QuireError);
  expect(fetch).not.toHaveBeenCalled();
});

it.each(['wasm', 'native'] as const)('retries an offline manifest, caches it and verifies the exact pack on %s', async (runtime) => {
  const base = runtime === 'native' ? 'https://bookbinder.party' : '';
  const fetch = vi.fn().mockRejectedValueOnce(new TypeError('offline'))
    .mockResolvedValueOnce(Response.json(manifest)).mockImplementation(pack);
  vi.stubGlobal('fetch', fetch);
  await expect(loadDictionaryCatalog(runtime)).rejects.toMatchObject({ code: 'network_error' });
  expect(await Promise.all([loadDictionaryCatalog(runtime), loadDictionaryCatalog(runtime)])).toEqual([catalog, catalog]);
  expect(fetch).toHaveBeenCalledTimes(2);
  expect(fetch.mock.calls[1][0]).toBe(base + '/dictionaries/manifest.json');
  const bytes = await downloadStarterDictionary(runtime, entry);
  expect(bytes.length).toBe(entry.bytes);
  expect(fetch.mock.calls[2][0]).toBe(base + '/dictionaries/' + entry.file);
  await expect(downloadStarterDictionary(runtime, { ...entry, sha256: '0'.repeat(64) }))
    .rejects.toMatchObject({ code: 'dictionary_checksum' });
  await expect(downloadStarterDictionary(runtime, { ...entry, bytes: entry.bytes - 1 }))
    .rejects.toMatchObject({ code: 'invalid_response' });
  fetch.mockResolvedValueOnce(new Response(null, { status: 503 }));
  await expect(downloadStarterDictionary(runtime, entry)).rejects.toMatchObject({ code: 'network_error' });
});

it.each([
  ['pt-BR', 'pt-BR'], ['en-gb', 'en-GB'], ['en-AU', 'en-US'], ['fr-CA', 'fr'],
  ['es-MX', 'es'], ['de-AT', 'de-DE'], ['ja', undefined], [undefined, undefined],
])('matches %s exactly before falling back to its primary language', (tag, expected) => {
  expect(matchDictionaryForLanguage(tag, [], catalog).starter?.language).toBe(expected);
  const installed = catalog.map((d) => ({ ...d, aff_bytes: 1, dic_bytes: 1, encoding: 'UTF-8' }));
  const result = matchDictionaryForLanguage(tag, installed, catalog);
  expect(result.installed?.language).toBe(expected);
  expect(result.starter).toBeUndefined();
});
