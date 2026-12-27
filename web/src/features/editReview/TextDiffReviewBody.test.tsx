// @vitest-environment happy-dom
import { readFileSync } from 'node:fs';
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { beforeAll, expect, it, onTestFinished, vi } from 'vitest';
import { replaceTextArgs, smartTypographyArgs } from '@/client/editArgs';
import {
  type Inline, QuireError, type ReplaceTextOptions, type SmartTypographyOptions, type StructurePolicy,
} from '@/client/types';
import type { CoreCommand } from '@/client/generated/core';
import { TextEditView } from '@/features/canvas/TextEditView';
import { I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { createMockClient, makeFile, makePreview } from '@/state/store/testHarness';
import { runCore } from '@/state/store/testRealCore';
import type { EditToolState } from '@/state/store/types';
import { StudioStoreContext } from '@/state/studioStore';
import { initSync, WasmQuireSession } from '@/wasm-pkg/quire_wasm.js';
import { RibbonFind } from '@/features/ribbon/RibbonFind';
import { ProofingDialog } from './ProofingDialog';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

beforeAll(() => {
  initSync({ module: readFileSync('src/wasm-pkg/quire_wasm_bg.wasm') });
});

function gate() {
  let release!: () => void;
  const wait = new Promise<void>((resolve) => { release = resolve; });
  return { wait, release: () => act(async () => release()) };
}

// Exercise the real write, structure refresh, scan and inline renderer. Hold only the delivery
// of a reply, so the new version can be reviewed while Apply is still refreshing Spread.
async function mount(
  mode: 'smart' | 'find',
  hold?: 'initial' | 'sample' | 'chapter' | 'refusal' | 'unchanged' | 'silent' | 'totals' | 'secondChapter' | 'more' |
    'reread',
  source = '# Chapter\n\nFirst...\n\nSecond... near -- jetty.',
  structure: StructurePolicy = 'auto',
) {
  const engine = new WasmQuireSession();
  const preview = gate();
  const reply = gate();
  const run = (cmd: CoreCommand) => runCore(engine, cmd);
  let applied = false;
  const reads: number[] = [];
  const totals: number[] = [];
  const writes: (ReplaceTextOptions | SmartTypographyOptions)[] = [];
  const review = async (cmd: CoreCommand, opts: ReplaceTextOptions | SmartTypographyOptions) => {
    const { dryRun, samples, skip } = opts;
    const limit = samples?.limit;
    if (!dryRun) writes.push(opts);
    if (!dryRun && hold === 'refusal') throw new QuireError('Refused', 'invalid_input');
    const result = run(cmd);
    if (dryRun && skip && hold === 'reread') await reply.wait;
    if (dryRun && limit === 0) {
      totals.push(result.state_version);
      if ((hold === 'totals' && totals.length === 1) || (hold === 'silent' && totals.length === 2)) {
        await reply.wait;
      }
    }
    if (!dryRun) applied = true;
    // The full chapter window is distinct from totals, the review list's short page and a reread.
    if (dryRun && limit === 200 && !skip) {
      reads.push(result.state_version);
      if ((hold === 'initial' && reads.length === 1) || (hold === 'sample' && reads.length === 2)) {
        await reply.wait;
      }
    }
    return result;
  };
  const client = createMockClient({
    importManuscript: async (name, bytes) =>
      JSON.parse(engine.import_source_named(name, bytes, JSON.stringify(structure))),
    undo: async (version) => run(version === undefined ? 'undo' : { undo_at: version }),
    inspectStructure: async (tree_offset = 0, tree_limit = 200) =>
      run({ inspect_structure: { tree_offset, tree_limit } }),
    readChapter: async (node_id, offset = 0, limit = 80, options) => {
      const chapter = run({ read_chapter: {
        node_id, offset, limit, include_inlines: true, include_neighbors: options?.includeNeighbors ?? true,
      } });
      if (applied && hold === 'chapter') await reply.wait;
      if (node_id === 2 && hold === 'secondChapter') {
        expect(options?.includeNeighbors).toBe(false);
        await reply.wait;
      }
      return chapter;
    },
    previewChapterSvg: async (_, id) => {
      if (applied) await preview.wait;
      return makePreview(id ?? 1);
    },
    applySmartTypography: async (opts) => {
      if (hold === 'more' && opts.samples?.offset) await reply.wait;
      return review({ edit_text: { smart_typography: smartTypographyArgs(opts) } }, opts);
    },
    replaceText: async (opts) => {
      const find = !opts.dryRun && hold === 'unchanged' ? 'absent' : opts.find;
      return review({ edit_text: { replace: replaceTextArgs({ ...opts, find }) } }, opts);
    },
  });
  const { store, dispose } = createStudioStore({
    createClient: async () => client, localStorage: null, sessionStorage: null,
  });
  const state = store.getState;
  const host = document.body.appendChild(document.createElement('div'));
  const root = createRoot(host);
  const onClose = vi.fn();
  onTestFinished(() => {
    act(() => root.unmount());
    dispose();
    engine.free();
    host.remove();
    vi.useRealTimers();
  });
  const click = (id: string, shiftKey = false) => act(async () => {
    const target = document.querySelector<HTMLButtonElement>(`[data-testid="${id}"]`)!;
    if (shiftKey) target.dispatchEvent(new MouseEvent('click', { bubbles: true, shiftKey }));
    else target.click();
  });
  const scan = () => act(async () => { await vi.runOnlyPendingTimersAsync(); });
  const proof = () => Array.from(document.querySelectorAll('mark[data-ed-mark-key]'),
    (m) => [m.getAttribute('data-ed-mark-key'), m.textContent]);
  await state().connectClient();
  await state().importManuscript(makeFile('proof.md', source));
  await state().selectNode(1, true);
  state().setProofingTool(mode);
  state().patchEditTool({ findQuery: '...', replaceText: '!', enabledRules: ['ellipsis'] });
  vi.useFakeTimers();
  const render = (open: boolean) => act(async () => root.render(
    <I18nProvider initialLocale="en">
      <StudioStoreContext.Provider value={store}>
        {open && <ProofingDialog onClose={onClose} />}
        {!open && <RibbonFind />}
        <TextEditView />
      </StudioStoreContext.Provider>
    </I18nProvider>,
  ));
  await render(true);
  await scan();
  /** The inline proof is the After view. A review opens on Now, and has the switch once a chapter is there. */
  const showAfter = () => act(async () => {
    Array.from(document.querySelectorAll<HTMLElement>('[data-testid="text-result-view"] [role="radio"]'))
      .find((radio) => radio.textContent === 'After')?.click();
  });
  const search = async (find: Partial<EditToolState>) => {
    await act(async () => state().patchEditTool(find));
    await scan();
    await showAfter();
  };
  await showAfter();
  return { click, state, scan, proof, preview, reply, reads, writes, onClose, render, totals, store, client, search, showAfter };
}

const byId = (id: string) => document.querySelector<HTMLElement>(`[data-testid="${id}"]`)!;
const disabled = (id: string) => byId(id).matches(':disabled, [aria-disabled="true"]');

/** Every change in the list and whether it is ticked. */
const listed = () => Array.from(document.querySelectorAll('[data-testid^="edit-occ-check-"]'), (box) =>
  [box.getAttribute('data-testid')!.slice('edit-occ-check-'.length), box.getAttribute('aria-checked') === 'true']);

/** The text of a block on the paper as it reads once struck text and signs are gone. */
function paperText(block: number) {
  const paper = document.querySelector(`[data-proof-block="${block}"]`)!.cloneNode(true) as Element;
  paper.querySelectorAll('del, [aria-hidden]').forEach((node) => node.remove());
  paper.querySelectorAll('br').forEach((node) => node.replaceWith('\n'));
  return paper.textContent;
}

/** The text of a run of inlines, with its line breaks. */
const textOf = (inlines: Inline[]) =>
  inlines.map((inline) => inline.type === 'line_break' ? '\n' : inline.data).join('');

for (const mode of ['smart', 'find'] as const) {
  it.each(['sample first', 'sample pending', 'chapter pending', 'scan after Apply'])(
    `${mode} keeps the current inline proof across a partial apply (%s)`,
    async (order) => {
      const hold = order === 'sample pending' ? 'sample' : order === 'chapter pending' ? 'chapter' : undefined;
      const { click, state, scan, proof, preview, reply, reads, totals } = await mount(mode, hold);
      const initial = state().structure!.state_version;
      await click('edit-occ-check-1-1-0');
      await click('edit-group-apply-1');
      const committed = state().structure!.state_version;
      expect(committed).toBeGreaterThan(initial);
      const expected = [['1:1:0', mode === 'smart' ? '…' : '!']];
      if (order !== 'scan after Apply') {
        await scan();
        expect(state().busyLabel).not.toBeNull();
        expect(reads).toEqual([initial, committed]);
        expect(proof()).toEqual(hold ? [] : expected);
      }
      if (hold === 'chapter') await reply.release();
      await preview.release();
      if (hold === 'sample') await reply.release();
      await scan();
      expect(proof()).toEqual(expected);
      expect(totals).toEqual([initial, committed]);
      await click(mode === 'smart' ? 'btn-smart-dry-run' : 'btn-replace-dry-run');
      await scan();
      expect(proof()).toEqual(expected);
      expect(reads).toEqual([initial, committed]);
    },
  );

  it.each(['whole manuscript', 'earlier sample'])(`${mode} preserves a new search past %s completion`, async (kind) => {
    const whole = kind === 'whole manuscript';
    const { click, state, scan, proof, preview, reply, reads, onClose } = await mount(mode, whole ? undefined : 'sample');
    await click(whole ? (mode === 'smart' ? 'btn-smart-apply' : 'btn-replace-apply') : 'edit-occ-apply-1-0-0');
    await scan();
    if (!whole) expect(reads).toHaveLength(2);
    await act(async () => state().patchEditTool(mode === 'smart'
      ? { enabledRules: ['dashes'] }
      : { findQuery: 'jetty', replaceText: 'dock' }));
    await scan();
    const expected = [['1:1:0', mode === 'smart' ? '—' : 'dock']];
    expect(proof()).toEqual(expected);
    await preview.release();
    await reply.release();
    await scan();
    expect(onClose).not.toHaveBeenCalled();
    expect(proof()).toEqual(expected);
  });
}

it('closes the submitted manuscript once when its selection is unchanged', async () => {
  const { click, scan, preview, onClose, proof } = await mount('find');
  await click('btn-replace-apply');
  await scan();
  await preview.release();
  expect(onClose).toHaveBeenCalledOnce();
  expect(proof()).toEqual([]);
});

it.each(['query', 'scope', 'rescan'])('a later review stays open after a %s change or return', async (field) => {
  const { click, state, scan, preview, onClose } = await mount('find');
  await click('btn-replace-apply');
  await scan();
  if (field === 'rescan') {
    await click('btn-replace-dry-run');
  } else {
    const original = state().editTool;
    await act(async () => state().patchEditTool(field === 'scope' ? { scope: 'chapter' } : { findQuery: 'jetty' }));
    await scan();
    await act(async () => state().patchEditTool({ scope: original.scope, findQuery: original.findQuery }));
  }
  await scan();
  await preview.release();
  expect(onClose).not.toHaveBeenCalled();
});

it('keeps a new skip made after reopening a review during a partial manuscript Apply', async () => {
  const { click, scan, proof, preview, render, state } = await mount('find');
  await click('edit-occ-check-1-1-0');
  await click('btn-replace-apply');
  await render(false);
  await render(true);
  await scan();
  expect(proof()).toEqual([['1:1:0', '...']]);
  await click('edit-occ-check-1-1-0');
  await preview.release();
  expect(state().editTool.skippedKeys).toEqual(['1:1:0']);
  expect(proof()).toEqual([['1:1:0', '...']]);
});

it('a late sample cannot restore cleared search results', async () => {
  const { state, scan, proof, reply } = await mount('find', 'initial');
  await act(async () => state().patchEditTool({ findQuery: '' }));
  await scan();
  await reply.release();
  expect(document.querySelector('[data-testid="edit-review-tree"]')).toBeNull();
  expect(document.querySelector<HTMLInputElement>('[data-testid="input-find-text"]')?.value).toBe('');
  expect(document.querySelector('[data-testid="input-replace-text"]')).not.toBeNull();
  expect(document.querySelector('[data-testid="edit-rules-pane"]')).toBeNull();
  expect(proof()).toEqual([]);
});

it('a remounted review waits for the rewritten chapter even after losing local Apply state', async () => {
  const { click, scan, proof, preview, reply, render, state } = await mount('find', 'chapter');
  await click('edit-occ-apply-1-0-0');
  await render(false);
  await render(true);
  await scan();
  expect(state().activeChapter!.state_version).toBeLessThan(state().structure!.state_version);
  expect(proof()).toEqual([]);
  await reply.release();
  expect(proof()).toEqual([['1:1:0', '...']]);
  await preview.release();
  expect(proof()).toEqual([['1:1:0', '...']]);
});

it.each(['refusal', 'unchanged'] as const)('rescans once after %s without a new revision', async (kind) => {
  const { click, scan, state, proof, totals, reads } = await mount('find', kind);
  const revision = state().structure!.state_version;
  await click('edit-occ-apply-1-0-0');
  await scan();
  if (kind === 'unchanged') expect(state().lastError).toBeNull();
  expect(totals).toEqual([revision, revision]);
  expect(reads).toEqual([revision]);
  expect(proof()).toHaveLength(2);
});

it('rescans a new revision when undo restores the same text after Apply', async () => {
  const { click, state, scan, proof, preview, reply, reads, showAfter } = await mount('find', 'initial');
  const original = state().structure!.state_version;
  expect(proof()).toEqual([]);
  await reply.release();
  await showAfter();
  await click('edit-occ-apply-1-0-0');
  await preview.release();
  await scan();
  const written = state().structure!.state_version;
  expect(proof()).toEqual([['1:1:0', '!']]);
  await act(async () => state().undo());
  await scan();
  const restored = state().structure!.state_version;
  expect(restored).toBeGreaterThan(written);
  expect(reads).toEqual([original, written, restored]);
  await click('edit-occ-check-1-1-0');
  const expected = [['1:0:0', '!'], ['1:1:0', '...']];
  expect(proof()).toEqual(expected);
});

it('a late write cannot close a new project or clear its selections', async () => {
  const { click, state, scan, preview, onClose, store } = await mount('find');
  await click('btn-replace-apply');
  await scan();
  await act(async () => {
    store.setState({ projectGen: state().projectGen + 1 });
    state().patchEditTool({ skippedKeys: ['1:1:0'] });
  });
  await preview.release();
  expect(onClose).not.toHaveBeenCalled();
  expect(state().editTool.skippedKeys).toEqual(['1:1:0']);
});

for (const mode of ['smart', 'find'] as const) {
  it(`${mode} publishes only accepted totals even if an older chapter page finishes last`, async () => {
    const { state, store, proof, scan, reply, showAfter } = await mount(mode, 'initial');
    const initial = state().dryRunSummary;
    expect(initial).toContain(mode === 'smart' ? '2 block(s)' : '2 replacement(s)');
    const changes: (string | null)[] = [];
    const stop = store.subscribe((next, prev) => {
      if (next.dryRunSummary !== prev.dryRunSummary) changes.push(next.dryRunSummary);
    });
    await act(async () => state().patchEditTool(mode === 'smart'
      ? { enabledRules: ['dashes'] }
      : { findQuery: 'jetty', replaceText: 'dock' }));
    await scan();
    const current = state().dryRunSummary;
    expect(current).toContain(mode === 'smart' ? '1 block(s)' : '1 replacement(s)');
    await reply.release();
    stop();
    expect(changes).toEqual([current]);
    await showAfter();
    expect(proof()).toEqual([['1:1:0', mode === 'smart' ? '—' : 'dock']]);
  });
}

it.each(['totals', 'silent'] as const)('an unmounted review cannot overwrite ribbon search with %s', async (hold) => {
  const { state, scan, render, reply, totals } = await mount('smart', hold);
  if (hold === 'silent') {
    await act(async () => state().triggerEditToolRescan(1));
    await scan();
  }
  expect(totals).toHaveLength(hold === 'silent' ? 2 : 1);
  const prior = state().dryRunSummary;
  await render(false);
  await act(async () => {
    state().setProofingTool(null);
    state().patchEditTool({ findQuery: 'jetty', replaceText: 'dock' });
  });
  expect(state().dryRunSummary).toBe(prior);
  await scan();
  const accepted = state().dryRunSummary;
  expect(accepted).toContain('1 match(es)');
  await reply.release();
  expect(state().dryRunSummary).toBe(accepted);
});

it('ribbon search keeps manuscript totals when later pages narrow to the active chapter', async () => {
  const source = '# One\n\n' + 'Signal...\n\n'.repeat(201) + '# Two\n\nSignal...';
  const { state, scan, render } = await mount('find', undefined, source);
  await render(false);
  await act(async () => {
    state().setProofingTool(null);
    state().patchEditTool({ findQuery: 'Signal' });
  });
  await scan();
  expect(document.querySelector('[data-testid="ribbon-find-count"]')?.textContent).toBe('1 of 202');
  expect(state().dryRunSummary).toContain('202 match(es), 0 replacement(s) across 2 chapter(s)');
});

it('a slow preview cannot replace a later hit or move the Text canvas', async () => {
  const source = '# One\n\nFirst...\n\n# Two\n\nSecond...\n\n# Three\n\nThird...';
  const { click, state, reply } = await mount('find', 'secondChapter', source);
  const paper = () => document.querySelector('[data-testid="proofing-paper"]')?.textContent;
  expect(paper()).toContain('First');
  await click('proof-next');
  expect(paper()).toBeUndefined();
  await act(async () => state().patchEditTool({ currentOccurrenceKey: '3:0:0' }));
  expect(paper()).toContain('Third');
  await reply.release();
  expect(paper()).toContain('Third');
  expect(state().activeChapter?.node_id).toBe(1);
});

it('Escape and Cancel protect skipped hits and Apply holds all dismiss controls', async () => {
  const { click, state, onClose, preview } = await mount('find');
  await click('edit-occ-check-1-1-0');
  const dialog = document.querySelector<HTMLElement>('[data-testid="find-replace-dialog"]')!;
  const escape = () => act(async () => {
    dialog.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }));
  });
  for (const leave of [escape, () => click('btn-edit-review-close')]) {
    await leave();
    expect(onClose).not.toHaveBeenCalled();
    const guard = dialog.querySelector('[data-testid="dialog-dirty-guard"]')!;
    expect(guard).not.toBeNull();
    expect(arrow(guard)).toBe(false);
    expect(arrow(guard, 'ArrowLeft')).toBe(false);
    await click('dialog-dirty-keep');
    expect(state().editTool.skippedKeys).toEqual(['1:1:0']);
  }
  await click('btn-replace-apply');
  await escape();
  expect(dialog.querySelector<HTMLButtonElement>('[data-q-dialog-dismiss]')!.disabled).toBe(true);
  expect(onClose).not.toHaveBeenCalled();
  await preview.release();
});

