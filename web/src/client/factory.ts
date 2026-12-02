import { LocalHttpQuireClient } from './httpClient';
import type { BootProgress, QuireClient, RuntimeInfo } from './types';
import { APP_VERSION } from './version';
import { WasmWorkerQuireClient } from './wasmClient';

export const AUTH_TOKEN_STORAGE_KEY = 'quire.authToken';

export class NativeAuthRequiredError extends Error {
  readonly invalidToken: boolean;
  constructor(invalidToken: boolean) {
    super(invalidToken ? 'Invalid server access token' : 'Server access token required');
    this.name = 'NativeAuthRequiredError';
    this.invalidToken = invalidToken;
  }
}

interface ProbeInfo {
  name?: string;
  mode?: string;
  version?: string;
  auth_required?: boolean;
  can_shutdown?: boolean;
  can_override_compile_limit?: boolean;
  lan_enabled?: boolean;
  custom_theme_css_present?: boolean;
  custom_theme_css_path?: string | null;
  local_mcp_url?: string;
  lan_mcp_url?: string | null;
}

export function readStoredAuthToken(): string | undefined {
  try {
    const raw = window.sessionStorage.getItem(AUTH_TOKEN_STORAGE_KEY);
    return raw && raw.trim().length > 0 ? raw.trim() : undefined;
  } catch {
    return undefined;
  }
}

export function writeStoredAuthToken(token: string | null): void {
  try {
    if (token && token.trim().length > 0) {
      window.sessionStorage.setItem(AUTH_TOKEN_STORAGE_KEY, token.trim());
    } else {
      window.sessionStorage.removeItem(AUTH_TOKEN_STORAGE_KEY);
    }
  } catch {
    // Ignore storage unavailability.
  }
}

/**
 * Automatically selects Local Native HTTP mode when served by `quire serve` (detected via
 * `GET /api/info`), prompts for a Bearer token instead of silently falling back when the
 * native server is token-protected, and falls back cleanly to Browser WASM Worker mode on
 * static hosting.
 */
export async function createQuireClient(
  explicitToken?: string,
  onBootProgress?: (progress: BootProgress) => void,
  onModeDetected?: (mode: RuntimeInfo['mode']) => void,
): Promise<QuireClient> {
  const forcedMode = new URLSearchParams(window.location.search).get('runtime');
  const token = explicitToken?.trim() || readStoredAuthToken();

  if (forcedMode !== 'wasm') {
    const controller = new AbortController();
    const timer = window.setTimeout(() => controller.abort(), 1200);
    let confirmedLocalNative = false;
    try {
      const headers: Record<string, string> = { Accept: 'application/json' };
      if (token) {
        headers.Authorization = `Bearer ${token}`;
      }
      const resp = await fetch('/api/info', {
        signal: controller.signal,
        headers,
      });
      const ct = resp.headers.get('Content-Type') ?? '';
      if (resp.status === 401 && ct.includes('application/json')) {
        const data = (await resp.json().catch(() => null)) as ProbeInfo | null;
        if (data?.name === 'quire' && data.mode === 'local_native' && data.auth_required) {
          if (token) {
            writeStoredAuthToken(null);
          }
          throw new NativeAuthRequiredError(Boolean(token));
        }
      }
      if (resp.ok && ct.includes('application/json')) {
        const data = (await resp.json()) as ProbeInfo;
        if (data.name === 'quire' && data.mode === 'local_native') {
          confirmedLocalNative = true;
          onModeDetected?.('local_native');
          if (explicitToken && explicitToken.trim()) {
            writeStoredAuthToken(explicitToken);
          }
          const client = new LocalHttpQuireClient(
            '',
            {
              mode: data.mode,
              version: data.version ?? APP_VERSION,
              can_shutdown: data.can_shutdown,
              can_override_compile_limit: data.can_override_compile_limit,
              lan_enabled: data.lan_enabled,
              custom_theme_css_present: data.custom_theme_css_present,
              custom_theme_css_path: data.custom_theme_css_path,
              local_mcp_url: data.local_mcp_url,
              lan_mcp_url: data.lan_mcp_url,
            },
            token,
          );
          await client.init();
          return client;
        }
      }
    } catch (err) {
      if (err instanceof NativeAuthRequiredError || confirmedLocalNative) {
        throw err;
      }
      // Not served by Local Native binary; proceed with Browser WASM mode.
    } finally {
      window.clearTimeout(timer);
    }
  }

  onModeDetected?.('browser_wasm');
  const wasmClient = new WasmWorkerQuireClient(onBootProgress);
  await wasmClient.init();
  return wasmClient;
}
