// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { createMockClient, makeChapter, makeFile } from '@/state/store/testHarness';
import { StudioStoreContext } from '@/state/studioStore';
import { EditScope } from './EditScope';
import { FindOptionsBar } from './FindOptionsBar';
import { TextEditView } from '@/features/canvas/TextEditView';

describe('FindOptionsBar & QuickFindBar skip invalidation', () => {
  afterEach(() => {
    document.body.innerHTML = '';
    vi.useRealTimers();
    vi.restoreAllMocks();
  });

  it('clears skippedKeys on every Find option and scope change', async () => {
    const client = createMockClient();
    const handle = createStudioStore({
      createClient: async () => client,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importManuscript(makeFile('find-opts.epub', [0x50, 0x4b, 0x03, 0x04]));

    store.getState().patchEditTool({
      findQuery: 'Word',
      skippedKeys: ['1:0:0', '2:1:0'],
      skipsResetChapter: 'Chapter 1',
    });

    const onOptionChange = vi.fn();
    const container = document.createElement('div');
    document.body.appendChild(container);
    const root = createRoot(container);

    act(() => {
      root.render(
        <I18nProvider initialLocale="en">
          <StudioStoreContext.Provider value={store}>
            <FindOptionsBar onOptionChange={onOptionChange} />
            <EditScope />
          </StudioStoreContext.Provider>
        </I18nProvider>,
      );
    });

    for (const testId of [
      'find-case-sensitive',
      'find-whole-word',
      'find-include-titles',
      'find-scope-current',
      'edit-scope-book',
      'edit-scope-manuscript',
    ]) {
      store.getState().patchEditTool({
        skippedKeys: ['1:0:0'],
        skipsResetChapter: 'Chapter 1',
      });
      const btn = container.querySelector<HTMLButtonElement>(`[data-testid="${testId}"]`);
      expect(btn, `${testId} should mount`).not.toBeNull();
      act(() => {
        btn!.click();
      });
      expect(store.getState().editTool.skippedKeys, `${testId} must clear skippedKeys`).toEqual([]);
      expect(store.getState().editTool.skipsResetChapter).toBeNull();
    }
    expect(onOptionChange).toHaveBeenCalledTimes(3);

    act(() => {
      root.unmount();
    });
    handle.dispose();
  });

  it('keeps both search filters reversible when the query changes', () => {
    const handle = createStudioStore({
      createClient: async () => createMockClient(),
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    const container = document.createElement('div');
    const root = createRoot(container);
    act(() => {
      root.render(
        <I18nProvider initialLocale="en">
          <StudioStoreContext.Provider value={store}>
            <FindOptionsBar />
          </StudioStoreContext.Provider>
        </I18nProvider>,
      );
    });
    for (const findQuery of ['\u05b0', '\u064e', '\u093f', '…', '2', 'ΟΣ']) {
      act(() => {
        store.getState().patchEditTool({ findQuery, wholeWord: true, caseSensitive: true });
      });
      for (const id of ['find-case-sensitive', 'find-whole-word']) {
        const button = container.querySelector<HTMLButtonElement>(`[data-testid="${id}"]`)!;
        expect(button.getAttribute('aria-disabled'), findQuery).not.toBe('true');
        act(() => button.click());
        expect(button.getAttribute('aria-pressed')).toBe('false');
      }
    }
    act(() => root.unmount());
    handle.dispose();
  });

  it('clears skippedKeys on Quick Find Replace-one', async () => {
    vi.useFakeTimers();
    const replaceText = vi.fn(async (opts: { dryRun?: boolean }) => ({
      dry_run: Boolean(opts.dryRun),
      replacements: 1,
      affected_nodes: [1],
      by_node: [{ node_id: 1, title: 'Chapter 1', count: 1, is_container: false }],
      samples_total: 1,
      samples: opts.dryRun
        ? [
            {
              node_id: 1,
              block_index: 0,
              location_kind: 'paragraph' as const,
              before: 'Old word',
              after: 'New word',
              count: 1,
              segments: [
                { text: 'Old', after: 'New', ordinal: 0, plain_start: 0, plain_end: 3 },
                { text: ' word' },
              ],
            },
          ]
        : [],
      state_version: opts.dryRun ? 1 : 2,
    }));
    const client = createMockClient({
      replaceText,
      readChapter: async (id) => {
        const chapter = makeChapter(id);
        chapter.blocks[0].text = 'Old word';
        return chapter;
      },
    });
    const handle = createStudioStore({
      createClient: async () => client,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importManuscript(makeFile('qf.epub', [0x50, 0x4b, 0x03, 0x04]));

    await store.getState().selectNode(1, true);
    store.getState().openQuickFind();
    store.getState().patchEditTool({
      findQuery: 'Old',
      replaceText: 'New',
      skippedKeys: ['1:0:0', '2:0:0'],
      skipsResetChapter: null,
    });

    const container = document.createElement('div');
    document.body.appendChild(container);
    const root = createRoot(container);
    vi.spyOn(Element.prototype, 'getBoundingClientRect').mockReturnValue(new DOMRect(0, 0, 100, 20));
    vi.spyOn(document, 'elementFromPoint').mockImplementation(() =>
      container.querySelector('mark[aria-current=true]'),
    );

    act(() => {
      root.render(
        <I18nProvider initialLocale="en">
          <StudioStoreContext.Provider value={store}>
            <TextEditView />
          </StudioStoreContext.Provider>
        </I18nProvider>,
      );
    });

    // Advance past Quick Find's 180ms debounce so dry run resolves and enables Replace-one.
    await act(async () => {
      await vi.advanceTimersByTimeAsync(200);
    });

    const replaceOneBtn = container.querySelector<HTMLButtonElement>(
      '[data-testid="btn-quick-find-replace-one"]',
    );
    expect(replaceOneBtn).not.toBeNull();
    await act(async () => { await vi.advanceTimersToNextFrame(); });
    expect(replaceOneBtn!.matches(':disabled, [aria-disabled="true"]')).toBe(false);

    await act(async () => {
      replaceOneBtn!.click();
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(store.getState().editTool.skippedKeys).toEqual([]);
    expect(store.getState().editTool.skipsResetChapter).toBeNull();

    act(() => {
      root.unmount();
    });
    handle.dispose();
  });
});
