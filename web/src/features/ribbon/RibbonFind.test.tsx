// @vitest-environment happy-dom
import { readFileSync } from 'node:fs';
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, beforeAll, describe, expect, it, onTestFinished, vi } from 'vitest';
import type { CoreCommand } from '@/client/generated/core';
import { initSync, WasmQuireSession } from '@/wasm-pkg/quire_wasm.js';
import { I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { createMockClient, createReplyQueue, makeFile } from '@/state/store/testHarness';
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
    const run = (command: CoreCommand) => JSON.parse(engine.execute_command(JSON.stringify(command)));
    const client = createMockClient({
      importManuscript: async (name, bytes) => JSON.parse(engine.import_source_named(name, bytes)),
      readChapter: async (node_id) => run({ read_chapter: { node_id, offset: 0, limit: 80, include_inlines: true } }),
      replaceText: async ({ find, replace, dryRun, samples, caseSensitive, wholeWord, includeTitles }) =>
        run({ edit_text: { replace: {
          dry_run: dryRun, find, replace,
          options: { samples, case_sensitive: caseSensitive, whole_word: wholeWord, include_titles: includeTitles },
        } } }),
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
