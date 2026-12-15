// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { createMockClient, makeChapter, makeFile } from '@/state/store/testHarness';
import { StudioStoreContext } from '@/state/studioStore';
import { TextEditView } from '@/features/canvas/TextEditView';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

describe('QuickFindBar external occurrence sync', () => {
  afterEach(() => {
    document.body.innerHTML = '';
    vi.restoreAllMocks();
    vi.useRealTimers();
  });

  it.each(['one', 'all'])('uses the selected occurrence and scanned version for Replace %s', async (mode) => {
    vi.useFakeTimers();
    const replaceText = vi.fn(async () => ({
      dry_run: true,
      chapters_changed: 1,
      blocks_changed: 1,
      replacements: 3,
      affected_nodes: [1],
      by_node: [{ node_id: 1, title: 'Chapter 1', count: 3, is_container: false }],
      samples: [
        {
          node_id: 1,
          title: 'Chapter 1',
          location_kind: 'paragraph' as const,
          block_index: 0,
          before: 'cat and cat and cat',
          after: 'dog and dog and dog',
          count: 3,
          segments: [
            { text: 'cat', after: 'dog', ordinal: 0, plain_start: 0, plain_end: 3 },
            { text: ' and ' },
            { text: 'cat', after: 'dog', ordinal: 1, plain_start: 8, plain_end: 11 },
            { text: ' and ' },
            { text: 'cat', after: 'dog', ordinal: 2, plain_start: 16, plain_end: 19 },
          ],
        },
      ],
      samples_total: 1,
      samples_omitted: 0,
      has_more_samples: false,
      state_version: 1,
      warnings: [],
      structured_warnings: [],
    }));
    const client = createMockClient({
      replaceText,
      readChapter: async (id) => {
        const chapter = makeChapter(id);
        chapter.blocks[0].text = 'cat and cat and cat';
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
    await store.getState().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));
    await store.getState().selectNode(1, true);
    store.getState().openQuickFind();
    store.getState().patchEditTool({ findQuery: 'cat', replaceText: 'dog' });

    const host = document.createElement('div');
    document.body.appendChild(host);
    const root = createRoot(host);
    let covered = true;
    vi.spyOn(Element.prototype, 'getBoundingClientRect').mockReturnValue(new DOMRect(0, 0, 100, 20));
    const hitTest = vi.spyOn(document, 'elementFromPoint').mockImplementation(() =>
      covered ? null : host.querySelector('mark[aria-current=true]'),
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

    const scan = async () => {
      await act(async () => { await vi.advanceTimersByTimeAsync(200); });
      act(() => { vi.advanceTimersToNextFrame(); });
    };
    await scan();
    expect(host.querySelector('[data-testid="quick-find-count"]')?.textContent).toBe('1 of 3');
    expect(host.querySelectorAll('mark')).toHaveLength(3);

    const button = host.querySelector<HTMLButtonElement>(`[data-testid="btn-quick-find-replace-${mode}"]`)!;
    const disabled = () => button.matches(':disabled, [aria-disabled="true"]');
    if (mode === 'one') expect(disabled()).toBe(true);
    covered = false;
    act(() => host.querySelectorAll<HTMLElement>('mark')[2].click());

    act(() => { vi.advanceTimersToNextFrame(); });
    expect(host.querySelector('[data-testid="quick-find-count"]')?.textContent).toBe('3 of 3');
    expect(disabled()).toBe(false);
    await act(async () => button.click());
    expect(replaceText).toHaveBeenLastCalledWith(expect.objectContaining({
      dryRun: false,
      expectedStateVersion: 1,
      ...(mode === 'one' ? { only: [{ node_id: 1, block_index: 0, ordinal: 2 }] } : {}),
    }));

    await scan();
    expect(disabled()).toBe(false);
    // A new edit invalidates the previous scan immediately, including the debounce interval.
    act(() => store.getState().triggerEditToolRescan());
    expect(disabled()).toBe(true);
    await scan();
    covered = true;
    act(() => host.querySelectorAll<HTMLElement>('mark')[1].click());
    act(() => { vi.advanceTimersToNextFrame(); });
    if (mode === 'one') expect(disabled()).toBe(true);
    act(() => store.getState().closeQuickFind());
    hitTest.mockClear();
    act(() => {
      window.dispatchEvent(new Event('resize'));
      vi.advanceTimersToNextFrame();
    });
    expect(hitTest).not.toHaveBeenCalled();
    act(() => root.unmount());
    handle.dispose();
  });
});
