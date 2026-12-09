import { isInformationalWarning, toStructuredList } from '@/client/humanizeError';
import type { RuntimeInfo, SourceFormat, StructureReport } from '@/client/types';

/** One failed operation recorded during this Studio session (kept in memory only). */
export interface ProblemEntry {
  id: number;
  /** Epoch milliseconds. */
  at: number;
  /** What the Studio was doing, e.g. "Importing my-book.epub…" (the busy label), if known. */
  context: string | null;
  /** The plain-language message the person saw. */
  message: string;
  /** The unmodified engine / transport message. */
  raw: string;
  /** True when only `raw` names the cause, so the log shows it expanded. */
  rawIsCause?: boolean;
}

export interface DiagnosticReportInput {
  runtime: RuntimeInfo | null;
  structure: StructureReport | null;
  problems: ProblemEntry[];
  traces: unknown;
  now: Date;
  userAgent: string;
  locale?: string;
}

interface TraceEventLike {
  seq?: unknown;
  op?: unknown;
  level?: unknown;
  duration_ms?: unknown;
  summary?: unknown;
  error?: unknown;
}

interface TraceBundleLike {
  target?: unknown;
  loaded_font_count?: unknown;
  dropped_events?: unknown;
  traces?: unknown;
}

function sourceFormatReportTag(format: SourceFormat | null | undefined): string {
  switch (format) {
    case 'docx':
      return 'DOCX';
    case 'markdown':
      return 'Markdown';
    case 'plain_text':
      return 'Plain Text';
    case 'html':
      return 'HTML';
    case 'combined':
      return 'Combined';
    default:
      return 'EPUB';
  }
}

function runtimeLabel(runtime: RuntimeInfo | null): string {
  return runtime?.mode === 'local_native' ? 'Local Native' : 'Browser (WASM)';
}

function formatTraceLine(event: TraceEventLike): string {
  const seq = typeof event.seq === 'number' ? `#${event.seq}` : '#?';
  const level = typeof event.level === 'string' ? event.level : 'info';
  const op = typeof event.op === 'string' ? event.op : 'op';
  const dur = typeof event.duration_ms === 'number' ? ` (${event.duration_ms}ms)` : '';
  const summary = typeof event.summary === 'string' && event.summary ? ` ${event.summary}` : '';
  const err = typeof event.error === 'string' && event.error ? ` | ${event.error}` : '';
  return `${seq} [${level}] ${op}${dur}${summary}${err}`;
}

function formatCompactTraces(traces: unknown): string[] {
  if (typeof traces === 'string') return [traces];
  if (!traces || typeof traces !== 'object') return [];

  const bundle = traces as TraceBundleLike;
  if (!Array.isArray(bundle.traces)) {
    return [JSON.stringify(traces)];
  }

  const lines: string[] = [];
  const meta: string[] = [];
  if (typeof bundle.target === 'string') meta.push(`target=${bundle.target}`);
  if (typeof bundle.loaded_font_count === 'number') meta.push(`fonts=${bundle.loaded_font_count}`);
  if (typeof bundle.dropped_events === 'number' && bundle.dropped_events > 0) {
    meta.push(`dropped=${bundle.dropped_events}`);
  }
  if (meta.length > 0) lines.push(`Engine bundle: ${meta.join(' · ')}`);

  const events = bundle.traces.filter(
    (e): e is TraceEventLike => Boolean(e) && typeof e === 'object',
  );
  // Keep every error/warn plus the most recent events so high-signal failures stay inside URL limits.
  const recentStart = Math.max(0, events.length - 12);
  const selected = events.filter(
    (e, idx) => idx >= recentStart || e.level === 'error' || e.level === 'warn',
  );
  const capped = selected.slice(-20);
  if (capped.length === 0) {
    lines.push('Recent traces: none');
  } else {
    lines.push(`Recent traces (${capped.length} of ${events.length}):`);
    for (const ev of capped) lines.push(formatTraceLine(ev));
  }
  return lines;
}

/**
 * Plain-text report a person can copy or save locally. Built on demand from data already in
 * this browser tab and never sent anywhere by Quire itself.
 */
type ReportWarningSource = Pick<
  StructureReport,
  'import_warnings' | 'structured_import_warnings' | 'warnings' | 'structured_warnings'
>;

