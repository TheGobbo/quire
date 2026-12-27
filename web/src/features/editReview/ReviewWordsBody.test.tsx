// @vitest-environment happy-dom
import { readFileSync } from 'node:fs';
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { beforeAll, expect, it, onTestFinished, vi } from 'vitest';
import * as catalog from '@/client/dictionaryCatalog';
import { replaceTextArgs } from '@/client/editArgs';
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
const input = (id: string) => byId(id) as HTMLInputElement;
const disabled = (id: string) => byId(id).matches(':disabled,[aria-disabled="true"]');
const fill = async (id: string, value: string) => {
  if (id === 'word-filter' && !byId(id)) await click(byId('word-toggle-filter'));
  await act(async () => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(input(id), value);
    input(id).dispatchEvent(new Event('input', { bubbles: true }));
  });
};
const current = () => byId('proofing-paper').querySelector('mark[aria-current=true]');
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
    readChapter: async (node_id, offset = 0, limit = 80) =>
      run({ read_chapter: { node_id, offset, limit, include_inlines: true } }),
    replaceText: async (options) => run({ edit_text: { replace: replaceTextArgs(options) } }),
    undo: async () => run('undo'),
    redo: async () => run('redo'),
    listAcceptedWords: async (filter?: string) => run({ list_accepted_words: filter ? { filter } : {} }),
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
  const text = async () => (await client.readChapter(1)).blocks.map((block) => block.text);
  const reopen = async () => {
    await act(async () => state().setProofingTool('words'));
    await scan();
  };
  return { state, store, scans, client, run, release, onClose, text, reopen };
}

it('explains the limits inside Rules, defers group details and only checks spelling after a requested download', async () => {
  const { scans, state } = await mount();
  expect(byId('btn-edit-open-rules').getAttribute('aria-expanded')).toBe('false');
  expect(byId('word-dictionary').getAttribute('aria-expanded')).toBe('false');
  expect(byId('word-filter')).toBeNull();
  await click(byId('btn-edit-open-rules'));
  const rules = document.querySelector<HTMLElement>('[data-q-slot="word-rules"]')!;
  expect(rules.textContent).toContain('“form” instead of “from”');
  expect(byId('word-language')).toBeNull();
  await click(byId('btn-edit-open-rules'));
  expect(document.body.textContent).not.toContain('“form” instead of “from”');
  await click(byId('btn-edit-open-rules'));
  expect(group('mixed_digit').textContent).toContain('l0ve');
  expect(group('broken_hyphen').textContent).toContain('→ paragraph');
  expect(group('source_marker').textContent).toContain('etext');
  expect(scans.at(-1)).toMatchObject({ include_unknown_words: false, defer_group_details: true });
  expect(group('unknown_word')).toBeNull();
  expect(catalog.downloadStarterDictionary).not.toHaveBeenCalled();
  await click(byId('word-dictionary'));
  expect(byId('btn-edit-open-rules').getAttribute('aria-expanded')).toBe('false');
  const dictionaries = byId('word-language').closest('[data-q-slot="word-dictionaries"]')!;
  expect(dictionaries.textContent).toContain('Book language');
  expect(byId('word-language').getAttribute('aria-label')).toContain('book language');
  await click(byId('word-download'));
  await scan();
  expect(byId('word-dictionary').textContent).toContain('English (US)');
  expect(state().editTool.wordDictionaryId).toBe('en-us');
  expect(scans.at(-1)).toMatchObject({ include_unknown_words: true });
  expect(byId('btn-edit-open-rules').textContent).toContain('3');
  const row = [...document.querySelectorAll<HTMLElement>('[data-testid="word-group-unknown_word"]')]
    .find((el) => el.textContent?.includes('Quireling'))!;
  await click(row);
  await click(byId('word-allow'));
  await scan();
  expect(state().acceptedWords?.words).toContain('Quireling');
});

it('retries a failed starter download in place without changing the selected hit', async () => {
  const { state } = await mount();
  await click(group('mixed_digit'));
  await click(byId('proof-next'));
  await click(byId('word-dictionary'));
  vi.mocked(catalog.downloadStarterDictionary).mockRejectedValueOnce(new QuireError('offline', 'network_error'));
  await click(byId('word-download'));
  expect(byId('word-download').textContent).toContain('Retry');
  expect(state().dictionaries).toHaveLength(0);
  expect(byId('proof-position').textContent).toBe('2 / 2');
  await click(byId('word-download'));
  await scan();
  expect(byId('word-dictionary-en-us').textContent).toContain('Selected');
  expect(byId('proof-position').textContent).toBe('2 / 2');
  expect(group('mixed_digit').getAttribute('aria-current')).toBe('true');
  expect(catalog.downloadStarterDictionary).toHaveBeenCalledTimes(2);
});

it('keeps a disabled dictionary installed and lets Use re-enable it without another download', async () => {
  const { state, scans } = await mount();
  await click(byId('word-dictionary'));
  await click(byId('word-download'));
  await scan();
  await click(byId('btn-edit-open-rules'));
  await click(document.querySelector<HTMLElement>('[aria-label="Unknown words"]')!);
  await scan();
  expect(byId('word-dictionary').textContent).toBe('Spelling off');
  expect(scans.at(-1)?.include_unknown_words).toBe(false);
  await click(byId('word-dictionary'));
  await click(byId('word-dictionary-en-us').querySelector('button')!);
  await scan();
  expect(state().editTool.wordDictionaryId).toBe('en-us');
  expect(scans.at(-1)?.include_unknown_words).toBe(true);
  expect(catalog.downloadStarterDictionary).toHaveBeenCalledTimes(1);
});