it('ignores a preview delivered after another project opens at the same hit', async () => {
  const { click, store, client, reply, scan } = await mount('find', 'secondChapter', '# One\n\nHere...\n\n# Two\n\nOld...');
  await click('proof-next');
  await act(async () => store.setState((s) => ({ projectGen: s.projectGen + 1 })));
  await click('btn-replace-dry-run');
  await scan();
  vi.spyOn(client, 'readChapter').mockResolvedValueOnce({
    ...store.getState().activeChapter!, node_id: 2, title: 'New project', total_blocks: 0, blocks: [],
  });
  await click('proof-next');
  expect(document.querySelector('[data-testid="proofing-paper"]')?.textContent).toContain('New project');
  await reply.release();
  expect(document.querySelector('[data-testid="proofing-paper"]')?.textContent).toContain('New project');
});

it.each(['next', 'prev'])('ribbon %s shares Proofing filters but searches beyond the scoped chapter', async (step) => {
  const source = '# One\n\nPin...\n\n# Two\n\nspinning pin\n\n# Three\n\nOther\n\n# Four\n\nPINE pin\n\n# Five\n\npins';
  const { state, render, scan, click } = await mount('find', undefined, source);
  await render(false);
  await act(async () => {
    state().setProofingTool(null);
    await state().selectNode(3, true);
    state().patchEditTool({ findQuery: 'pin', caseSensitive: true, wholeWord: true, scope: 'chapter' });
  });
  await scan();
  expect(document.querySelector('[data-testid="ribbon-find-count"]')?.textContent).toBe('0 of 2');
  await click('ribbon-find-' + step);
  await scan();
  expect(state().activeChapter?.node_id).toBe(step === 'next' ? 4 : 2);
  expect(state().editTool).toMatchObject({ caseSensitive: true, wholeWord: true, scope: 'chapter' });
});

