// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, onTestFinished, vi } from 'vitest';
import { I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { applyOptimisticImposition } from '@/state/store/helpers';
import { createMockClient, makeFile, setInputValue } from '@/state/store/testHarness';
import { StudioStoreContext } from '@/state/studioStore';
import { ImposeOptionsDialog } from './ImposeOptionsDialog';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

async function mount() {
  const client = createMockClient();
  const { store, dispose } = createStudioStore({
    createClient: async () => client,
    localStorage: null,
    sessionStorage: null,
    triggerDownload: vi.fn(),
  });
  vi.mocked(client.setImposition).mockImplementation(async (_volume, patch) => {
    const saved = applyOptimisticImposition(store.getState().volumeSettings!, patch);
    return { ...saved, state_version: saved.state_version + 1 };
  });
  await store.getState().connectClient();
  await store.getState().importManuscript(makeFile('book.md', '# Chapter\n\nText'));
  store.getState().setImposeOptionsOpen(true);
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
        <ImposeOptionsDialog />
      </StudioStoreContext.Provider>
    </I18nProvider>,
  ));
  const byId = <T extends HTMLElement = HTMLElement>(id: string) =>
    document.querySelector<T>(`[data-testid="${id}"]`);
  return { store, byId };
}

it('keeps the typed sheet size when the orientation flips before the field is left', async () => {
  const { store, byId } = await mount();
  await act(async () => void store.getState().updateImposition({ sheet_width_mm: 300, sheet_height_mm: 200 }));
  await act(async () => byId('options-section-layout')!.click());
  const height = byId<HTMLInputElement>('input-sheet-height-dialog')!;
  // Some browsers leave focus in the field when a button is clicked, so no blur saves it first.
  await act(async () => {
    height.focus();
    setInputValue(height, '180');
  });
  await act(async () => byId('sheet-orientation-portrait-dialog')!.click());
  await vi.waitFor(() => expect(store.getState().impositionPending).toBe(false));
  expect(store.getState().volumeSettings!.imposition).toMatchObject({ sheet_width_mm: 180, sheet_height_mm: 300 });
});