it('hides Allow in book for URLs exceeding the accepted-word byte limit', async () => {
  await mount('Visit https://example.com/' + 'a'.repeat(140) + ' today.');
  await click(group('source_marker'));
  expect(byId('word-selected')).toBeTruthy();
  expect(byId('word-allow')).toBeNull();
});

it('allowing and restoring each update the book and create reversible history entries', async () => {
  const { state, store } = await mount();
  const depth = state().structure!.undo_depth;
  store.setState({ hasUnsavedChanges: false });
  await click(group('mixed_digit'));
  await click(button('Allow in book'));
  await scan();
  expect(state().hasUnsavedChanges).toBe(true);
  expect(state().structure?.undo_depth).toBe(depth + 1);
  expect(group('mixed_digit')).toBeNull();
  expect(byId('accepted-words').textContent).toBe('Allowed (1)');
  await click(byId('accepted-words'));
  const allowedRow = byId('word-allowed-list').querySelector('[role="listitem"]')!;
  expect(allowedRow).toBeTruthy();
  expect(allowedRow.querySelector('button')?.getAttribute('aria-label')).toBe('Restore “l0ve”');
  await fill('word-filter', 'l0\u00adve');
  await scan();
  expect(byId('word-allowed-list').textContent).toContain('l0ve');
  await fill('word-filter', 'zzz');
  await scan();
  expect(document.body.textContent).toContain('No allowed words match this filter.');
  await fill('word-filter', '');
  await click(button('Restore'));
  await scan();
  expect(state().structure?.undo_depth).toBe(depth + 2);
  expect(group('mixed_digit')).toBeTruthy();
  await act(async () => state().undo());
  await scan();
  expect(state().acceptedWords?.total).toBe(1);
  expect(group('mixed_digit')).toBeNull();
  await act(async () => state().redo());
  await scan();
  expect(group('mixed_digit')).toBeTruthy();
  expect(state().acceptedWords?.total).toBe(0);
});

it('previews an automatic join on paper and replaces it in place before advancing', async () => {
  const { state, text } = await mount();
  await click(group('broken_hyphen'));
  expect(byId('proof-skip')).toBeNull();
  expect(byId('word-open-find-replace')).toBeNull();
  expect(byId('word-suggestion')).toBeNull();
  expect(input('word-custom-replace').value).toBe('');
  expect(current()?.textContent).toBe('para- graph');
  expect(disabled('word-replace-one')).toBe(true);
  expect(byId('text-result-view')).toBeNull();
  await click(document.querySelector<HTMLElement>('[aria-label="Show suggestions"]')!);
  expect(byId('word-suggestion').textContent).toBe('paragraph');
  await click(byId('word-suggestion'));
  expect(input('word-custom-replace').value).toBe('paragraph');
  expect(disabled('word-replace-one')).toBe(false);
  expect(current()?.textContent).toBe('paragraph');
  expect((await text())[0]).toContain('para- graph');
  await click(byId('word-replace-one'));
  await scan();
  expect((await text())[0]).toContain('a paragraph.');
  expect(group('broken_hyphen')).toBeNull();
  expect(state().activeModal).toMatchObject({ kind: 'proofing', tool: 'words' });
  expect(byId('word-selected')).toBeTruthy();
});

it.each([0, 1])('uses the selected ordinal %i for a single fix among identical hits in one block', async (index) => {
  const { client, text, state } = await mount('First l0ve and second l0ve.');
  const calls = vi.spyOn(client, 'replaceText');
  const version = state().structure!.state_version;
  if (index) await click(byId('proof-next'));
  expect(current()?.getAttribute('data-ed-mark-key')).toBe('1:0:' + index);
  expect(byId('text-result-view')).toBeNull();
  expect(disabled('word-replace-one')).toBe(true);
  await fill('word-custom-replace', 'l0ve');
  expect(disabled('word-replace-one')).toBe(true);
  expect(current()?.textContent).toBe('l0ve');
  await fill('word-custom-replace', 'love');
  expect(current()?.textContent).toBe('love');
  await click(byId('word-replace-one'));
  await scan();
  expect(calls.mock.calls.filter(([opts]) => !opts.dryRun)).toEqual([[expect.objectContaining({
    find: 'l0ve', replace: 'love', wholeWord: true, caseSensitive: false, regex: false, includeTitles: true,
    captionPlacements: false, expectedStateVersion: version, only: [{ node_id: 1, block_index: 0, ordinal: index }],
  })]]);
  expect(await text()).toEqual([index ? 'First l0ve and second love.' : 'First love and second l0ve.']);
  expect(byId('proof-position')).toBeNull();
  expect(byId('proof-next')).toBeNull();
  expect(byId('proof-prev')).toBeNull();
  expect(input('word-custom-replace').value).toBe('');
  expect(current()?.textContent).toBe('l0ve');
  expect(byId('word-replace-all')).toBeNull();
});

it('addresses an inline footnote between two host matches by its reading-order ordinal', async () => {
  const { client } = await mount('First l0ve.[^n] Last l0ve.\n\n[^n]: Middle l0ve.');
  await click(byId('proof-next'));
  expect(byId('proof-position').textContent).toBe('2 / 3');
  expect(current()?.getAttribute('data-ed-mark-key')).toBe('1:0:1');
  await fill('word-custom-replace', 'love');
  await click(byId('word-replace-one'));
  await scan();
  const [block] = (await client.readChapter(1)).blocks;
  expect(block.text).toContain('First l0ve.');
  expect(block.text).toContain('Last l0ve.');
  expect(block.inlines).toContainEqual({ type: 'footnote', data: [{ type: 'text', data: 'Middle love.' }] });
  expect(byId('proof-position').textContent).toBe('2 / 2');
});