it('previews what the groups of a pattern put back, run by run, and applies the same text', async () => {
  const source = '# Letters\n\nHe said "keep the *paste* warm" twice.\n\nSmith, John owes $5.';
  const { click, state, scan, proof, preview, search, showAfter } = await mount('find', undefined, source);
  await search({ findQuery: '"([^"]+)"', replaceText: '“$1”' });
  expect(proof()).toEqual([]);
  expect(document.querySelector('[data-testid="find-pattern-note"]')).toBeNull();
  await click('btn-edit-open-rules');
  await click('find-regex');
  await scan();
  await showAfter();
  const note = () => document.querySelector('[data-testid="find-pattern-note"]')!;
  expect(note().textContent).toBe('$1 puts back the first group, and $$ writes a dollar sign.');
  expect(document.querySelector('[data-testid="input-replace-text"]')!.getAttribute('aria-describedby')).toBe(note().id);
  // Only the quotes change, so the emphasis keeps its own run of the one change.
  expect(proof()).toEqual([['1:0:0', '“keep the '], ['1:0:0', 'paste'], ['1:0:0', ' warm”']]);

  await search({ findQuery: String.raw`(\w+), (\w+) owes \$(\d+)`, replaceText: '$2 $1 pays $$$3' });
  expect(proof()).toEqual([['1:1:0', 'John Smith pays $5']]);
  expect(document.querySelector('[data-testid="btn-edit-open-rules"]')!.textContent).toContain('.*');
  await click('btn-replace-apply');
  await preview.release();
  await scan();
  expect(state().activeChapter!.blocks.map((block) => block.text)).toEqual([
    'He said "keep the paste warm" twice.', 'John Smith pays $5.',
  ]);
});

