// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, onTestFinished, vi } from 'vitest';
import { I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { createMockClient, makeFile } from '@/state/store/testHarness';
import { StudioStoreContext } from '@/state/studioStore';
import { ManuscriptTab } from './ManuscriptTab';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

it('counts only the boilerplate that leaving out all of it would take, never a title page put back', async () => {
  const client = createMockClient();
  const { store, dispose } = createStudioStore({
    createClient: async () => client,
    localStorage: null,
    sessionStorage: null,
    triggerDownload: vi.fn(),
  });
  await store.getState().connectClient();
  await store.getState().importManuscript(makeFile('book.md', '# Chapter\n\nText'));
  const structure = store.getState().structure!;
  const candidate = (node_id: number, titlePage: boolean) => ({
    node_id, title: titlePage ? 'Title Page' : 'Copyright', reason: 'left out', kind: 'front_matter' as const,
    word_count: 3, skip_in_bulk_exclusion: titlePage,
  });
  store.setState({
    structure: {
      ...structure,
      volumes: [{ ...structure.volumes[0], node_ids: [1, 2, 3] }],
      boilerplate_candidates: [candidate(1, true), candidate(2, false), candidate(4, false)],
    },
  });
  const host = document.body.appendChild(document.createElement('div'));
  const root = createRoot(host);
  onTestFinished(() => {
    act(() => root.unmount());
    dispose();
    host.remove();
  });
  await act(async () => root.render(
    <I18nProvider initialLocale="en">
      <StudioStoreContext.Provider value={store}>
        <ManuscriptTab dialogController={{ openGroup: vi.fn(), openRename: vi.fn() }} />
      </StudioStoreContext.Provider>
    </I18nProvider>,
  ));
  // Node 1 is a title page put back, node 4 is already left out: only node 2 is counted.
  expect(host.querySelector('[data-testid="boilerplate-count-badge"]')?.textContent).toBe('1');
});
