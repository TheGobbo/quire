// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { describe, expect, it, onTestFinished, vi } from 'vitest';
import { I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { createMockClient, makeFile } from '@/state/store/testHarness';
import { StudioStoreContext } from '@/state/studioStore';
import { ThemeProvider } from '@/theme/ThemeProvider';
import { CommandPalette } from './CommandPalette';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

async function mountPalette(withBook = true) {
  const { store, dispose } = createStudioStore({
    createClient: async () => createMockClient(),
    localStorage: null,
    sessionStorage: null,
    triggerDownload: vi.fn(),
  });
  await store.getState().connectClient();
  if (withBook) await store.getState().importManuscript(makeFile('book.md', '# Chapter\n\nText'));
  store.getState().setCommandPaletteOpen(true);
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
        <ThemeProvider>
          <CommandPalette />
        </ThemeProvider>
      </StudioStoreContext.Provider>
    </I18nProvider>,
  ));
  const input = document.querySelector<HTMLInputElement>('[data-testid="command-palette-input"]')!;
  const search = async (query: string) => {
    await act(async () => {
      const setValue = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!;
      setValue.call(input, query);
      input.dispatchEvent(new Event('input', { bubbles: true }));
    });
    const active = input.getAttribute('aria-activedescendant');
    return active ? document.getElementById(active)?.textContent ?? null : null;
  };
  return { search, input, store };
}

describe('the command palette', () => {
  it.each([
    ['Review Words', true, { kind: 'proofing', tool: 'words' }],
    ['Dictionaries', false, { kind: 'assets', initialTab: 'dictionaries' }],
  ] as const)('opens %s directly in its owning dialog', async (label, withBook, modal) => {
    const { search, input, store } = await mountPalette(withBook);
    expect(await search(label)).toContain(label);
    act(() => input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true })));
    expect(store.getState().activeModal).toMatchObject(modal);
  });

  it.each([true, false])('opens the Format Guide from Help with a book open = %s', async (withBook) => {
    const { search, input, store } = await mountPalette(withBook);
    const command = await search('format guide');
    expect(command).toContain('Format Guide');
    expect(command).toContain('Help');
    act(() => input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true })));
    expect(store.getState().activeModal).toBeNull();
    expect(store.getState().formatGuideOpen).toBe(true);
  });

  it('names the page size as its field does and still finds it by its trade names', async () => {
    const { search } = await mountPalette();
    for (const query of ['page size', 'trim size', 'trade']) {
      expect(await search(query), query).toMatch(/^Page size/);
    }
  });

  it('finds each print shift by the words a binder types, whatever the tips around it say', async () => {
    const { search } = await mountPalette();
    for (const [query, label] of [
      ['back offset x', /^Back ΔX/],
      ['back offset y', /^Back ΔY/],
      ['image shift x', /^Image shift ΔX/],
      ['paper middle y', /^Image shift ΔY/],
    ] as const) {
      expect(await search(query), query).toMatch(label);
    }
  });

  it.each([
    [null, 'divider', 'select-scene-break-ornament'],
    ['divider', null, 'input-scene-break-glyph'],
  ])('opens the scene break control in use when the divider goes from %s to %s as Enter lands', async (before, after, testId) => {
    const { search, input, store } = await mountPalette();
    const setDivider = (scene_break_asset: string | null) => {
      const settings = store.getState().volumeSettings!;
      store.setState({ volumeSettings: { ...settings, layout: { ...settings.layout, scene_break_asset } } });
    };
    act(() => setDivider(before));
    expect(await search('scene break')).toMatch(/^Scene break/i);
    act(() => {
      setDivider(after);
      input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }));
    });
    expect(store.getState().spotlight?.selector).toBe(`[data-testid="${testId}"]`);
  });

  it('indexes Book Options controls including Book language, Accent Ink, headings, lead-in, and monospace font', async () => {
    const { store } = await mountPalette();
    for (const [query, expectedLabel, expectedTestId] of [
      ['book language', /^Language/, 'select-book-language'],
      ['accent ink', /^Accent Ink/, 'accent-custom-picker'],
      ['heading style', /^Heading/, 'select-heading-style'],
      ['heading font', /^Heading font/, 'select-heading-font'],
      ['chapter numbering', /^Label line/, 'select-chapter-label-mode'],
      ['lead-in', /^Lead-in/, 'select-lead-in'],
      ['monospace font', /^Monospace font/, 'select-code-font'],
      ['end-of-book', /^End-of-Book page/, 'switch-end-page'],
    ] as const) {
      await act(async () => {
        store.getState().setCommandPaletteOpen(true);
      });
      const input = document.querySelector<HTMLInputElement>('[data-testid="command-palette-input"]')!;
      await act(async () => {
        const setValue = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!;
        setValue.call(input, query);
        input.dispatchEvent(new Event('input', { bubbles: true }));
      });
      const active = input.getAttribute('aria-activedescendant');
      const shown = active ? document.getElementById(active)?.textContent ?? null : null;
      expect(shown, query).toMatch(expectedLabel);
      act(() => input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true })));
      expect(store.getState().spotlight?.selector, query).toBe(`[data-testid="${expectedTestId}"]`);
    }
  });
});