it('says why a pattern cannot run, in place of its changes and without a notice', async () => {
  const { click, state, scan, proof } = await mount('find');
  const { toasts } = state();
  const note = () => document.querySelector('[data-testid="find-pattern-note"]')!;
  const find = () => document.querySelector('[data-testid="input-find-text"]')!;
  const type = async (findQuery: string) => {
    await act(async () => state().patchEditTool({ findQuery }));
    await scan();
  };
  await click('btn-edit-open-rules');
  await click('find-regex');
  await type(String.raw`\.{3}`);
  expect(proof()).toHaveLength(2);

  await type(String.raw`(\.{3}`);
  expect(note().textContent).toBe('This pattern is not a valid regular expression (unclosed group).');
  expect(note().hasAttribute('data-fault')).toBe(true);
  expect(find().getAttribute('aria-invalid')).toBe('true');
  expect(find().getAttribute('aria-describedby')).toBe(note().id);
  expect(proof()).toEqual([]);
  // Neither empty panel may claim that the search ran and found nothing.
  const dialog = document.querySelector('[data-testid="find-replace-dialog"]')!;
  expect(dialog.textContent).not.toContain('No matching changes.');
  expect(dialog.textContent!.split('Pattern error')).toHaveLength(3);
  const reason = note().textContent;
  await click('btn-edit-open-rules');
  expect(note().textContent).toBe(reason);
  expect(find().getAttribute('aria-describedby')).toBe(note().id);
  await click('btn-edit-open-rules');
  expect(disabled('btn-replace-apply')).toBe(true);
  expect(state().toasts).toEqual(toasts);
  expect(state().lastError).toBeNull();

  await type(String.raw`(\w{100}){100}`);
  expect(note().textContent).toContain('too complex');
  await type(String.raw`(\.{3})`);
  expect(note().hasAttribute('data-fault')).toBe(false);
  expect(find().getAttribute('aria-invalid')).toBeNull();
  expect(proof()).toHaveLength(2);
});

