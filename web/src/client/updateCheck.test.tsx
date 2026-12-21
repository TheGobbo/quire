// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, describe, expect, it, onTestFinished, vi } from 'vitest';
import { TopBarEnd } from '@/components/TopBar';
import { I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { createMockClient } from '@/state/store/testHarness';
import { StudioLifecycle, StudioStoreContext } from '@/state/studioStore';
import { ThemeProvider } from '@/theme/ThemeProvider';
import { registerStudioCache, resetStudioUpdateForTests } from './studioCache';
import {
  AUTO_CHECK_UPDATES_KEY,
  checkNativeUpdateIfDue,
  DISMISSED_UPDATE_VERSION_KEY,
  LAST_UPDATE_CHECK_KEY,
  readAutoCheckUpdates,
  UPDATE_CHECK_INTERVAL_MS,
  writeAutoCheckUpdates,
  writeDismissedUpdateVersion,
  writeLastUpdateCheckAt,
  type UpdateStorage,
} from './updateCheck';
import type { ReleaseManifest } from './version';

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

describe('updateCheck (Local Native quiet daily check)', () => {
  afterEach(() => {
    vi.restoreAllMocks();
    resetStudioUpdateForTests();
  });

  it('persists autoCheckUpdates defaulting to true and respects opt-out', () => {
    const storage = memoryStorage();
    expect(readAutoCheckUpdates(storage)).toBe(true);
    writeAutoCheckUpdates(storage, false);
    expect(storage.data.get(AUTO_CHECK_UPDATES_KEY)).toBe('0');
    expect(readAutoCheckUpdates(storage)).toBe(false);
    writeAutoCheckUpdates(storage, true);
    expect(storage.data.get(AUTO_CHECK_UPDATES_KEY)).toBe('1');
    expect(readAutoCheckUpdates(storage)).toBe(true);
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
    expect(first).toEqual({ status: 'available', manifest, notify: true });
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
    expect(nextDay).toEqual({ status: 'available', manifest, notify: true });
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

  it('never re-toasts a dismissed version, but DOES toast when a newer version ships', async () => {
    const storage = memoryStorage();
    const t0 = 1_700_000_000_000;
    writeDismissedUpdateVersion(storage, '2026.12.25');
    expect(storage.data.get(DISMISSED_UPDATE_VERSION_KEY)).toBe('2026.12.25');

    const same = await checkNativeUpdateIfDue({
      isNative: true,
      currentVersion: '2026.12.20',
      autoCheckEnabled: true,
      storage,
      now: () => t0,
      fetchManifest: async () => ({ version: '2026.12.25' }),
      ignoreAutomationGuard: true,
    });
    expect(same).toEqual({
      status: 'available',
      manifest: { version: '2026.12.25' },
      notify: false,
    });

    writeLastUpdateCheckAt(storage, t0 - UPDATE_CHECK_INTERVAL_MS);
    const newer = await checkNativeUpdateIfDue({
      isNative: true,
      currentVersion: '2026.12.20',
      autoCheckEnabled: true,
      storage,
      now: () => t0,
      fetchManifest: async () => ({ version: '2026.12.26' }),
      ignoreAutomationGuard: true,
    });
    expect(newer).toEqual({
      status: 'available',
      manifest: { version: '2026.12.26' },
      notify: true,
    });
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
    handle.store.getState().setAutoCheckUpdates(false);
    expect(handle.store.getState().autoCheckUpdates).toBe(false);
    expect(storage.data.get(AUTO_CHECK_UPDATES_KEY)).toBe('0');

    const onDismiss = vi.fn();
    handle.store.getState().pushToast('neutral', 'Quire 2026.12.25 is available', undefined, { onDismiss });
    const toastId = handle.store.getState().toasts[0]!.id;
    handle.store.getState().dismissToast(toastId);
    expect(onDismiss).toHaveBeenCalledTimes(1);
    expect(handle.store.getState().toasts).toHaveLength(0);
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
          draftRecovery: true,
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

  it('shows one PWA Reload toast when a waiting service worker installs, and protects unsaved text drafts before reloading', async () => {
    const waiting = Object.assign(new EventTarget(), { state: 'installed', postMessage: vi.fn() });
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

    const handle = createStudioStore({
      createClient: async () => createMockClient(),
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
          </StudioStoreContext.Provider>
        </I18nProvider>,
      );
    });

    // Wait for mock client connection, then confirm Browser Mode receives the waiting SW update toast.
    await act(async () => {
      await Promise.resolve();
      handle.store.setState({
        ready: true,
        runtime: {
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
    });

    const toast = handle.store.getState().toasts.find((t) => t.message === 'New version ready');
    expect(toast).toBeDefined();
    expect(toast?.action?.label).toBe('Reload');

    // Never auto-reloads on its own.
    expect(waiting.postMessage).not.toHaveBeenCalled();
    expect(reload).not.toHaveBeenCalled();

    // Open text draft blocks reload cleanly and warns instead of losing work.
    await act(async () => {
      handle.store.setState({
        textDrafts: { '1:0': { value: 'Unsaved edit', format: 'plain' } },
      });
      toast!.action!.onClick();
      await Promise.resolve();
    });
    expect(waiting.postMessage).not.toHaveBeenCalled();
    expect(reload).not.toHaveBeenCalled();
    expect(
      handle.store.getState().toasts.some((t) => t.tone === 'warn' && /draft/i.test(t.message)),
    ).toBe(true);

    // Once drafts are cleared, clicking Reload posts QUIRE_SKIP_WAITING and reloads on controllerchange.
    await act(async () => {
      handle.store.setState({ textDrafts: {} });
      toast!.action!.onClick();
      await Promise.resolve();
    });
    expect(waiting.postMessage).toHaveBeenCalledWith({ type: 'QUIRE_SKIP_WAITING' });
    expect(reload).not.toHaveBeenCalled();

    workers.dispatchEvent(new Event('controllerchange'));
    expect(reload).toHaveBeenCalledTimes(1);
  });
});
