// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { describe, expect, it, onTestFinished, vi } from 'vitest';
import { I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { applyOptimisticImposition } from '@/state/store/helpers';
import { createMockClient, createReplyQueue, makeFile } from '@/state/store/testHarness';
import { StudioStoreContext } from '@/state/studioStore';
import { SignaturesDialog } from '@/features/signatures';
import { PrintTab } from './PrintTab';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

/** The Print ribbon and the Signatures dialog over a book whose sheets are on screen. */
async function mount() {
  const triggerDownload = vi.fn();
  const client = createMockClient();
  const { store, dispose } = createStudioStore({
    createClient: async () => client,
    localStorage: null,
    sessionStorage: null,
    triggerDownload,
  });
  vi.mocked(client.setImposition).mockImplementation(async (_volume, patch) => {
    const saved = applyOptimisticImposition(store.getState().volumeSettings!, patch);
    return { ...saved, state_version: saved.state_version + 1 };
  });
  await store.getState().connectClient();
  await store.getState().importManuscript(makeFile('book.md', '# Chapter\n\nText'));
  await store.getState().imposeActiveVolume();
  store.getState().setRibbonTab('print');
  store.getState().setCanvasView('imposed');
  const host = document.body.appendChild(document.createElement('div'));
  const root = createRoot(host);
  let mounted = true;
  const unmount = () => {
    if (!mounted) return;
    mounted = false;
    act(() => root.unmount());
    dispose();
    host.remove();
    vi.useRealTimers();
  };
  onTestFinished(unmount);
  await act(async () => root.render(
    <I18nProvider initialLocale="en">
      <StudioStoreContext.Provider value={store}>
        <PrintTab />
        <SignaturesDialog />
      </StudioStoreContext.Provider>
    </I18nProvider>,
  ));
  const button = (id: string) => document.querySelector<HTMLElement>(`[data-testid="${id}"]`)!;
  /** Opens the Signatures dialog where the button is: a signature's own PDF is on its map row. */
  const showDialogFor = async (id: string) => {
    await act(async () => store.getState().setSignaturesDialogOpen(true));
    if (id.startsWith('sig-dialog-download-')) await act(async () => button('signatures-view-map').click());
  };
  vi.useFakeTimers();
  return { store, queue: createReplyQueue(client), button, showDialogFor, triggerDownload, unmount };
}

const RIBBON = 'ribbon-impose-download';
const BUTTONS = [RIBBON, 'sig-dialog-download-1', 'btn-download-all-sigs-zip'];
const off = (el: HTMLElement) => el.getAttribute('aria-disabled') === 'true' || el.hasAttribute('disabled');

/**
 * Saves a settings change, lands `wait` replies and timers, then shows the button. The dialog opens
 * only then: sheets do not refresh behind an open Signatures Map, but it can open over a refresh.
 */
async function during(id: string, wait: number) {
  const app = await mount();
  await act(async () => void app.store.getState().updateImposition({ creep_mm: 0.2 }));
  let more = true;
  for (let i = 0; i < wait && more; i += 1) more = await act(() => app.queue.step());
  if (id !== RIBBON) await app.showDialogFor(id);
  return { ...app, more };
}

describe('buttons that make a file while the sheets refresh on their own', () => {
  it.each(BUTTONS)('%s makes one file for a press at any moment', async (id) => {
    let pressedDuringRefresh = false;
    for (let wait = 0, more = true; more; wait += 1) {
      const app = await during(id, wait);
      more = app.more;
      const { store, queue, button, triggerDownload, unmount } = app;
      const { compileState, impositionPending } = store.getState();
      // A change still being saved may renumber the dialog's rows, so only those wait for it.
      if (id === RIBBON || !impositionPending) {
        expect(off(button(id)), `off after ${wait} steps, ${compileState}`).toBe(false);
        pressedDuringRefresh ||= compileState === 'imposing';
        await act(async () => button(id).click());
        await act(() => queue.drain());
        if (store.getState().exportPreflight) {
          await act(async () => void store.getState().confirmExportPreflight());
          await act(() => queue.drain());
        }
        expect(triggerDownload, `pressed after ${wait} steps, ${compileState}`).toHaveBeenCalledTimes(1);
      }
      unmount();
    }
    expect(pressedDuringRefresh, 'a press landed while the sheets were refreshing').toBe(true);
  });
});

describe('buttons that make a file while the user changes the book', () => {
  it.each(BUTTONS)('%s waits for a change that shows no busy label, then makes one file', async (id) => {
    const { store, queue, button, showDialogFor, triggerDownload } = await mount();
    if (id !== RIBBON) await showDialogFor(id);
    const chapter = store.getState().structure!.tree[0]!.id;
    let grouped: Promise<boolean> | undefined;
    await act(async () => {
      grouped = store.getState().organizeGroup('part', 'Part', [chapter]);
    });
    expect(store.getState()).toMatchObject({ structuralBusy: true, structuralBusyLabel: null });
    expect(off(button(id))).toBe(true);
    await act(async () => button(id).click());
    await act(() => queue.drain());
    await act(async () => void await grouped);
    expect(triggerDownload).not.toHaveBeenCalled();
    expect(store.getState().exportPreflight).toBeNull();
    expect(off(button(id))).toBe(false);
    await act(async () => button(id).click());
    await act(() => queue.drain());
    if (store.getState().exportPreflight) {
      await act(async () => void store.getState().confirmExportPreflight());
      await act(() => queue.drain());
    }
    expect(triggerDownload).toHaveBeenCalledTimes(1);
  });
});