it('shows the matches of a run that would leave a title blank, and holds only the edits that would do it', async () => {
  const source = '# Needle\n\nFirst needle.\n\n# Pin pin\n\nLast needle.';
  const { click, state, scan, preview, search } = await mount('find', undefined, source);
  const { toasts } = state();
  const note = () => byId('edit-blank-titles-note');
  const titles = () => state().structure!.tree.map((node) => node.title);
  await search({ findQuery: 'needle', replaceText: '', includeTitles: true });
  expect(listed()).toEqual([['1-title-0', true], ['1-0-0', true]]);
  expect(note().textContent).toBe('“Needle” would be left without a title');
  expect(disabled('btn-replace-apply')).toBe(true);
  expect([disabled('edit-group-apply-1'), disabled('edit-occ-apply-1-title-0')]).toEqual([true, true]);
  expect([disabled('edit-group-apply-2'), disabled('edit-occ-apply-1-0-0')]).toEqual([false, false]);
  expect(state().toasts).toEqual(toasts);
  expect(state().lastError).toBeNull();

  // Any replacement gives the title text again.
  await search({ replaceText: 'pin' });
  expect(note()).toBeNull();
  expect(disabled('btn-replace-apply')).toBe(false);

  // One match left alone keeps a title that has two, so neither is held back on its own.
  await search({ findQuery: 'needle|pin', replaceText: '', regex: true });
  expect(note().textContent).toBe('2 chapters would be left without a title');
  await click('edit-occ-check-1-title-0');
  await scan();
  expect(note().textContent).toBe('“Pin pin” would be left without a title');
  expect(disabled('edit-occ-apply-1-title-0')).toBe(true);
  await click('edit-blank-titles-note');
  await scan();
  expect(state().editTool.currentOccurrenceKey).toBe('2:title:0');
  expect([disabled('edit-occ-apply-2-title-0'), disabled('edit-occ-apply-2-title-1')]).toEqual([false, false]);
  await click('edit-occ-check-2-title-1');
  await scan();
  expect(note()).toBeNull();
  expect(disabled('btn-replace-apply')).toBe(false);
  await click('btn-replace-apply');
  await preview.release();
  await scan();
  expect(titles()).toEqual(['Needle', ' pin']);
});

it('never says that nothing matches when the engine refused to look', async () => {
  const { state, search } = await mount('find', undefined, '# Needle\n\nFirst needle.');
  await search({ findQuery: 'needle', replaceText: 'x'.repeat(1_100) });
  expect(state().toasts.at(-1)!.tone).toBe('danger');
  expect(byId('find-replace-dialog').textContent).not.toContain('No matching changes.');
  expect(disabled('btn-replace-apply')).toBe(true);
});

it('says how many changes of a dense block the list and the paper leave out, and applies them all', async () => {
  // One report lists 20,000 changes at most.
  const source = `# Ink\n\n${'o'.repeat(20_050)}\n\nwood`;
  const { click, state, scan, preview } = await mount('find', undefined, source);
  await act(async () => state().patchEditTool({ findQuery: 'o', replaceText: 'u' }));
  await scan();
  const position = () => document.querySelector('[data-testid="proof-position"]')!.textContent;
  expect(position()).toBe('1 / 20,052');
  // Back from the first change is the last one, behind the changes that are not listed.
  await click('proof-prev');
  expect(position()).toBe('20,052 / 20,052');
  expect(document.querySelector('mark[aria-current=true]')!.getAttribute('data-ed-mark-key')).toBe('1:1:1');
  const tree = document.querySelector('[data-testid="edit-review-tree"]')!;
  expect(tree.textContent).toContain('+50 more');
  const paper = [...document.querySelectorAll('[data-proof-block]')].map((block) => block.textContent);
  expect(paper).toEqual([`${'o'.repeat(20_050)}+50 more`, 'wood']);
  expect(document.querySelector('[data-testid="btn-replace-apply"]')!.textContent).toBe('Apply 20052 changes');
  await click('btn-replace-apply');
  await preview.release();
  expect(state().activeChapter!.blocks.map((block) => block.text)).toEqual(['u'.repeat(20_050), 'wuud']);
}, 30_000);

it('lists the start of a change that is longer than a report, and applies all of it', async () => {
  const source = `# Ink\n\n${'o'.repeat(2_200_000)}`;
  const { click, state, proof, preview, search } = await mount('find', undefined, source);
  await search({ findQuery: '(o+)o', replaceText: '$1', regex: true });
  const start = 'o'.repeat(250);
  expect(listed()).toEqual([['1-0-0', true]]);
  for (const side of ['del', 'ins']) expect(byId('diff-card-1-0').querySelector(side)!.textContent).toBe(`${start}…`);
  // The start of a result would read as all of it, so the paper keeps the text and says one is missing.
  expect(proof()).toEqual([['1:0:0', start]]);
  expect(document.querySelector('mark[data-ed-result]')).toBeNull();
  expect(document.querySelector('[data-proof-block="0"]')!.textContent!.slice(-9)).toBe('oo+1 more');
  expect(byId('edit-review-tree').textContent).not.toContain('more');
  await click('btn-replace-apply');
  await preview.release();
  expect(state().activeChapter!.blocks[0]!.text).toHaveLength(2_199_999);
}, 30_000);

it('applies every change of a part, listed or not, and none in its chapters', async () => {
  const source = `# Ink\n\n${'o'.repeat(20_001)}\n\n## Wood\n\nroot`;
  const { click, client, preview, search, writes } = await mount('find', undefined, source, 'h1_parts_h2_chapters');
  await search({ findQuery: 'o', replaceText: 'u' });
  expect(document.querySelector('[data-proof-block="0"]')!.textContent).toContain('+1 more');
  await click('edit-occ-check-1-0-0');
  expect(byId('edit-group-1').textContent).toBe('Ink20,000/20,001');
  await click('edit-group-apply-1');
  await preview.release();
  expect(writes).toHaveLength(1);
  expect(writes[0]).toMatchObject({
    scopeNodeIds: [1], ownOnly: true, skip: [{ node_id: 1, block_index: 0, ordinal: 0 }],
  });
  expect(writes[0]!.only).toBeUndefined();
  const text = async (node: number) => (await client.readChapter(node)).blocks.map((block) => block.text);
  expect(await text(1)).toEqual([`o${'u'.repeat(20_000)}`]);
  expect(await text(2)).toEqual(['root']);
}, 30_000);

it('names a chapter by its whole title, though a report cuts long ones short', async () => {
  const title = '製本'.repeat(150);
  const { search, state } = await mount('find', undefined, `# ${title}\n\nink`);
  await search({ findQuery: 'ink' });
  const report = await state().replaceText({
    find: 'ink', caseSensitive: false, includeTitles: true, dryRun: true, samples: { limit: 0 },
  });
  expect(report!.by_node[0]!.title.length).toBeLessThan(title.length);
  expect(byId('edit-group-1').textContent).toBe(`${title}1`);
});

