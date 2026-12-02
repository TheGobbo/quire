import { afterEach, describe, expect, it, vi } from 'vitest';
import {
  type BeforeInstallPromptEvent,
  detectPwaDevice,
  detectStandaloneDisplay,
  getPwaInstallSnapshot,
  initPwaInstallMonitor,
  promptPwaInstall,
  resetPwaInstallForTests,
} from './pwaInstall';

describe('detectPwaDevice', () => {
  it('detects iPhone, iPad, iPadOS desktop UA, and iOS browsers as ios', () => {
    expect(
      detectPwaDevice({
        userAgent:
          'Mozilla/5.0 (iPhone; CPU iPhone OS 17_5 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.5 Mobile/15E148 Safari/604.1',
        platform: 'iPhone',
        maxTouchPoints: 5,
      }),
    ).toBe('ios');

    expect(
      detectPwaDevice({
        userAgent:
          'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.5 Safari/605.1.15',
        platform: 'MacIntel',
        maxTouchPoints: 5,
      }),
    ).toBe('ios');

    expect(
      detectPwaDevice({
        userAgent:
          'Mozilla/5.0 (iPhone; CPU iPhone OS 17_5 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) CriOS/126.0.0.0 Mobile/15E148 Safari/604.1',
        platform: 'iPhone',
        maxTouchPoints: 5,
      }),
    ).toBe('ios');
  });

  it('detects Android browsers as android', () => {
    expect(
      detectPwaDevice({
        userAgent:
          'Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Mobile Safari/537.36',
        platform: 'Linux armv8l',
        maxTouchPoints: 5,
      }),
    ).toBe('android');
  });

  it('defaults desktop browsers and missing navigator to desktop', () => {
    expect(detectPwaDevice(undefined)).toBe('desktop');
    expect(
      detectPwaDevice({
        userAgent: 'Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 Chrome/126.0.0.0 Safari/537.36',
        platform: 'Linux x86_64',
        maxTouchPoints: 0,
      }),
    ).toBe('desktop');
    expect(
      detectPwaDevice({
        userAgent: 'Mozilla/5.0 (Macintosh; ARM Mac OS X 14_5) AppleWebKit/605.1.15 Safari/605.1.15',
        platform: 'MacIntel',
        maxTouchPoints: 0,
      }),
    ).toBe('desktop');
  });
});

describe('detectStandaloneDisplay', () => {
  it('detects iOS navigator.standalone and CSS display-mode standalone / WCO', () => {
    const noMatch = { matchMedia: () => ({ matches: false }) as MediaQueryList };
    const standaloneMatch = {
      matchMedia: (q: string) => ({ matches: q === '(display-mode: standalone)' }) as MediaQueryList,
    };
    const wcoMatch = {
      matchMedia: (q: string) =>
        ({ matches: q === '(display-mode: window-controls-overlay)' }) as MediaQueryList,
    };

    expect(detectStandaloneDisplay(noMatch, {} as Navigator)).toBe(false);
    expect(
      detectStandaloneDisplay(noMatch, { standalone: true } as Navigator & { standalone: boolean }),
    ).toBe(true);
    expect(detectStandaloneDisplay(standaloneMatch, {} as Navigator)).toBe(true);
    expect(detectStandaloneDisplay(wcoMatch, {} as Navigator)).toBe(true);
  });
});

describe('PWA install monitor state machine', () => {
  afterEach(() => {
    resetPwaInstallForTests();
    vi.unstubAllGlobals();
  });

  function installFakeWindow(initialStandalone = false) {
    const listeners = new Map<string, Set<EventListener>>();
    const mqListeners = new Set<() => void>();
    let standalone = initialStandalone;

    const fakeWindow = {
      addEventListener: (type: string, fn: EventListener) => {
        if (!listeners.has(type)) listeners.set(type, new Set());
        listeners.get(type)!.add(fn);
      },
      removeEventListener: (type: string, fn: EventListener) => {
        listeners.get(type)?.delete(fn);
      },
      dispatchEvent: (event: Event) => {
        for (const fn of listeners.get(event.type) ?? []) fn(event);
        return !event.defaultPrevented;
      },
      matchMedia: (query: string) => ({
        matches: query === '(display-mode: standalone)' ? standalone : false,
        addEventListener: (_type: string, fn: () => void) => mqListeners.add(fn),
        removeEventListener: (_type: string, fn: () => void) => mqListeners.delete(fn),
      }),
    };

    vi.stubGlobal('window', fakeWindow);
    vi.stubGlobal('navigator', {});

    return {
      fakeWindow,
      setStandalone(next: boolean) {
        standalone = next;
        for (const fn of mqListeners) fn();
      },
    };
  }

  function makeInstallPromptEvent(outcome: 'accepted' | 'dismissed') {
    const promptSpy = vi.fn().mockResolvedValue(undefined);
    const event = new Event('beforeinstallprompt', { cancelable: true }) as BeforeInstallPromptEvent;
    Object.defineProperty(event, 'prompt', { value: promptSpy });
    Object.defineProperty(event, 'userChoice', {
      value: Promise.resolve({ outcome, platform: 'web' }),
    });
    return { event, promptSpy };
  }

  it('captures beforeinstallprompt, prompts on demand, and updates outcome transitions', async () => {
    const { fakeWindow } = installFakeWindow(false);
    initPwaInstallMonitor();

    expect(getPwaInstallSnapshot()).toEqual({
      canPrompt: false,
      isStandalone: false,
      prompting: false,
      outcome: null,
    });

    const first = makeInstallPromptEvent('dismissed');
    fakeWindow.dispatchEvent(first.event);
    expect(first.event.defaultPrevented).toBe(true);
    expect(getPwaInstallSnapshot().canPrompt).toBe(true);

    const dismissed = await promptPwaInstall();
    expect(first.promptSpy).toHaveBeenCalledTimes(1);
    expect(dismissed).toBe('dismissed');
    expect(getPwaInstallSnapshot()).toEqual({
      canPrompt: false,
      isStandalone: false,
      prompting: false,
      outcome: 'dismissed',
    });

    // A later beforeinstallprompt re-enables one-click install and clears prior dismissal.
    const second = makeInstallPromptEvent('accepted');
    fakeWindow.dispatchEvent(second.event);
    expect(getPwaInstallSnapshot()).toEqual({
      canPrompt: true,
      isStandalone: false,
      prompting: false,
      outcome: null,
    });

    const accepted = await promptPwaInstall();
    expect(accepted).toBe('accepted');
    expect(getPwaInstallSnapshot().outcome).toBe('accepted');
  });

  it('reacts to appinstalled and display-mode standalone changes', () => {
    const { fakeWindow, setStandalone } = installFakeWindow(false);
    initPwaInstallMonitor();

    const { event } = makeInstallPromptEvent('accepted');
    fakeWindow.dispatchEvent(event);
    expect(getPwaInstallSnapshot().canPrompt).toBe(true);

    fakeWindow.dispatchEvent(new Event('appinstalled'));
    expect(getPwaInstallSnapshot().canPrompt).toBe(false);
    expect(getPwaInstallSnapshot().outcome).toBe('accepted');

    setStandalone(true);
    expect(getPwaInstallSnapshot().isStandalone).toBe(true);
  });
});
