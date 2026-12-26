import { afterEach, beforeAll, expect, it, vi } from 'vitest';
import { useInProcessWorker } from '@/state/store/testRealCore';

beforeAll(() => useInProcessWorker());
afterEach(() => vi.unstubAllGlobals());

it('keeps activation and each scan together under concurrent requests, errors and removals', async () => {
  const { WasmWorkerQuireClient } = await import('./wasmClient');
  const client = new WasmWorkerQuireClient();
  const bytes = (s: string) => new TextEncoder().encode(s);
  try {
    await client.init();
    await client.importManuscript('test.md', bytes('# Proof\n\nquokka narwhal'));
    for (const word of ['quokka', 'narwhal']) {
      const { dictionary } = await client.installDictionaryPair({
        id: word.toUpperCase(), name: word, affBytes: bytes('SET UTF-8\n'), dicBytes: bytes('1\n' + word + '\n'),
      });
      expect(dictionary.id).toBe(word);
    }
    const [first, absent, second, artifacts, matches] = await Promise.all([
      client.reviewWords({}, 'QUOKKA'),
      client.reviewWords({}, 'missing').catch((error) => error.code),
      client.reviewWords({}, 'narwhal'),
      client.reviewWords({}, null),
      client.listWordOccurrences({ key: 'narwhal', reason: 'unknown_word' }, 'quokka'),
    ]);
    expect(first.groups.map((g) => g.word)).toContain('narwhal');
    expect(first.groups.map((g) => g.word)).not.toContain('quokka');
    expect(absent).toBe('asset_not_found');
    expect(second.groups.map((g) => g.word)).toContain('quokka');
    expect(second.groups.map((g) => g.word)).not.toContain('narwhal');
    expect(artifacts.groups).toEqual([]);
    expect(matches.total).toBe(1);
    expect(await client.removeDictionary('QuOkKa')).toEqual({ removed: true, id: 'quokka' });
    await expect(client.reviewWords({}, 'quokka')).rejects.toMatchObject({ code: 'asset_not_found' });
    expect((await client.listDictionaries()).map((d) => d.id)).toEqual(['narwhal']);

    // Reinstalling the active dictionary invalidates the warm cache AND a subsequent null scan
    // must still clear the worker's active dictionary rather than scanning with stale words.
    const beforeReinstall = await client.reviewWords({}, 'narwhal');
    expect(beforeReinstall.groups.map((g) => g.word)).toContain('quokka');
    await client.installDictionaryPair({
      id: 'narwhal', name: 'narwhal', affBytes: bytes('SET UTF-8\n'), dicBytes: bytes('2\nnarwhal\nquokka\n'),
    });
    const noneAfterReinstall = await client.reviewWords({}, null);
    expect(noneAfterReinstall.dictionary_id).toBeUndefined();
    expect(noneAfterReinstall.groups).toEqual([]);
    const reloaded = await client.reviewWords({}, 'narwhal');
    expect(reloaded.groups.map((g) => g.word)).toEqual(['Proof']);
  } finally {
    await client.dispose();
  }
}, 60000);