it('replaces all hits only inside the selected scan scope', async () => {
  const { state, client, text } = await mount('l0ve and l0ve.\n\n# Other\n\nStill l0ve.');
  await act(async () => { await state().selectNode(1, true); });
  await click(byId('find-scope-current'));
  await scan();
  await fill('word-custom-replace', 'love');
  const requestAll = async () => {
    await click(byId('word-replace-menu'));
    expect(byId('word-replace-all').textContent).toBe('Replace all (2)');
    await click(byId('word-replace-all'));
    await scan();
  };
  await requestAll();
  expect(byId('word-replace-confirm').textContent).toContain('Replace “l0ve” with “love”?');
  expect(byId('word-replace-confirm').textContent).toContain('Current chapter only');
  expect(byId('word-confirm-all').textContent).toBe('Apply 2 changes');
  expect(byId('word-review-in-find')).toBeNull();
  await click(byId('word-cancel-all'));
  expect(await text()).toEqual(['l0ve and l0ve.']);
  expect(input('word-custom-replace').value).toBe('love');
  await requestAll();
  await click(byId('word-confirm-all'));
  await scan();
  expect(await text()).toEqual(['love and love.']);
  expect((await client.readChapter(2)).blocks[0].text).toBe('Still l0ve.');
  expect(byId('review-words-dialog')).toBeTruthy();
  expect(group('mixed_digit')).toBeNull();
});

it('highlights a literal spelling for inspection and edits only the separate whole word', async () => {
  const { state, text } = await mount('An e\u00adtext with l0ve. Another etext.');
  await fill('word-filter', 'etext');
  await scan();
  await click(group('source_marker'));
  expect(byId('proof-open-text')).toBeTruthy();
  expect(current()?.textContent).toBe('e\u00adtext');
  expect(byId('review-words-dialog').querySelectorAll('mark')).toHaveLength(1);
  await fill('word-custom-replace', 'text');
  expect(byId('word-replace-one')).toBeNull();
  expect(byId('word-replace-menu')).toBeNull();
  expect(byId('text-result-view')).toBeNull();
  await click(byId('word-open-find-replace'));
  expect(state().activeModal).toMatchObject({ kind: 'proofing', tool: 'find' });
  expect(state().editTool).toMatchObject({
    findQuery: 'e\u00adtext', replaceText: 'text', wholeWord: false, caseSensitive: false,
    regex: false, includeTitles: true, skippedKeys: [],
  });
  await click(byId('btn-back-to-review-words'));
  await scan();
  expect(state().editTool.returnToWords).toBeUndefined();
  expect(input('word-filter').value).toBe('etext');
  expect(group('source_marker').getAttribute('aria-current')).toBe('true');
  expect(byId('proof-position').textContent).toBe('1 / 2');
  await click(byId('proof-next'));
  await fill('word-custom-replace', 'text');
  expect(byId('word-replace-menu')).toBeNull();
  expect(current()?.textContent).toBe('text');
  await click(byId('word-replace-one'));
  await scan();
  expect(await text()).toEqual(['An e\u00adtext with l0ve. Another text.']);
});

it('uses the same reviewed positions for paper, navigation, confirmation, apply and undo', async () => {
  const source = 'pgdp-based pgdp pgdp’s PGDP.';
  const { state, text } = await mount(source);
  const paper = byId('proofing-paper');
  const marks = paper.querySelectorAll<HTMLElement>('mark');
  expect(Array.from(marks, (hit) => hit.textContent)).toEqual(['pgdp', 'PGDP']);
  expect(current()?.getAttribute('data-ed-mark-key')).toBe('1:0:1');
  await click(marks[1]);
  expect(byId('proof-position').textContent).toBe('2 / 2');
  expect(current()?.getAttribute('data-ed-mark-key')).toBe('1:0:3');
  await fill('word-custom-replace', 'proof');
  expect(paper.textContent).toContain('pgdp-based proof pgdp’s proof.');
  await click(byId('word-replace-menu'));
  await click(byId('word-replace-all'));
  await scan();
  expect(byId('word-confirm-all').textContent).toBe('Apply 2 changes');
  expect(byId('word-replace-confirm').textContent).toContain('2 more matches outside this review');
  expect(await text()).toEqual([source]);
  await click(byId('word-confirm-all'));
  await scan();
  expect(await text()).toEqual(['pgdp-based proof pgdp’s proof.']);
  await act(async () => state().undo());
  expect(await text()).toEqual([source]);
});

it('carries only the reviewed selection into Find and restores the original draft on Back', async () => {
  const source = 'pgdp-based pgdp pgdp’s PGDP.';
  const { state, text } = await mount(source);
  await click(byId('proof-next'));
  await fill('word-custom-replace', 'proof');
  const review = async () => {
    await click(byId('word-replace-menu'));
    await click(byId('word-replace-all'));
    await scan();
    await click(byId('word-review-in-find'));
    await scan();
    expect(state().editTool).toMatchObject({
      findQuery: 'pgdp', replaceText: 'proof', wholeWord: true, regex: false, caseSensitive: false,
      includeTitles: true, skippedKeys: ['1:0:0', '1:0:2'], currentOccurrenceKey: '1:0:0',
    });
    expect(byId('btn-replace-apply').textContent).toBe('Apply 2 changes');
    expect(await text()).toEqual([source]);
  };
  await review();
  // The extra matches temporarily disappear when the draft already matches their spelling.
  await fill('input-replace-text', 'pgdp');
  await scan();
  await fill('input-replace-text', 'editor');
  await scan();
  expect(state().editTool.skippedKeys).toEqual(['1:0:0', '1:0:2']);
  expect(byId('btn-replace-apply').textContent).toBe('Apply 2 changes');
  await click(byId('btn-back-to-review-words'));
  await scan();
  expect(byId('dialog-dirty-guard')).toBeNull();
  expect(byId('proof-position').textContent).toBe('2 / 2');
  expect(input('word-custom-replace').value).toBe('proof');
  expect(current()?.textContent).toBe('proof');
  await review();
  await click(byId('btn-replace-apply'));
  await scan();
  expect(await text()).toEqual(['pgdp-based proof pgdp’s proof.']);
  await act(async () => state().undo());
  expect(await text()).toEqual([source]);
});