// Tab stops and blank edge lines follow from every change in a code block, so what a ticked change
// leaves there depends on the unticked ones.
for (const [where, quote] of [['code', ''], ['quoted code', '> ']] as const) {
  it.each([
    ['a line that stays above an emptied one', ['x1', 'x2', 'body'], String.raw`x\d`, '', 0, 'x1\n\nbody'],
    ['a line that stays below an emptied one', ['x1', 'x2', 'body'], String.raw`x\d`, '', 1, 'x2\nbody'],
    ['blank text that two changes hold', ['ab', '  cd'], 'ab|cd', '', 0, 'ab'],
    ['a tab after a tab', ['a b c'], String.raw`(\w) `, '$1\t', 0, 'a b     c'],
    ['a change that does nothing alone', ['a b     c'], String.raw`(\w) +`, '$1\t', 0, 'a b     c'],
    ['a change that another one hides', ['a b       c d'], String.raw`(\w) +`, '$1\t', 0, 'a b     c       d'],
  ])(`shows what the ticked changes leave in ${where}: %s`, async (_, code, findQuery, replaceText, skipped, want) => {
    const block = ['```', ...code, '```'].map((line) => `${quote}${line}`).join('\n');
    const { click, state, scan, proof, preview, search } = await mount('find', undefined, `# Ink\n\n${block}`);
    await search({ findQuery, replaceText, regex: true });
    await click(`edit-occ-check-1-0-${skipped}`);
    await scan();
    expect(paperText(0)).toBe(want);
    // The unticked change keeps its mark, on the text it leaves alone.
    expect(proof().some(([key]) => key === `1:0:${skipped}`)).toBe(true);
    await click('btn-replace-apply');
    await preview.release();
    const stored = state().activeChapter!.blocks[0]!;
    expect(textOf(quote ? stored.children![0]!.inlines! : stored.inlines!)).toBe(want);
  });
}

// A tab after each letter. The second one already ends at its tab stop, unless the first stays out.
const TABS = { findQuery: String.raw`(\w) +`, replaceText: '$1\t', regex: true };
const TABBED = '```\na b       c d\n```';

it.each(['the whole search', 'the part', 'the chapter'])(
  'lists a change that only shows without another, and writes what the paper shows for %s',
  async (scope) => {
    const { click, state, client, preview, search, writes } = await mount(
      'find', undefined, `# Part\n\n${TABBED}\n\n## Chapter\n\n${TABBED}`, 'h1_parts_h2_chapters',
    );
    await search(TABS);
    const node = scope === 'the chapter' ? 2 : 1;
    await act(async () => state().patchEditTool({ currentOccurrenceKey: `${node}:0:2` }));
    const ticks = () => listed().filter(([id]) => String(id).startsWith(`${node}-`)).map(([, ticked]) => ticked);
    const counts = () => [byId(`edit-group-${node}`), byId('proof-position'), byId('btn-replace-apply')]
      .map((el) => el.textContent);
    const name = node === 1 ? 'Part' : 'Chapter';
    const place = (at: number, total: number) => `${node === 1 ? at : at + 2} / ${total}`;
    expect(ticks()).toEqual([true, true]);
    expect(counts()).toEqual([`${name}2`, place(2, 4), 'Apply 4 changes']);

    // Without the first change the second one has something to do, so it is there to leave out too.
    await click(`edit-occ-check-${node}-0-0`);
    expect(ticks()).toEqual([false, true, true]);
    expect(counts()).toEqual([`${name}2/3`, place(3, 5), 'Apply 4 changes']);
    expect(paperText(0)).toBe('a b     c       d');
    await click(`edit-occ-check-${node}-0-1`);
    expect(ticks()).toEqual([false, false, true]);
    expect(counts()).toEqual([`${name}1/3`, place(3, 5), 'Apply 3 changes']);
    expect(paperText(0)).toBe('a b       c     d');
    // With the first change back it has nothing to do again, ticked or not.
    await click(`edit-occ-check-${node}-0-0`);
    expect(ticks()).toEqual([true, true]);
    expect(counts()).toEqual([`${name}2`, place(2, 4), 'Apply 4 changes']);
    await click(`edit-occ-check-${node}-0-0`);
    expect(ticks()).toEqual([false, false, true]);
    await click(`edit-occ-check-${node}-0-1`);
    const paper = paperText(0);
    expect(paper).toBe('a b     c       d');

    await click(scope === 'the whole search' ? 'btn-replace-apply' : `edit-group-apply-${node}`);
    await preview.release();
    expect(writes).toHaveLength(1);
    expect(writes[0]!.skip).toEqual([{ node_id: node, block_index: 0, ordinal: 0 }]);
    const text = async (id: number) => textOf((await client.readChapter(id)).blocks[0]!.inlines!);
    expect(await text(node)).toBe(paper);
    expect(await text(3 - node)).toBe(scope === 'the whole search' ? 'a       b       c       d' : 'a b       c d');
  },
);

it.each([['code', '1-0-0', '1-1-0'], ['plain text', '1-1-0', '1-0-0']])(
  'holds every Apply until the paper has caught up with the ticks, which stay free, from one in %s on',
  async (_, first, second) => {
    const { click, reply, search, writes } = await mount('find', 'reread', `# Ink\n\n${TABBED}\n\nx y`);
    await search(TABS);
    const applies = ['btn-replace-apply', 'edit-group-apply-1', 'edit-occ-apply-1-0-2'];
    expect(applies.filter(disabled)).toEqual([]);
    await click(`edit-occ-check-${first}`);
    expect(applies.filter(disabled)).toEqual(applies);
    for (const id of applies) await click(id);
    expect(writes).toEqual([]);
    await click(`edit-occ-check-${second}`);
    expect(listed()).toEqual([['1-0-0', false], ['1-0-2', true], ['1-1-0', false]]);
    await reply.release();
    expect(listed()).toEqual([['1-0-0', false], ['1-0-1', true], ['1-0-2', true], ['1-1-0', false]]);
    expect(applies.filter(disabled)).toEqual([]);
  },
);

