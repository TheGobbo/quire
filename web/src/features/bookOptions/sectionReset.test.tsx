// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { SettingResetFields, VolumeSettingsView } from '@/client/types';
import { I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { createMockClient, makeFile } from '@/state/store/testHarness';
import { StudioStoreContext } from '@/state/studioStore';
import { BookOptionsDialog } from './BookOptionsDialog';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

describe('Book Options section reset', () => {
  afterEach(() => {
    document.body.innerHTML = '';
  });

  it('resets only the active section and drops only its own text draft', async () => {
    const base = createMockClient();
    const margins = { margin_inner_mm: 6, margin_outer_mm: 5, margin_top_mm: 5, margin_bottom_mm: 7 };
    let saved: VolumeSettingsView = await base.getVolumeSettings(1);
    saved = {
      ...saved,
      layout: { ...saved.layout, ...margins, chapter_top_space_mm: 3, accent_color: '#7A1F5C' },
      non_default: {
        typography: ['margin_inner_mm', 'margin_outer_mm', 'margin_top_mm', 'margin_bottom_mm', 'chapter_top_space_mm', 'accent_color'],
        imposition: [],
      },
    };
    // What the core's reset returns: the named settings back at their default.
    const resetSettings = vi.fn(async (_volume: number, fields: SettingResetFields) => {
      const named = new Set<string>([...fields.typography ?? [], ...fields.imposition ?? []]);
      saved = {
        ...saved,
        state_version: saved.state_version + 1,
        layout: {
          ...saved.layout,
          ...(named.has('chapter_top_space_mm') && { chapter_top_space_mm: saved.bounds.layout.chapter_top_space_mm.default }),
          ...(named.has('accent_color') && { accent_color: null }),
        },
        non_default: {
          typography: saved.non_default.typography.filter((key) => !named.has(key)),
          imposition: saved.non_default.imposition.filter((key) => !named.has(key)),
        },
      };
      return saved;
    });
    const handle = createStudioStore({
      createClient: async () =>
        createMockClient({ getVolumeSettings: vi.fn(async () => saved), resetSettings }),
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
    const byId = <T extends HTMLElement = HTMLElement>(id: string) =>
      document.querySelector<T>(`[data-testid="${id}"]`)!;
    const reset = () => byId<HTMLButtonElement>('book-options-reset');
    const resetDone = () => reset().getAttribute('aria-disabled') === 'true';
    const openSection = (id: string) => act(async () => byId(`options-section-${id}`).click());

    expect(reset().textContent).toBe('Reset Chapter Opener');
    expect(resetDone()).toBe(false);
    await act(async () => {
      reset().click();
      await vi.waitFor(() => expect(resetDone()).toBe(true));
    });
    expect(resetSettings).toHaveBeenCalledTimes(1);
    expect(resetSettings).toHaveBeenCalledWith(1, { typography: ['chapter_top_space_mm'], imposition: [] });
    const { layout, bounds } = store.getState().volumeSettings!;
    expect(layout.chapter_top_space_mm).toBe(bounds.layout.chapter_top_space_mm.default);
    // The margins are Page & Paper's and the ink is its own section's: neither moved.
    expect(layout).toMatchObject({ ...margins, accent_color: '#7A1F5C' });

    // A section with nothing changed has nothing to reset.
    await openSection('heads');
    expect(reset().textContent).toBe('Reset Running Heads & Page Numbers');
    expect(resetDone()).toBe(true);

    // A text draft in Book Pages keeps that section's reset on, and Accent Ink resets alone.
    await openSection('pages');
    const tocTitle = byId<HTMLInputElement>('input-toc-title');
    if (tocTitle) {
      await act(async () => {
        tocTitle.focus();
        tocTitle.value = 'Inhalt';
        tocTitle.dispatchEvent(new Event('input', { bubbles: true }));
      });
    }
    await openSection('accent');
    expect(resetDone()).toBe(false);
    await act(async () => {
      reset().click();
      await vi.waitFor(() => expect(resetDone()).toBe(true));
    });
    expect(resetSettings).toHaveBeenLastCalledWith(1, { typography: ['accent_color'], imposition: [] });
    expect(store.getState().volumeSettings!.non_default.typography).toEqual([
      'margin_inner_mm', 'margin_outer_mm', 'margin_top_mm', 'margin_bottom_mm',
    ]);
    expect(store.getState().toasts.filter(({ tone }) => tone !== 'ok')).toEqual([]);

    act(() => root.unmount());
    handle.dispose();
  });
});
