import { useCallback, useSyncExternalStore } from 'react';

export type PwaDevice = 'desktop' | 'ios' | 'android';

export interface BeforeInstallPromptEvent extends Event {
  readonly platforms?: string[];
  readonly userChoice: Promise<{ outcome: 'accepted' | 'dismissed'; platform: string }>;
  prompt(): Promise<void>;
}

export type PwaInstallOutcome = 'accepted' | 'dismissed' | null;

export interface PwaInstallState {
  canPrompt: boolean;
  isStandalone: boolean;
  prompting: boolean;
  outcome: PwaInstallOutcome;
}

type DeviceNav = Pick<Navigator, 'userAgent' | 'platform' | 'maxTouchPoints'>;

/** Detects which PWA install instructions match the visitor's device. */
export function detectPwaDevice(
  nav: DeviceNav | undefined = typeof navigator === 'undefined' ? undefined : navigator,
): PwaDevice {
  if (!nav) return 'desktop';
  const ua = (nav.userAgent ?? '').toLowerCase();
  const platform = (nav.platform ?? '').toLowerCase();
  if (/iphone|ipad|ipod|crios|fxios/.test(ua)) return 'ios';
  // iPadOS Safari reports a Macintosh user agent with multi-touch support.
  if ((nav.maxTouchPoints ?? 0) > 1 && (ua.includes('macintosh') || platform.includes('mac'))) {
    return 'ios';
  }
  if (/android/.test(ua)) return 'android';
  return 'desktop';
}

/** Detects whether the app is already running inside an installed standalone PWA window. */
export function detectStandaloneDisplay(
  win: Pick<Window, 'matchMedia'> | undefined = typeof window === 'undefined' ? undefined : window,
  nav: (Navigator & { standalone?: boolean }) | undefined = typeof navigator === 'undefined'
    ? undefined
    : (navigator as Navigator & { standalone?: boolean }),
): boolean {
  if (nav?.standalone === true) return true;
  if (!win?.matchMedia) return false;
  return (
    win.matchMedia('(display-mode: standalone)').matches ||
    win.matchMedia('(display-mode: window-controls-overlay)').matches
  );
}

let initialized = false;
let deferredPrompt: BeforeInstallPromptEvent | null = null;
let state: PwaInstallState = {
  canPrompt: false,
  isStandalone: false,
  prompting: false,
  outcome: null,
};
const listeners = new Set<() => void>();
let cleanupFns: Array<() => void> = [];

function emit(next: PwaInstallState) {
  if (
    state.canPrompt === next.canPrompt &&
    state.isStandalone === next.isStandalone &&
    state.prompting === next.prompting &&
    state.outcome === next.outcome
  ) {
    return;
  }
  state = next;
  for (const listener of listeners) listener();
}

/**
 * Starts listening for `beforeinstallprompt`, `appinstalled`, and display-mode changes.
 * Call once during app startup before React mounts so early browser prompts are never missed
 * while locale catalogs load or before the user navigates to `/download`.
 */
export function initPwaInstallMonitor(): void {
  if (initialized || typeof window === 'undefined') return;
  initialized = true;

  emit({
    ...state,
    isStandalone: detectStandaloneDisplay(),
  });

  const onBeforeInstallPrompt = (event: Event) => {
    const promptEvent = event as BeforeInstallPromptEvent;
    if (typeof promptEvent.prompt !== 'function') return;
    event.preventDefault();
    deferredPrompt = promptEvent;
    emit({
      ...state,
      canPrompt: true,
      outcome: null,
    });
  };

  const onAppInstalled = () => {
    deferredPrompt = null;
    emit({
      ...state,
      canPrompt: false,
      prompting: false,
      outcome: 'accepted',
    });
  };

  window.addEventListener('beforeinstallprompt', onBeforeInstallPrompt);
  window.addEventListener('appinstalled', onAppInstalled);
  cleanupFns.push(() => {
    window.removeEventListener('beforeinstallprompt', onBeforeInstallPrompt);
    window.removeEventListener('appinstalled', onAppInstalled);
  });

  const mediaQuery = window.matchMedia?.('(display-mode: standalone)');
  if (mediaQuery?.addEventListener) {
    const onDisplayModeChange = () => {
      emit({
        ...state,
        isStandalone: detectStandaloneDisplay(),
      });
    };
    mediaQuery.addEventListener('change', onDisplayModeChange);
    cleanupFns.push(() => mediaQuery.removeEventListener('change', onDisplayModeChange));
  }
}

export async function promptPwaInstall(): Promise<PwaInstallOutcome> {
  if (!deferredPrompt || state.prompting) return null;
  const promptEvent = deferredPrompt;
  deferredPrompt = null;
  emit({
    ...state,
    canPrompt: false,
    prompting: true,
  });
  try {
    await promptEvent.prompt();
    const choice = await promptEvent.userChoice;
    const outcome: PwaInstallOutcome = choice?.outcome === 'accepted' ? 'accepted' : 'dismissed';
    emit({
      ...state,
      canPrompt: false,
      prompting: false,
      outcome,
    });
    return outcome;
  } catch {
    emit({
      ...state,
      canPrompt: false,
      prompting: false,
    });
    return null;
  }
}

function subscribePwaInstall(listener: () => void): () => void {
  initPwaInstallMonitor();
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

export function getPwaInstallSnapshot(): PwaInstallState {
  return state;
}

export function usePwaInstall(): PwaInstallState & { promptInstall: () => Promise<PwaInstallOutcome> } {
  const snapshot = useSyncExternalStore(
    subscribePwaInstall,
    getPwaInstallSnapshot,
    getPwaInstallSnapshot,
  );
  const promptInstall = useCallback(() => promptPwaInstall(), []);
  return { ...snapshot, promptInstall };
}

/** Resets singleton listeners and state between unit tests. */
export function resetPwaInstallForTests(): void {
  for (const fn of cleanupFns) fn();
  cleanupFns = [];
  initialized = false;
  deferredPrompt = null;
  listeners.clear();
  state = {
    canPrompt: false,
    isStandalone: false,
    prompting: false,
    outcome: null,
  };
}
