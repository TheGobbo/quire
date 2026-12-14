// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { createMockClient, makeFile } from '@/state/store/testHarness';
import { StudioStoreContext } from '@/state/studioStore';
import { QuickFindBar } from './QuickFindBar';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

describe('QuickFindBar external occurrence sync', () => {
  afterEach(() => {
    document.body.innerHTML = '';
    vi.restoreAllMocks();
  });

  it.each(['one', 'all'])('uses the selected occurrence and scanned version for Replace %s', async (mode) => {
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
            { text: 'cat', after: 'dog', ordinal: 0 },
            { text: ' and ' },
            { text: 'cat', after: 'dog', ordinal: 1 },
            { text: ' and ' },
            { text: 'cat', after: 'dog', ordinal: 2 },
          ],
        },
      ],
      samples_total: 3,
      samples_omitted: 0,
      has_more_samples: false,
      state_version: 1,
      warnings: [],
      structured_warnings: [],
    }));
    const client = createMockClient({ replaceText });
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

    act(() => {
      root.render(
        <I18nProvider initialLocale="en">
          <StudioStoreContext.Provider value={store}>
            <QuickFindBar />
          </StudioStoreContext.Provider>
        </I18nProvider>,
      );
    });

    await vi.waitFor(() => {
      expect(document.querySelector('[data-testid="quick-find-count"]')?.textContent).toBe('1 of 3');
    });

    // Clicking the 3rd highlighted occurrence mark in TextEditView updates currentOccurrenceKey.
    act(() => {
      store.getState().patchEditTool({ currentOccurrenceKey: '1:0:2' });
    });

    await vi.waitFor(() => {
      expect(document.querySelector('[data-testid="quick-find-count"]')?.textContent).toBe('3 of 3');
    });

    const button = host.querySelector<HTMLButtonElement>(`[data-testid="btn-quick-find-replace-${mode}"]`)!;
    await act(async () => button.click());
    expect(replaceText).toHaveBeenLastCalledWith(expect.objectContaining({
      dryRun: false,
      expectedStateVersion: 1,
      ...(mode === 'one' ? { only: [{ node_id: 1, block_index: 0, ordinal: 2 }] } : {}),
    }));

    await vi.waitFor(() => {
      expect(button.matches(':disabled, [aria-disabled="true"]')).toBe(false);
    });
    // A new edit invalidates the previous scan immediately, including the debounce interval.
    act(() => store.getState().triggerEditToolRescan());
    expect(button.matches(':disabled, [aria-disabled="true"]')).toBe(true);
    act(() => root.unmount());
    handle.dispose();
  });
});
