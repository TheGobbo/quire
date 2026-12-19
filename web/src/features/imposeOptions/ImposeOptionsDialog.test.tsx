// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, onTestFinished, vi } from 'vitest';
import { I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { applyOptimisticImposition } from '@/state/store/helpers';
import { createMockClient, makeFile } from '@/state/store/testHarness';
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

it('leaves the paper, fold, fit and binding direction to Page & Paper', async () => {
  const { byId } = await mount();
  const rail = [...document.querySelectorAll<HTMLElement>('[data-testid^="options-section-"]')];
  const sections = [...new Set(rail.map((el) => el.dataset.testid))];
  expect(sections).toEqual([
    'options-section-signatures', 'options-section-duplex', 'options-section-creep', 'options-section-marks',
  ]);
  const paperFields = [
    'select-sheet-preset-dialog', 'sheet-orientation-control-dialog', 'select-impose-format-dialog',
    'input-sheet-margin', 'select-scaling-mode', 'select-page-positioning', 'select-page-direction',
    'select-impose-page-direction', 'select-source-rotation',
  ];
  for (const section of sections) {
    await act(async () => byId(section!)!.click());
    for (const id of paperFields) expect(byId(id), `${section} ${id}`).toBeNull();
  }
});