it('keeps the direct confirmation when per-placement search would shift the excluded matches', async () => {
  const { client, text } = await mount('pgdp-based pgdp PGDP.');
  const replace = client.replaceText;
  vi.spyOn(client, 'replaceText').mockImplementation(async (options) => {
    const report = await replace(options);
    return options.captionPlacements && options.replace === undefined
      ? { ...report, matches: report.matches + 1 } : report;
  });
  await fill('word-custom-replace', 'proof');
  await click(byId('word-replace-menu'));
  await click(byId('word-replace-all'));
  await scan();
  expect(byId('word-review-in-find')).toBeNull();
  expect(byId('word-confirm-all').textContent).toBe('Apply 2 changes');
  await click(byId('word-confirm-all'));
  await scan();
  expect(await text()).toEqual(['pgdp-based proof proof.']);
});

it('keeps sparse ordinals across occurrence pages and excludes unreviewed case variants', async () => {
  const { text } = await mount('pgdp-based ' + 'pgdp '.repeat(25) + 'PGDP.');
  await fill('word-custom-replace', 'pgdp');
  await click(byId('proof-prev'));
  expect(byId('proof-position').textContent).toBe('26 / 26');
  expect(current()?.getAttribute('data-ed-mark-key')).toBe('1:0:26');
  expect(current()?.textContent).toBe('pgdp');
  await click(byId('word-replace-menu'));
  await click(byId('word-replace-all'));
  await scan();
  expect(byId('word-replace-confirm').textContent).toContain('1 more match outside this review');
  expect(byId('word-confirm-all').textContent).toBe('Apply 1 change');
  await click(byId('word-confirm-all'));
  await scan();
  expect(await text()).toEqual(['pgdp-based ' + 'pgdp '.repeat(25) + 'pgdp.']);
});

it('hides for the session without dirtying the book or guarding dismissal, then shows the hidden rows', async () => {
  const { state, store, onClose, reopen } = await mount();
  store.setState({ hasUnsavedChanges: false });
  await click(group('mixed_digit'));
  await click(button('Hide for now'));
  expect(group('mixed_digit')).toBeNull();
  expect(state().hasUnsavedChanges).toBe(false);
  await click(byId('btn-edit-review-close'));
  expect(onClose).toHaveBeenCalledOnce();
  expect(byId('dialog-dirty-guard')).toBeNull();
  await reopen();
  expect(group('mixed_digit')).toBeNull();
  await click(button('Show hidden (1)'));
  expect(group('mixed_digit')).toBeTruthy();
  expect(state().editTool.wordSkips).toEqual([]);
});

it('keeps review settings across Find and closing and resets them with the next project', async () => {
  const { state, reopen } = await mount();
  await click(group('source_marker'));
  await click(byId('word-hide'));
  await act(async () => state().patchEditTool({
    wordDictionaryId: '', wordChecks: { ...state().editTool.wordChecks, include_source_markers: false },
  }));
  await click(byId('btn-edit-open-rules'));
  await fill('word-filter', 'l0ve');
  await scan();
  await click(byId('proof-next'));
  await fill('word-custom-replace', 'love');
  await act(async () => {
    input('word-filter').dispatchEvent(new KeyboardEvent('keydown', { key: 'f', ctrlKey: true, bubbles: true }));
  });
  expect(state().activeModal).toMatchObject({ kind: 'proofing', tool: 'find' });
  await click(byId('btn-edit-review-close'));
  expect(state().editTool.returnToWords).toBeUndefined();
  await reopen();
  expect(byId('btn-edit-open-rules').getAttribute('aria-expanded')).toBe('false');
  expect(input('word-filter').value).toBe('l0ve');
  expect(byId('proof-position').textContent).toBe('2 / 2');
  expect(state().editTool).toMatchObject({
    wordDictionaryId: '', wordChecks: { include_source_markers: false },
    wordSkips: [{ key: 'source_marker:etext' }], wordSelectedKey: 'mixed_digit:l0ve', wordOccurrenceIndex: 1,
  });
  await click(byId('btn-edit-review-close'));
  const gen = state().projectGen;
  await act(async () => { await state().importManuscript(makeFile('new.md', '# New\n\n1nk.')); });
  expect(state().projectGen).toBeGreaterThan(gen);
  expect(state().editTool.wordDictionaryId).toBeUndefined();
  expect(state().editTool).toMatchObject({
    wordFilter: '', wordChecks: { include_source_markers: true },
    wordSkips: [], wordSelectedKey: null, wordOccurrenceIndex: 0,
  });
});

it('never shows a late scan from a superseded filter and runs just the last queued search', async () => {
  const { release, scans } = await mount(undefined, true);
  for (const value of ['love', 'etext']) {
    await fill('word-filter', value);
    await scan();
  }
  expect(scans).toHaveLength(1);
  await act(async () => release());
  await scan();
  expect(scans.map((s) => s.filter)).toEqual(['', 'etext']);
  expect(group('source_marker')).toBeTruthy();
  expect(group('mixed_digit')).toBeNull();
  expect(byId('word-selected').textContent).toBe('etext');
});

