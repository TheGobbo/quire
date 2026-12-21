// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, onTestFinished, vi } from 'vitest';
import { I18nProvider } from '@/i18n';
import en from '@/i18n/locales/en.json';
import { createStudioStore } from '@/state/store/createStudioStore';
import { createMockClient, makeFile } from '@/state/store/testHarness';
import { StudioStoreContext } from '@/state/studioStore';
import { SectionMenu } from './SectionMenu';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

it('an open menu follows the store, so items held by a structural write enable when it ends', async () => {
  const client = createMockClient();
  const { store, dispose } = createStudioStore({
    createClient: async () => client,
    localStorage: null,
    sessionStorage: null,
    triggerDownload: vi.fn(),
  });
  await store.getState().connectClient();
  await store.getState().importManuscript(makeFile('book.md', '# One\n\nText.\n\n# Two\n\nMore.'));
  const nodeId = store.getState().structure!.tree[0].id;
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
        <SectionMenu nodeId={nodeId} title="One" surface="row" />
      </StudioStoreContext.Provider>
    </I18nProvider>,
  ));
  const edit = () => document.querySelector<HTMLElement>(`[data-testid="section-menu-edit-${nodeId}"]`);

  await act(async () => store.setState({ structuralBusy: true }));
  await act(async () => document.querySelector<HTMLElement>(`[data-testid="section-menu-${nodeId}"]`)!.click());
  expect(edit()?.getAttribute('aria-disabled')).toBe('true');
  expect(edit()?.textContent).toContain(en['edit.waitForChange']);
  for (const item of document.querySelectorAll('[role="menuitem"][aria-disabled=true]')) {
    expect(item.hasAttribute('data-q-tip')).toBe(false);
    expect(item.querySelector('span + span')?.textContent?.trim()).toBeTruthy();
  }

  await act(async () => store.setState({ structuralBusy: false }));
  expect(edit()).not.toBeNull();
  expect(edit()!.textContent).toBe(en['section.editItem']);
  expect(edit()!.getAttribute('aria-disabled')).not.toBe('true');
});
