// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { QuireClient } from '@/client/types';
import { I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { makeTestVolumeSettings } from '@/state/store/testFixtures';
import { createMockClient, makeEpubReport, makeFile, setInputValue } from '@/state/store/testHarness';
import { StudioStoreContext } from '@/state/studioStore';
import { AssetsDialog } from './AssetsDialog';

const UPLOADS = [
  ['assets-upload-font', 'assets-font-file'],
  ['assets-upload-craft', 'assets-ornament-file'],
  ['assets-upload-initial', 'assets-initial-file'],
  ['assets-bulk-upload-initials', 'assets-initials-bulk-file'],
] as const;

// React only flushes act() updates where the environment says it supports them.
(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const byTestId = <T extends HTMLElement>(id: string) =>
  document.querySelector<T>(`[data-testid="${id}"]`);
/** A QButton stays focusable while disabled, so it says so with aria-disabled. */
const buttonDisabled = (id: string) => byTestId(id)?.getAttribute('aria-disabled') === 'true';

describe('AssetsDialog uploads', () => {
  const mount = (client: QuireClient) => {
    const handle = createStudioStore({
      createClient: async () => client,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });

    const { store } = handle;
    const container = document.createElement('div');
    document.body.appendChild(container);
    const root = createRoot(container);
    act(() => {
      store.getState().setAssetsOpen(true);
      root.render(
        <I18nProvider initialLocale="en">
          <StudioStoreContext.Provider value={store}>
            <AssetsDialog />
          </StudioStoreContext.Provider>
        </I18nProvider>,
      );
    });

    const close = () => {
      act(() => root.unmount());
      handle.dispose();
    };
    return { store, close };
  };

  afterEach(() => {
    document.body.innerHTML = '';
  });

  it('keeps every upload disabled until the engine is ready, then takes the files', async () => {
    const registerCraftAsset = vi.fn(async () => ({ project_changed: false }));
    const client = createMockClient({
      registerCraftAsset,
      identifyInitials: async () => ({ 'A.png': 'A', 'dropcap_B.png': 'B' }),
    });
    const { store, close } = mount(client);

    // The empty shell can open Assets while the engine is still starting: nothing accepts a file.
    expect(store.getState().client).toBeNull();
    for (const [button, input] of UPLOADS) {
      expect(buttonDisabled(button), button).toBe(true);
      expect(byTestId<HTMLInputElement>(input)?.disabled, input).toBe(true);
    }

    await act(async () => {
      await store.getState().connectClient();
    });
    for (const [button, input] of UPLOADS) {
      expect(buttonDisabled(button), button).toBe(false);
      expect(byTestId<HTMLInputElement>(input)?.disabled, input).toBe(false);
    }

    const bulk = byTestId<HTMLInputElement>('assets-initials-bulk-file')!;
    const files = [makeFile('A.png', [0x89, 0x50]), makeFile('dropcap_B.png', [0x89, 0x50])];
    Object.defineProperty(bulk, 'files', { value: files, configurable: true });
    await act(async () => {
      bulk.dispatchEvent(new Event('change', { bubbles: true }));
      await Promise.resolve();
    });
    await vi.waitFor(() => expect(registerCraftAsset).toHaveBeenCalledTimes(2));
    close();
  });

  it.each([
    { edits: [], expected: '' },
    { edits: ['next'], expected: 'next' },
    { edits: ['next', 'rose'], expected: 'rose' },
  ])('clears only the submitted ornament name after $edits', async ({ edits, expected }) => {
    let finish!: () => void;
    const pending = new Promise<void>((resolve) => { finish = resolve; });
    const registerCraftAsset = vi.fn(async () => {
      await pending;
      return { project_changed: false };
    });
    const { store, close } = mount(createMockClient({ registerCraftAsset }));
    try {
      await act(async () => { await store.getState().connectClient(); });
      const name = byTestId<HTMLInputElement>('assets-craft-id')!;
      const input = byTestId<HTMLInputElement>('assets-ornament-file')!;
      act(() => setInputValue(name, 'rose'));
      Object.defineProperty(input, 'files', { value: [makeFile('art.png', [1])] });
      await act(async () => { input.dispatchEvent(new Event('change', { bubbles: true })); });
      expect(registerCraftAsset).toHaveBeenCalledTimes(1);
      for (const edit of edits) act(() => setInputValue(name, edit));
      await act(async () => { finish(); });
      expect(name.value).toBe(expected);
    } finally {
      close();
    }
  });

  const library = (library_revision: string) => ({
    library_revision, ornaments: ['rose'], initials: [], pages: [], fonts: [], loaded_font_families: [],
  });

  it('keeps the reviewed library version while an overwrite waits for confirmation', async () => {
    const registerCraftAsset = vi.fn(async () => ({ project_changed: false }));
    const client = createMockClient({ registerCraftAsset });
    const { store, close } = mount(client);
    try {
      act(() => store.setState({ client, localAssets: library('reviewed') }));
      const name = byTestId<HTMLInputElement>('assets-craft-id')!;
      const input = byTestId<HTMLInputElement>('assets-ornament-file')!;
      act(() => setInputValue(name, 'rose'));
      Object.defineProperty(input, 'files', { value: [makeFile('rose.png', [1])] });
      await act(async () => { input.dispatchEvent(new Event('change', { bubbles: true })); });
      expect(registerCraftAsset).not.toHaveBeenCalled();
      act(() => store.setState({ localAssets: library('peer') }));
      await act(async () => { byTestId('confirm-assets-overwrite')!.click(); });
      expect(registerCraftAsset).toHaveBeenCalledWith(
        'ornaments', 'rose', 'rose.png', new Uint8Array([1]), true, 'reviewed',
      );
    } finally {
      close();
    }
  });

  it.each(['stale removal', 'project switch', 'volume switch', 'edited before retry', 'unlink retry'])(
    'unlinks only the confirmed books after a guarded removal (%s)',
    async (scenario) => {
      const report = makeEpubReport();
      const settings = makeTestVolumeSettings();
      const volume = (volume_id: number) => ({
        ...settings, volume_id, layout: { ...settings.layout, scene_break_asset: 'rose' },
      });
      const client = createMockClient({
        getVolumeSettings: async (id) => volume(id),
        removeLocalAsset: async () => ({ changed: true }),
      });
      let resolve!: (removed: boolean) => void;
      const removal = new Promise<boolean>((done) => { resolve = done; });
      const removeLocalAssets = vi.fn(() => removal);
      const updateTypography = vi.fn(async () => true).mockResolvedValueOnce(true).mockResolvedValueOnce(false);
      const { store, close } = mount(client);
      try {
        act(() => store.setState({
          client, removeLocalAssets, updateTypography, localAssets: library('reviewed'),
          structure: {
            ...report, volumes: [1, 2].map((volume_id) => ({ ...report.volumes[0], volume_id })),
          },
          volumeSettings: volume(1),
        }));
        const confirm = () => byTestId('confirm-remove-inuse-asset')!;
        await act(async () => { byTestId('remove-ornament-rose')!.click(); });
        act(() => store.setState({ localAssets: library('peer') }));
        await act(async () => { confirm().click(); });
        expect(removeLocalAssets).toHaveBeenCalledWith('ornaments', ['rose'], 'rose', 'reviewed');
        expect(updateTypography).not.toHaveBeenCalled();
        if (scenario === 'project switch') {
          act(() => store.setState((s) => ({ projectGen: s.projectGen + 1 })));
        }
        if (scenario === 'volume switch') {
          act(() => store.setState({ activeVolumeId: 2 }));
        }
        await act(async () => { resolve(scenario !== 'stale removal'); });
        if (scenario === 'edited before retry') {
          act(() => store.setState({ structure: { ...report, state_version: report.state_version + 1 } }));
          await act(async () => { confirm().click(); });
          expect(updateTypography).toHaveBeenCalledTimes(2);
          expect(confirm()).toBeNull();
        } else if (scenario === 'unlink retry') {
          expect(confirm().textContent).toContain('Retry unlinking');
          act(() => store.setState({ localAssets: library('reused') }));
          await act(async () => { confirm().click(); });
          expect(updateTypography.mock.calls).toEqual([1, 2, 2].map((volumeId) => [
            { scene_break_asset: null }, true, { volumeId },
          ]));
          expect(confirm()).toBeNull();
        } else {
          expect(updateTypography).not.toHaveBeenCalled();
        }
        expect(removeLocalAssets).toHaveBeenCalledTimes(1);
      } finally {
        close();
      }
    },
  );
});
