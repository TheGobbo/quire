// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vitest';
import { I18nProvider } from '@/i18n';
import { createStudioStore, StudioStoreContext } from '@/state/studioStore';
import { makeEpubReport } from '@/state/store/testHarness';
import { PHONE_LAYOUT_MEDIA_QUERY } from '@/ui';
import { TutorialProvider } from './TutorialRuntime';
import { TutorialLayer } from './TutorialStrip';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

it('reserves the new strip height for the sheet before the next resize notification', async () => {
  const media = window.matchMedia.bind(window);
  const phone = vi.spyOn(window, 'matchMedia').mockImplementation((query) =>
    media(query === PHONE_LAYOUT_MEDIA_QUERY ? '(min-width: 1px)' : query),
  );
  const handle = createStudioStore({ localStorage: null, sessionStorage: null });
  const { store } = handle;
  const host = document.body.appendChild(document.createElement('div'));
  const root = createRoot(host);
  const reserved = () => document.documentElement.style.getPropertyValue('--q-guide-dock-bottom');
  try {
    store.setState({ structure: makeEpubReport(), tutorialBookOpen: true, tutorialStep: 0 });
    await act(async () => root.render(
      <I18nProvider initialLocale="en">
        <StudioStoreContext.Provider value={store}>
          <TutorialProvider><TutorialLayer /></TutorialProvider>
        </StudioStoreContext.Provider>
      </I18nProvider>,
    ));
    act(() => store.setState({ ribbonSheetOpen: true }));
    const strip = host.querySelector<HTMLElement>('[data-tutorial-strip]')!;
    const instruction = strip.textContent;
    Object.defineProperty(strip, 'offsetHeight', { get: () => strip.textContent === instruction ? 48 : 127 });
    expect(strip.offsetHeight).toBe(48);
    act(() => store.setState({ activeSpreadPage: 2 }));
    expect(strip.offsetHeight).toBe(127);
    expect(reserved()).toBe('127px');
    act(() => store.setState({ ribbonSheetOpen: false }));
    expect(reserved()).toBe('');
  } finally {
    act(() => root.unmount());
    handle.dispose();
    host.remove();
    phone.mockRestore();
  }
});
