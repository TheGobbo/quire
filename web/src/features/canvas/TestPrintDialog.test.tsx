// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, expect, it } from 'vitest';
import { I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { createMockClient, makeFile } from '@/state/store/testHarness';
import { StudioStoreContext } from '@/state/studioStore';
import { TestPrintDialog } from './TestPrintDialog';

const cleanups: (() => void)[] = [];
afterEach(() => cleanups.splice(0).forEach((clean) => clean()));

it('names a Fit page by its printed size alone', async () => {
  const client = createMockClient();
  const handle = createStudioStore({ createClient: async () => client, localStorage: null, sessionStorage: null });
  const { store } = handle;
  await store.getState().connectClient();
  await store.getState().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));
  const settings = store.getState().volumeSettings!;
  store.setState({
    volumeSettings: {
      ...settings,
      layout: { ...settings.layout, page_size: 'fit_sheet', trim_width_mm: 148.5, trim_height_mm: 210 },
    },
  });
  const host = document.body.appendChild(document.createElement('div'));
  const root = createRoot(host);
  cleanups.push(() => {
    act(() => root.unmount());
    handle.dispose();
    document.body.innerHTML = '';
  });
  await act(async () => root.render(
    <I18nProvider initialLocale="en">
      <StudioStoreContext.Provider value={store}>
        <TestPrintDialog open onOpenChange={() => undefined} visiblePages={[1]} />
      </StudioStoreContext.Provider>
    </I18nProvider>,
  ));
  const dialog = document.querySelector('[data-testid="test-print-dialog"]')!;
  expect(dialog.textContent).toContain('148.5\u00a0×\u00a0210\u00a0mm');
  expect(dialog.textContent).not.toContain('Fit');
});
