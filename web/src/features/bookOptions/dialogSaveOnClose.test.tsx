// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { BookPagesDialog } from '@/features/bookPages/BookPagesDialog';
import { I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { createMockClient, makeFile, setInputValue } from '@/state/store/testHarness';
import { StudioStoreContext } from '@/state/studioStore';
import { BookOptionsDialog } from './BookOptionsDialog';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

describe('options dialogs preserve drafts and stay open when save-on-close fails', () => {
  afterEach(() => {
    document.body.innerHTML = '';
    vi.restoreAllMocks();
  });

  it('keeps BookOptionsDialog open and preserves typed drafts when setTypography rejects at close', async () => {
    const setTypography = vi.fn(async () => {
      throw new Error('session lost');
    });
    const client = createMockClient({ setTypography });
    const handle = createStudioStore({
      createClient: async () => client,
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

    // Open the Openings & Breaks section where the scene-break glyph text input lives.
    const openingsTab = document.querySelector<HTMLButtonElement>('[data-section-tab="openings"]');
    expect(openingsTab).not.toBeNull();
    act(() => {
      openingsTab!.click();
    });

    const glyphInput = document.querySelector<HTMLInputElement>(
      '[data-testid="input-scene-break-glyph"]',
    );
    expect(glyphInput).not.toBeNull();
    act(() => {
      setInputValue(glyphInput!, '~~~');
    });
    expect(glyphInput!.value).toBe('~~~');

    const closeBtn = document.querySelector<HTMLButtonElement>('[data-testid="book-options-close"]');
    expect(closeBtn).not.toBeNull();
    await act(async () => {
      closeBtn!.click();
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(setTypography).toHaveBeenCalled();
    expect(store.getState().activeModal?.kind).toBe('bookOptions');
    expect(
      document.querySelector<HTMLInputElement>('[data-testid="input-scene-break-glyph"]')?.value,
    ).toBe('~~~');

    act(() => root.unmount());
    handle.dispose();
  });

  it('keeps BookPagesDialog open and preserves framing drafts when updateTypography rejects at close', async () => {
    const baseClient = createMockClient();
    const origGetSettings = baseClient.getVolumeSettings.bind(baseClient);
    const client = createMockClient({
      getVolumeSettings: vi.fn(async (volId: number) => {
        const vs = await origGetSettings(volId);
        return {
          ...vs,
          layout: {
            ...vs.layout,
            title_page_asset: 'title-art',
          },
        };
      }),
      setTypography: vi.fn(async () => {
        throw new Error('session lost');
      }),
    });
    const handle = createStudioStore({
      createClient: async () => client,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));
    store.getState().setPageDesignTarget({ kind: 'title_page' });

    const host = document.createElement('div');
    document.body.appendChild(host);
    const root = createRoot(host);

    act(() => {
      root.render(
        <I18nProvider initialLocale="en">
          <StudioStoreContext.Provider value={store}>
            <BookPagesDialog />
          </StudioStoreContext.Provider>
        </I18nProvider>,
      );
    });

    // Switch to Artwork tab and edit scale (debounced framing draft).
    const artTab = document.querySelector<HTMLButtonElement>('[data-testid="book-pages-tab-artwork"]');
    expect(artTab).not.toBeNull();
    act(() => {
      artTab!.click();
    });

    const scaleInput = document.querySelector<HTMLInputElement>(
      '[data-testid="page-design-scale-input"]',
    );
    expect(scaleInput).not.toBeNull();
    act(() => {
      setInputValue(scaleInput!, '140');
    });
    act(() => {
      scaleInput!.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }));
      scaleInput!.dispatchEvent(new Event('blur', { bubbles: true }));
    });

    const closeBtn = document.querySelector<HTMLButtonElement>('[data-testid="book-pages-close"]');
    expect(closeBtn).not.toBeNull();
    await act(async () => {
      closeBtn!.click();
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(store.getState().activeModal?.kind).toBe('pageDesign');
    expect(
      document.querySelector<HTMLInputElement>('[data-testid="page-design-scale-input"]')?.value,
    ).toBe('140');

    // Replacing the book can unmount the editor with this refused draft still pending.
    // A title page with the same rail id in the new book must not receive that retry.
    vi.mocked(client.setTypography).mockClear();
    act(() => {
      store.setState({ projectGen: store.getState().projectGen + 1 });
      root.unmount();
    });
    expect(client.setTypography).not.toHaveBeenCalled();
    handle.dispose();
  });
});
