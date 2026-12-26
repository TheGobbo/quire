// @vitest-environment happy-dom
import { readFileSync } from 'node:fs';
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { beforeAll, expect, it, onTestFinished, vi } from 'vitest';
import * as catalog from '@/client/dictionaryCatalog';
import type { CoreCommand } from '@/client/generated/core';
import { QuireError, type WordReviewOptions } from '@/client/types';
import { I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { createMockClient, makeFile } from '@/state/store/testHarness';
import { runCore } from '@/state/store/testRealCore';
import { StudioStoreContext } from '@/state/studioStore';
import { initSync, WasmQuireSession } from '@/wasm-pkg/quire_wasm.js';
import { ProofingDialog } from './ProofingDialog';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

beforeAll(() => {
  initSync({ module: readFileSync('src/wasm-pkg/quire_wasm_bg.wasm') });
});

const byId = (id: string) => document.querySelector<HTMLElement>(`[data-testid="${id}"]`)!;
const click = (element: HTMLElement) => act(async () => element.click());
const scan = () => act(async () => { await vi.runOnlyPendingTimersAsync(); });
const group = (reason: string) => byId('word-group-' + reason);
const button = (text: string, root: ParentNode = document) =>
  [...root.querySelectorAll('button')].find((b) => b.textContent === text)!;

async function mount(source = 'The etext has l0ve and a para- graph. Another l0ve. Quireling.', holdFirst = false) {
  const packs = catalog.parseDictionaryCatalog(JSON.parse(readFileSync('public/dictionaries/manifest.json', 'utf8')));
  vi.spyOn(catalog, 'loadDictionaryCatalog').mockResolvedValue(packs);
  vi.spyOn(catalog, 'downloadStarterDictionary').mockImplementation(async (_, entry) =>
    new Uint8Array(readFileSync('public/dictionaries/' + entry.file)));
  const engine = new WasmQuireSession();
  const run = (command: CoreCommand) => runCore(engine, command);
  const scans: WordReviewOptions[] = [];
  let release!: () => void;
  const gate = new Promise<void>((resolve) => { release = resolve; });
  const client = createMockClient({
    importManuscript: async (name, bytes) => JSON.parse(engine.import_source_named(name, bytes, '"auto"')),
    inspectStructure: async (tree_offset = 0, tree_limit = 200) => run({ inspect_structure: { tree_offset, tree_limit } }),
    undo: async () => run('undo'),
    listAcceptedWords: async () => run('list_accepted_words'),
    acceptWords: async (words, expected_state_version) => run({ accept_words: { words, expected_state_version } }),
    removeAcceptedWords: async (words, expected_state_version) => run({ remove_accepted_words: { words, expected_state_version } }),
    reviewWords: async (options, id) => {
      scans.push(options);
      if (!id) engine.clear_active_dictionary();
      const result = run({ review_words: options });
      if (holdFirst && scans.length === 1) await gate;
      return result;
    },
    listWordOccurrences: async (args) => run({ list_word_occurrences: args }),
    installDictionaryArchive: async ({ id, name, language, source, license, preferredStem, bytes }) => {
      const pack = engine.admit_dictionary_archive(id, name, language, source, license, preferredStem, bytes);
      engine.load_active_dictionary(JSON.stringify(pack.info), pack.aff_utf8, pack.dic_utf8);
      return { dictionary: pack.info, available_stems: pack.available_stems };
    },
  });
  const { store, dispose } = createStudioStore({
    createClient: async () => client, localStorage: null, sessionStorage: null,
  });
  const state = store.getState;
  const host = document.body.appendChild(document.createElement('div'));
  const root = createRoot(host);
  const onClose = vi.fn(() => state().setProofingTool(null));
  onTestFinished(() => {
    act(() => root.unmount());
    dispose();
    engine.free();
    host.remove();
    vi.restoreAllMocks();
    vi.useRealTimers();
  });
  await state().connectClient();
  await state().importManuscript(makeFile('proof.md', '# Proofs\n\n' + source));
  state().setProofingTool('words');
  vi.useFakeTimers();
  await act(async () => {
    root.render(
      <I18nProvider initialLocale="en">
        <StudioStoreContext.Provider value={store}>
          <ProofingDialog onClose={onClose} />
        </StudioStoreContext.Provider>
      </I18nProvider>,
    );
  });
  await act(async () => { await import('./ReviewWordsBody'); });
  await scan();
  return { state, store, scans, client, release, onClose };
}

it('explains the limits, scans without a dictionary and only checks spelling after a requested download', async () => {
  const { scans, state } = await mount();
  expect(document.body.textContent).toContain('“form” instead of “from”');
  expect(group('mixed_digit').querySelector('mark')?.textContent).toBe('l0ve');
  expect(group('source_marker').textContent).toContain('etext');
  expect(scans.at(-1)).toMatchObject({ include_unknown_words: false });
  expect(group('unknown_word')).toBeNull();
  expect(catalog.downloadStarterDictionary).not.toHaveBeenCalled();
  await click(byId('word-download'));
  await scan();
  expect(byId('word-dictionary').textContent).toContain('English (US)');
  expect(state().dictionaries[0].id).toBe('en-us');
  expect(scans.at(-1)).toMatchObject({ include_unknown_words: true });
  expect(group('unknown_word').parentElement?.textContent).toContain('Quireling');
  await click(button('Accept in book', group('unknown_word')));
  await scan();
  expect(state().acceptedWords?.words).toContain('Quireling');
});

it('hides Accept in book for URLs exceeding the accepted-word byte limit', async () => {
  const longUrl = 'https://example.com/' + 'a'.repeat(140);
  await mount(`Visit ${longUrl} today.`);
  const row = group('source_marker');
  expect(row).toBeTruthy();
  expect(button('Accept in book', row)).toBeUndefined();
});

it('acceptance and restoration each update dirty state and create a reversible history entry', async () => {
  const { state, store } = await mount();
  const depth = state().structure!.undo_depth;
  store.setState({ hasUnsavedChanges: false });
  await click(button('Accept in book', group('mixed_digit')));
  await scan();
  expect(state().hasUnsavedChanges).toBe(true);
  expect(state().structure?.undo_depth).toBe(depth + 1);
  expect(group('mixed_digit')).toBeNull();
  await click(byId('accepted-words'));
  await click(button('Restore'));
  await scan();
  expect(state().structure?.undo_depth).toBe(depth + 2);
  expect(group('mixed_digit')).toBeTruthy();
  await act(async () => state().undo());
  await scan();
  expect(state().acceptedWords?.total).toBe(1);
  expect(group('mixed_digit')).toBeNull();
  await act(async () => state().undo());
  await scan();
  expect(group('mixed_digit')).toBeTruthy();
  expect(state().acceptedWords?.total).toBe(0);
});

it('inspects unsafe suggestions and hands only whole words to a literal, case-insensitive search', async () => {
  const { state } = await mount();
  const row = group('broken_hyphen');
  expect(button('Fix in Find & Replace', row)).toBeUndefined();
  await click(row.querySelector<HTMLElement>('[data-testid="word-suggestion"]')!);
  await scan();
  expect(row.textContent).toContain('Check each occurrence');
  expect(row.querySelector('[data-testid="word-suggestion"]')).toBeNull();
  expect(button('Jump to text', row)).toBeTruthy();
  await click(button('Fix in Find & Replace', group('mixed_digit')));
  expect(state().activeModal).toMatchObject({ kind: 'proofing', tool: 'find' });
  expect(state().editTool).toMatchObject({
    findQuery: 'l0ve', wholeWord: true, caseSensitive: false, regex: false, includeTitles: true,
  });
});

it('guards session skips on dismissal and lets the reader bring the skipped rows back', async () => {
  const { state, onClose } = await mount();
  await click(button('Skip', group('mixed_digit')));
  expect(group('mixed_digit')).toBeNull();
  expect(state().editTool.wordSkips).toHaveLength(1);
  await click(byId('btn-edit-review-close'));
  expect(onClose).not.toHaveBeenCalled();
  expect(byId('dialog-dirty-guard')).toBeTruthy();
  await click(byId('dialog-dirty-keep'));
  await click(button('Show skipped (1)'));
  expect(group('mixed_digit')).toBeTruthy();
  expect(state().editTool.wordSkips).toEqual([]);
});

it('never shows a late scan from a superseded filter and runs just the last queued search', async () => {
  const { release, scans } = await mount(undefined, true);
  for (const value of ['love', 'etext']) {
    await act(async () => {
      const input = byId('word-filter') as HTMLInputElement;
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(input, value);
      input.dispatchEvent(new Event('input', { bubbles: true }));
    });
    await scan();
  }
  expect(scans).toHaveLength(1);
  await act(async () => release());
  await scan();
  expect(scans.map((s) => s.filter)).toEqual(['', 'etext']);
  expect(group('source_marker')).toBeTruthy();
  expect(group('mixed_digit')).toBeNull();
});

it('appends successive group and occurrence pages without losing earlier rows', async () => {
  const words = Array.from({ length: 24 }, (_, i) => 'typo' + i + 'word');
  await mount([...Array<string>(13).fill('l0ve'), ...words].join(' '));
  const all = () => document.querySelectorAll('[data-testid="word-group-mixed_digit"]');
  expect(all()).toHaveLength(20);
  await click(button('Load more'));
  expect(all()).toHaveLength(25);
  const row = [...all()].find((item) => item.querySelector('strong')?.textContent === 'l0ve')!;
  await click(button('Show occurrences', row));
  await scan();
  const jumps = () => [...row.querySelectorAll('button')].filter((b) => b.textContent === 'Jump to text');
  expect(jumps()).toHaveLength(10);
  await click(button('Load more', row));
  expect(jumps()).toHaveLength(13);
});

it('reconciles an accepted spelling after a lost reply without submitting the edit a second time', async () => {
  const { state, client } = await mount();
  const depth = state().structure!.undo_depth;
  const accept = client.acceptWords;
  const write = vi.spyOn(client, 'acceptWords').mockImplementationOnce(async (...args) => {
    await accept(...args);
    throw new QuireError('Lost reply', 'network_error');
  });
  await click(button('Accept in book', group('mixed_digit')));
  await scan();
  expect(write).toHaveBeenCalledTimes(1);
  expect(state().structure?.undo_depth).toBe(depth + 1);
  expect(state().acceptedWords?.total).toBe(1);
  expect(group('mixed_digit')).toBeNull();
});

it('discards a late occurrence page after skipping its group', async () => {
  const { client } = await mount();
  const read = client.listWordOccurrences;
  let release!: () => void;
  const gate = new Promise<void>((resolve) => { release = resolve; });
  const pending = vi.spyOn(client, 'listWordOccurrences').mockImplementationOnce(async (...args) => {
    const page = await read(...args);
    await gate;
    return page;
  });
  await click(button('Show occurrences', group('mixed_digit')));
  await scan();
  expect(pending).toHaveBeenCalledTimes(1);
  await click(button('Skip', group('mixed_digit')));
  await act(async () => release());
  expect(group('mixed_digit')).toBeNull();
  expect(button('Jump to text')).toBeUndefined();
});