it('keeps the newest selection when a previous occurrence reply arrives late', async () => {
  const { client, state } = await mount();
  const read = client.listWordOccurrences;
  let resume!: () => void;
  const gate = new Promise<void>((resolve) => { resume = resolve; });
  const pending = vi.spyOn(client, 'listWordOccurrences').mockImplementationOnce(async (...args) => {
    const page = await read(...args);
    await gate;
    return page;
  });
  await click(group('broken_hyphen'));
  expect(pending).toHaveBeenCalledOnce();
  await click(group('source_marker'));
  expect(byId('word-selected').textContent).toBe('etext');
  await act(async () => resume());
  expect(state().editTool.wordSelectedKey).toBe('source_marker:etext');
  expect(current()?.textContent).toBe('etext');
  expect(input('word-custom-replace').value).toBe('');
});

it('discards a superseded paper diff while a new replacement is being typed', async () => {
  const { client } = await mount('The l0ve story.');
  const read = client.replaceText;
  let resume!: () => void;
  const gate = new Promise<void>((resolve) => { resume = resolve; });
  const calls = vi.spyOn(client, 'replaceText').mockImplementationOnce(async (options) => {
    const page = await read(options);
    await gate;
    return page;
  });
  for (const value of ['lo', 'lov', 'love']) await fill('word-custom-replace', value);
  expect(calls).toHaveBeenCalledOnce();
  await act(async () => resume());
  expect(calls.mock.calls.map(([query]) => query.replace)).toEqual(['lo', 'love']);
  expect(current()?.textContent).toBe('love');
});

it('keeps unchanged spellings in reading order while previewing a change of case', async () => {
  await mount('l0ve L0ve l0ve.');
  await fill('word-custom-replace', 'L0ve');
  await click(byId('proof-next'));
  expect(current()?.getAttribute('data-ed-mark-key')).toBe('1:0:1');
  await click(byId('proofing-paper').querySelector<HTMLElement>('mark[data-ed-mark-key="1:0:2"]')!);
  expect(byId('proof-position').textContent).toBe('3 / 3');
  expect(current()?.textContent).toBe('L0ve');
});

it('keeps the selected group and hidden count across rule changes, rescans and reopening a paged list', async () => {
  const words = Array.from({ length: 32 }, (_, i) => 'typo' + i + 'word');
  const { scans, reopen } = await mount(words.join(' '));
  const all = () => [...document.querySelectorAll<HTMLElement>('[data-testid="word-group-mixed_digit"]')];
  expect(all().length).toBeLessThan(20);
  await click(button('Load more'));
  expect(scans.at(-1)?.offset).toBe(20);
  expect(byId('word-load-more')).toBeNull();
  const list = byId('word-groups');
  await act(async () => {
    list.scrollTop = 25 * 40;
    list.dispatchEvent(new Event('scroll'));
    await vi.runOnlyPendingTimersAsync();
  });
  const row = all().at(-1)!;
  const name = row.querySelector('strong')!.textContent;
  await click(row);
  await click(byId('btn-edit-open-rules'));
  await click(document.querySelector<HTMLElement>('[aria-label="Source markers"]')!);
  await scan();
  expect(byId('word-selected').textContent).toBe(name);
  await click(byId('btn-edit-review-close'));
  await reopen();
  expect(byId('word-selected').textContent).toBe(name);
  await click(byId('word-hide'));
  const count = () => byId('word-list-flagged').textContent;
  expect(count()).toBe('To review (31)');
  await click(byId('btn-words-rescan'));
  await scan();
  expect(count()).toBe('To review (31)');
  await fill('word-filter', name);
  await scan();
  expect(count()).toBe('To review (0)');
  await fill('word-filter', '');
  await scan();
  expect(count()).toBe('To review (31)');
});

it('steps across occurrence pages, wraps both ways and jumps from a paper mark', async () => {
  const { client, reopen } = await mount(Array<string>(54).fill('l0ve').join(' '));
  const read = vi.spyOn(client, 'listWordOccurrences');
  const marks = vi.spyOn(client, 'replaceText');
  const next = byId('proof-next');
  next.focus();
  for (let n = 1; n <= 25; n++) {
    await act(async () => { next.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true })); });
  }
  expect(document.activeElement).toBe(next);
  expect(marks).not.toHaveBeenCalled();
  expect(read).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({ offset: 25, limit: 25 }), null);
  expect(byId('proof-position').textContent).toBe('26 / 54');
  expect(current()?.getAttribute('data-ed-mark-key')).toBe('1:0:25');
  await click(byId('btn-edit-review-close'));
  await reopen();
  expect(byId('proof-position').textContent).toBe('26 / 54');
  await click(byId('proofing-paper').querySelector<HTMLElement>('mark[data-ed-mark-key="1:0:0"]')!);
  await click(byId('proof-prev'));
  expect(byId('proof-position').textContent).toBe('54 / 54');
  expect(current()?.getAttribute('data-ed-mark-key')).toBe('1:0:53');
  await click(byId('proof-next'));
  expect(byId('proof-position').textContent).toBe('1 / 54');
});

