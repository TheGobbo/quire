// @vitest-environment happy-dom
import { readFileSync } from 'node:fs';
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, onTestFinished, vi } from 'vitest';
import * as catalog from '@/client/dictionaryCatalog';
import { QuireError, type DictionaryInfo } from '@/client/types';
import { I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { createMockClient, makeFile } from '@/state/store/testHarness';
import { StudioStoreContext } from '@/state/studioStore';
import DictionariesTab from './DictionariesTab';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const starter = catalog.parseDictionaryCatalog(JSON.parse(readFileSync('public/dictionaries/manifest.json', 'utf8')))[0];
const legacy: DictionaryInfo = {
  id: 'custom', name: 'Local test', language: 'da', aff_bytes: 9, dic_bytes: 100, encoding: 'ISO-8859-1',
  license: 'CC0', source: 'Test lexicon', sha256: '0'.repeat(64),
};
const byId = (id: string) => document.querySelector<HTMLElement>(`[data-testid="${id}"]`)!;
const row = () => byId('starter-dictionary-' + starter.id);
const click = (target: HTMLElement) => act(async () => target.click());
const upload = (...files: File[]) => act(async () => {
  const input = byId('dictionary-files');
  Object.defineProperty(input, 'files', { value: files, configurable: true });
  input.dispatchEvent(new Event('change', { bubbles: true }));
});

async function mount(offline = false) {
  const manifest = vi.spyOn(catalog, 'loadDictionaryCatalog');
  if (offline) manifest.mockRejectedValue(new QuireError('offline', 'network_error'));
  else manifest.mockResolvedValue([starter]);
  const download = vi.spyOn(catalog, 'downloadStarterDictionary').mockResolvedValue(new Uint8Array([42]));
  const client = createMockClient({
    listDictionaries: async () => [legacy],
    installDictionaryArchive: async ({ id, preferredStem }) => id
      ? { dictionary: { ...legacy, ...starter }, available_stems: ['en-US'] }
      : { dictionary: { ...legacy, id: preferredStem ?? 'de' }, available_stems: ['de', 'fr'] },
    installDictionaryPair: async ({ name, id }) => ({ dictionary: { ...legacy, name, id: id || name.toLowerCase() } }),
    removeDictionary: async (id) => ({ id, removed: true }),
  });
  vi.spyOn(client, 'installDictionaryArchive');
  vi.spyOn(client, 'installDictionaryPair');
  vi.spyOn(client, 'removeDictionary');
  const { store, dispose } = createStudioStore({
    createClient: async () => client, localStorage: null, sessionStorage: null,
  });
  const host = document.body.appendChild(document.createElement('div'));
  const root = createRoot(host);
  onTestFinished(() => {
    act(() => root.unmount());
    dispose();
    host.remove();
    vi.restoreAllMocks();
  });
  await store.getState().connectClient();
  store.getState().setAssetsOpen(true, { initialTab: 'dictionaries' });
  expect(manifest).not.toHaveBeenCalled();
  await act(async () => root.render(
    <I18nProvider initialLocale="en">
      <StudioStoreContext.Provider value={store}>
        <DictionariesTab />
      </StudioStoreContext.Provider>
    </I18nProvider>,
  ));
  return { store, client, download };
}

it('shows the encoding and attribution and only updates installed badges after a successful write', async () => {
  const { client, download } = await mount();
  const local = byId('installed-dictionary-custom');
  expect(local.textContent).toContain('Converted from ISO-8859-1 to UTF-8');
  expect(local.textContent).toContain('Test lexicon · CC0');
  download.mockRejectedValueOnce(new QuireError('checksum', 'dictionary_checksum'));
  await click(row().querySelector('button')!);
  expect(row().querySelector('[role="alert"]')?.textContent).toContain('failed verification');
  expect(client.installDictionaryArchive).not.toHaveBeenCalled();
  await click(row().querySelector('button')!);
  expect(client.installDictionaryArchive).toHaveBeenCalledWith({
    id: starter.id, name: starter.name, language: starter.language, source: starter.source, license: starter.license,
    bytes: new Uint8Array([42]),
  });
  expect(row().textContent).toContain('Installed');
  await click(byId('installed-dictionary-en-us').querySelector('button')!);
  expect(client.removeDictionary).toHaveBeenCalledWith(starter.id);
  expect(row().textContent).toContain('Download');
  expect(byId('installed-dictionary-en-us')).toBeNull();
});

it.each([undefined, 'en-us'])('removing the active dictionary (%s) never silently chooses another region', async (id) => {
  const { store } = await mount();
  const state = store.getState;
  await act(async () => { await state().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04])); });
  const us = { ...legacy, id: 'en-us', name: 'US', language: 'en-US' };
  const gb = { ...legacy, id: 'en-gb', name: 'UK', language: 'en-GB' };
  await act(async () => {
    store.setState({ dictionaries: [us, gb], volumeSettings: null, structure: { ...state().structure!, language: 'en-US' } });
    state().patchEditTool({ wordDictionaryId: id });
  });
  const checks = state().editTool.wordChecks;
  await act(async () => { await state().removeDictionary(us.id); });
  expect(state().dictionaries).toEqual([gb]);
  expect(state().editTool.wordChecks).toEqual(checks);
  expect(state().editTool.wordDictionaryId).toBe('');
});

it('allows a pair in either file order while the starter catalog is offline', async () => {
  const { client } = await mount(true);
  expect(document.body.textContent).toContain('Starter dictionaries are unavailable');
  const dic = makeFile('de.dic', [2]);
  const aff = makeFile('de.aff', [1]);
  await upload(dic);
  expect(client.installDictionaryPair).not.toHaveBeenCalled();
  expect(document.querySelector('[role="alert"]')?.textContent).toContain('both files');
  for (const pair of [[dic, aff], [aff, dic]]) {
    await upload(...pair);
    expect(client.installDictionaryPair).toHaveBeenCalledWith({
      id: '', name: 'de', affBytes: new Uint8Array([1]), dicBytes: new Uint8Array([2]),
    });
    expect(byId('installed-dictionary-de')).toBeTruthy();
  }
});

it.each(['oxt', 'zip'])('retains the original .%s archive to reinstall a chosen stem', async (extension) => {
  const { client } = await mount();
  await upload(makeFile('collection.' + extension, [1, 2, 3]));
  expect(byId('installed-dictionary-de')).toBeTruthy();
  await click(byId('dictionary-variant'));
  await click([...document.querySelectorAll<HTMLElement>('[role="option"]')].find((o) => o.textContent === 'fr')!);
  await click([...document.querySelectorAll('button')].find((b) => b.textContent === 'Install variant')!);
  expect(client.installDictionaryArchive).toHaveBeenLastCalledWith({
    bytes: new Uint8Array([1, 2, 3]), preferredStem: 'fr',
  });
  expect(byId('installed-dictionary-fr')).toBeTruthy();
});

it('drops a completed download after switching projects, before admission or storage', async () => {
  const { store, client, download } = await mount();
  let resolve!: (bytes: Uint8Array<ArrayBuffer>) => void;
  download.mockReturnValueOnce(new Promise((done) => { resolve = done; }));
  await click(row().querySelector('button')!);
  await act(async () => { store.setState({ projectGen: store.getState().projectGen + 1 }); });
  await act(async () => resolve(new Uint8Array([42])));
  expect(client.installDictionaryArchive).not.toHaveBeenCalled();
  expect(store.getState().dictionaries).toEqual([legacy]);
});