it('reads again only the title or block whose ticks changed', async () => {
  const { click, client, search } = await mount(
    'find', undefined, '# Ink on ink\n\nink, ink\n\nwood\n\nink, ink',
  );
  await search({ findQuery: 'ink', replaceText: 'glue', includeTitles: true });
  const windows: unknown[] = [];
  const { replaceText } = client;
  client.replaceText = (opts) => {
    windows.push([opts.samples?.block_start, opts.samples?.block_end]);
    return replaceText(opts);
  };
  for (const [change, window, ticked] of [
    ['1-2-0', [2, 3], 5],
    ['1-0-1', [0, 1], 4],
    // No window that names blocks takes in a title.
    ['1-title-1', [undefined, undefined], 3],
    ['1-2-0', null, 4],
  ] as const) {
    await click(`edit-occ-check-${change}`);
    expect(windows.splice(0), change).toEqual(window ? [window] : []);
    expect(byId('btn-replace-apply').textContent, change).toBe(`Apply ${ticked} changes`);
  }
});

// `a(a)?` takes "aaa" in two matches. One puts in the letter that the other takes out, so on their own
// they change nothing.
it.each([
  ['a long paragraph', `# Ink\n\nZ${'aaa.'.repeat(10_000)}`, '1-0', 20_001],
  ['a title', '# Zaaa\n\nInk', '1-title', 3],
])('has nothing to apply while the ticked changes undo each other, in %s', async (_, source, place, all) => {
  const { click, client, preview, search, writes } = await mount('find', undefined, source);
  const query = { regex: true, includeTitles: true };
  await search({ ...query, findQuery: 'a(a)?|Z', replaceText: '$1$1$1' });
  const applies = ['btn-replace-apply', 'edit-group-apply-1'];
  const text = async () => {
    const { title, blocks } = await client.readChapter(1);
    return place === '1-title' ? title : blocks[0]!.text;
  };
  const before = await text();
  expect(byId('btn-replace-apply').textContent).toBe(`Apply ${all} changes`);

  await click(`edit-occ-check-${place}-0`);
  expect(listed()).toEqual([[`${place}-0`, false]]);
  expect(byId('edit-group-1').textContent).toMatch(/0\/1$/);
  expect(applies.filter(disabled)).toEqual(applies);
  // The core has nothing to write either.
  const skip = [{ node_id: 1, block_index: place === '1-title' ? null : 0, ordinal: 0 }];
  const { replacements } = await client.replaceText({
    ...query, find: 'a(a)?|Z', replace: '$1$1$1', caseSensitive: false, skip, dryRun: false,
  });
  expect(replacements).toBe(0);
  expect(await text()).toBe(before);

  // The change left out is still there to tick, and the others come back with it.
  await click(`edit-occ-check-${place}-0`);
  expect(listed()[1]).toEqual([`${place}-1`, true]);
  expect(applies.filter(disabled)).toEqual([]);
  expect(byId('btn-replace-apply').textContent).toBe(`Apply ${all} changes`);
  await click('btn-replace-apply');
  await preview.release();
  expect(writes.at(-1)!.skip).toBeUndefined();
  expect(await text()).toBe(before.slice(1));
}, 60_000);

it('keeps Apply out of reach when the paper cannot be read again, until the change is ticked', async () => {
  const { click, client, search } = await mount('find', undefined, `# Ink\n\n${TABBED}`);
  await search(TABS);
  const { replaceText } = client;
  client.replaceText = (opts) => opts.skip ? Promise.reject(new QuireError('Lost', 'internal')) : replaceText(opts);
  await click('edit-occ-check-1-0-0');
  expect(disabled('btn-replace-apply')).toBe(true);
  await click('edit-occ-check-1-0-0');
  expect(disabled('btn-replace-apply')).toBe(false);
});

it('finds an unticked change again that only shows without another', async () => {
  const { click, state, scan, render, search } = await mount('find', undefined, `# Ink\n\n${TABBED}`);
  await search(TABS);
  await click('edit-occ-check-1-0-0');
  await click('edit-occ-check-1-0-1');
  const ticks = [['1-0-0', false], ['1-0-1', false], ['1-0-2', true]];
  expect(listed()).toEqual(ticks);
  await click('btn-replace-dry-run');
  await scan();
  expect(listed()).toEqual(ticks);
  await render(false);
  await render(true);
  await scan();
  expect(listed()).toEqual(ticks);
  expect(state().editTool).toMatchObject({ skippedKeys: ['1:0:0', '1:0:1'], skipsResetChapter: null });
});

it.each([['code', '```'], ['plain text', '']])(
  'keeps an unticked change that the first report of a long block leaves out, in %s',
  async (_, fence) => {
    // One report lists 20,000 changes at most.
    const { click, state, scan, preview, render, search, writes } = await mount(
      'find', undefined, ['# Ink', '', fence, 'a'.repeat(20_001), fence].join('\n'),
    );
    await search({ findQuery: 'a', replaceText: 'b' });
    const apply = () => byId('btn-replace-apply').textContent;
    const leavesOneOut = () => document.querySelector('[data-proof-block="0"]')!.textContent!.includes('+1 more');
    /** Steps back from the first change to the last one, which is there once the first is unticked. */
    const untickTheLast = async () => {
      expect(leavesOneOut()).toBe(true);
      await click('edit-occ-check-1-0-0');
      expect(leavesOneOut()).toBe(false);
      await click('proof-prev');
      await click('edit-occ-check-1-0-20000');
      expect(apply()).toBe('Apply 19999 changes');
      await click('proof-next');
      await click('edit-occ-check-1-0-0');
    };
    const onlyTheLastIsUnticked = async () => {
      expect(apply()).toBe('Apply 20000 changes');
      expect(byId('edit-skipped-badge').textContent).toBe('1 skipped');
      expect(state().editTool).toMatchObject({ skippedKeys: ['1:0:20000'], skipsResetChapter: null });
      expect(leavesOneOut()).toBe(false);
      await click('proof-prev');
      expect(byId('proof-position').textContent).toBe('20,001 / 20,001');
      expect(listed().at(-1)).toEqual(['1-0-20000', false]);
      await click('proof-next');
      expect(listed()[0]).toEqual(['1-0-0', true]);
      expect(byId('edit-group-1').textContent).toBe('Ink20,000/20,001');
    };
    await untickTheLast();
    await onlyTheLastIsUnticked();
    await click('btn-replace-dry-run');
    await scan();
    await onlyTheLastIsUnticked();
    await render(false);
    await render(true);
    await scan();
    await onlyTheLastIsUnticked();
    await act(async () => Array.from(document.querySelectorAll('button')).find((b) => b.textContent === 'Select all')!.click());
    expect(apply()).toBe('Apply 20001 changes');
    expect(state().editTool.skippedKeys).toEqual([]);

    await untickTheLast();
    await click('btn-replace-apply');
    await preview.release();
    expect(writes).toHaveLength(1);
    expect(writes[0]!.skip).toEqual([{ node_id: 1, block_index: 0, ordinal: 20_000 }]);
    expect(state().activeChapter!.blocks[0]!.text).toBe(`${'b'.repeat(20_000)}a`);
  },
  60_000,
);