it('reconciles an allowed spelling after a lost reply without submitting the edit twice', async () => {
  const { state, client } = await mount();
  const depth = state().structure!.undo_depth;
  const accept = client.acceptWords;
  const write = vi.spyOn(client, 'acceptWords').mockImplementationOnce(async (...args) => {
    await accept(...args);
    throw new QuireError('Lost reply', 'network_error');
  });
  await click(group('mixed_digit'));
  await click(byId('word-allow'));
  await scan();
  expect(write).toHaveBeenCalledOnce();
  expect(state().structure?.undo_depth).toBe(depth + 1);
  expect(state().acceptedWords?.total).toBe(1);
  expect(group('mixed_digit')).toBeNull();
  await click(byId('accepted-words'));
  const remove = client.removeAcceptedWords;
  const restore = vi.spyOn(client, 'removeAcceptedWords').mockImplementationOnce(async (...args) => {
    await remove(...args);
    throw new QuireError('Lost reply', 'network_error');
  });
  await click(button('Restore'));
  await scan();
  expect(restore).toHaveBeenCalledOnce();
  expect(state().structure?.undo_depth).toBe(depth + 2);
  expect(state().acceptedWords?.total).toBe(0);
  expect(group('mixed_digit')).toBeTruthy();
});

it('recovers a lost single-fix reply without also replacing the next occurrence', async () => {
  const { client, text } = await mount('First l0ve and second l0ve.');
  await fill('word-custom-replace', 'love');
  const replace = client.replaceText;
  const write = vi.spyOn(client, 'replaceText').mockImplementationOnce(async (options) => {
    await replace(options);
    throw new QuireError('Lost reply', 'network_error');
  });
  await click(byId('word-replace-one'));
  await scan();
  expect(write.mock.calls.filter(([opts]) => !opts.dryRun)).toHaveLength(1);
  expect(await text()).toEqual(['First love and second l0ve.']);
  expect(byId('proof-position')).toBeNull();
  expect(byId('proof-next')).toBeNull();
  expect(byId('proof-prev')).toBeNull();
  expect(input('word-custom-replace').value).toBe('');
});

it('leaves a newer selection in place when a write confirms late', async () => {
  const { client, state } = await mount();
  await click(group('mixed_digit'));
  const allow = client.acceptWords;
  let resume!: () => void;
  const gate = new Promise<void>((resolve) => { resume = resolve; });
  vi.spyOn(client, 'acceptWords').mockImplementationOnce(async (...args) => {
    await gate;
    return allow(...args);
  });
  await click(byId('word-allow'));
  await click(group('source_marker'));
  await act(async () => resume());
  await scan();
  expect(state().acceptedWords?.words).toEqual(['l0ve']);
  expect(byId('word-selected').textContent).toBe('etext');
  expect(current()?.textContent).toBe('etext');
});

it('keeps a refused fix ready for correction without advancing or retrying the write', async () => {
  const { state, client, text } = await mount('l0ve and l0ve.');
  await click(byId('proof-next'));
  await fill('word-custom-replace', 'love');
  const write = vi.spyOn(client, 'replaceText').mockRejectedValueOnce(new QuireError('Refused', 'invalid_input'));
  await click(byId('word-replace-one'));
  await scan();
  expect(write.mock.calls.filter(([opts]) => !opts.dryRun)).toHaveLength(1);
  expect(await text()).toEqual(['l0ve and l0ve.']);
  expect(input('word-custom-replace').value).toBe('love');
  expect(state().editTool.wordOccurrenceIndex).toBe(1);
});

it.each(['l0ve', 'L0ve'])('can change case to %s without counting identical hits as edits', async (spelling) => {
  const { text } = await mount('L0ve is here. More l0ve.');
  await fill('word-custom-replace', spelling);
  expect(disabled('word-replace-one')).toBe(spelling === 'L0ve');
  await click(byId('proof-next'));
  expect(disabled('word-replace-one')).toBe(spelling === 'l0ve');
  expect(disabled('word-replace-menu')).toBe(false);
  await click(byId('word-replace-menu'));
  await click(byId('word-replace-all'));
  await scan();
  expect(byId('word-replace-confirm').textContent).toContain('Replace all 2 occurrences?');
  const changed = spelling === 'l0ve' ? 'L0ve' : 'l0ve';
  expect(byId('word-replace-confirm').textContent).toContain(`Replace “${changed}” with “${spelling}”?`);
  expect(byId('word-confirm-all').textContent).toBe('Apply 1 change');
  await click(byId('word-confirm-all'));
  await scan();
  expect(await text()).toEqual([spelling + ' is here. More ' + spelling + '.']);
});

it('checks the entire scope for a case change even when the current page already matches', async () => {
  await mount(Array(50).fill('l0ve').join(' ') + ' L0ve.');
  await fill('word-custom-replace', 'l0ve');
  expect(disabled('word-replace-one')).toBe(true);
  expect(byId('text-result-view')).toBeNull();
  await click(byId('word-replace-menu'));
  await click(byId('word-replace-all'));
  await scan();
  expect(byId('word-replace-confirm').textContent).toContain('Replace “L0ve” with “l0ve”?');
  expect(byId('word-confirm-all').textContent).toBe('Apply 1 change');
});

it('lists unlisted occurrences and previews After diffs when mixed casing switches to search coordinates', async () => {
  await mount('L0ve.\n\n' + Array<string>(420).fill('l0ve').join(' ') + '.');
  await fill('word-custom-replace', 'L0ve');
  expect(byId('proof-position').textContent).toBe('1 / 421');
  await click(byId('proof-prev'));
  expect(byId('proof-position').textContent).toBe('421 / 421');
  expect(current()?.getAttribute('data-ed-mark-key')).toBe('1:1:419');
  expect(current()?.textContent).toBe('L0ve');
});

