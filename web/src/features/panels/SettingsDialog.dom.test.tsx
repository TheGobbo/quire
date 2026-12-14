// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { createMockClient } from '@/state/store/testHarness';
import { StudioStoreContext } from '@/state/studioStore';
import { ThemeProvider } from '@/theme/ThemeProvider';
import { SettingsDialog } from './SettingsDialog';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

describe('SettingsDialog diagnostics trace clearing', () => {
  afterEach(() => {
    document.body.innerHTML = '';
    vi.restoreAllMocks();
  });

  it('calls getTraces(true) when Clear Traces is clicked in Settings Diagnostics', async () => {
    const getTraces = vi.fn(async (_clear?: boolean) => ({ traces: [] }));
    const client = createMockClient({ getTraces });
    const handle = createStudioStore({
      createClient: async () => client,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();
    store.getState().setSettingsOpen(true);

    const host = document.createElement('div');
    document.body.appendChild(host);
    const root = createRoot(host);

    act(() => {
      root.render(
        <ThemeProvider>
          <I18nProvider initialLocale="en">
            <StudioStoreContext.Provider value={store}>
              <SettingsDialog />
            </StudioStoreContext.Provider>
          </I18nProvider>
        </ThemeProvider>,
      );
    });

    // Switch to the Help section where Diagnostics controls live.
    const helpTab = document.querySelector<HTMLButtonElement>('[data-section-tab="help"]');
    expect(helpTab).not.toBeNull();
    act(() => {
      helpTab!.click();
    });

    const clearBtn = document.querySelector<HTMLButtonElement>(
      '[data-testid="settings-clear-traces"]',
    );
    expect(clearBtn).not.toBeNull();

    await act(async () => {
      clearBtn!.click();
      await Promise.resolve();
    });

    expect(getTraces).toHaveBeenCalledWith(true);

    act(() => root.unmount());
    handle.dispose();
  });
});
