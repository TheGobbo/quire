import type { RuntimeInfo, StructureReport } from '@/client/types';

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
}

/**
 * Plain-text report a person can paste into an issue or email. It is built on demand from data
 * already in this browser tab and is never sent anywhere by Quire itself.
 */
export function buildDiagnosticReport(input: {
  runtime: RuntimeInfo | null;
  structure: StructureReport | null;
  problems: ProblemEntry[];
  traces: unknown;
  now: Date;
  userAgent: string;
}): string {
  const { runtime, structure, problems, traces, now, userAgent } = input;
  const lines: string[] = [];
  lines.push('Quire diagnostic report');
  lines.push(`Generated: ${now.toISOString()}`);
  lines.push(
    `Quire: ${runtime?.version ?? 'unknown'} · ${
      runtime?.mode === 'local_native' ? 'Local Native' : 'Browser (WASM)'
    }`,
  );
  lines.push(`Browser: ${userAgent}`);
  lines.push('');

  if (structure) {
    if (structure.source_kind === 'pdf' && structure.pdf_source) {
      const info = structure.pdf_source;
      lines.push(
        `Book: "${structure.title}" (PDF) · ${info.page_count} pages · ${info.page_width_mm}×${info.page_height_mm} mm${info.mixed_page_sizes ? ' (mixed sizes)' : ''}`,
      );
    } else {
      lines.push(
        `Book: "${structure.title}" · ${structure.chapter_count} chapters · ${structure.total_words} words · ${structure.volumes.length} volume(s)`,
      );
    }
    const warnings = [...(structure.import_warnings ?? []), ...(structure.warnings ?? [])];
    lines.push(`Import and structure warnings (${warnings.length}):`);
    for (const w of warnings) lines.push(`- ${w}`);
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
