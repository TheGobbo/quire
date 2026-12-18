// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { createMockClient, makeFile } from '@/state/store/testHarness';
import { StudioStoreContext } from '@/state/studioStore';
import { BookOptionsDialog } from './BookOptionsDialog';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

describe('Book Options reset and the page margins', () => {
  afterEach(() => {
    document.body.innerHTML = '';
  });

  it('resets only the fields Book Options shows and counts as done with custom margins', async () => {
    const base = createMockClient();
    const custom = { margin_inner_mm: 6, margin_outer_mm: 5, margin_top_mm: 5, margin_bottom_mm: 7 };
    let saved = await base.getVolumeSettings(1);
    saved = { ...saved, layout: { ...saved.layout, ...custom, chapter_top_space_mm: 3 } };
    const setTypography = vi.fn(async (_volume: number, patch: object) => {
      const { toc, ...layout } = patch as { toc?: object };
      saved = {
        ...saved,
        state_version: saved.state_version + 1,
        layout: { ...saved.layout, ...layout },
        toc: { ...saved.toc, ...toc },
      };
      return saved;
    });
    const handle = createStudioStore({
      createClient: async () =>
        createMockClient({ getVolumeSettings: vi.fn(async () => saved), setTypography }),
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));
    store.getState().setBookOptionsOpen(true);
    const host = document.createElement('div');
    document.body.appendChild(host);
    const root = createRoot(host);
    act(() => {
      root.render(
        <I18nProvider initialLocale="en">
          <StudioStoreContext.Provider value={store}>
            <BookOptionsDialog fontFamilies={['Liberation Serif']} />
          </StudioStoreContext.Provider>
        </I18nProvider>,
      );
    });
    const reset = () =>
      document.querySelector<HTMLButtonElement>('[data-testid="book-options-reset"]')!;
    const resetDone = () => reset().getAttribute('aria-disabled') === 'true';
    expect(resetDone()).toBe(false);

    await act(async () => {
      reset().click();
      await vi.waitFor(() => {
        expect(setTypography).toHaveBeenCalledOnce();
        expect(store.getState().typographyPending).toBe(false);
      });
    });

    for (const key of Object.keys(custom)) expect(setTypography.mock.calls[0][1], key).not.toHaveProperty(key);
    const { layout, bounds } = store.getState().volumeSettings!;
    expect(layout).toMatchObject(custom);
    expect(layout.chapter_top_space_mm).toBe(bounds.layout.chapter_top_space_mm.default);
    // The margins are Page & Paper's, so they do not keep Book Options from its defaults.
    expect(resetDone()).toBe(true);
    expect(store.getState().toasts.filter(({ tone }) => tone !== 'ok')).toEqual([]);

    act(() => root.unmount());
    handle.dispose();
  });
});
