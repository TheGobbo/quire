// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { createMockClient, makeFile } from '@/state/store/testHarness';
import { StudioStoreContext } from '@/state/studioStore';
import { AssetsDialog } from './AssetsDialog';

const UPLOADS = [
  ['assets-upload-font', 'assets-font-file'],
  ['assets-upload-craft', 'assets-ornament-file'],
  ['assets-upload-initial', 'assets-initial-file'],
  ['assets-bulk-upload-initials', 'assets-initials-bulk-file'],
] as const;

// React only flushes act() updates where the environment says it supports them.
(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const byTestId = <T extends HTMLElement>(id: string) =>
  document.querySelector<T>(`[data-testid="${id}"]`);
/** A QButton stays focusable while disabled, so it says so with aria-disabled. */
const buttonDisabled = (id: string) => byTestId(id)?.getAttribute('aria-disabled') === 'true';

describe('AssetsDialog uploads before the engine has started', () => {
  afterEach(() => {
    document.body.innerHTML = '';
  });

  it('keeps every upload disabled until the engine is ready, then takes the files', async () => {
    const registerCraftAsset = vi.fn(async () => ({ project_changed: false }));
    const client = createMockClient({
      registerCraftAsset,
      identifyInitials: async () => ({ 'A.png': 'A', 'dropcap_B.png': 'B' }),
    });
    const { store } = createStudioStore({
      createClient: async () => client,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });

    const container = document.createElement('div');
    document.body.appendChild(container);
    const root = createRoot(container);
    act(() => {
      store.getState().setAssetsOpen(true);
      root.render(
        <I18nProvider initialLocale="en">
          <StudioStoreContext.Provider value={store}>
            <AssetsDialog />
          </StudioStoreContext.Provider>
        </I18nProvider>,
      );
    });

    // The empty shell can open Assets while the engine is still starting: nothing accepts a file.
    expect(store.getState().client).toBeNull();
    for (const [button, input] of UPLOADS) {
      expect(buttonDisabled(button), button).toBe(true);
      expect(byTestId<HTMLInputElement>(input)?.disabled, input).toBe(true);
    }

    await act(async () => {
      await store.getState().connectClient();
    });
    for (const [button, input] of UPLOADS) {
      expect(buttonDisabled(button), button).toBe(false);
      expect(byTestId<HTMLInputElement>(input)?.disabled, input).toBe(false);
    }

    const bulk = byTestId<HTMLInputElement>('assets-initials-bulk-file')!;
    const files = [makeFile('A.png', [0x89, 0x50]), makeFile('dropcap_B.png', [0x89, 0x50])];
    Object.defineProperty(bulk, 'files', { value: files, configurable: true });
    await act(async () => {
      bulk.dispatchEvent(new Event('change', { bubbles: true }));
      await Promise.resolve();
    });
    await vi.waitFor(() => expect(registerCraftAsset).toHaveBeenCalledTimes(2));
    act(() => root.unmount());
  });
});
