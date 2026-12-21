import {
  compareCalVer,
  DEFAULT_RELEASE_MANIFEST_URL,
  fetchReleaseManifest,
  type ReleaseManifest,
} from './version';

export type UpdateStorage = Pick<Storage, 'getItem' | 'setItem' | 'removeItem'>;

export const AUTO_CHECK_UPDATES_KEY = 'quire.autoCheckUpdates';
export const LAST_UPDATE_CHECK_KEY = 'quire.lastUpdateCheckAt';
export const DISMISSED_UPDATE_VERSION_KEY = 'quire.dismissedUpdateVersion';
export const UPDATE_CHECK_INTERVAL_MS = 24 * 60 * 60 * 1000;
const STORAGE_PROBE_KEY = 'quire.updateStorageProbe';

/**
 * Verifies that `storage` can persist and read back update preferences and throttle timestamps.
 * Unattended startup checks fail closed when storage is blocked, read-only, or throwing.
 */
export function canPersistUpdateState(storage: UpdateStorage | null): boolean {
  if (!storage) return false;
  try {
    storage.setItem(STORAGE_PROBE_KEY, '1');
    const verified = storage.getItem(STORAGE_PROBE_KEY) === '1';
    storage.removeItem(STORAGE_PROBE_KEY);
    return verified;
  } catch {
    return false;
  }
}

export function readAutoCheckUpdates(storage: UpdateStorage | null): boolean {
  if (!canPersistUpdateState(storage)) return false;
  try {
    const raw = storage!.getItem(AUTO_CHECK_UPDATES_KEY);
    if (raw === '0' || raw === 'false') return false;
    return true;
  } catch {
    return false;
  }
}

export function writeAutoCheckUpdates(storage: UpdateStorage | null, enabled: boolean): boolean {
  if (!storage) return false;
  const expected = enabled ? '1' : '0';
  try {
    storage.setItem(AUTO_CHECK_UPDATES_KEY, expected);
    return storage.getItem(AUTO_CHECK_UPDATES_KEY) === expected;
  } catch {
    return false;
  }
}

export function readLastUpdateCheckAt(storage: UpdateStorage | null): number | null {
  if (!storage) return null;
  try {
    const raw = storage.getItem(LAST_UPDATE_CHECK_KEY);
    if (!raw) return null;
    const parsed = Number(raw);
    return Number.isFinite(parsed) && parsed > 0 ? parsed : null;
  } catch {
    return null;
  }
}

export function writeLastUpdateCheckAt(storage: UpdateStorage | null, atMs: number): boolean {
  if (!storage || !Number.isFinite(atMs) || atMs <= 0) return false;
  const expected = String(Math.floor(atMs));
  try {
    storage.setItem(LAST_UPDATE_CHECK_KEY, expected);
    return storage.getItem(LAST_UPDATE_CHECK_KEY) === expected;
  } catch {
    return false;
  }
}

export function readDismissedUpdateVersion(storage: UpdateStorage | null): string | null {
  if (!storage) return null;
  try {
    const raw = storage.getItem(DISMISSED_UPDATE_VERSION_KEY)?.trim();
    return raw ? raw : null;
  } catch {
    return null;
  }
}

export function writeDismissedUpdateVersion(
  storage: UpdateStorage | null,
  version: string,
): boolean {
  if (!storage) return false;
  const expected = version.trim();
  try {
    storage.setItem(DISMISSED_UPDATE_VERSION_KEY, expected);
    return storage.getItem(DISMISSED_UPDATE_VERSION_KEY) === expected;
  } catch {
    return false;
  }
}

export function isUpdateCheckDue(
  storage: UpdateStorage | null,
  nowMs = Date.now(),
  intervalMs = UPDATE_CHECK_INTERVAL_MS,
): boolean {
  if (!storage) return false;
  let raw: string | null;
  try {
    raw = storage.getItem(LAST_UPDATE_CHECK_KEY);
  } catch {
    return false;
  }
  if (!raw) return true;
  const lastAt = Number(raw);
  if (!Number.isFinite(lastAt) || lastAt <= 0) return true;
  if (nowMs < lastAt) return true;
  return nowMs - lastAt >= intervalMs;
}

export function isUpdateDismissed(storage: UpdateStorage | null, version: string): boolean {
  const dismissed = readDismissedUpdateVersion(storage);
  return dismissed !== null && compareCalVer(dismissed, version) >= 0;
}

/** Suppresses unsolicited live network fetches during automated browser tests or explicit opt-out. */
export function isAutomatedEnvironment(): boolean {
  if (import.meta.env.VITE_DISABLE_AUTO_UPDATE === '1') return true;
  if (typeof navigator !== 'undefined' && navigator.webdriver === true) return true;
  return false;
}

export type NativeUpdateCheckOutcome =
  | { status: 'skipped'; reason: 'disabled' | 'automated' | 'throttled' | 'storage_unavailable' }
  | { status: 'up_to_date'; manifest: ReleaseManifest }
  | { status: 'available'; manifest: ReleaseManifest; notify: boolean }
  | { status: 'error' };

export interface NativeUpdateCheckOptions {
  isNative: boolean;
  currentVersion: string;
  autoCheckEnabled: boolean;
  storage: UpdateStorage | null;
  now?: () => number;
  url?: string;
  fetchManifest?: (url: string) => Promise<ReleaseManifest>;
  /** Set in unit tests that explicitly exercise the check under automated test runners. */
  ignoreAutomationGuard?: boolean;
}

/**
 * Quiet daily update check for Local Native builds. Never throws, never logs to console, fails
 * closed when storage cannot persist opt-out or throttle state, and records its attempt timestamp
 * before fetching so offline restarts do not retry repeatedly within 24 hours.
 */
export async function checkNativeUpdateIfDue({
  isNative,
  currentVersion,
  autoCheckEnabled,
  storage,
  now = () => Date.now(),
  url = DEFAULT_RELEASE_MANIFEST_URL,
  fetchManifest = fetchReleaseManifest,
  ignoreAutomationGuard = false,
}: NativeUpdateCheckOptions): Promise<NativeUpdateCheckOutcome> {
  if (!isNative || !autoCheckEnabled) {
    return { status: 'skipped', reason: 'disabled' };
  }
  if (!ignoreAutomationGuard && isAutomatedEnvironment()) {
    return { status: 'skipped', reason: 'automated' };
  }
  if (!canPersistUpdateState(storage)) {
    return { status: 'skipped', reason: 'storage_unavailable' };
  }
  if (!readAutoCheckUpdates(storage)) {
    return { status: 'skipped', reason: 'disabled' };
  }
  const nowMs = now();
  if (!isUpdateCheckDue(storage, nowMs)) {
    return { status: 'skipped', reason: 'throttled' };
  }
  if (!writeLastUpdateCheckAt(storage, nowMs)) {
    return { status: 'skipped', reason: 'storage_unavailable' };
  }
  try {
    const manifest = await fetchManifest(url);
    if (compareCalVer(currentVersion, manifest.version) < 0) {
      return {
        status: 'available',
        manifest,
        notify: !isUpdateDismissed(storage, manifest.version),
      };
    }
    return { status: 'up_to_date', manifest };
  } catch {
    return { status: 'error' };
  }
}
