import { describe, expect, it } from 'vitest';
import type { RuntimeInfo, StructureReport } from '@/client/types';
import {
  buildDiagnosticReport,
  buildGithubIssueDiagnostics,
  type DiagnosticReportInput,
} from './diagnosticReport';

const sampleRuntime: RuntimeInfo = {
  mode: 'local_native',
  version: '2026.12.01',
  capabilities: {
    bookshelf: true,
    localAssets: true,
    localMcp: true,
    customThemeCss: true,
    canShutdown: true,
    draftRecovery: false,
    canOverrideCompileLimit: true,
    canWriteHostLibrary: true,
  },
};

const sampleEpubStructure = {
  source_kind: 'epub',
  title: 'Confidential Manuscript: Chapter Secrets',
  chapter_count: 14,
  total_words: 42_500,
  volumes: [{ volume_id: 1 }],
  import_warnings: ['Skipped missing font referenced in secret-chapter.xhtml'],
  warnings: ['Chapter "Private Prologue" has an unmapped heading'],
} as unknown as StructureReport;

const samplePdfStructure = {
  source_kind: 'pdf',
  title: 'Private Contract Scan.pdf',
  pdf_source: {
    page_count: 64,
    page_width_mm: 148,
    page_height_mm: 210,
    mixed_page_sizes: false,
  },
  chapter_count: 0,
  total_words: 0,
  volumes: [{ volume_id: 1 }],
  import_warnings: [],
  warnings: [],
} as unknown as StructureReport;

function makeInput(overrides: Partial<DiagnosticReportInput> = {}): DiagnosticReportInput {
  return {
    runtime: sampleRuntime,
    structure: sampleEpubStructure,
    problems: [
      {
        id: 1,
        at: Date.UTC(2026, 11, 1, 10, 0, 0),
        context: 'Importing secret-draft.epub…',
        message: 'Could not import secret-draft.epub',
        raw: 'zip error on /home/alice/secret-draft.epub',
      },
    ],
    traces: {
      quire_version: '2026.12.01',
      target: 'native',
      loaded_font_count: 4,
      dropped_events: 0,
      traces: [
        { seq: 1, op: 'import_source', level: 'info', duration_ms: 12.4, summary: '14 chapters' },
        {
          seq: 2,
          op: 'compile_book',
          level: 'error',
          duration_ms: 44.1,
          summary: 'failed',
          error: 'typst layout failed on <redacted-path>',
        },
      ],
    },
    now: new Date(Date.UTC(2026, 11, 1, 10, 5, 0)),
    userAgent: 'Mozilla/5.0 TestBrowser',
    locale: 'pt-BR',
    ...overrides,
  };
}

describe('buildDiagnosticReport', () => {
  it('keeps complete local context for Copy Report and Save Report', () => {
    const report = buildDiagnosticReport(makeInput());
    expect(report).toContain('Quire: 2026.12.01 · Local Native');
    expect(report).toContain('Locale: pt-BR');
    expect(report).toContain('Book: "Confidential Manuscript: Chapter Secrets" · 14 chapters');
    expect(report).toContain('Importing secret-draft.epub…');
    expect(report).toContain('engine: zip error on /home/alice/secret-draft.epub');
  });
});

describe('buildGithubIssueDiagnostics', () => {
  it('omits book titles, filenames, raw warnings, and problem prose by construction', () => {
    const epubDiag = buildGithubIssueDiagnostics(makeInput());
    expect(epubDiag).toContain('Quire: 2026.12.01 · Local Native');
    expect(epubDiag).toContain('Locale: pt-BR');
    expect(epubDiag).toContain('Book: EPUB · 14 chapters · 42500 words · 1 volume(s)');
    expect(epubDiag).toContain('Import and structure warnings: 2');
    expect(epubDiag).toContain('Problems this session: 1');
    expect(epubDiag).toContain('Engine bundle: target=native · fonts=4');
    expect(epubDiag).toContain('#2 [error] compile_book (44.1ms) failed | typst layout failed on <redacted-path>');

    for (const secret of [
      'Confidential Manuscript',
      'Chapter Secrets',
      'secret-chapter.xhtml',
      'Private Prologue',
      'secret-draft.epub',
      '/home/alice',
    ]) {
      expect(epubDiag).not.toContain(secret);
    }

    const pdfDiag = buildGithubIssueDiagnostics(makeInput({ structure: samplePdfStructure }));
    expect(pdfDiag).toContain('Book: PDF · 64 pages · 148×210 mm');
    expect(pdfDiag).not.toContain('Private Contract Scan');
  });

  it('retains earlier error traces alongside the latest events when the trace log is long', () => {
    const manyTraces = Array.from({ length: 40 }, (_, i) => ({
      seq: i + 1,
      op: i === 2 ? 'compile_book' : 'preview_chapter_svg',
      level: i === 2 ? 'error' : 'info',
      duration_ms: 5,
      summary: i === 2 ? 'failed' : 'ok',
      ...(i === 2 ? { error: 'layout overflow' } : {}),
    }));
    const diag = buildGithubIssueDiagnostics(
      makeInput({
        traces: { target: 'wasm32', loaded_font_count: 2, dropped_events: 3, traces: manyTraces },
      }),
    );
    expect(diag).toContain('dropped=3');
    expect(diag).toContain('#3 [error] compile_book (5ms) failed | layout overflow');
    expect(diag).toContain('#40 [info] preview_chapter_svg (5ms) ok');
  });
});