it('reconciles an out-of-band state_version advance on rescan instead of deadlocking on scanError', async () => {
  const { run, state, store } = await mount('The l0ve and etext.');
  const initialVersion = state().structure!.state_version;
  // Simulate a layout-only edit (such as changing Book Language via Review Words' own button)
  // that advances both live `state_version` and `volumeSettings.state_version` while leaving
  // `structure.state_version` at `initialVersion`.
  const accepted = run({ accept_words: { words: ['etext'], expected_state_version: initialVersion } });
  const liveVersion = accepted.state_version;
  await act(async () => {
    const vs = state().volumeSettings;
    if (vs) store.setState({ volumeSettings: { ...vs, state_version: liveVersion } });
    else store.setState({ volumeSettings: { state_version: liveVersion } as NonNullable<ReturnType<typeof state>['volumeSettings']> });
  });
  await click(byId('btn-words-rescan'));
  await scan();
  expect(state().structure!.state_version).toBe(liveVersion);
  expect(group('source_marker')).toBeNull();
  expect(group('mixed_digit')).toBeTruthy();
});

it('falls back to the first group when a change in scope or rules removes the selection', async () => {
  const { state } = await mount('The etext has l0ve and para- graph.');
  await act(async () => { state().patchEditTool({ wordGroupIndex: 120 }); });
  await click(byId('find-scope-current'));
  expect(state().editTool.wordGroupIndex).toBe(0);
  await act(async () => { state().patchEditTool({ wordGroupIndex: 95 }); });
  await click(byId('btn-edit-open-rules'));
  await click(document.querySelector<HTMLElement>('[aria-label="Scanning errors"]')!);
  await scan();
  expect(state().editTool.wordGroupIndex).toBe(0);
  expect(byId('word-selected').textContent).toBe('etext');
});

it('keeps full review scope when previewing a group that touches a shared image caption', async () => {
  const { client } = await mount('A l0ve story.');
  const baseOcc = client.listWordOccurrences;
  vi.spyOn(client, 'listWordOccurrences').mockImplementation(async (...args) => ({
    ...(await baseOcc(...args)),
    has_shared_caption: true,
  }));
  const replaceSpy = vi.spyOn(client, 'replaceText');
  await click(byId('btn-words-rescan'));
  await scan();
  expect(replaceSpy).toHaveBeenCalledWith(expect.objectContaining({
    dryRun: true,
    scopeNodeIds: undefined,
    ownOnly: false,
  }));
});

it('uses singular nouns in the Review Words summary when a single group or hit is flagged', async () => {
  await mount('l0ve');
  const tab = byId('word-list-flagged');
  expect(tab.textContent).toBe('To review (1)');
  expect(tab.getAttribute('data-q-tip')).toBe('1 group · 1 hit · 2 words scanned');
});

it('keeps confirmed Allowed total across filter clear, hides stale read error during healthy filtered reads, and restores cleanly', async () => {
  const { state, store, client } = await mount('The l0ve and etext.');
  await click(group('mixed_digit'));
  await click(byId('word-allow'));
  await scan();
  await click(group('source_marker'));
  await click(byId('word-allow'));
  await scan();
  expect(state().acceptedWords?.total).toBe(2);
  // Simulate an initially failed unfiltered read while filtered reads succeed.
  const baseList = client.listAcceptedWords;
  let unfilteredCalls = 0;
  let failUnfiltered = true;
  vi.spyOn(client, 'listAcceptedWords').mockImplementation(async (filter?: string) => {
    if (!filter) {
      unfilteredCalls += 1;
      if (failUnfiltered) throw new QuireError('Temporary failure', 'network_error');
    }
    return baseList(filter);
  });
  await act(async () => { store.setState({ acceptedWords: null }); });
  await scan();
  await click(byId('accepted-words'));
  await fill('word-filter', 'l0ve');
  await scan();
  expect(byId('accepted-words').textContent).toBe('Allowed (2)');
  expect(byId('word-allowed-list').textContent).toContain('l0ve');
  expect(document.body.textContent).not.toContain('could not be updated');

  // Clearing the filter while the replacement unfiltered read is still pending keeps Allowed (2),
  // shows a loading spinner instead of resurrecting the stale failure, and recovers when resolved.
  const callsBeforeClear = unfilteredCalls;
  let releaseRetry: (() => void) | undefined;
  const retryGate = new Promise<void>((resolve) => { releaseRetry = resolve; });
  vi.spyOn(client, 'listAcceptedWords').mockImplementation(async (filter?: string) => {
    if (!filter) {
      unfilteredCalls += 1;
      await retryGate;
      if (failUnfiltered) throw new QuireError('Temporary failure', 'network_error');
    }
    return baseList(filter);
  });
  await fill('word-filter', '');
  await act(async () => { await Promise.resolve(); });
  expect(unfilteredCalls).toBeGreaterThan(callsBeforeClear);
  expect(byId('accepted-words').textContent).toBe('Allowed (2)');
  expect(document.body.textContent).not.toContain('could not be updated');
  releaseRetry!();
  await scan();
  expect(byId('accepted-words').textContent).toBe('Allowed (2)');

  // Restore works directly from a filtered read even when the unfiltered read is still failing.
  await fill('word-filter', 'l0ve');
  await scan();
  failUnfiltered = false;
  const restoreBtn = button('Restore');
  expect(restoreBtn.getAttribute('aria-label')).toBe('Restore “l0ve”');
  await click(restoreBtn);
  await scan();
  expect(state().acceptedWords?.total).toBe(1);
  expect(byId('accepted-words').textContent).toBe('Allowed (1)');
  await click(byId('word-list-flagged'));
  await scan();
  expect(group('mixed_digit')).toBeTruthy();
});

