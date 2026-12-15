// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { createBrowserDraftStore } from '@/client/draftStore';
import { createVirtualBrowser } from '@/client/testBrowserStorage';
import { I18nProvider } from '@/i18n';
import { ThemeProvider } from '@/theme/ThemeProvider';
import * as factory from './store/createStudioStore';
import { createMockClient } from './store/testHarness';
import { StudioProvider } from './studioStore';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

describe('Studio page lifecycle', () => {
  afterEach(() => { vi.restoreAllMocks(); });

  it.each(['background', 'back-forward cache', 'exit before visibilitychange', 'exit after visibilitychange'] as const)(
    'only flushes pending edits with a live client on %s',
    async (event) => {
      const browser = createVirtualBrowser();
      const original = new Uint8Array([1]);
      const latest = new Uint8Array([2]);
      browser.idb.seedEntry('book', 'Book', original);
      const shelf = createBrowserDraftStore(browser.tabEnv('studio'));
      const client = createMockClient();
      client.info.capabilities.draftRecovery = true;
      const save = vi.mocked(client.exportProjectArchive).mockResolvedValue(latest);
      const handle = factory.createStudioStore({ createClient: async () => client, browserDraftStore: shelf });
      vi.spyOn(factory, 'createStudioStore').mockReturnValue(handle);
      const state = handle.store.getState;
      const root = createRoot(document.createElement('div'));
      const page = (type: 'pagehide' | 'pageshow', persisted: boolean) =>
        window.dispatchEvent(Object.assign(new Event(type), { persisted }));
      const background = () => document.dispatchEvent(new Event('visibilitychange'));
      try {
        await act(async () => root.render(
          <ThemeProvider>
            <I18nProvider initialLocale="en"><StudioProvider>{null}</StudioProvider></I18nProvider>
          </ThemeProvider>,
        ));
        await act(async () => {
          await state().openFromBookshelf('book');
          await state().updateTypography({ font_size_pt: 13 }, false);
        });
        expect(state().browserSave).toBe('pending');
        save.mockClear();
        vi.spyOn(document, 'hidden', 'get').mockReturnValue(true);
        const cached = event === 'back-forward cache';
        const exiting = event.startsWith('exit');
        await act(async () => {
          if (cached || event === 'exit before visibilitychange') page('pagehide', cached);
          background();
          if (event === 'exit after visibilitychange') page('pagehide', false);
          if (cached) page('pageshow', true);
        });
        if (exiting) {
          expect(client.dispose).toHaveBeenCalledTimes(1);
          expect(save).not.toHaveBeenCalled();
          expect(state().client).toBeNull();
          expect(await shelf.read('book')).toMatchObject({ bytes: original });
        } else {
          expect(client.dispose).not.toHaveBeenCalled();
          expect(state().client).toBe(client);
          expect(save).toHaveBeenCalledTimes(1);
          expect(state().browserSave).toBe('saved');
          expect(await shelf.read('book')).toMatchObject({ bytes: latest });
        }
      } finally {
        act(() => root.unmount());
        shelf.dispose();
      }
      expect(client.dispose).toHaveBeenCalledTimes(1);
    },
  );
});
