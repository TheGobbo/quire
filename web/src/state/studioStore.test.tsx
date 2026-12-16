// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { createBrowserDraftStore } from '@/client/draftStore';
import { createVirtualBrowser } from '@/client/testBrowserStorage';
import { TopBarEnd } from '@/components/TopBar';
import { I18nProvider } from '@/i18n';
import { ThemeProvider } from '@/theme/ThemeProvider';
import { PHONE_LAYOUT_MEDIA_QUERY } from '@/ui';
import * as factory from './store/createStudioStore';
import { createMockClient, createShelfClient, makeFile } from './store/testHarness';
import { StudioProvider } from './studioStore';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

describe('Studio page lifecycle', () => {
  afterEach(() => { vi.restoreAllMocks(); });

  it('keeps drafts guarded through a pending or refused quit until shutdown is acknowledged', async () => {
    let refuse!: (error: Error) => void;
    const shutdownServer = vi.fn(async () => {}).mockImplementationOnce(
      () => new Promise<void>((_, reject) => { refuse = reject; }),
    );
    const client = createShelfClient({ shutdownServer });
    client.info.capabilities.canShutdown = true;
    const handle = factory.createStudioStore({ createClient: async () => client });
    vi.spyOn(factory, 'createStudioStore').mockReturnValue(handle);
    const state = handle.store.getState;
    const media = window.matchMedia.bind(window);
    vi.spyOn(window, 'matchMedia').mockImplementation((query) =>
      media(query === PHONE_LAYOUT_MEDIA_QUERY ? '(min-width: 1px)' : query),
    );
    const host = document.body.appendChild(document.createElement('div'));
    const root = createRoot(host);
    const button = (id: string) => document.querySelector<HTMLButtonElement>(`[data-testid="${id}"]`)!;
    const guarded = () => !window.dispatchEvent(new Event('beforeunload', { cancelable: true }));
    try {
      await act(async () => root.render(
        <ThemeProvider>
          <I18nProvider initialLocale="en"><StudioProvider><TopBarEnd /></StudioProvider></I18nProvider>
        </ThemeProvider>,
      ));
      await act(async () => {
        await state().importManuscript(makeFile('book.md', [65]));
        state().setTextDraft('1:0', 'Pending text');
      });
      const drafts = state().textDrafts;
      act(() => button('btn-quit-native').click());
      expect(document.querySelector('[data-testid="quit-confirm-dialog"] [role="note"]')).not.toBeNull();
      const confirm = button('confirm-quit-native');
      const dismiss = document.querySelector<HTMLButtonElement>('[data-q-dialog-dismiss]')!;
      await vi.waitFor(() => expect(document.activeElement).toBe(dismiss));
      const layer = () => window.history.state?.__quireBackLayer;
      const first = layer();
      expect(first).toBeDefined();
      act(() => { confirm.focus(); confirm.click(); confirm.click(); });
      expect(confirm.getAttribute('aria-busy')).toBe('true');
      expect(dismiss.disabled).toBe(true);
      act(() => { dismiss.click(); window.history.back(); });
      await vi.waitFor(() => expect(layer()).toBeGreaterThan(first));
      expect(document.activeElement).toBe(confirm);
      expect(shutdownServer).toHaveBeenCalledOnce();
      expect(guarded()).toBe(true);
      await act(async () => { refuse(new Error('Refused')); });
      expect(state().serverStopped).toBe(false);
      expect(state().textDrafts).toEqual(drafts);
      expect(guarded()).toBe(true);
      expect(dismiss.disabled).toBe(false);
      expect(document.activeElement).toBe(confirm);
      await act(async () => { confirm.click(); });
      await vi.waitFor(() => expect(layer()).toBeUndefined());
      expect(shutdownServer).toHaveBeenCalledTimes(2);
      expect(state().serverStopped).toBe(true);
      expect(guarded()).toBe(false);
      expect(client.closeProject).not.toHaveBeenCalled();
    } finally {
      act(() => root.unmount());
      host.remove();
    }
  });

  it('keeps detached drafts guarded without an open project, even after Quit', async () => {
    let expire!: (reason: string) => void;
    const client = createShelfClient({
      onSessionLost: (fn) => { expire = fn; return () => {}; },
      shutdownServer: async () => {},
    });
    client.info.capabilities.canShutdown = true;
    const handle = factory.createStudioStore({ createClient: async () => client });
    vi.spyOn(factory, 'createStudioStore').mockReturnValue(handle);
    const state = handle.store.getState;
    const root = createRoot(document.createElement('div'));
    const guarded = () => !window.dispatchEvent(new Event('beforeunload', { cancelable: true }));
    try {
      await act(async () => root.render(
        <ThemeProvider>
          <I18nProvider initialLocale="en"><StudioProvider>{null}</StudioProvider></I18nProvider>
        </ThemeProvider>,
      ));
      for (const book of ['First', 'Second']) {
        await act(async () => {
          await state().importManuscript(makeFile('book.md', [65]));
          state().setTextDraft('1:0', book);
          expire('Expired');
        });
        expect(guarded()).toBe(true);
      }
      await act(async () => { expect(await state().shutdownLocalServer()).toBe(true); });
      expect(guarded()).toBe(true);
      const drafts = state().detachedTextDrafts;
      expect(drafts.map((draft) => draft.value)).toEqual(['First', 'Second']);
      act(() => state().discardDetachedTextDraft(drafts[0].id));
      expect(guarded()).toBe(true);
      act(() => state().discardDetachedTextDraft(drafts[1].id));
      expect(guarded()).toBe(false);
    } finally {
      act(() => root.unmount());
    }
  });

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