it('clamps oversized word filter pastes by Unicode scalar values even when volumeSettings is null', async () => {
  const { state, store, client } = await mount('The l0ve and etext.');
  const maxChars = state().structure!.bounds.edit.max_word_filter_chars;
  // Simulate a failed volume switch clearing volumeSettings while editable structure stays mounted.
  await act(async () => { store.setState({ volumeSettings: null }); });
  const spy = vi.spyOn(client, 'listAcceptedWords');
  await click(byId('accepted-words'));

  // 175,000 BMP CJK characters clamp cleanly to maxChars (4,096) even with volumeSettings null.
  await fill('word-filter', '漢'.repeat(175_000));
  await scan();
  expect([...state().editTool.wordFilter]).toHaveLength(maxChars);
  expect(spy).toHaveBeenCalledWith('漢'.repeat(maxChars));

  // 2,049 supplementary-plane scalar values (4,098 UTF-16 code units) are preserved intact,
  // matching Rust's `str::chars().count()`, and maxChars + 1 clamps cleanly without split surrogates.
  const astralOk = '𠀀'.repeat(2_049);
  await fill('word-filter', astralOk);
  await scan();
  expect(state().editTool.wordFilter).toBe(astralOk);

  await fill('word-filter', '𠀀'.repeat(maxChars + 5));
  await scan();
  expect([...state().editTool.wordFilter]).toHaveLength(maxChars);
  expect(state().editTool.wordFilter).toBe('𠀀'.repeat(maxChars));
});

it('clears stale filtered Allowed errors across Rescan, clear-and-reenter, and tab switches while pending', async () => {
  const { client } = await mount('The l0ve and etext.');
  await click(byId('word-allow'));
  await scan();
  await click(byId('accepted-words'));
  await scan();
  expect(byId('accepted-words').textContent).toBe('Allowed (1)');

  const baseList = client.listAcceptedWords.bind(client);
  let mode: 'fail' | 'hold' = 'fail';
  let release: () => void = () => {};
  vi.spyOn(client, 'listAcceptedWords').mockImplementation(async (filter?: string) => {
    if (filter) {
      if (mode === 'fail') throw new QuireError('Filtered read failed', 'network_error');
      await new Promise<void>((resolve) => { release = resolve; });
    }
    return baseList(filter);
  });

  // 1. Trigger a failed filtered read.
  await fill('word-filter', 'l0ve');
  await scan();
  expect(document.body.textContent).toContain('could not be updated');
  expect(byId('accepted-words').textContent).toBe('Allowed (1)');

  // 2. Rescan while replacement filtered read is pending clears stale error immediately.
  mode = 'hold';
  await click(byId('btn-words-rescan'));
  await act(async () => { await Promise.resolve(); });
  expect(document.body.textContent).not.toContain('could not be updated');
  release();
  await scan();
  expect(byId('word-allowed-list').textContent).toContain('l0ve');

  // 3. Fail again, then clear and re-enter the same query while held pending.
  mode = 'fail';
  await fill('word-filter', 'l0v');
  await scan();
  expect(document.body.textContent).toContain('could not be updated');
  mode = 'hold';
  await fill('word-filter', '');
  await act(async () => { await Promise.resolve(); });
  await fill('word-filter', 'l0v');
  await act(async () => { await Promise.resolve(); });
  expect(document.body.textContent).not.toContain('could not be updated');
  release();
  await scan();
  expect(byId('word-allowed-list').textContent).toContain('l0ve');

  // 4. Fail again, leave Allowed for To review and return while held pending.
  mode = 'fail';
  await fill('word-filter', 'l0ve');
  await scan();
  expect(document.body.textContent).toContain('could not be updated');
  mode = 'hold';
  await click(byId('word-list-flagged'));
  await act(async () => { await Promise.resolve(); });
  await click(byId('accepted-words'));
  await act(async () => { await Promise.resolve(); });
  expect(document.body.textContent).not.toContain('could not be updated');
  release();
  await scan();
  expect(byId('word-allowed-list').textContent).toContain('l0ve');
});

it('does not trigger a redundant filtered retry when an initial unfiltered Allowed read finishes at the same revision', async () => {
  const { client, store, state } = await mount('The l0ve and etext.');
  await click(byId('word-allow'));
  await scan();

  const baseList = client.listAcceptedWords.bind(client);
  let releaseUnfiltered: () => void = () => {};
  let unfilteredCalls = 0;
  let filteredCalls = 0;
  // Install the interception BEFORE clearing cached acceptedWords so the immediate refresh effect
  // is deterministically captured and held open while the filtered query fails.
  vi.spyOn(client, 'listAcceptedWords').mockImplementation(async (filter?: string) => {
    if (!filter) {
      unfilteredCalls += 1;
      await new Promise<void>((resolve) => { releaseUnfiltered = resolve; });
      return baseList();
    }
    filteredCalls += 1;
    throw new QuireError('Filtered read failed', 'network_error');
  });

  await act(async () => { store.setState({ acceptedWords: null }); });
  await act(async () => { await Promise.resolve(); });
  expect(unfilteredCalls).toBe(1);
  expect(state().acceptedWords).toBeNull();

  await click(byId('accepted-words'));
  await fill('word-filter', 'l0ve');
  await scan();
  expect(filteredCalls).toBe(1);
  expect(document.body.textContent).toContain('could not be updated');
  expect(state().acceptedWords).toBeNull();

  // Resolving the held unfiltered read at the same revision updates acceptedWords without
  // launching a redundant filtered read against the unchanged request key.
  releaseUnfiltered();
  await scan();
  expect(state().acceptedWords?.total).toBe(1);
  expect(filteredCalls).toBe(1);
  expect(byId('accepted-words').textContent).toBe('Allowed (1)');
});
