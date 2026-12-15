// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { type QuireClient, QuireError } from '@/client/types';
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

  it.each(['fonts', 'ornaments', 'initials'] as const)(
    'waits for the new %s listing before accepting a removal, even after reopening',
    async (category) => {
      let finish!: () => void;
      const pending = new Promise<void>((resolve) => { finish = resolve; });
      const listed = {
        ...library('before'), initials: ['A'], fonts: ['Serif.ttf'], loaded_font_families: ['Serif'],
        font_families: { 'Serif.ttf': ['Serif'] },
      };
      const client = createMockClient({
        removeFonts: vi.fn(), removeLocalAsset: vi.fn(),
        listLocalAssets: async () => {
          await pending;
          return { ...listed, library_revision: 'after' };
        },
      });
      const { store, close } = mount(client);
      try {
        act(() => store.setState({ client, localAssets: listed }));
        let write!: Promise<unknown>;
        act(() => {
          const state = store.getState();
          write = category === 'fonts' ? state.registerUserFont(makeFile('Serif.ttf', [1])) :
            state.registerCraftAsset(category, category === 'ornaments' ? 'rose' : 'A', makeFile('art.png', [1]));
        });
        act(() => store.getState().setAssetsOpen(false));
        act(() => store.getState().setAssetsOpen(true));
        const disabled = () => ({
          fonts: buttonDisabled('remove-font-Serif'),
          ornaments: buttonDisabled('remove-ornament-rose'),
          initials: document.querySelector('[aria-label="Remove initial A"]')?.getAttribute('aria-disabled') === 'true',
        });
        expect(disabled()).toEqual({ fonts: false, ornaments: false, initials: false, [category]: true });
        await act(async () => { finish(); await write; });
        expect(store.getState().localAssets?.library_revision).toBe('after');
        expect(disabled()).toEqual({ fonts: false, ornaments: false, initials: false });
      } finally {
        finish();
        close();
      }
    },
  );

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

  it.each([
    'conflict', 'lost reply', 'late edit', 'stale unlink', 'unconfirmed unlink',
    'retry', 'cancel retry', 'edited before retry',
  ])(
    'only unlinks the reviewed font from affected books after a confirmed deletion (%s)',
    async (scenario) => {
      const family = 'Serif';
      const files = scenario === 'conflict' ? ['Regular.ttf'] : ['Italic.ttf', 'Regular.ttf'];
      const fonts = {
        ...library('reviewed'), fonts: files, loaded_font_families: [family],
        font_families: Object.fromEntries(files.map((file) => [file, [family]])),
      };
      let version = 1;
      let firstAttempt = true;
      const report = makeEpubReport();
      const book = () => ({
        ...report, state_version: version,
        volumes: [1, 2, 3].map((volume_id) => ({ ...report.volumes[0], volume_id })),
      });
      const settings = makeTestVolumeSettings();
      const volume = (volume_id: number) => ({
        ...settings, volume_id, state_version: version,
        layout: {
          ...settings.layout,
          font_family: volume_id === 2 ? family : 'Elsewhere',
          chapter_heading_font: volume_id === 3 ? family : null,
        },
      });
      const client = createMockClient({
        getVolumeSettings: async (id) => volume(id),
        inspectStructure: async () => book(),
        listLocalAssets: async () => library('fresh'),
        removeLocalAsset: vi.fn(async () => ({ changed: true })),
        removeFonts: vi.fn(async () => {
          if (scenario === 'conflict') throw new QuireError('conflict', 'font_library_changed');
          version = 4;
          if (scenario === 'lost reply') throw new QuireError('lost', 'network_error');
          if (scenario === 'late edit') version++;
          return { changed: true, state_version: 4 };
        }),
        setTypography: vi.fn(async (id: number) => {
          if (id === 3 && firstAttempt) {
            firstAttempt = false;
            if (scenario === 'stale unlink' || scenario === 'unconfirmed unlink') {
              version++;
              throw new QuireError('edit conflict', scenario === 'stale unlink' ? 'stale_preview' : 'network_error');
            }
            throw new QuireError('refused', 'invalid_input');
          }
          version++;
          return volume(id);
        }),
      });
      const { store, close } = mount(client);
      const confirm = () => byTestId('confirm-remove-inuse-asset');
      try {
        act(() => store.setState({
          client, localAssets: fonts, structure: book(), capabilities: report.capabilities, volumeSettings: volume(1),
        }));
        await act(async () => { byTestId('remove-font-Serif')!.click(); });
        expect(byTestId('assets-remove-inuse-confirm')?.textContent).toContain('Body font');
        act(() => store.setState({ localAssets: library('peer') }));
        await act(async () => { confirm()!.click(); });
        expect(client.removeFonts).toHaveBeenCalledExactlyOnceWith(files, 'reviewed', 1);
        expect(client.removeLocalAsset).not.toHaveBeenCalled();
        const notices = () => store.getState().toasts;
        expect(notices().some((notice) => notice.tone === 'neutral')).toBe(false);
        if (scenario === 'conflict' || scenario === 'lost reply') {
          expect(client.setTypography).not.toHaveBeenCalled();
          expect(confirm()).toBeNull();
          expect(notices().at(-1)?.tone).toBe('danger');
          return;
        }
        if (scenario === 'late edit' || scenario === 'stale unlink' || scenario === 'unconfirmed unlink') {
          expect(client.setTypography).toHaveBeenCalledTimes(scenario === 'late edit' ? 0 : 2);
          expect(confirm()).toBeNull();
          expect(notices()).toHaveLength(1);
          expect(notices()[0].message).toContain('removed from the library');
          expect(notices()[0].message).toContain('settings');
          return;
        }
        expect(client.setTypography).toHaveBeenNthCalledWith(
          1, 2, { font_family: 'Liberation Serif' }, { expectedStateVersion: 4 },
        );
        expect(client.setTypography).toHaveBeenNthCalledWith(
          2, 3, { chapter_heading_font: null }, { expectedStateVersion: 5 },
        );
        expect(confirm()?.textContent).toContain('Retry unlinking');
        if (scenario === 'edited before retry') {
          version++;
          act(() => store.setState({ structure: book() }));
        }
        act(() => store.setState({ localAssets: { ...fonts, library_revision: 'reused' } }));
        await act(async () => {
          if (scenario === 'cancel retry') {
            const dialog = byTestId('assets-remove-inuse-confirm')!;
            Array.from(dialog.querySelectorAll('button')).find((b) => b.textContent === 'Cancel')!.click();
          } else confirm()!.click();
        });
        expect(confirm()).toBeNull();
        expect(client.removeFonts).toHaveBeenCalledTimes(1);
        expect(client.setTypography).toHaveBeenCalledTimes(scenario === 'retry' ? 3 : 2);
        expect(notices().some((notice) => notice.tone === 'neutral')).toBe(scenario === 'retry');
        expect(client.setTypography).toHaveBeenLastCalledWith(
          3, { chapter_heading_font: null }, { expectedStateVersion: 5 },
        );
      } finally {
        close();
      }
    },
  );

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
        expect(removeLocalAssets).toHaveBeenCalledWith('ornaments', ['rose'], 'rose', {
          libraryRevision: 'reviewed', guard: expect.objectContaining({ expectedStateVersion: 0 }), deferSuccess: true,
        });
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
            { scene_break_asset: null }, true,
            { volumeId, guard: expect.objectContaining({ expectedStateVersion: 0 }) },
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
