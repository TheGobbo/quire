// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { VolumeSettingsView } from '@/client/types';
import { createStudioStore } from '@/state/store/createStudioStore';
import { createMockClient, makeFile } from '@/state/store/testHarness';
import { StudioStoreContext } from '@/state/studioStore';
import { type BlurCommitField, type OptionsSectionReset, useBlurCommitField } from '@/ui';
import { useSectionReset } from './useSectionReset';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

interface Rendered {
  own: BlurCommitField;
  other: BlurCommitField;
  reset: OptionsSectionReset;
}

describe('useSectionReset and section text drafts', () => {
  afterEach(() => {
    document.body.innerHTML = '';
  });

  async function mount() {
    const client = createMockClient();
    const handle = createStudioStore({
      createClient: async () => client,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));
    const settings = store.getState().volumeSettings!;
    store.setState({
      volumeSettings: { ...settings, non_default: { typography: ['chapter_label_text'], imposition: [] } },
    });
    const saveOwn = vi.fn(async (_value: string) => true);
    const saveOther = vi.fn(async (_value: string) => true);
    // A draft edit or cancel supersedes a pending Close; the reset's own discard must not.
    const ownChanged = vi.fn();
    const rendered: { current: Rendered | null } = { current: null };
    function Harness() {
      // `own` belongs to the section being reset; `other` to another section.
      const own = useBlurCommitField('', saveOwn, 'refused', { onDraftChange: ownChanged });
      const other = useBlurCommitField('', saveOther, 'refused');
      const sectionReset = useSectionReset();
      rendered.current = { own, other, reset: sectionReset({ typography: ['chapter_label_text'] }, { drafts: [own] }) };
      return null;
    }
    const host = document.body.appendChild(document.createElement('div'));
    const root = createRoot(host);
    act(() => {
      root.render(
        <StudioStoreContext.Provider value={store}>
          <Harness />
        </StudioStoreContext.Provider>,
      );
    });
    const now = () => rendered.current!;
    act(() => {
      now().own.setDraft('Book');
      now().other.setDraft('Index');
    });
    const done = (version: number): VolumeSettingsView => ({
      ...store.getState().volumeSettings!,
      non_default: { typography: [], imposition: [] },
      state_version: version,
    });
    let mounted = true;
    const unmount = () => {
      if (mounted) act(() => root.unmount());
      mounted = false;
    };
    const dispose = () => {
      unmount();
      handle.dispose();
    };
    return { client, store, now, saveOwn, saveOther, ownChanged, done, unmount, dispose };
  }

  it('keeps every draft when the reset fails, and a held blur saves the draft only after it', async () => {
    const { client, now, saveOwn, saveOther, dispose } = await mount();
    expect(now().reset.atDefaults).toBe(false);
    vi.mocked(client.resetSettings).mockRejectedValueOnce(new Error('refused'));
    await act(async () => { await now().reset.onReset(); });
    expect(now().own.draft).toBe('Book');
    expect(now().other.draft).toBe('Index');
    expect(saveOwn).not.toHaveBeenCalled();

    let refuse!: (error: Error) => void;
    vi.mocked(client.resetSettings).mockImplementationOnce(
      () => new Promise((_, reject) => { refuse = reject; }),
    );
    let reset!: Promise<void>;
    act(() => { reset = Promise.resolve(now().reset.onReset()); });
    await vi.waitFor(() => expect(client.resetSettings).toHaveBeenCalledTimes(2));
    // A blur while the reset is out waits for it.
    let blurred!: Promise<boolean>;
    act(() => { blurred = now().own.commit(); });
    await Promise.resolve();
    expect(saveOwn).not.toHaveBeenCalled();
    await act(async () => {
      refuse(new Error('refused'));
      await reset;
      // The reset failed, so the typed text is still the user's, and the blur saves it.
      expect(await blurred).toBe(true);
    });
    expect(saveOwn).toHaveBeenCalledTimes(1);
    expect(saveOwn.mock.calls[0]?.[0]).toBe('Book');
    expect(now().other.draft).toBe('Index');
    expect(saveOther).not.toHaveBeenCalled();
    dispose();
  });

  it('drops only the section\'s own draft once core confirms the reset, and a held blur writes nothing', async () => {
    const { client, store, now, saveOwn, saveOther, ownChanged, done, dispose } = await mount();
    const changes = ownChanged.mock.calls.length;
    let confirm!: (settings: VolumeSettingsView) => void;
    vi.mocked(client.resetSettings).mockImplementationOnce(
      () => new Promise((resolve) => { confirm = resolve; }),
    );

    let reset!: Promise<void>;
    act(() => { reset = Promise.resolve(now().reset.onReset()); });
    await vi.waitFor(() => expect(client.resetSettings).toHaveBeenCalledTimes(1));
    let blurred!: Promise<boolean>;
    act(() => { blurred = now().own.commit(); });
    // Nothing is discarded while the reset is still out.
    expect(now().own.draft).toBe('Book');
    await act(async () => {
      confirm(done(store.getState().volumeSettings!.state_version + 1));
      await reset;
    });
    expect(now().own.draft).toBeNull();
    expect(now().other.draft).toBe('Index');
    await act(async () => { expect(await blurred).toBe(true); });
    expect(saveOwn).not.toHaveBeenCalled();
    expect(saveOther).not.toHaveBeenCalled();
    expect(ownChanged).toHaveBeenCalledTimes(changes);
    expect(now().reset.atDefaults).toBe(true);
    dispose();
  });

  /** Starts a reset that waits for `settle`, and a blur held behind it. */
  async function heldReset(ctx: Awaited<ReturnType<typeof mount>>) {
    let settle!: (outcome: VolumeSettingsView | Error) => void;
    vi.mocked(ctx.client.resetSettings).mockImplementationOnce(() => new Promise((resolve, reject) => {
      settle = (outcome) => (outcome instanceof Error ? reject(outcome) : resolve(outcome));
    }));
    let reset!: Promise<void>;
    act(() => { reset = Promise.resolve(ctx.now().reset.onReset()); });
    await vi.waitFor(() => expect(ctx.client.resetSettings).toHaveBeenCalledTimes(1));
    let blurred!: Promise<boolean>;
    act(() => { blurred = ctx.now().own.commit(); });
    return { settle: (outcome: VolumeSettingsView | Error) => settle(outcome), reset, blurred };
  }

  for (const outcome of ['confirmed', 'refused'] as const) {
    it(`drops the drafts when another volume opens during a ${outcome} reset, so the held blur writes nothing`, async () => {
      const ctx = await mount();
      const { store, now, saveOwn, done, dispose } = ctx;
      const { settle, reset, blurred } = await heldReset(ctx);
      act(() => store.setState({ activeVolumeId: store.getState().activeVolumeId + 1 }));
      await act(async () => {
        settle(outcome === 'confirmed' ? done(store.getState().volumeSettings!.state_version + 1) : new Error('refused'));
        await reset;
        expect(await blurred).toBe(true);
      });
      expect(now().own.draft).toBeNull();
      expect(saveOwn).not.toHaveBeenCalled();
      // Only the section's own drafts were held.
      expect(now().other.draft).toBe('Index');
      dispose();
    });
  }

  it('releases the held blur when the dialog closes during the reset', async () => {
    const ctx = await mount();
    const { store, saveOwn, done, unmount, dispose } = ctx;
    const { settle, reset, blurred } = await heldReset(ctx);
    unmount();
    await act(async () => {
      settle(done(store.getState().volumeSettings!.state_version + 1));
      await reset;
      expect(await blurred).toBe(true);
    });
    expect(saveOwn).not.toHaveBeenCalled();
    dispose();
  });

  it('keeps the drafts and takes the next reset when resetting throws', async () => {
    const { client, store, now, saveOwn, done, dispose } = await mount();
    const resetSettings = store.getState().resetSettings;
    act(() => store.setState({ resetSettings: vi.fn(async () => { throw new Error('worker lost'); }) }));
    await act(async () => {
      await expect(Promise.resolve(now().reset.onReset())).rejects.toThrow('worker lost');
    });
    expect(now().own.draft).toBe('Book');
    expect(saveOwn).not.toHaveBeenCalled();
    act(() => store.setState({ resetSettings }));
    vi.mocked(client.resetSettings).mockResolvedValueOnce(done(store.getState().volumeSettings!.state_version + 1));
    await act(async () => { await now().reset.onReset(); });
    expect(client.resetSettings).toHaveBeenCalledTimes(1);
    expect(now().own.draft).toBeNull();
    dispose();
  });
});
