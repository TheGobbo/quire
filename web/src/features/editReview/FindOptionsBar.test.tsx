// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { createMockClient, makeFile } from '@/state/store/testHarness';
import { StudioStoreContext } from '@/state/studioStore';
import { EditScope } from './EditScope';
import { FindOptionsBar } from './FindOptionsBar';

describe('FindOptionsBar skip invalidation', () => {
  afterEach(() => {
    document.body.innerHTML = '';
    vi.useRealTimers();
    vi.restoreAllMocks();
  });

  it('clears skippedKeys on every Find option and scope change', async () => {
    const client = createMockClient();
    const handle = createStudioStore({
      createClient: async () => client,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importManuscript(makeFile('find-opts.epub', [0x50, 0x4b, 0x03, 0x04]));

    store.getState().patchEditTool({
      findQuery: 'Word',
      skippedKeys: ['1:0:0', '2:1:0'],
      skipsResetChapter: 'Chapter 1',
    });

    const container = document.createElement('div');
    document.body.appendChild(container);
    const root = createRoot(container);

    act(() => {
      root.render(
        <I18nProvider initialLocale="en">
          <StudioStoreContext.Provider value={store}>
            <FindOptionsBar />
            <EditScope />
          </StudioStoreContext.Provider>
        </I18nProvider>,
      );
    });

    for (const testId of [
      'find-case-sensitive',
      'find-whole-word',
      'find-include-titles',
      'find-regex',
      'find-scope-current',
      'edit-scope-book',
      'edit-scope-manuscript',
    ]) {
      store.getState().patchEditTool({
        skippedKeys: ['1:0:0'],
        skipsResetChapter: 'Chapter 1',
      });
      const btn = container.querySelector<HTMLButtonElement>(`[data-testid="${testId}"]`);
      expect(btn, `${testId} should mount`).not.toBeNull();
      act(() => {
        btn!.click();
      });
      expect(store.getState().editTool.skippedKeys, `${testId} must clear skippedKeys`).toEqual([]);
      expect(store.getState().editTool.skipsResetChapter).toBeNull();
    }

    act(() => {
      root.unmount();
    });
    handle.dispose();
  });

  it('keeps both search filters reversible when the query changes', () => {
    const handle = createStudioStore({
      createClient: async () => createMockClient(),
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    const container = document.createElement('div');
    const root = createRoot(container);
    act(() => {
      root.render(
        <I18nProvider initialLocale="en">
          <StudioStoreContext.Provider value={store}>
            <FindOptionsBar />
          </StudioStoreContext.Provider>
        </I18nProvider>,
      );
    });
    for (const findQuery of ['\u05b0', '\u064e', '\u093f', '…', '2', 'ΟΣ']) {
      act(() => {
        store.getState().patchEditTool({ findQuery, wholeWord: true, caseSensitive: true });
      });
      for (const id of ['find-case-sensitive', 'find-whole-word']) {
        const button = container.querySelector<HTMLButtonElement>(`[data-testid="${id}"]`)!;
        expect(button.getAttribute('aria-disabled'), findQuery).not.toBe('true');
        act(() => button.click());
        expect(button.getAttribute('aria-pressed')).toBe('false');
      }
    }
    act(() => root.unmount());
    handle.dispose();
  });
});
