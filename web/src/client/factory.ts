import { LocalHttpQuireClient } from './httpClient';
import type { BootProgress, QuireClient, RuntimeInfo } from './types';
import { APP_VERSION } from './version';
import { WasmWorkerQuireClient } from './wasmClient';

interface ProbeInfo {
  name?: string;
  mode?: string;
  version?: string;
  can_shutdown?: boolean;
  custom_theme_css_present?: boolean;
  custom_theme_css_path?: string | null;
  local_mcp_url?: string;
}

const PROBE_TIMEOUTS_MS = [1200, 2000] as const;

/**
 * Automatically selects Local Native HTTP mode when served by `quire serve` (detected via
 * `GET /api/info`), and falls back cleanly to Browser WASM Worker mode on static hosting.
 */
export async function createQuireClient(
  onBootProgress?: (progress: BootProgress) => void,
  onModeDetected?: (mode: RuntimeInfo['mode']) => void,
): Promise<QuireClient> {
  const forcedMode = new URLSearchParams(window.location.search).get('runtime');

  if (forcedMode !== 'wasm') {
    const headers: Record<string, string> = { Accept: 'application/json' };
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
        if (resp.ok && ct.includes('application/json')) {
          const data = (await resp.json()) as ProbeInfo;
          if (data.name === 'quire' && data.mode === 'local_native') {
            confirmedLocalNative = true;
            onModeDetected?.('local_native');
            const client = new LocalHttpQuireClient('', {
              mode: data.mode,
              version: data.version ?? APP_VERSION,
              can_shutdown: data.can_shutdown,
              custom_theme_css_present: data.custom_theme_css_present,
              custom_theme_css_path: data.custom_theme_css_path,
              local_mcp_url: data.local_mcp_url,
            });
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
        if (confirmedLocalNative) {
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
