import { LocalHttpQuireClient } from './httpClient';
import type { QuireClient } from './types';
import { WasmWorkerQuireClient } from './wasmClient';

interface ProbeInfo {
  name?: string;
  mode?: string;
  version?: string;
  can_shutdown?: boolean;
  custom_theme_css_present?: boolean;
  custom_theme_css_path?: string | null;
  local_mcp_url?: string;
  lan_mcp_url?: string | null;
}

/**
 * Automatically selects Local Native HTTP mode when served by `quire serve` (detected via
 * `GET /api/info`), and falls back cleanly to Browser WASM Worker mode on static hosting.
 */
export async function createQuireClient(): Promise<QuireClient> {
  const forcedMode = new URLSearchParams(window.location.search).get('runtime');
  if (forcedMode !== 'wasm') {
    const controller = new AbortController();
    const timer = window.setTimeout(() => controller.abort(), 1200);
    try {
      const resp = await fetch('/api/info', {
        signal: controller.signal,
        headers: { Accept: 'application/json' },
      });
      if (resp.ok) {
        const ct = resp.headers.get('Content-Type') ?? '';
        if (ct.includes('application/json')) {
          const data = (await resp.json()) as ProbeInfo;
          if (data.name === 'quire' && data.mode === 'local_native') {
            const client = new LocalHttpQuireClient('', {
              mode: data.mode,
              version: data.version ?? '2026.11.25',
              can_shutdown: data.can_shutdown,
              custom_theme_css_present: data.custom_theme_css_present,
              custom_theme_css_path: data.custom_theme_css_path,
              local_mcp_url: data.local_mcp_url,
              lan_mcp_url: data.lan_mcp_url,
            });
            await client.init();
            return client;
          }
        }
      }
    } catch {
      // Not served by Local Native binary — proceed with Browser WASM mode.
    } finally {
      window.clearTimeout(timer);
    }
  }

  const wasmClient = new WasmWorkerQuireClient();
  await wasmClient.init();
  return wasmClient;
}
