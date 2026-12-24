// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, describe, expect, it, onTestFinished, vi } from 'vitest';
import { TopBarEnd } from '@/components/TopBar';
import { I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { createMockClient, makeEpubReport, makeFile } from '@/state/store/testHarness';
import { StudioLifecycle, StudioStoreContext, useStudioShallow } from '@/state/studioStore';
import { ThemeProvider } from '@/theme/ThemeProvider';
import { QToastStack } from '@/ui';
import { registerStudioCache, resetStudioUpdateForTests } from './studioCache';
import {
  AUTO_CHECK_UPDATES_KEY,
  checkNativeUpdateIfDue,
  LAST_UPDATE_CHECK_KEY,
  readAutoCheckUpdates,
  UPDATE_CHECK_INTERVAL_MS,
  writeAutoCheckUpdates,
  type UpdateStorage,
} from './updateCheck';
import { DEFAULT_RELEASE_MANIFEST_URL, type ReleaseManifest } from './version';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

function memoryStorage(): UpdateStorage & { data: Map<string, string> } {
  const data = new Map<string, string>();
  return {
    data,
    getItem: (k) => data.get(k) ?? null,
    setItem: (k, v) => void data.set(k, v),
    removeItem: (k) => void data.delete(k),
  };
}

function throwingStorage(): UpdateStorage {
  return {
    getItem: () => {
      throw new Error('SecurityError');
    },
    setItem: () => {
      throw new Error('QuotaExceededError');
    },
    removeItem: () => {
      throw new Error('SecurityError');
    },
  };
}

function readOnlyStorage(): UpdateStorage {
  return {
    getItem: () => null,
    setItem: () => {
      // Silently drops writes.
    },
    removeItem: () => {},
  };
}

function LiveToastStack() {
  const { toasts, dismissToast, setToastsPaused } = useStudioShallow((s) => ({
    toasts: s.toasts,
    dismissToast: s.dismissToast,
    setToastsPaused: s.setToastsPaused,
  }));
  return (
    <QToastStack
      toasts={toasts}
      onDismiss={dismissToast}
      onPauseChange={setToastsPaused}
    />
  );
}

describe('updateCheck (Local Native quiet daily check)', () => {
  afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
    resetStudioUpdateForTests();
  });

  it('persists autoCheckUpdates defaulting to true on writable storage and respects opt-out', () => {
    const storage = memoryStorage();
    expect(readAutoCheckUpdates(storage)).toBe(true);
    expect(writeAutoCheckUpdates(storage, false)).toBe(true);
    expect(storage.data.get(AUTO_CHECK_UPDATES_KEY)).toBe('0');
    expect(readAutoCheckUpdates(storage)).toBe(false);
    expect(writeAutoCheckUpdates(storage, true)).toBe(true);
    expect(storage.data.get(AUTO_CHECK_UPDATES_KEY)).toBe('1');
    expect(readAutoCheckUpdates(storage)).toBe(true);
  });

  it('fails closed when preference or throttle storage is missing, throwing, or read-only', async () => {
    const fetchManifest = vi.fn<() => Promise<ReleaseManifest>>();
    for (const badStorage of [null, throwingStorage(), readOnlyStorage()]) {
      expect(readAutoCheckUpdates(badStorage)).toBe(false);
      expect(writeAutoCheckUpdates(badStorage, false)).toBe(false);
      expect(
        await checkNativeUpdateIfDue({
          isNative: true,
          currentVersion: '2026.12.20',
          autoCheckEnabled: true,
          storage: badStorage,
          fetchManifest,
          ignoreAutomationGuard: true,
        }),
      ).toEqual({ status: 'skipped', reason: 'storage_unavailable' });
    }
    expect(fetchManifest).not.toHaveBeenCalled();

    // Store setAutoCheckUpdates returns false, reverts state, and warns when storage fails.
    const handle = createStudioStore({
      createClient: async () => createMockClient(),
      localStorage: throwingStorage(),
      sessionStorage: null,
    });
    onTestFinished(() => handle.dispose());
    expect(handle.store.getState().autoCheckUpdates).toBe(false);
    expect(handle.store.getState().setAutoCheckUpdates(true)).toBe(false);
    expect(handle.store.getState().autoCheckUpdates).toBe(false);
    expect(handle.store.getState().toasts.some((toast) => toast.tone === 'warn')).toBe(true);
  });

  it('skips network fetch when opted out, non-native, or under automation guard', async () => {
    const storage = memoryStorage();
    const fetchManifest = vi.fn<() => Promise<ReleaseManifest>>();

    expect(
      await checkNativeUpdateIfDue({
        isNative: true,
        currentVersion: '2026.12.20',
        autoCheckEnabled: false,
        storage,
        fetchManifest,
        ignoreAutomationGuard: true,
      }),
    ).toEqual({ status: 'skipped', reason: 'disabled' });

    expect(
      await checkNativeUpdateIfDue({
        isNative: false,
        currentVersion: '2026.12.20',
        autoCheckEnabled: true,
        storage,
        fetchManifest,
        ignoreAutomationGuard: true,
      }),
    ).toEqual({ status: 'skipped', reason: 'disabled' });

    const originalWebdriver = Object.getOwnPropertyDescriptor(navigator, 'webdriver');
    Object.defineProperty(navigator, 'webdriver', { value: true, configurable: true });
    try {
      expect(
        await checkNativeUpdateIfDue({
          isNative: true,
          currentVersion: '2026.12.20',
          autoCheckEnabled: true,
          storage,
          fetchManifest,
        }),
      ).toEqual({ status: 'skipped', reason: 'automated' });
    } finally {
      if (originalWebdriver) Object.defineProperty(navigator, 'webdriver', originalWebdriver);
      else delete (navigator as { webdriver?: boolean }).webdriver;
    }

    expect(fetchManifest).not.toHaveBeenCalled();
  });

  it('throttles checks to at most once every 24 hours', async () => {
    const storage = memoryStorage();
    const manifest: ReleaseManifest = { version: '2026.12.25' };
    const fetchManifest = vi.fn(async () => manifest);
    const t0 = 1_700_000_000_000;

    const first = await checkNativeUpdateIfDue({
      isNative: true,
      currentVersion: '2026.12.20',
      autoCheckEnabled: true,
      storage,
      now: () => t0,
      fetchManifest,
      ignoreAutomationGuard: true,
    });
    expect(first).toEqual({ status: 'available', manifest });
    expect(storage.data.get(LAST_UPDATE_CHECK_KEY)).toBe(String(t0));
    expect(fetchManifest).toHaveBeenCalledTimes(1);

    const withinDay = await checkNativeUpdateIfDue({
      isNative: true,
      currentVersion: '2026.12.20',
      autoCheckEnabled: true,
      storage,
      now: () => t0 + UPDATE_CHECK_INTERVAL_MS - 1,
      fetchManifest,
      ignoreAutomationGuard: true,
    });
    expect(withinDay).toEqual({ status: 'skipped', reason: 'throttled' });
    expect(fetchManifest).toHaveBeenCalledTimes(1);

    const nextDay = await checkNativeUpdateIfDue({
      isNative: true,
      currentVersion: '2026.12.20',
      autoCheckEnabled: true,
      storage,
      now: () => t0 + UPDATE_CHECK_INTERVAL_MS,
      fetchManifest,
      ignoreAutomationGuard: true,
    });
    expect(nextDay).toEqual({ status: 'available', manifest });
    expect(fetchManifest).toHaveBeenCalledTimes(2);
  });

  it('fails completely silently when offline or when manifest fetch rejects', async () => {
    const storage = memoryStorage();
    const errorSpy = vi.spyOn(console, 'error').mockImplementation(() => {});
    const warnSpy = vi.spyOn(console, 'warn').mockImplementation(() => {});
    const fetchManifest = vi.fn(async () => {
      throw new Error('Failed to fetch');
    });

    const outcome = await checkNativeUpdateIfDue({
      isNative: true,
      currentVersion: '2026.12.20',
      autoCheckEnabled: true,
      storage,
      now: () => 1_700_000_000_000,
      fetchManifest,
      ignoreAutomationGuard: true,
    });
    expect(outcome).toEqual({ status: 'error' });
    expect(errorSpy).not.toHaveBeenCalled();
    expect(warnSpy).not.toHaveBeenCalled();
  });

  it('keeps persistent notices through timer expiry, pause and timed overflow', () => {
    vi.useFakeTimers();
    const handle = createStudioStore({ localStorage: null, sessionStorage: null });
    const state = handle.store.getState;
    const messages = () => state().toasts.map((item) => item.message);
    try {
      const onDismiss = vi.fn();
      const before = vi.getTimerCount();
      const id = state().pushToast('neutral', 'Update', undefined, { persistent: true, onDismiss });
      expect(vi.getTimerCount()).toBe(before);
      state().setToastsPaused(true);
      for (const message of ['Saved', 'Compiled', 'Imposed']) state().pushToast('ok', message);
      expect(messages()).toEqual(['Update', 'Compiled', 'Imposed']);
      state().setToastsPaused(false);
      vi.advanceTimersByTime(60_000);
      expect(messages()).toEqual(['Update']);
      expect(onDismiss).not.toHaveBeenCalled();
      state().dismissToast(id);
      expect(onDismiss).toHaveBeenCalledOnce();
      expect(messages()).toEqual([]);
      for (const message of ['A', 'B', 'C', 'D']) {
        state().pushToast('neutral', message, undefined, { persistent: true });
      }
      expect(messages()).toEqual(['B', 'C', 'D']);
    } finally {
      handle.dispose();
      vi.useRealTimers();
    }
  });

  it('invokes toast onDismiss only on explicit user dismissal and persists autoCheckUpdates in store', () => {
    const storage = memoryStorage();
    const handle = createStudioStore({
      createClient: async () => createMockClient(),
      localStorage: storage,
      sessionStorage: null,
    });
    onTestFinished(() => handle.dispose());

    expect(handle.store.getState().autoCheckUpdates).toBe(true);
    expect(handle.store.getState().setAutoCheckUpdates(false)).toBe(true);
    expect(handle.store.getState().autoCheckUpdates).toBe(false);
    expect(storage.data.get(AUTO_CHECK_UPDATES_KEY)).toBe('0');

    const onDismiss = vi.fn();
    handle.store.getState().pushToast('neutral', 'Quire 2026.12.25 is available', undefined, { onDismiss });
    const toastId = handle.store.getState().toasts[0]!.id;
    handle.store.getState().dismissToast(toastId);
    expect(onDismiss).toHaveBeenCalledTimes(1);
    expect(handle.store.getState().toasts).toHaveLength(0);
  });

  it.each(['close', 'download'])('offers the same native update next day after %s', async (action) => {
    const originalWebdriver = Object.getOwnPropertyDescriptor(navigator, 'webdriver');
    Object.defineProperty(navigator, 'webdriver', { value: false, configurable: true });
    onTestFinished(() => {
      if (originalWebdriver) Object.defineProperty(navigator, 'webdriver', originalWebdriver);
      else delete (navigator as { webdriver?: boolean }).webdriver;
    });
    const storage = memoryStorage();
    const fetchMock = vi.fn(async () =>
      new Response(JSON.stringify({ version: '2026.12.25', notes: 'Release notes' }), {
        status: 200,
        headers: { 'Content-Type': 'application/json' },
      }),
    );
    vi.stubGlobal('fetch', fetchMock);

    const client = createMockClient({
      info: {
        mode: 'local_native',
        version: '2026.12.20',
        capabilities: {
          bookshelf: true,
          localAssets: true,
          localMcp: true,
          customThemeCss: true,
          canShutdown: true,
          draftRecovery: false,
        },
      },
    });
    const handle = createStudioStore({
      createClient: async () => client,
      localStorage: storage,
      sessionStorage: null,
    });
    const host = document.body.appendChild(document.createElement('div'));
    const root = createRoot(host);
    onTestFinished(() => {
      act(() => root.unmount());
      handle.dispose();
      host.remove();
    });

    await act(async () => {
      root.render(
        <ThemeProvider>
          <I18nProvider initialLocale="en">
            <StudioStoreContext.Provider value={handle.store}>
              <StudioLifecycle handle={handle} />
              <TopBarEnd />
              <LiveToastStack />
            </StudioStoreContext.Provider>
          </I18nProvider>
        </ThemeProvider>,
      );
    });

    await vi.waitFor(() => {
      expect(fetchMock).toHaveBeenCalledWith(DEFAULT_RELEASE_MANIFEST_URL, expect.anything());
      expect(host.querySelector('[data-testid="settings-update-dot"]')).not.toBeNull();
      expect(document.body.querySelector('[data-testid="toast-neutral"]')?.textContent).toContain(
        'Quire 2026.12.25 is available',
      );
    });

    expect(handle.store.getState().toasts.at(-1)?.persistent).toBe(true);
    const selector = action === 'close'
      ? '[data-testid="toast-neutral"] button[aria-label="Dismiss notification"]'
      : '[data-testid="toast-action-neutral"]';
    await act(async () => { document.body.querySelector<HTMLButtonElement>(selector)!.click(); });
    expect(handle.store.getState().toasts).toHaveLength(0);
    expect(handle.store.getState().route).toBe(action === 'download' ? 'download' : 'studio');

    const checked = Number(storage.getItem(LAST_UPDATE_CHECK_KEY));
    const again = (elapsed: number) => checkNativeUpdateIfDue({
      storage, isNative: true, autoCheckEnabled: true, currentVersion: client.info.version,
      now: () => checked + elapsed,
    });
    expect(await again(UPDATE_CHECK_INTERVAL_MS - 1)).toMatchObject({ reason: 'throttled' });
    expect(await again(UPDATE_CHECK_INTERVAL_MS)).toMatchObject({
      status: 'available', manifest: { version: '2026.12.25' },
    });
  });

  it('renders the subtle accent dot on the TopBar Settings button only when a newer native release is available', async () => {
    const client = createMockClient({
      info: {
        mode: 'local_native',
        version: '2026.12.20',
        capabilities: {
          bookshelf: true,
          localAssets: true,
          localMcp: true,
          customThemeCss: true,
          canShutdown: true,
          draftRecovery: false,
        },
      },
    });
    const handle = createStudioStore({
      createClient: async () => client,
      localStorage: null,
      sessionStorage: null,
    });
    await handle.store.getState().connectClient();
    const host = document.body.appendChild(document.createElement('div'));
    const root = createRoot(host);
    onTestFinished(() => {
      act(() => root.unmount());
      handle.dispose();
      host.remove();
    });

    await act(async () => {
      root.render(
        <ThemeProvider>
          <I18nProvider initialLocale="en">
            <StudioStoreContext.Provider value={handle.store}>
              <TopBarEnd />
            </StudioStoreContext.Provider>
          </I18nProvider>
        </ThemeProvider>,
      );
    });

    expect(host.querySelector('[data-testid="settings-update-dot"]')).toBeNull();

    await act(async () => {
      handle.store.getState().setLatestRelease({ version: '2026.12.20' });
    });
    expect(host.querySelector('[data-testid="settings-update-dot"]')).toBeNull();

    await act(async () => {
      handle.store.getState().setLatestRelease({ version: '2026.12.25' });
    });
    expect(host.querySelector('[data-testid="settings-update-dot"]')).not.toBeNull();
    expect(host.querySelector('[data-testid="btn-settings"]')?.getAttribute('aria-label')).toContain('2026.12.25');

    // Never shows the dot in Browser Mode.
    await act(async () => {
      handle.store.setState({
        runtime: { ...handle.store.getState().runtime!, mode: 'browser_wasm' },
      });
    });
    expect(host.querySelector('[data-testid="settings-update-dot"]')).toBeNull();
  });

  it('guards PWA reload through the real QToastStack across drafts, failed flushes, multi-tab deferral, and mid-activation edits', async () => {
    let otherTabsOpen = false;
    const waiting = Object.assign(new EventTarget(), {
      state: 'installed',
      postMessage: vi.fn((_msg: unknown, transfer?: Transferable[]) => {
        const port = transfer?.[0] as MessagePort | undefined;
        if (otherTabsOpen) {
          port?.postMessage({ status: 'deferred', reason: 'other_tabs' });
        } else {
          port?.postMessage({ status: 'activating' });
        }
      }),
    });
    const controller = { postMessage: vi.fn() };
    const registration = Object.assign(new EventTarget(), {
      waiting: waiting as unknown as ServiceWorker,
      installing: null,
      update: vi.fn(),
    });
    const workers = Object.assign(new EventTarget(), {
      controller: controller as unknown as ServiceWorker,
      register: vi.fn(async () => registration),
    });
    const reload = vi.fn();

    await registerStudioCache(workers as unknown as ServiceWorkerContainer, undefined, { reload });

    let saveBlocked = false;
    let releaseArchive!: () => void;
    let holdArchive = false;
    const client = createMockClient({
      info: {
        mode: 'browser_wasm',
        version: '2026.12.20',
        capabilities: {
          bookshelf: false,
          localAssets: false,
          localMcp: false,
          customThemeCss: false,
          canShutdown: false,
          draftRecovery: true,
        },
      },
      inspectStructure: vi.fn(async () => makeEpubReport()),
      importManuscript: vi.fn(async () => makeEpubReport()),
      exportProjectArchive: vi.fn(async () => {
        if (holdArchive) {
          holdArchive = false;
          await new Promise<void>((resolve) => {
            releaseArchive = resolve;
          });
        }
        return new Uint8Array([0x50, 0x4b, 0x03, 0x04]);
      }),
    });
    let activeDocId: string | null = 'doc-1';
    const browserDraftStore = {
      list: vi.fn(async () => []),
      load: vi.fn(async () => null),
      save: vi.fn(async (id: string, title: string, bytes: Uint8Array) =>
        saveBlocked
          ? ({ kind: 'full', maxEntries: 5 } as const)
          : ({
              kind: 'saved',
              entry: {
                id,
                title,
                savedAtUnix: 1_700_000_000,
                sizeBytes: bytes.byteLength,
                sourceKind: 'epub' as const,
                bookKey: id,
                checkpoints: [],
              },
            } as const),
      ),
      remove: vi.fn(async () => true),
      getActiveDocId: () => activeDocId,
      startNewDoc: vi.fn(async () => {
        activeDocId = 'doc-1';
        return activeDocId;
      }),
      bindExistingDoc: vi.fn(async (id: string) => {
        activeDocId = id;
        return true;
      }),
      releaseActiveDoc: vi.fn(),
      onActiveDocRotated: vi.fn(() => () => {}),
      dispose: vi.fn(),
    };

    const handle = createStudioStore({
      createClient: async () => client,
      browserDraftStore: browserDraftStore as never,
      localStorage: null,
      sessionStorage: null,
    });
    const host = document.body.appendChild(document.createElement('div'));
    const root = createRoot(host);
    onTestFinished(() => {
      act(() => root.unmount());
      handle.dispose();
      host.remove();
    });

    await act(async () => {
      root.render(
        <I18nProvider initialLocale="en">
          <StudioStoreContext.Provider value={handle.store}>
            <StudioLifecycle handle={handle} />
            <LiveToastStack />
          </StudioStoreContext.Provider>
        </I18nProvider>,
      );
    });

    await vi.waitFor(() => {
      expect(handle.store.getState().ready).toBe(true);
      expect(document.body.querySelector('[data-testid="toast-action-neutral"]')?.textContent).toBe('Reload');
    });

    expect(handle.store.getState().toasts.at(-1)?.persistent).toBe(true);
    // Never auto-reloads on its own.
    expect(waiting.postMessage).not.toHaveBeenCalled();
    expect(reload).not.toHaveBeenCalled();

    // 1) Open a book and simulate a delayed flush that fails (storage full): Reload refuses without
    // activating SW, shows distinct save warning (NOT draft warning), and keeps a Reload retry button.
    await act(async () => {
      await handle.store.getState().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));
      handle.store.setState({ browserSave: 'pending' });
    });
    saveBlocked = true;
    holdArchive = true;
    await act(async () => {
      document.body.querySelector<HTMLButtonElement>('[data-testid="toast-action-neutral"]')!.click();
      await Promise.resolve();
    });
    expect(waiting.postMessage).not.toHaveBeenCalled();
    await act(async () => {
      releaseArchive();
      await Promise.resolve();
      await Promise.resolve();
    });
    await vi.waitFor(() => {
      const warns = [...document.body.querySelectorAll<HTMLElement>('[data-testid="toast-warn"]')];
      const saveWarn = warns.find((el) =>
        el.textContent?.includes('Browser storage could not save your book'),
      );
      expect(saveWarn).toBeDefined();
      expect(saveWarn?.textContent).not.toMatch(/export/i);
      expect(saveWarn?.querySelector('[data-testid="toast-action-warn"]')?.textContent).toBe('Reload');
    });
    expect(waiting.postMessage).not.toHaveBeenCalled();

    // 2) Storage clears, but an open text draft blocks Reload: distinct draft warning appears and
    // automatically re-offers "New version ready" + "Reload" once the draft clears!
    saveBlocked = false;
    await act(async () => {
      handle.store.setState({
        browserSave: 'saved',
        hasUnsavedChanges: false,
        textDrafts: { '1:0': { value: 'Unsaved edit', format: 'plain' } },
      });
      const reloadRetryBtn = [
        ...document.body.querySelectorAll<HTMLButtonElement>('[data-testid="toast-action-warn"]'),
      ].find((btn) => btn.textContent === 'Reload');
      expect(reloadRetryBtn).toBeDefined();
      reloadRetryBtn!.click();
      await Promise.resolve();
    });
    await vi.waitFor(() => {
      const warns = [...document.body.querySelectorAll<HTMLElement>('[data-testid="toast-warn"]')];
      const draftWarn = warns.find((el) =>
        el.textContent?.includes('Apply or discard open text drafts before reloading'),
      );
      expect(draftWarn).toBeDefined();
      expect(draftWarn?.querySelector('[data-testid="toast-action-warn"]')?.textContent).toBe(
        'Review drafts',
      );
    });
    expect(waiting.postMessage).not.toHaveBeenCalled();

    // Clearing drafts automatically re-offers the Reload toast in QToastStack.
    await act(async () => {
      handle.store.setState({ textDrafts: {} });
    });
    await vi.waitFor(() => {
      expect(document.body.querySelector('[data-testid="toast-action-neutral"]')?.textContent).toBe('Reload');
    });

    // 3) Peer tab open -> SW defers activation, warns to close other tabs; even if that warning
    // toast expires via timeout before the user returns, Reload is re-offered cleanly!
    otherTabsOpen = true;
    await act(async () => {
      document.body.querySelector<HTMLButtonElement>('[data-testid="toast-action-neutral"]')!.click();
      await new Promise((r) => setTimeout(r, 10));
    });
    await vi.waitFor(() => {
      const warns = [...document.body.querySelectorAll<HTMLElement>('[data-testid="toast-warn"]')];
      const tabsWarn = warns.find((el) =>
        el.textContent?.includes('Close other Quire tabs before reloading'),
      );
      expect(tabsWarn).toBeDefined();
      expect(tabsWarn?.querySelector('[data-testid="toast-action-warn"]')?.textContent).toBe('Reload');
    });
    expect(reload).not.toHaveBeenCalled();

    expect(handle.store.getState().toasts.at(-1)?.persistent).toBeFalsy();
    // Simulate the warning toast expiring automatically (timer expiry removes it without onDismiss).
    await act(async () => {
      handle.store.setState({ toasts: [] });
    });
    await vi.waitFor(() => {
      expect(document.body.querySelector('[data-testid="toast-action-neutral"]')?.textContent).toBe('Reload');
    });
    expect(handle.store.getState().toasts.at(-1)?.persistent).toBe(true);
    // A stack replacement can also remove the offer. Returning focus restores it.
    await act(async () => {
      handle.store.setState({ toasts: [] });
      window.dispatchEvent(new Event('focus'));
    });
    await vi.waitFor(() => {
      expect(document.body.querySelector('[data-testid="toast-action-neutral"]')?.textContent).toBe('Reload');
    });

    // 4) Peer tab closed -> click Reload -> mid-activation edit arrives BEFORE controllerchange ->
    // reload() is aborted! Clearing the draft re-offers Reload, which then reloads cleanly.
    otherTabsOpen = false;
    await act(async () => {
      document.body.querySelector<HTMLButtonElement>('[data-testid="toast-action-neutral"]')!.click();
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(waiting.postMessage).toHaveBeenCalledTimes(2);
    expect(reload).not.toHaveBeenCalled();

    // Mid-activation draft appears before controllerchange fires for `waiting`.
    await act(async () => {
      handle.store.setState({
        textDrafts: { '1:0': { value: 'Mid-activation edit', format: 'plain' } },
      });
      workers.controller = waiting as unknown as ServiceWorker;
      waiting.state = 'activated';
      workers.dispatchEvent(new Event('controllerchange'));
      await Promise.resolve();
    });
    expect(reload).not.toHaveBeenCalled();
    await vi.waitFor(() => {
      const warns = [...document.body.querySelectorAll<HTMLElement>('[data-testid="toast-warn"]')];
      expect(
        warns.some((el) =>
          el.textContent?.includes('Apply or discard open text drafts before reloading'),
        ),
      ).toBe(true);
    });

    // Clearing the mid-activation draft re-offers Reload; clicking it reloads immediately on the activated SW.
    await act(async () => {
      handle.store.setState({ textDrafts: {} });
    });
    await vi.waitFor(() => {
      expect(document.body.querySelector('[data-testid="toast-action-neutral"]')?.textContent).toBe('Reload');
    });
    await act(async () => {
      document.body.querySelector<HTMLButtonElement>('[data-testid="toast-action-neutral"]')!.click();
      await Promise.resolve();
    });
    expect(reload).toHaveBeenCalledTimes(1);
  });

  it('keeps at most one PWA update toast visible on focus, honors explicit dismiss on warning toasts, and reports activation timeouts truthfully', async () => {
    let replyMode: 'other_tabs' | 'silent' | 'activate' = 'other_tabs';
    const waiting = Object.assign(new EventTarget(), {
      state: 'installed',
      postMessage: vi.fn((_msg: unknown, transfer?: Transferable[]) => {
        const port = transfer?.[0] as MessagePort | undefined;
        if (replyMode === 'other_tabs') {
          port?.postMessage({ status: 'deferred', reason: 'other_tabs' });
        } else if (replyMode === 'activate') {
          port?.postMessage({ status: 'activating' });
        }
      }),
    });
    const controller = { postMessage: vi.fn() };
    const registration = Object.assign(new EventTarget(), {
      waiting: waiting as unknown as ServiceWorker,
      installing: null,
      update: vi.fn(),
    });
    const workers = Object.assign(new EventTarget(), {
      controller: controller as unknown as ServiceWorker,
      register: vi.fn(async () => registration),
    });
    const reload = vi.fn();

    await registerStudioCache(workers as unknown as ServiceWorkerContainer, undefined, {
      reload,
      handshakeTimeoutMs: 25,
    });

    const client = createMockClient({
      info: {
        mode: 'browser_wasm',
        version: '2026.12.20',
        capabilities: {
          bookshelf: false,
          localAssets: false,
          localMcp: false,
          customThemeCss: false,
          canShutdown: false,
          draftRecovery: true,
        },
      },
    });
    const handle = createStudioStore({
      createClient: async () => client,
      localStorage: null,
      sessionStorage: null,
    });
    const host = document.body.appendChild(document.createElement('div'));
    const root = createRoot(host);
    onTestFinished(() => {
      act(() => root.unmount());
      handle.dispose();
      host.remove();
    });

    await act(async () => {
      root.render(
        <I18nProvider initialLocale="en">
          <StudioStoreContext.Provider value={handle.store}>
            <StudioLifecycle handle={handle} />
            <LiveToastStack />
          </StudioStoreContext.Provider>
        </I18nProvider>,
      );
    });

    await vi.waitFor(() => {
      expect(handle.store.getState().ready).toBe(true);
      expect(document.body.querySelector('[data-testid="toast-action-neutral"]')?.textContent).toBe('Reload');
    });

    // 1) Peer-tab deferral replaces the ready notice with one warning toast; focusing the window
    // while that warning is visible must NOT spawn a second Reload toast.
    await act(async () => {
      document.body.querySelector<HTMLButtonElement>('[data-testid="toast-action-neutral"]')!.click();
      await new Promise((r) => setTimeout(r, 10));
    });
    await vi.waitFor(() => {
      expect(handle.store.getState().toasts).toHaveLength(1);
      expect(handle.store.getState().toasts[0]?.message).toContain(
        'Close other Quire tabs before reloading',
      );
    });
    await act(async () => {
      window.dispatchEvent(new Event('focus'));
      await Promise.resolve();
    });
    expect(handle.store.getState().toasts).toHaveLength(1);
    expect(document.body.querySelectorAll('[data-testid^="toast-action-"]')).toHaveLength(1);

    // 2) Activation timeout shows a truthful activation-failure message (NOT the peer-tabs warning)
    // with a retryable Reload button.
    replyMode = 'silent';
    await act(async () => {
      document.body.querySelector<HTMLButtonElement>('[data-testid="toast-action-warn"]')!.click();
      await new Promise((r) => setTimeout(r, 45));
    });
    await vi.waitFor(() => {
      expect(handle.store.getState().toasts).toHaveLength(1);
      const msg = handle.store.getState().toasts[0]?.message ?? '';
      expect(msg).toContain('Could not activate the update yet');
      expect(msg).not.toContain('Close other Quire tabs');
      expect(document.body.querySelector('[data-testid="toast-action-warn"]')?.textContent).toBe('Reload');
    });

    // 3) Explicitly clicking the dismiss button on the warning toast silences it permanently:
    // neither the expiry effect nor subsequent window focus may respawn a replacement toast.
    const dismissBtn = document.body.querySelector<HTMLButtonElement>(
      '[data-testid="toast-warn"] button[aria-label="Dismiss notification"]',
    );
    expect(dismissBtn).not.toBeNull();
    await act(async () => {
      dismissBtn!.click();
      await Promise.resolve();
    });
    expect(handle.store.getState().toasts).toHaveLength(0);
    await act(async () => {
      window.dispatchEvent(new Event('focus'));
      document.dispatchEvent(new Event('visibilitychange'));
      await Promise.resolve();
    });
    expect(handle.store.getState().toasts).toHaveLength(0);
  });
});
