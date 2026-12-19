// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, onTestFinished, vi } from 'vitest';
import type { SettingResetFields, VolumeSettingsView } from '@/client/types';
import { I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { createMockClient, makeFile, setInputValue } from '@/state/store/testHarness';
import { StudioStoreContext } from '@/state/studioStore';
import { SignaturesDialog } from './SignaturesDialog';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

async function mount(
  imposition: Partial<VolumeSettingsView['imposition']> = {},
  nonDefault: string[] = [],
) {
  const base = createMockClient();
  let saved: VolumeSettingsView = await base.getVolumeSettings(1);
  saved = {
    ...saved,
    imposition: { ...saved.imposition, ...imposition },
    non_default: { typography: [], imposition: nonDefault as VolumeSettingsView['non_default']['imposition'] },
  };
  // The core's reset: the named settings back at their defaults.
  const resetSettings = vi.fn(async (_volume: number, fields: SettingResetFields) => {
    const named = new Set<string>(fields.imposition ?? []);
    saved = {
      ...saved,
      state_version: saved.state_version + 1,
      imposition: {
        ...saved.imposition,
        ...(named.has('custom_signatures') && { custom_signatures: null }),
        ...(named.has('front_flyleaves') && { front_flyleaves: 0 }),
      },
      non_default: { typography: [], imposition: saved.non_default.imposition.filter((key) => !named.has(key)) },
    };
    return saved;
  });
  const { store, dispose } = createStudioStore({
    createClient: async () => createMockClient({ getVolumeSettings: vi.fn(async () => saved), resetSettings }),
    localStorage: null,
    sessionStorage: null,
    triggerDownload: vi.fn(),
  });
  await store.getState().connectClient();
  await store.getState().importManuscript(makeFile('book.md', '# Chapter\n\nText'));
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
        <SignaturesDialog />
      </StudioStoreContext.Provider>
    </I18nProvider>,
  ));
  const byId = <T extends HTMLElement = HTMLElement>(id: string) =>
    document.querySelector<T>(`[data-testid="${id}"]`);
  const shown = () => ({
    section: document.querySelector('[data-testid^="options-section-"][aria-selected="true"]')
      ?.getAttribute('data-testid'),
    view: document.querySelector('[data-testid^="signatures-view-"][aria-checked="true"]')
      ?.getAttribute('data-testid'),
  });
  const open = (selector?: string) => act(async () => {
    if (selector) store.getState().pulseSpotlight(selector, 'Setting');
    store.getState().setSignaturesDialogOpen(true);
  });
  const close = () => act(async () => store.getState().setSignaturesDialogOpen(false));
  return { store, byId, shown, open, close, resetSettings };
}

it('opens on the map, or on the section and drawing of the setting it was sent to', async () => {
  const { byId, shown, open, close } = await mount();
  await open();
  expect(shown()).toEqual({ section: 'options-section-gatherings', view: 'signatures-view-map' });
  expect(byId('sig-dialog-row-1')).not.toBeNull();
  await close();

  for (const [selector, section, view] of [
    ['[data-testid="input-sheets-per-sig"]', 'gatherings', 'folding'],
    ['[data-testid="input-page-range"]', 'gatherings', 'map'],
    ['[data-testid="sig-map-blank-placement"]', 'blanks', 'map'],
    ['[data-testid="sig-dialog-back-flyleaves"]', 'blanks', 'map'],
    // A signature row names no setting: the map shows it.
    ['[data-testid="sig-dialog-row-1"]', 'gatherings', 'map'],
  ] as const) {
    await open(selector);
    expect(shown(), selector).toEqual({ section: `options-section-${section}`, view: `signatures-view-${view}` });
    await close();
  }
});

it('resets Gatherings with its text draft and leaves Blanks & flyleaves as they are', async () => {
  const { byId, open, resetSettings, store } = await mount(
    { custom_signatures: [2, 2], front_flyleaves: 2 },
    ['custom_signatures', 'front_flyleaves'],
  );
  await open();
  const reset = () => byId<HTMLButtonElement>('signatures-reset')!;
  const off = () => reset().getAttribute('aria-disabled') === 'true' || reset().disabled;
  expect(reset().textContent).toBe('Reset Gatherings');
  expect(off()).toBe(false);
  await act(async () => setInputValue(byId<HTMLInputElement>('input-custom-signatures')!, '2, x'));
  await act(async () => reset().click());
  expect(resetSettings).toHaveBeenCalledTimes(1);
  const [, fields] = resetSettings.mock.calls[0];
  expect(fields.imposition).toContain('custom_signatures');
  expect(fields.imposition).not.toContain('front_flyleaves');
  await vi.waitFor(() => expect(byId<HTMLInputElement>('input-custom-signatures')!.value).toBe(''));
  expect(byId('input-custom-signatures')!.getAttribute('aria-invalid')).not.toBe('true');
  expect(off()).toBe(true);
  // The draft went with the reset, so Close needs no decision.
  await act(async () => byId('signatures-close')!.click());
  expect(byId('dialog-dirty-guard')).toBeNull();
  expect(store.getState().activeModal).toBeNull();
  expect(store.getState().volumeSettings?.imposition.front_flyleaves).toBe(2);
});