/**
 * A book's import and structure messages, split by `isInformationalWarning` into the warnings
 * every warning count uses and the notes (such as the structure summary) that no count includes.
 */
export function splitStructureWarnings(structure: ReportWarningSource): {
  warnings: string[];
  notes: string[];
} {
  const all = [
    ...toStructuredList(structure.structured_import_warnings, structure.import_warnings),
    ...toStructuredList(structure.structured_warnings, structure.warnings),
  ];
  return {
    warnings: all.filter((w) => !isInformationalWarning(w)).map((w) => w.message),
    notes: all.filter((w) => isInformationalWarning(w)).map((w) => w.message),
  };
}

export function buildDiagnosticReport(input: DiagnosticReportInput): string {
  const { runtime, structure, problems, traces, now, userAgent, locale } = input;
  const lines: string[] = [];
  lines.push('Quire diagnostic report');
  lines.push(`Generated: ${now.toISOString()}`);
  lines.push(`Quire: ${runtime?.version ?? 'unknown'} · ${runtimeLabel(runtime)}`);
  if (locale) lines.push(`Locale: ${locale}`);
  lines.push(`Browser: ${userAgent}`);
  lines.push('');

  if (structure) {
    if (structure.source_kind === 'pdf' && structure.pdf_source) {
      const info = structure.pdf_source;
      lines.push(
        `Book: "${structure.title}" (PDF) · ${info.page_count} pages · ${info.page_width_mm}×${info.page_height_mm} mm${info.mixed_page_sizes ? ' (mixed sizes)' : ''}`,
      );
    } else {
      const fmtTag = structure.source_format ? ` (${sourceFormatReportTag(structure.source_format)})` : '';
      lines.push(
        `Book: "${structure.title}"${fmtTag} · ${structure.chapter_count} chapters · ${structure.total_words} words · ${structure.volumes.length} volume(s)`,
      );
    }
    const { warnings, notes } = splitStructureWarnings(structure);
    lines.push(`Import and structure warnings (${warnings.length}):`);
    for (const w of warnings) lines.push(`- ${w}`);
    if (notes.length > 0) {
      lines.push(`Import notes (${notes.length}):`);
      for (const n of notes) lines.push(`- ${n}`);
    }
  } else {
    lines.push('Book: none loaded');
  }
  lines.push('');

  lines.push(`Problems this session (${problems.length}, newest first):`);
  for (const p of problems) {
    lines.push(`[${new Date(p.at).toISOString()}]${p.context ? ` ${p.context}` : ''}`);
    lines.push(`  shown: ${p.message}`);
    lines.push(`  engine: ${p.raw}`);
  }
  lines.push('');

  lines.push('Engine traces:');
  lines.push(JSON.stringify(traces ?? [], null, 2));
  return `${lines.join('\n')}\n`;
}

/**
 * Compact allowlist summary for prefilling a GitHub bug report URL. Omits book titles,
 * filenames, raw warning prose, and session problem text by construction; relies on
 * `quire-core`'s already privacy-safe trace bundle as the single source of truth.
 */
export function buildGithubIssueDiagnostics(input: DiagnosticReportInput): string {
  const { runtime, structure, problems, traces, now, locale } = input;
  const lines: string[] = [];
  lines.push(`Generated: ${now.toISOString()}`);
  lines.push(`Quire: ${runtime?.version ?? 'unknown'} · ${runtimeLabel(runtime)}`);
  if (locale) lines.push(`Locale: ${locale}`);

  if (structure) {
    if (structure.source_kind === 'pdf' && structure.pdf_source) {
      const info = structure.pdf_source;
      lines.push(
        `Book: PDF · ${info.page_count} pages · ${info.page_width_mm}×${info.page_height_mm} mm${info.mixed_page_sizes ? ' (mixed sizes)' : ''}`,
      );
    } else {
      lines.push(
        `Book: ${sourceFormatReportTag(structure.source_format)} · ${structure.chapter_count} chapters · ${structure.total_words} words · ${structure.volumes.length} volume(s)`,
      );
    }
    lines.push(`Import and structure warnings: ${splitStructureWarnings(structure).warnings.length}`);
  } else {
    lines.push('Book: none loaded');
  }

  lines.push(`Problems this session: ${problems.length}`);
  const traceLines = formatCompactTraces(traces);
  if (traceLines.length > 0) {
    lines.push('');
    lines.push(...traceLines);
  }
  return lines.join('\n');
}