function arrow(target: Element, key = 'ArrowRight', modifiers: KeyboardEventInit = {}) {
  const event = new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true, ...modifiers });
  act(() => { target.dispatchEvent(event); });
  return event.defaultPrevented;
}

it.each(['find', 'smart'] as const)('%s steps in both directions and applies a checkbox range in one write', async (mode) => {
  const { state, store, click } = await mount(mode, undefined, '# One\n\nFirst...\n\nSecond...\n\nThird...');
  const button = document.querySelector<HTMLElement>('[data-testid="proof-next"]')!;
  act(() => button.focus());
  expect(arrow(button)).toBe(true);
  expect(state().editTool.currentOccurrenceKey).toBe('1:1:0');
  expect(arrow(button, 'ArrowLeft')).toBe(true);
  expect(state().editTool.currentOccurrenceKey).toBe('1:0:0');
  await click('edit-occ-check-1-0-0');
  const writes: string[][] = [];
  const unsubscribe = store.subscribe((next, prev) => {
    if (next.editTool.skippedKeys !== prev.editTool.skippedKeys) writes.push(next.editTool.skippedKeys);
  });
  await click('edit-occ-check-1-2-0', true);
  expect(writes).toEqual([['1:0:0', '1:1:0', '1:2:0']]);
  await click('edit-occ-check-1-0-0', true);
  expect(writes[1]).toEqual([]);
  unsubscribe();
});

it('leaves both arrows to focused editors, composite controls, chapter groups and modified shortcuts', async () => {
  const { state } = await mount('smart');
  const button = document.querySelector<HTMLElement>('[data-testid="proof-next"]')!;
  const dialog = button.closest('[role="dialog"]')!;
  const initial = state().editTool.currentOccurrenceKey;
  for (const key of ['ArrowLeft', 'ArrowRight']) {
    act(() => button.focus());
    for (const modifier of ['ctrlKey', 'metaKey', 'altKey', 'shiftKey', 'isComposing']) {
      expect(arrow(button, key, { [modifier]: true }), modifier).toBe(false);
    }
    for (const control of ['input', 'textarea', 'select', 'contenteditable', 'plaintext-only', 'radiogroup', 'tablist',
      'menu', 'listbox', 'slider', 'treeitem', 'sticky']) {
      const el = document.createElement(['input', 'textarea', 'select'].includes(control) ? control : 'div');
      if (control === 'sticky') el.setAttribute('data-proof-group', '');
      else if (control === 'contenteditable') el.setAttribute(control, '');
      else if (control === 'plaintext-only') el.setAttribute('contenteditable', control);
      else if (el.tagName === 'DIV') el.setAttribute('role', control);
      if (control === 'treeitem') el.setAttribute('aria-expanded', 'false');
      el.tabIndex = 0;
      dialog.appendChild(el);
      act(() => button.focus());
      expect(arrow(el, key), control).toBe(false);
      act(() => el.focus());
      expect(arrow(button, key), 'focus in ' + control).toBe(false);
      el.remove();
    }
  }
  expect(state().editTool.currentOccurrenceKey).toBe(initial);
});

it('does not consume arrows for a single hit', async () => {
  await mount('smart', undefined, '# One\n\nOnly...');
  const paper = document.querySelector('[data-testid="proofing-paper"]')!;
  expect(arrow(paper)).toBe(false);
  expect(arrow(paper, 'ArrowLeft')).toBe(false);
});

it('leaves arrows on Matches until the compact preview is visible', async () => {
  const media = window.matchMedia.bind(window);
  const compact = vi.spyOn(window, 'matchMedia').mockImplementation((query) =>
    media(query === '(max-width: 760px)' ? '(min-width: 1px)' : query),
  );
  onTestFinished(() => compact.mockRestore());
  const { state, click } = await mount('smart');
  const button = document.querySelector<HTMLElement>('[data-testid="btn-edit-review-close"]')!;
  const step = () => {
    act(() => button.focus());
    return arrow(button);
  };
  expect(step()).toBe(false);
  expect(state().editTool.currentOccurrenceKey).toBeNull();
  await click('proofing-preview');
  expect(step()).toBe(true);
  await click('proofing-hits');
  expect(step()).toBe(false);
  expect(state().editTool.currentOccurrenceKey).toBe('1:1:0');
});

it.each(['collapsed', 'more', 'loading', 'unlisted'])('starts a fresh range after a gap in the list (%s)', async (gap) => {
  // One report lists 20,000 changes at most, so a denser block ends in a row for the rest.
  const middle = gap === 'collapsed' ? 'Hidden...'
    : gap === 'unlisted' ? 'Change...'.repeat(20_001) : Array(21).fill('Change...').join('\n\n');
  const { click, state, reply } = await mount('smart', gap === 'loading' ? 'more' : undefined,
    `# One\n\nFirst...\n\nSecond...\n\n# Two\n\n${middle}\n\n# Three\n\nA...\n\nB...\n\nC...`);
  await click('edit-occ-check-1-0-0');
  if (gap !== 'collapsed') await click('edit-group-2');
  // Stepping backwards reveals the last chapter even when the middle one fills the virtual list.
  await click('proof-prev');
  if (gap === 'loading') await click('edit-group-more-2');
  await click('edit-occ-check-3-2-0', true);
  expect(state().editTool.skippedKeys).toEqual(['1:0:0', '3:2:0']);
  await click('edit-occ-check-3-0-0', true);
  expect(state().editTool.skippedKeys).toEqual(['1:0:0', '3:2:0', '3:0:0', '3:1:0']);
  await reply.release();
}, 30_000);
