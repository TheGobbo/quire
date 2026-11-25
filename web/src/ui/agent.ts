import { createAgent, registerTools } from '@ui-sdk/react/agent';

export interface CraftTelemetrySnapshot {
  runtime: string | null;
  compileState: string | null;
  volumeId: number | null;
  pages: number | null;
  sheets: number | null;
  signatures: number | null;
  blanks: number | null;
  spineMm: number | null;
  shortTrailing: number | null;
  widows: number | null;
  imageWarnings: number | null;
  pageDirection: string | null;
  canvasView: string | null;
  lastToast: string | null;
  lastError: string | null;
  dryRunSummary: string | null;
}

/**
 * Global UI SDK agent bridge.
 * MUST be initialized before React renders so it registers every mounted Q* component.
 */
export const quireAgent = createAgent();

let unregisterWebMcp: (() => void) | null = null;

function parseOptInt(raw: string | undefined): number | null {
  if (!raw) return null;
  const n = Number.parseInt(raw, 10);
  return Number.isFinite(n) ? n : null;
}

function parseOptFloat(raw: string | undefined): number | null {
  if (!raw) return null;
  const n = Number.parseFloat(raw);
  return Number.isFinite(n) ? n : null;
}

export function getCraftTelemetry(): CraftTelemetrySnapshot {
  const root =
    typeof document !== 'undefined'
      ? document.querySelector<HTMLElement>('[data-quire-studio]')
      : null;
  const ds = root?.dataset;
  return {
    runtime: ds?.quireRuntime ?? null,
    compileState: ds?.quireCompileState ?? null,
    volumeId: parseOptInt(ds?.quireVolumeId),
    pages: parseOptInt(ds?.quirePages),
    sheets: parseOptInt(ds?.quireSheets),
    signatures: parseOptInt(ds?.quireSignatures),
    blanks: parseOptInt(ds?.quireBlanks),
    spineMm: parseOptFloat(ds?.quireSpineMm),
    shortTrailing: parseOptInt(ds?.quireShortTrailing),
    widows: parseOptInt(ds?.quireWidows),
    imageWarnings: parseOptInt(ds?.quireImageWarnings),
    pageDirection: ds?.quirePageDirection ?? null,
    canvasView: ds?.quireCanvasView ?? null,
    lastToast: ds?.quireLastToast || null,
    lastError: ds?.quireLastError || null,
    dryRunSummary: ds?.quireDryRunSummary || null,
  };
}

/** Compact snapshot containing only currently visible controls (drops off-page tab noise). */
export function visibleSnapshot() {
  return quireAgent.snapshot().filter((c) => !('offPage' in c && c.offPage));
}

/** Wait until `compileState` reaches `ready` or `error` and return the latest craft telemetry. */
export async function waitForCompile(timeoutMs = 30_000): Promise<CraftTelemetrySnapshot> {
  const start = Date.now();
  while (Date.now() - start < timeoutMs) {
    const t = getCraftTelemetry();
    if (t.compileState === 'ready' || t.compileState === 'error') {
      return t;
    }
    await new Promise((r) => window.setTimeout(r, 80));
  }
  return getCraftTelemetry();
}

export function initQuireAgentBridge(): void {
  if (typeof window === 'undefined') return;
  if (!unregisterWebMcp) {
    unregisterWebMcp = registerTools(quireAgent, {
      allow: (step) => !step.confirm,
    });
  }
  const win = window as Window & {
    __quireAgent?: {
      snapshot: typeof quireAgent.snapshot;
      visibleSnapshot: typeof visibleSnapshot;
      act: typeof quireAgent.act;
      query: typeof quireAgent.query;
      tools: typeof quireAgent.tools;
      getCraftTelemetry: typeof getCraftTelemetry;
      waitForCompile: typeof waitForCompile;
    };
  };
  win.__quireAgent = {
    snapshot: () => quireAgent.snapshot(),
    visibleSnapshot,
    act: (input, options) => quireAgent.act(input, options),
    query: (input) => quireAgent.query(input),
    tools: quireAgent.tools,
    getCraftTelemetry,
    waitForCompile,
  };
}
