import { LocalHttpQuireClient } from './httpClient';
import type { BootProgress, QuireClient, RuntimeInfo } from './types';
import { APP_VERSION } from './version';
import { WasmWorkerQuireClient } from './wasmClient';

const AUTH_TOKEN_STORAGE_KEY = 'quire.authToken';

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
  can_write_host_library?: boolean;
  lan_enabled?: boolean;
  custom_theme_css_present?: boolean;
  custom_theme_css_path?: string | null;
  local_mcp_url?: string;
  lan_mcp_url?: string | null;
}

function readStoredAuthToken(): string | undefined {
  try {
    const raw = window.sessionStorage.getItem(AUTH_TOKEN_STORAGE_KEY);
    return raw && raw.trim().length > 0 ? raw.trim() : undefined;
  } catch {
    return undefined;
  }
}

function writeStoredAuthToken(token: string | null): void {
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

const PROBE_TIMEOUTS_MS = [1200, 2000] as const;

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
    const headers: Record<string, string> = { Accept: 'application/json' };
    if (token) {
      headers.Authorization = `Bearer ${token}`;
    }
    let confirmedLocalNative = false;
    for (let attempt = 0; attempt < PROBE_TIMEOUTS_MS.length; attempt += 1) {
      const controller = new AbortController();
      const timer = window.setTimeout(() => controller.abort(), PROBE_TIMEOUTS_MS[attempt]);
      try {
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
                auth_required: data.auth_required,
                can_shutdown: data.can_shutdown,
                can_override_compile_limit: data.can_override_compile_limit,
                can_write_host_library: data.can_write_host_library,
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
          break;
        }
        // Only retry transient 5xx responses; a clean 404 or HTML fallback means static hosting.
        if (resp.status < 500) {
          break;
        }
      } catch (err) {
        if (err instanceof NativeAuthRequiredError || confirmedLocalNative) {
          throw err;
        }
        // Retry once on transient timeout or network hiccup before falling back to Browser WASM.
      } finally {
        window.clearTimeout(timer);
      }
    }
  }

  onModeDetected?.('browser_wasm');
  const wasmClient = new WasmWorkerQuireClient(onBootProgress);
  await wasmClient.init();
  return wasmClient;
}
