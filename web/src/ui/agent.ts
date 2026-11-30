import { createAgent, registerTools } from '@ui-sdk/react/agent';
import { type LayoutMeasurements, measureLayout } from './layoutAudit';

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

const RUNTIME_ERROR_LIMIT = 50;
const RUNTIME_ERRORS_KEY = Symbol.for('quire.runtimeErrors');

/**
 * Uncaught `error` and `unhandledrejection` messages, newest last. The buffer and its listeners
 * live on `window` under a registry symbol, so a hot reload of this module reuses them instead
 * of adding a second pair of listeners.
 */
function runtimeErrors(): string[] {
  const win = window as Window & { [RUNTIME_ERRORS_KEY]?: string[] };
  const existing = win[RUNTIME_ERRORS_KEY];
  if (existing) return existing;
  const buffer: string[] = [];
  win[RUNTIME_ERRORS_KEY] = buffer;
  const record = (message: string) => {
    buffer.push(message);
    if (buffer.length > RUNTIME_ERROR_LIMIT) buffer.shift();
  };
  window.addEventListener('error', (e) => {
    const where = e.filename ? ` (${e.filename}:${e.lineno}:${e.colno})` : '';
    record(`${e.message || String(e.error)}${where}`);
  });
  window.addEventListener('unhandledrejection', (e) => {
    const reason: unknown = e.reason;
    record(`Unhandled rejection: ${reason instanceof Error ? reason.message : String(reason)}`);
  });
  return buffer;
}

export type LayoutAudit = LayoutMeasurements & {
  runtime: string | null;
  agentControls: { total: number; visible: number; unlabelledInteractive: number };
  runtimeErrors: string[];
};

/** One JSON report of layout, contrast, disabled-state, overlay, and runtime-error facts. */
export function auditLayout(): LayoutAudit {
  const { viewport, theme, locale, ...findings } = measureLayout();
  const components = quireAgent.snapshot();
  const more = components.find((c) => c.component === 'more');
  const listed = components.filter((c) => c.component !== 'more');
  const visible = listed.filter((c) => !c.offPage);
  return {
    viewport,
    theme,
    locale,
    runtime: getCraftTelemetry().runtime,
    agentControls: {
      total: listed.length + (typeof more?.more === 'number' ? more.more : 0),
      visible: visible.length,
      unlabelledInteractive: visible.filter((c) => c.actions.length > 0 && !c.label?.trim()).length,
    },
    ...findings,
    runtimeErrors: [...runtimeErrors()],
  };
}

export function initQuireAgentBridge(): void {
  if (typeof window === 'undefined') return;
  runtimeErrors();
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
      subscribe: typeof quireAgent.subscribe;
      tools: typeof quireAgent.tools;
      getCraftTelemetry: typeof getCraftTelemetry;
      waitForCompile: typeof waitForCompile;
      auditLayout: typeof auditLayout;
      clearRuntimeErrors: () => void;
    };
  };
  win.__quireAgent = {
    snapshot: () => quireAgent.snapshot(),
    visibleSnapshot,
    act: (input, options) => quireAgent.act(input, options),
    query: (input) => quireAgent.query(input),
    subscribe: (listener) => quireAgent.subscribe(listener),
    tools: quireAgent.tools,
    getCraftTelemetry,
    waitForCompile,
    auditLayout,
    clearRuntimeErrors: () => {
      runtimeErrors().length = 0;
    },
  };
}
