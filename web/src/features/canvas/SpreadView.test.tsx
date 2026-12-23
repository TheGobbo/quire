// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it } from 'vitest';
import { I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { StudioStoreContext } from '@/state/studioStore';
import { SpreadView } from './SpreadView';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

it('prompts for a chapter only while the empty preview is idle', async () => {
  const { store, dispose } = createStudioStore({ localStorage: null, sessionStorage: null });
  const host = document.body.appendChild(document.createElement('div'));
  const root = createRoot(host);
  try {
    await act(async () => root.render(
      <I18nProvider initialLocale="en">
        <StudioStoreContext.Provider value={store}>
          <SpreadView />
        </StudioStoreContext.Provider>
      </I18nProvider>,
    ));
    const prompt = 'Select a chapter on the left to preview.';
    expect(host.textContent).toContain(prompt);
    act(() => store.setState({ previewBusyLabel: 'Loading' }));
    expect(host.textContent).not.toContain(prompt);
    act(() => store.setState({ previewBusyLabel: null }));
    expect(host.textContent).toContain(prompt);
  } finally {
    act(() => root.unmount());
    dispose();
    host.remove();
  }
});
