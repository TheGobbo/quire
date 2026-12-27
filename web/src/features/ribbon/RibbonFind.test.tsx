// @vitest-environment happy-dom
import { readFileSync } from 'node:fs';
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, beforeAll, describe, expect, it, onTestFinished, vi } from 'vitest';
import { replaceTextArgs } from '@/client/editArgs';
import type { CoreCommand } from '@/client/generated/core';
import { initSync, WasmQuireSession } from '@/wasm-pkg/quire_wasm.js';
import { I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { createMockClient, createReplyQueue, makeFile } from '@/state/store/testHarness';
import { runCore } from '@/state/store/testRealCore';
import { StudioStoreContext } from '@/state/studioStore';
import { ProofingDialog } from '@/features/editReview/ProofingDialog';
import { RibbonFind } from './RibbonFind';
import { TextEditView } from '@/features/canvas/TextEditView';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

beforeAll(() => {
  initSync({ module: readFileSync('src/wasm-pkg/quire_wasm_bg.wasm') });
});

describe('RibbonFind', () => {
  afterEach(() => {
    vi.restoreAllMocks();
    vi.useRealTimers();
  });

  async function mount(source = '# Chapter 1\n\ncat and cat and cat') {
    const engine = new WasmQuireSession();
    const run = (command: CoreCommand) => runCore(engine, command);
    const client = createMockClient({
      importManuscript: async (name, bytes) => JSON.parse(engine.import_source_named(name, bytes)),
      readChapter: async (node_id) => run({ read_chapter: { node_id, offset: 0, limit: 80, include_inlines: true } }),
      replaceText: async (opts) => run({ edit_text: { replace: replaceTextArgs(opts) } }),
    });
    const handle = createStudioStore({
      createClient: async () => client,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importManuscript(makeFile('book.md', source));
    await store.getState().selectNode(1, true);
    store.getState().setRibbonTab('manuscript');
    store.getState().patchEditTool({ findQuery: 'cat', replaceText: 'dog' });

    vi.useFakeTimers();
    const host = document.createElement('div');
    document.body.appendChild(host);
    const root = createRoot(host);
    onTestFinished(() => {
      act(() => root.unmount());
      handle.dispose();
      engine.free();
      host.remove();
    });
    let covered = true;
    vi.spyOn(Element.prototype, 'getBoundingClientRect').mockReturnValue(new DOMRect(0, 0, 100, 20));
    const hitTest = vi.spyOn(document, 'elementFromPoint').mockImplementation(() =>
      covered ? null : host.querySelector('mark[aria-current=true]'),
    );

    act(() => {
      root.render(
        <I18nProvider initialLocale="en">
          <StudioStoreContext.Provider value={store}>
            <RibbonFind />
            <TextEditView />
            <ProofingDialog onClose={() => store.getState().setProofingTool(null)} />
          </StudioStoreContext.Provider>
        </I18nProvider>,
      );
    });

    const scan = async () => {
      await act(async () => { await vi.advanceTimersByTimeAsync(200); });
      act(() => { vi.advanceTimersToNextFrame(); });
    };
    const byId = (id: string) => document.querySelector<HTMLElement>(`[data-testid="${id}"]`)!;
    const click = (id: string) => act(async () => { byId(id).click(); });
    const toggle = (label: string) => act(async () => {
      document.querySelector<HTMLElement>(`[role="checkbox"][aria-label="${label}"]`)!.click();
    });
    const escape = () => act(async () => {
      document.activeElement!.dispatchEvent(new KeyboardEvent('keydown', {
        key: 'Escape', bubbles: true, cancelable: true,
      }));
      vi.advanceTimersToNextFrame();
    });
    await scan();
    return {
      host, scan, store, client, hitTest, byId, click, toggle, escape,
      cover: (value: boolean) => { covered = value; },
    };
  }

  it('clears matches inline and keeps the input focused until Escape returns to the canvas', async () => {
    const { byId, click, host, store, escape } = await mount();
    expect(byId('ribbon-find-clear').getAttribute('aria-label')).toBe('Clear search');
    await click('ribbon-find-clear');
    expect(document.activeElement).toBe(byId('ribbon-find'));
    expect(byId('ribbon-find-clear')).toBeNull();
    expect(byId('ribbon-find-count').textContent).toBe('');
    expect(host.querySelectorAll('mark')).toHaveLength(0);
    expect(store.getState().editTool).toMatchObject({
      findQuery: '', activeChapterMarks: {}, nodeMatchCounts: {}, currentOccurrenceKey: null,
    });
    act(() => store.getState().patchEditTool({ findQuery: 'cat' }));
    await escape();
    expect(store.getState().editTool.findQuery).toBe('');
    expect(document.activeElement).toBe(host.querySelector('[data-text-canvas]'));
  });

  it('rescans immediately on each option and reset, including badges and inline marks', async () => {
    const { byId, click, toggle, host, store } = await mount('# cat road\n\nCat and cats and cat');
    const results = (total: number, filtered: boolean) => {
      expect(byId('ribbon-find-count').textContent).toBe(`1 of ${total}`);
      expect(host.querySelectorAll('mark')).toHaveLength(total);
      expect(host.querySelectorAll('mark[aria-current=true]')).toHaveLength(1);
      expect(store.getState().editTool.nodeMatchCounts).toEqual({ 1: total });
      expect(byId('ribbon-find-options').hasAttribute('data-active')).toBe(filtered);
      expect(byId('ribbon-find-reset-options').getAttribute('aria-disabled') === 'true').toBe(!filtered);
    };
    await click('ribbon-find-options');
    results(4, false);
    for (const [label, total] of [
      ['Case sensitive', 3], ['Whole word', 2], ['Include chapter titles', 1],
    ] as const) {
      act(() => store.getState().patchEditTool({
        currentOccurrenceKey: '1:0:2', skippedKeys: ['1:0:0'], skipsResetChapter: 'cat road',
      }));
      await toggle(label);
      results(total, true);
      expect(store.getState().editTool).toMatchObject({ skippedKeys: [], skipsResetChapter: null });
    }
    expect(host.querySelector('mark')?.textContent).toBe('cat');
    await click('ribbon-find-reset-options');
    results(4, false);
    expect(store.getState().editTool).toMatchObject({
      caseSensitive: false, wholeWord: false, includeTitles: true, findQuery: 'cat',
    });
  });

  it('finds a pattern live and hands it to Proofing with its own replacement text', async () => {
    const { byId, click, toggle, scan, client, host, store } = await mount('# Pages\n\nSee 12-14 and 3-9, not 24.');
    const search = vi.spyOn(client, 'replaceText');
    act(() => store.getState().patchEditTool({ findQuery: String.raw`(\d+)-(\d+)`, replaceText: '$2-$1' }));
    await scan();
    expect(byId('ribbon-find-count').textContent).toBe('0 of 0');
    expect(byId('ribbon-find-options').textContent).toBe('Aa.*');
    expect(byId('ribbon-find-options').hasAttribute('data-active')).toBe(false);

    await click('ribbon-find-options');
    await toggle('Regular expression');
    await scan();
    expect(byId('ribbon-find-count').textContent).toBe('1 of 2');
    expect(Array.from(host.querySelectorAll('mark'), (mark) => mark.textContent)).toEqual(['12-14', '3-9']);
    expect(byId('ribbon-find-options').hasAttribute('data-active')).toBe(true);
    expect(store.getState().editTool.nodeMatchCounts).toEqual({ 1: 2 });
    // The search leaves the replacement out, whatever the field in Proofing holds.
    expect(new Set(search.mock.calls.map(([opts]) => opts.replace))).toEqual(new Set([undefined]));

    await click('ribbon-find-reset-options');
    await scan();
    expect(byId('ribbon-find-count').textContent).toBe('0 of 0');
    await toggle('Regular expression');
    await click('ribbon-find-replace');
    await scan();
    expect(byId('btn-edit-open-rules').textContent).toContain('.*');
    await click('btn-edit-open-rules');
    expect(byId('find-regex').getAttribute('aria-checked')).toBe('true');
    expect((byId('input-replace-text') as HTMLInputElement).value).toBe('$2-$1');
    expect(search.mock.lastCall![0]).toMatchObject({ regex: true, replace: '$2-$1' });
  });

  it('finds every match, though Proofing lists only what the replacement changes', async () => {
    const { byId, click, scan, host, store } = await mount('# Book\n\nInk and an Arch');
    act(() => store.getState().patchEditTool({ findQuery: 'a', replaceText: 'a' }));
    await scan();
    expect(byId('ribbon-find-count').textContent).toBe('1 of 3');
    expect(Array.from(host.querySelectorAll('mark'), (mark) => mark.textContent)).toEqual(['a', 'a', 'A']);

    await click('ribbon-find-replace');
    await scan();
    expect(byId('proof-position')).toBeNull();
    expect(document.querySelectorAll('[data-testid^="edit-occ-check-"]')).toHaveLength(1);
    expect(byId('edit-occ-check-1-0-2')).not.toBeNull();
    act(() => store.getState().patchEditTool({ replaceText: '$0', regex: true }));
    await scan();
    expect(byId('find-replace-dialog').textContent).toContain('No matching changes.');
    expect(byId('btn-replace-apply').matches(':disabled, [aria-disabled="true"]')).toBe(true);
  });

  it('keeps the place of a match behind a block with more matches than a report lists', async () => {
    const { byId, click, scan, store } = await mount(`# Ink\n\n${'o'.repeat(20_050)}\n\nwood`);
    act(() => store.getState().patchEditTool({ findQuery: 'o' }));
    await scan();
    expect(byId('ribbon-find-count').textContent).toBe('1 of 20,052');
    await click('ribbon-find-prev');
    expect(store.getState().editTool.currentOccurrenceKey).toBe('1:1:1');
    expect(byId('ribbon-find-count').textContent).toBe('20,052 of 20,052');
    expect(store.getState().editTool.activeChapterMarks[0]).toHaveLength(20_000);
  }, 30_000);

  describe('in a block with more matches than a report lists', () => {
    // Ten 300,000-byte matches exceed the 8 MiB report limit, so one report lists nine at most
    // while keeping DOM rendering fast under happy-dom (the 20,000-match cap is covered above).
    const CHUNK = 'o'.repeat(300_000);
    const DENSE = `# Ink\n\n${Array.from({ length: 10 }, () => CHUNK).join(' ')}`;
    const search = async (source: string, node = 1) => {
      const view = await mount(source);
      const { byId, click, client, host, scan, store } = view;
      await act(async () => {
        await store.getState().selectNode(node, true);
        store.getState().patchEditTool({ findQuery: 'o+', regex: true });
      });
      await scan();
      const reads = vi.spyOn(client, 'replaceText');
      /** The place, the match and the marked length after a step. */
      const at = () => [
        byId('ribbon-find-count').textContent, store.getState().editTool.currentOccurrenceKey,
        Array.from(host.querySelectorAll('mark[aria-current=true]'), (mark) => mark.textContent?.length ?? 0),
      ];
      const step = async (button: 'next' | 'prev') => {
        await click(`ribbon-find-${button}`);
        return at();
      };
      return { ...view, at, step, reads };
    };

    it('steps back from the first match to the last one, and on to the first', async () => {
      const { at, step, reads } = await search(DENSE);
      expect(at()).toEqual(['1 of 10', '1:0:0', [CHUNK.length]]);
      expect(await step('prev')).toEqual(['10 of 10', '1:0:9', [CHUNK.length]]);
      // The part that ends in the last match also lists the ones before it.
      expect(await step('prev')).toEqual(['9 of 10', '1:0:8', [CHUNK.length]]);
      expect(await step('next')).toEqual(['10 of 10', '1:0:9', [CHUNK.length]]);
      expect(reads).toHaveBeenCalledTimes(1);
      expect(await step('next')).toEqual(['1 of 10', '1:0:0', [CHUNK.length]]);
      expect(reads).toHaveBeenCalledTimes(2);
    }, 30_000);

    it('steps on from the last listed match to the one behind it, and stays there in a new scan', async () => {
      const { at, step, scan, store } = await search(DENSE);
      act(() => store.getState().patchEditTool({ currentOccurrenceKey: '1:0:8' }));
      expect(at()).toEqual(['9 of 10', '1:0:8', [CHUNK.length]]);
      const last = ['10 of 10', '1:0:9', [CHUNK.length]];
      expect(await step('next')).toEqual(last);
      act(() => store.getState().triggerEditToolRescan());
      await scan();
      expect(at()).toEqual(last);
    }, 30_000);

    it('enters the chapter at its last match from the one after it', async () => {
      const { at, step } = await search(`${DENSE}\n\n# Tree\n\nox`, 2);
      expect(at()).toEqual(['11 of 11', '2:0:0', [1]]);
      expect(await step('prev')).toEqual(['10 of 11', '1:0:9', [CHUNK.length]]);
      expect(await step('next')).toEqual(['11 of 11', '2:0:0', [1]]);
    }, 30_000);
  });

  it('steps onto a match that is longer than a whole report, and marks where it starts', async () => {
    const { byId, click, scan, host, store } = await mount(`# Ink\n\n${'墨'.repeat(2_800_000)}\n\n墨`);
    act(() => store.getState().patchEditTool({ findQuery: '墨+', regex: true }));
    await scan();
    const at = () => [
      byId('ribbon-find-count').textContent, store.getState().editTool.currentOccurrenceKey,
      host.querySelector('mark[aria-current=true]')?.textContent,
    ];
    const first = ['1 of 2', '1:0:0', '墨'.repeat(250)];
    expect(at()).toEqual(first);
    await click('ribbon-find-next');
    expect(at()).toEqual(['2 of 2', '1:1:0', '墨']);
    await click('ribbon-find-prev');
    expect(at()).toEqual(first);
  }, 30_000);

  it('explains an unfinished pattern beside the field and raises no notice', async () => {
    const { byId, click, toggle, scan, host, store } = await mount('# Pages\n\nPage 12, page 14 and page (x).');
    const type = async (findQuery: string) => {
      act(() => store.getState().patchEditTool({ findQuery }));
      await scan();
    };
    const label = () => byId('ribbon-find-count');
    const field = () => byId('ribbon-find');
    const { toasts } = store.getState();
    await click('ribbon-find-options');
    await toggle('Regular expression');
    await type(String.raw`page \d+`);
    expect(label().textContent).toBe('1 of 2');

    await type('page (');
    expect(label().textContent).toBe('Pattern error');
    expect(label().getAttribute('role')).toBe('status');
    expect(field().getAttribute('aria-invalid')).toBe('true');
    // The field's description is the reason itself, in one line, not the engine's caret dump.
    expect(field().getAttribute('aria-describedby')).toBe(label().id);
    expect(label().getAttribute('aria-label')).toBe(
      'This pattern is not a valid regular expression (unclosed group).',
    );
    expect(label().getAttribute('data-q-tip')).toBe(label().getAttribute('aria-label'));
    expect(host.querySelectorAll('mark')).toHaveLength(0);
    expect(store.getState().editTool).toMatchObject({ activeChapterMarks: {}, nodeMatchCounts: {} });
    expect(byId('ribbon-find-next')).toBeNull();
    expect(store.getState().toasts).toEqual(toasts);
    expect(store.getState().lastError).toBeNull();

    // The next keystroke keeps the label until its own answer arrives.
    act(() => store.getState().patchEditTool({ findQuery: 'page (?' }));
    expect(label().textContent).toBe('Pattern error');
    await type(String.raw`page (\d+)`);
    expect(label().textContent).toBe('1 of 2');
    expect(field().getAttribute('aria-invalid')).toBeNull();
    expect(host.querySelectorAll('mark')).toHaveLength(2);

    // The same characters are ordinary text as soon as the option is off.
    await type('page (');
    await toggle('Regular expression');
    expect(field().getAttribute('aria-invalid')).toBeNull();
    await scan();
    expect(label().textContent).toBe('1 of 1');
    expect(store.getState().toasts).toEqual(toasts);
  });

  it('discards a pending chapter step when a filter removes its destination', async () => {
    const { byId, click, toggle, client, store } = await mount('# First\n\ncat\n\n# Cat\n\nPaper');
    expect(byId('ribbon-find-count').textContent).toBe('1 of 2');
    const queue = createReplyQueue(client);
    await click('ribbon-find-next');
    expect(queue.nextDue()?.name).toBe('replaceText');
    await click('ribbon-find-options');
    await toggle('Include chapter titles');
    expect(byId('ribbon-find-options').hasAttribute('data-active')).toBe(true);
    expect(byId('ribbon-find-count').textContent).toBe('');
    expect(store.getState().editTool).toMatchObject({
      currentOccurrenceKey: null, activeChapterMarks: {}, nodeMatchCounts: {},
    });
    await act(async () => { await queue.step(); });
    expect(store.getState().selectedNodeId).toBe(1);
    expect(queue.nextDue()?.name).toBe('replaceText');
    await act(async () => { await queue.step(); });
    expect(byId('ribbon-find-count').textContent).toBe('1 of 1');
    expect(store.getState().editTool.nodeMatchCounts).toEqual({ 1: 1 });
  });

  it('closes only the options on Escape and hands the same search to Proofing', async () => {
    const { byId, click, toggle, escape } = await mount();
    await click('ribbon-find-options');
    await toggle('Case sensitive');
    await toggle('Whole word');
    await toggle('Include chapter titles');
    await escape();
    expect(byId('ribbon-find-reset-options')).toBeNull();
    expect(document.activeElement).toBe(byId('ribbon-find-options'));
    expect((byId('ribbon-find') as HTMLInputElement).value).toBe('cat');
    await click('ribbon-find-replace');
    expect((byId('input-find-text') as HTMLInputElement).value).toBe('cat');
    expect(byId('btn-edit-open-rules').getAttribute('aria-expanded')).toBe('false');
    await click('btn-edit-open-rules');
    expect(byId('find-case-sensitive').getAttribute('aria-pressed')).toBe('true');
    expect(byId('find-whole-word').getAttribute('aria-pressed')).toBe('true');
    expect(byId('find-include-titles').getAttribute('aria-pressed')).toBe('false');
  });

  it('synchronizes selected marks and invalidates stale results before the debounce', async () => {
    const { host, scan, store, cover, hitTest } = await mount();
    expect(host.querySelector('[data-testid="ribbon-find-count"]')?.textContent).toBe('1 of 3');
    expect(host.querySelectorAll('mark')).toHaveLength(3);

    const button = host.querySelector<HTMLButtonElement>('[data-testid="ribbon-find-next"]')!;
    const disabled = () => button.matches(':disabled, [aria-disabled="true"]');
    cover(false);
    act(() => host.querySelectorAll<HTMLElement>('mark')[2].click());

    act(() => { vi.advanceTimersToNextFrame(); });
    expect(host.querySelector('[data-testid="ribbon-find-count"]')?.textContent).toBe('3 of 3');
    expect(disabled()).toBe(false);
    await act(async () => button.click());
    expect(host.querySelector('[data-testid="ribbon-find-count"]')?.textContent).toBe('1 of 3');
    // A new edit invalidates the previous scan immediately, including the debounce interval.
    act(() => store.getState().triggerEditToolRescan());
    expect(disabled()).toBe(true);
    await scan();
    cover(true);
    act(() => host.querySelectorAll<HTMLElement>('mark')[1].click());
    act(() => { vi.advanceTimersToNextFrame(); });
    act(() => store.getState().setRibbonTab('design'));
    hitTest.mockClear();
    act(() => {
      window.dispatchEvent(new Event('resize'));
      vi.advanceTimersToNextFrame();
    });
    expect(hitTest).not.toHaveBeenCalled();
  });
});
