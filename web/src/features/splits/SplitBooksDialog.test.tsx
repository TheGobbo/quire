// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vitest';
import { I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { createMockClient, makeFile, setInputValue } from '@/state/store/testHarness';
import { StudioStoreContext } from '@/state/studioStore';
import { SplitBooksDialog } from './SplitBooksDialog';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

it.each(['direct', 'paged', 'previewPhysicalSplits', 'previewAutoSplits'] as const)(
  'keeps a split draft tied to its chapter order until explicit discard (%s)',
  async (path) => {
    const client = createMockClient();
    const handle = createStudioStore({
      createClient: async () => client,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    const host = document.body.appendChild(document.createElement('div'));
    const root = createRoot(host);
    const find = (id: string) => document.querySelector<HTMLButtonElement>(`[data-testid="${id}"]`);
    const click = async (id: string) => act(async () => { find(id)!.click(); });
    const pattern = () => document.querySelector<HTMLInputElement>('[data-testid="split-subtitle-pattern"]')!;
    try {
      await store.getState().connectClient();
      await store.getState().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));
      const initial = store.getState().structure!;
      const windowOf = (report: typeof initial) => path === 'paged'
        ? { ...report, tree_truncated: true, tree: report.tree.slice(0, 1) } : report;
      store.setState({ structure: windowOf(initial) });
      store.getState().openSplitEditor();
      await act(async () => root.render(
        <I18nProvider initialLocale="en">
          <StudioStoreContext.Provider value={store}>
            <SplitBooksDialog />
          </StudioStoreContext.Provider>
        </I18nProvider>,
      ));
      const original = pattern().value;
      const changed = {
        ...initial, undo_depth: 1, state_version: initial.state_version + 1,
        volumes: [{ ...initial.volumes[0], node_ids: [1] }],
      };
      vi.mocked(client.inspectStructure).mockResolvedValue(changed);
      const external = path === 'previewPhysicalSplits' || path === 'previewAutoSplits';
      if (external) vi.mocked(client[path]).mockRejectedValueOnce(new Error('Chapter removed'));
      await act(async () => setInputValue(pattern(), 'Part {n}'));
      if (!external) await act(async () => { store.setState({ structure: windowOf(changed) }); });
      expect(store.getState().structure?.state_version).toBe(changed.state_version);
      expect(find('confirm-split-books')).toBeNull();
      expect(find('splits-preview-error')).not.toBeNull();
      await click('refresh-split-books');
      await click('dialog-dirty-keep');
      expect(pattern().value).toBe('Part {n}');
      expect(find('confirm-split-books')).toBeNull();
      await click('refresh-split-books');
      await click('dialog-dirty-discard');
      expect(pattern().value).toBe(original);
      expect(find('confirm-split-books')?.getAttribute('aria-disabled')).toBe('true');
      expect(client.setPhysicalSplits).not.toHaveBeenCalled();
    } finally {
      act(() => root.unmount());
      handle.dispose();
      host.remove();
    }
  },
);
