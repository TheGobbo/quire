// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { QuireError } from '@/client/types';
import { I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { createMockClient, makeFile } from '@/state/store/testHarness';
import { StudioStoreContext } from '@/state/studioStore';
import { BookOptionsDialog } from './BookOptionsDialog';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

describe('Book Options reset and the page margins', () => {
  afterEach(() => {
    document.body.innerHTML = '';
    vi.restoreAllMocks();
  });

  it.each([
    ['writes everything once when the page has room for the default margins', null, 1],
    ['keeps only the margins when core refuses them for this page size', 'margins', 2],
    ['changes nothing and blames no margin when core refuses the rest too', 'everything', 2],
  ] as const)('%s', async (_name, refuses, writes) => {
    vi.spyOn(console, 'warn').mockImplementation(() => {});
    const base = createMockClient();
    const custom = { margin_inner_mm: 6, margin_outer_mm: 5, margin_top_mm: 5, margin_bottom_mm: 7 };
    let saved = await base.getVolumeSettings(1);
    saved = { ...saved, layout: { ...saved.layout, ...custom, chapter_top_space_mm: 3 } };
    const setTypography = vi.fn(async (_volume: number, patch: object) => {
      if (refuses === 'everything' || (refuses && 'margin_inner_mm' in patch)) {
        throw new QuireError('horizontal margins leave less than 20 mm', 'invalid_input', {
          reason: 'invalid_settings',
        });
      }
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
        expect(setTypography).toHaveBeenCalledTimes(writes);
        expect(store.getState().typographyPending).toBe(false);
      });
    });

    const { layout, bounds } = store.getState().volumeSettings!;
    for (const key of Object.keys(custom) as (keyof typeof custom)[]) {
      expect(layout[key], key).toBe(refuses ? custom[key] : bounds.layout[key].default);
    }
    expect(layout.chapter_top_space_mm).toBe(
      refuses === 'everything' ? 3 : bounds.layout.chapter_top_space_mm.default,
    );
    // Reset stays available while anything still differs from the defaults.
    expect(resetDone()).toBe(refuses === null);
    // One notice says what happened. A refusal that the reset recovered from is not an error.
    const notices = store.getState().toasts.filter(({ tone }) => tone !== 'ok');
    expect(notices.map(({ tone, message }) => [tone, /^Margins kept/.test(message)])).toEqual(
      refuses === null ? [] : [refuses === 'margins' ? ['warn', true] : ['danger', false]],
    );

    act(() => root.unmount());
    handle.dispose();
  });
});
