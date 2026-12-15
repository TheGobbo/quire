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
const LOOPBACK_HOSTS = new Set(['localhost', '127.0.0.1', '::1', '[::1]']);

interface PrefetchedClientBoot {
  promise: Promise<QuireClient>;
  onBootProgress?: (progress: BootProgress) => void;
  onModeDetected?: (mode: RuntimeInfo['mode']) => void;
  lastProgress: BootProgress | null;
  detectedMode: RuntimeInfo['mode'] | null;
  settled: boolean;
}

let prefetchedBoot: PrefetchedClientBoot | null = null;

/**
 * Per `DA-08`, `quire serve` only binds loopback HTTP. On a public HTTPS origin, probing
 * `/api/info` can never reach a local daemon and only stalls WASM boot by one network RTT.
 */
function isNonLoopbackHttps(): boolean {
  const loc = typeof window !== 'undefined' ? window.location : undefined;
  if (!loc || loc.protocol !== 'https:') return false;
  const host = (loc.hostname ?? '').toLowerCase();
  return host.length > 0 && !LOOPBACK_HOSTS.has(host) && !host.endsWith('.localhost');
}

async function bootQuireClient(
  onBootProgress?: (progress: BootProgress) => void,
  onModeDetected?: (mode: RuntimeInfo['mode']) => void,
  studioOpened?: Promise<void>,
): Promise<QuireClient> {
  const forcedMode = new URLSearchParams(window.location.search).get('runtime');
  const shouldProbeLocalNative =
    forcedMode !== 'wasm' && (forcedMode === 'local_native' || !isNonLoopbackHttps());

  if (shouldProbeLocalNative) {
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
  // A direct download visit needs the runtime mode for the release links, but no engine.
  if (studioOpened) await studioOpened;
  const wasmClient = new WasmWorkerQuireClient(onBootProgress);
  await wasmClient.init();
  return wasmClient;
}

/**
 * Starts runtime detection and WASM worker boot ahead of React mount so locale chunk loading and
 * client initialization overlap. Consumed once by the next `createQuireClient` call.
 */
export function prefetchStudioClient(studioOpened?: Promise<void>): void {
  if (prefetchedBoot !== null) return;
  const slot: PrefetchedClientBoot = {
    promise: null as unknown as Promise<QuireClient>,
    lastProgress: null,
    detectedMode: null,
    settled: false,
  };
  slot.promise = bootQuireClient(
    (progress) => {
      slot.lastProgress = progress;
      slot.onBootProgress?.(progress);
    },
    (mode) => {
      slot.detectedMode = mode;
      slot.onModeDetected?.(mode);
    },
    studioOpened,
  ).finally(() => {
    slot.settled = true;
  });
  // Keep a failure silent until `createQuireClient` consumes and surfaces it to the store.
  slot.promise.catch(() => {});
  prefetchedBoot = slot;
}

/**
 * Automatically selects Local Native HTTP mode when served by `quire serve` (detected via
 * `GET /api/info`), and falls back cleanly to Browser WASM Worker mode on static hosting.
 */
export async function createQuireClient(
  onBootProgress?: (progress: BootProgress) => void,
  onModeDetected?: (mode: RuntimeInfo['mode']) => void,
): Promise<QuireClient> {
  const slot = prefetchedBoot;
  if (slot) {
    prefetchedBoot = null;
    slot.onBootProgress = onBootProgress;
    slot.onModeDetected = onModeDetected;
    if (slot.detectedMode !== null) {
      onModeDetected?.(slot.detectedMode);
    }
    if (!slot.settled && slot.lastProgress !== null) {
      onBootProgress?.(slot.lastProgress);
    }
    return slot.promise;
  }
  return bootQuireClient(onBootProgress, onModeDetected);
}
