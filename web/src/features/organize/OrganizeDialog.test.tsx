// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, onTestFinished, vi } from 'vitest';
import { I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { createMockClient, makeFile, setInputValue } from '@/state/store/testHarness';
import { StudioStoreContext } from '@/state/studioStore';
import { OrganizeDialog } from './OrganizeDialog';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

async function mount() {
  const client = createMockClient();
  const { store, dispose } = createStudioStore({
    createClient: async () => client, localStorage: null, sessionStorage: null,
  });
  await store.getState().connectClient();
  await store.getState().importManuscript(makeFile('book.md', '# One\n\nText.\n\n# Two\n\nMore.'));
  store.getState().setOrganizeOpen(true);
  const host = document.body.appendChild(document.createElement('div'));
  const root = createRoot(host);
  onTestFinished(() => {
    act(() => root.unmount());
    dispose();
    host.remove();
  });
  await act(async () => root.render(
    <I18nProvider initialLocale="en">
      <StudioStoreContext.Provider value={store}><OrganizeDialog /></StudioStoreContext.Provider>
    </I18nProvider>,
  ));
  const get = (id: string) => document.querySelector<HTMLElement>('[data-testid="' + id + '"]');
  const click = (id: string) => act(async () => get(id)!.click());
  return { store, client, click, get };
}

it.each(['accepted', 'refused', 'project changed'])('a delayed bulk reply clears only the accepted selection (%s)', async (result) => {
  const { store, click, get } = await mount();
  let finish!: (ok: boolean) => void;
  const write = vi.fn(() => new Promise<boolean>((resolve) => { finish = resolve; }));
  store.setState({ setNodeExcluded: write });
  await click('organize-check-1');
  await click('organize-exclude');
  expect(write).toHaveBeenCalledExactlyOnceWith([1], true);
  expect(get('organize-close')!.matches(':disabled, [aria-disabled=true]')).toBe(true);
  if (result === 'project changed') await act(async () => store.setState((s) => ({ projectGen: s.projectGen + 1 })));
  await act(async () => finish(result !== 'refused'));
  expect(Boolean(get('organize-clear'))).toBe(result !== 'accepted');
});

it('blank blur reverts the title, and moving to Close leaves a rename for the discard guard', async () => {
  const { get, click, client } = await mount();
  const rename = async (title: string) => {
    await click('organize-title-1');
    await act(async () => setInputValue(get('organize-input-1') as HTMLInputElement, title));
  };
  await rename(' ');
  await act(async () => get('organize-input-1')!.blur());
  expect(get('organize-input-1')).toBeNull();
  await rename('New title');
  await act(async () => get('organize-close')!.focus());
  await click('organize-close');
  expect(get('dialog-dirty-guard')).not.toBeNull();
  expect(client.updateNode).not.toHaveBeenCalled();
});
