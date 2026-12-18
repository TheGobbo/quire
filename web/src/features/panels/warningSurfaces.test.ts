import { afterEach, describe, expect, it, vi } from 'vitest';
import { buildGithubIssueDiagnostics, splitStructureWarnings } from '@/client/diagnosticReport';
import { isInformationalWarning } from '@/client/humanizeError';
import type { StructuredWarning, WarningCode } from '@/client/types';
import { defaultTranslator } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { createMockClient, makeFile, makePreview } from '@/state/store/testHarness';
import {
  collectCountedEngineWarnings,
  collectEngineWarnings,
  countedWarnings,
  exportPreflightEngineWarnings,
  isSheetImpositionOnlyWarning,
  statusWarningTally,
} from './inspectorWarnings';

const EVERY_CODE: Record<WarningCode, true> = {
  trim_marks_suppressed: true,
  mixed_size_marks_suppressed: true,
  spine_bounds_suppressed: true,
  sewing_tape_ignored: true,
  page_sides_swapped: true,
  creep_limited: true,
  creep_clips_page: true,
  back_page_clipped: true,
  back_marks_clipped: true,
  sewing_marks_suppressed: true,
  pages_scaled_down: true,
  inner_gutter_narrow: true,
  outer_margins_narrow: true,
  narrow_text_column: true,
  margins_held_for_text: true,
  missing_glyphs: true,
  creep_excessive: true,
  page_range_applied: true,
  page_range_invalid: true,
  custom_signatures_mismatch: true,
  uniform_signature_padding: true,
  empty_signature_pass: true,
  sheet_orientation_mismatch: true,
  calibration_sheet_turned: true,
  printer_not_checked: true,
  spine_thick: true,
  collation_marks_dense: true,
  collation_marks_obscured: true,
  vertical_writing_fallback: true,
  static_index_pages: true,
  line_overflow: true,
  text_outside_trim: true,
  chapter_folio_overlap: true,
  source_pdf_damaged: true,
  mixed_page_sizes: true,
  dropped_content: true,
  general: true,
};

/**
 * Every code without detail, plus typed notices. The core sets `informational`; several cases
 * carry the flag their kind would not get, so the surfaces are shown to follow the flag alone.
 */
const CASES: StructuredWarning[] = [
  ...(Object.keys(EVERY_CODE) as WarningCode[]).map((code) => ({
    code,
    message: `sample ${code} notice`,
    informational: false,
  })),
  {
    code: 'general',
    message: 'Markdown imported as 2 chapters.',
    informational: true,
    detail: {
      kind: 'import_structure_summary',
      format: 'markdown',
      split_rule: 'markdown_h1_chapters',
      part_count: 0,
      chapter_count: 2,
    },
  },
  {
    code: 'general',
    message: 'EPUB imported as 2 parts and 9 chapters.',
    informational: false,
    detail: {
      kind: 'import_structure_summary',
      format: 'epub',
      split_rule: 'epub_toc_parts_and_chapters',
      part_count: 2,
      chapter_count: 9,
    },
  },
  {
    code: 'general',
    message: 'no headings',
    informational: false,
    detail: { kind: 'import_no_headings_single_chapter', format: 'markdown' },
  },
  {
    code: 'general',
    message: 'untitled',
    informational: false,
    detail: { kind: 'import_untitled_headings', untitled_chapters: 2, untitled_parts: 0 },
  },
  {
    code: 'general',
    message: 'nav lists',
    informational: true,
    detail: { kind: 'epub_navigation_lists_skipped' },
  },
  {
    code: 'general',
    message: 'html policy',
    informational: false,
    detail: { kind: 'html_structure_policy_ignored' },
  },
  {
    code: 'general',
    message: 'links',
    informational: true,
    detail: { kind: 'markdown_links_stripped', count: 2 },
  },
  {
    code: 'line_overflow',
    message: 'flagged without detail',
    informational: true,
  },
];

async function storeWithImportWarning(warn: StructuredWarning) {
  const handle = createStudioStore({
    createClient: async () => createMockClient(),
    localStorage: null,
    sessionStorage: null,
    triggerDownload: vi.fn(),
  });
  const { store } = handle;
  await store.getState().connectClient();
  await store.getState().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));
  const structure = store.getState().structure!;
  store.setState({
    structure: {
      ...structure,
      structured_import_warnings: [warn],
      import_warnings: [warn.message],
      structured_warnings: [],
      warnings: [],
    },
    images: [],
    diagnostics: null,
    imposedOutput: null,
    inspectorHasOpened: false,
  });
  return handle;
}

describe('warning surfaces', () => {
  const handles: { dispose: () => void }[] = [];
  afterEach(() => {
    for (const h of handles.splice(0)) h.dispose();
  });

  it('keeps missing or clipped content ahead of layout advice in each output', () => {
    const diagnostics = { warnings: [], structured_warnings: CASES };
    const listed = collectEngineWarnings({ diagnostics }, defaultTranslator);
    const active = countedWarnings(listed);
    const risks = ['text_outside_trim', 'creep_clips_page', 'back_page_clipped', 'missing_glyphs', 'source_pdf_damaged', 'dropped_content'];
    const codes = (warnings: typeof active) => warnings.map((w) => w.code);
    const advice = listed.filter((w) => !isInformationalWarning(w) && !risks.includes(w.code));
    expect(codes(active)).toEqual([...risks, ...codes(advice)]);
    for (const kind of ['reading', 'imposed'] as const) {
      const shown = exportPreflightEngineWarnings(kind, { diagnostics }, defaultTranslator);
      const expected = kind === 'imposed' ? risks : ['text_outside_trim', 'missing_glyphs', 'source_pdf_damaged', 'dropped_content'];
      expect(codes(shown.slice(0, expected.length))).toEqual(expected);
    }
  });

  it('narrows blank pages, obscured bars and empty passes to the signature being printed', () => {
    const pass: StructuredWarning = {
      code: 'empty_signature_pass', message: 'Blank pass', informational: false,
      detail: { kind: 'empty_signature_pass', signature: 1, additional_signatures: [3, 5], backs_only: true },
    };
    const blank: StructuredWarning = {
      code: 'empty_signature_pass', message: 'Blank book pages', informational: false,
      detail: { kind: 'blank_signature_selection', signatures: [2, 4] },
    };
    const obscured: StructuredWarning = {
      code: 'collation_marks_obscured', message: 'Missing bar', informational: false,
      detail: { kind: 'collation_marks_obscured', signatures: [2, 4] },
    };
    const diagnostics = { warnings: [], structured_warnings: [pass, blank, obscured] };
    const sources = { diagnostics, imposedOutput: diagnostics };
    const signature = (signatureIndex: number) =>
      exportPreflightEngineWarnings('imposed', sources, defaultTranslator, { type: 'signature', signatureIndex });
    for (const index of [1, 3, 5]) {
      expect(signature(index)).toEqual([{ ...pass, detail: {
        kind: 'empty_signature_pass', signature: index, backs_only: true,
      } }]);
    }
    for (const index of [2, 4]) {
      expect(signature(index)).toEqual([
        { ...blank, detail: { kind: 'blank_signature_selection', signatures: [index] } },
        { ...obscured, detail: { kind: 'collation_marks_obscured', signatures: [index] } },
      ]);
    }
    expect(signature(6)).toEqual([]);
    expect(exportPreflightEngineWarnings('imposed', sources, defaultTranslator)).toEqual([pass, blank, obscured]);
    expect(exportPreflightEngineWarnings('reading', sources, defaultTranslator)).toEqual([]);
  });

  it('uses the sizes in the selected pages and then the prepared signature over the full source', () => {
    const mixed = (page: number): StructuredWarning => ({
      code: 'mixed_page_sizes', page, message: 'Mixed sizes', informational: false,
    });
    const structure = {
      warnings: [], structured_warnings: [], import_warnings: [], structured_import_warnings: [mixed(1)],
    };
    expect(collectEngineWarnings({ structure }, defaultTranslator)).toEqual([mixed(1)]);
    for (const selected of [[], [mixed(6)]]) {
      const diagnostics = { warnings: [], structured_warnings: selected };
      expect(collectEngineWarnings({ structure, diagnostics }, defaultTranslator)).toEqual(selected);
      for (const printed of [[], [mixed(9)]]) {
        const file = { bytes: new Uint8Array(), structured_warnings: printed };
        expect(exportPreflightEngineWarnings('imposed', { diagnostics }, defaultTranslator, {
          type: 'signature', signatureIndex: 2, file,
        })).toEqual(printed);
      }
    }
  });

  it('lists missing streams ahead of recovered streams even on the same source page', () => {
    const recovered: StructuredWarning[] = Array.from({ length: 8 }, (_, i) => ({
      code: 'source_pdf_damaged', page: i + 1, message: 'Recovered', informational: false,
      detail: { kind: 'source_pdf_recovered_streams', page: i + 1, count: 2 },
    }));
    const missing: StructuredWarning = {
      code: 'source_pdf_damaged', page: 8, message: 'Missing', informational: false,
      detail: { kind: 'source_pdf_undecodable_streams', page: 8, count: 1 },
    };
    const imposedOutput = { warnings: [], structured_warnings: [...recovered, missing] };
    const warnings = exportPreflightEngineWarnings('imposed', { imposedOutput }, defaultTranslator);
    expect(warnings).toEqual([missing, ...recovered]);
  });

  it('keeps all damaged source pages in the Inspector but checks only the rendered pages before download', () => {
    const pageWarning = (page: number): StructuredWarning => ({
      code: 'source_pdf_damaged', page, message: 'Source damage', informational: false,
      detail: { kind: 'source_pdf_damaged', page },
    });
    const unverified: StructuredWarning = {
      code: 'general', page: 6, message: 'Unknown filter', informational: false,
      detail: { kind: 'source_pdf_unknown_filter', page: 6 },
    };
    const all = [pageWarning(3), pageWarning(7), unverified];
    const diagnostics = { warnings: [], structured_warnings: all };
    for (const selected of [[], [all[1]], [all[2]], all]) {
      const imposedOutput = { warnings: [], structured_warnings: selected };
      const sources = { diagnostics, volumeSettings: diagnostics, imposedOutput };
      expect(collectEngineWarnings(sources, defaultTranslator)).toEqual(all);
      expect(exportPreflightEngineWarnings('reading', sources, defaultTranslator)).toEqual(all);
      expect(exportPreflightEngineWarnings('imposed', sources, defaultTranslator)).toEqual(selected);
      for (const printed of [[], [all[0]], [all[1]], [all[2]]]) {
        const file = { bytes: new Uint8Array(), structured_warnings: printed };
        for (const delivery of [
          { type: 'signature', signatureIndex: 1, file },
          { type: 'all_signatures_zip', file },
        ] as const) {
          expect(exportPreflightEngineWarnings('imposed', sources, defaultTranslator, delivery)).toEqual(printed);
        }
      }
    }
  });

  it('puts the reviewed source pages first while inspecting a reprint without hiding other pages', () => {
    const warnings: StructuredWarning[] = Array.from({ length: 300 }, (_, i) => ({
      code: 'source_pdf_damaged', page: i + 1, message: 'Damaged page', informational: false,
      detail: { kind: 'source_pdf_damaged', page: i + 1 },
    }));
    warnings[284] = {
      code: 'general', page: 285, message: 'Unknown filter', informational: false,
      detail: { kind: 'source_pdf_unknown_filter', page: 285 },
    };
    const diagnostics = { warnings: [], structured_warnings: warnings };
    const pages = [warnings[296], warnings[284]];
    for (const target of [19, 'zip'] as const) {
      const printReport = { target, warnings: pages };
      const inspected = collectEngineWarnings({ diagnostics, printReport }, defaultTranslator);
      expect(inspected).toHaveLength(warnings.length);
      expect(inspected.slice(0, pages.length)).toEqual(pages.map((w) => ({ ...w, printTarget: target })));
      expect(inspected.slice(pages.length)).toEqual(warnings.filter((w) => !pages.includes(w)));
    }
    expect(collectEngineWarnings({ diagnostics }, defaultTranslator)).toEqual(warnings);
  });

  it('shows an empty pass only in exports containing the affected signature', () => {
    const warning: StructuredWarning = {
      code: 'empty_signature_pass', page: 9, message: 'Blank pass', informational: false,
      detail: { kind: 'empty_signature_pass', signature: 2, backs_only: true },
    };
    const diagnostics = { warnings: [], structured_warnings: [warning] };
    const sources = { diagnostics, imposedOutput: diagnostics };
    const signature = (signatureIndex: number) =>
      exportPreflightEngineWarnings('imposed', sources, defaultTranslator, { type: 'signature', signatureIndex });
    expect(signature(1)).toEqual([]);
    expect(signature(2)).toEqual([warning]);
    expect(exportPreflightEngineWarnings('imposed', sources, defaultTranslator)).toEqual([warning]);
    expect(exportPreflightEngineWarnings('reading', sources, defaultTranslator)).toEqual([]);
  });

  it.each([
    ['text_outside_trim', 'text_outside_trim'],
    ['chapter_folio_overlap', 'chapter_folio_overlap'],
    ['line_overflow', 'added_page_text_overflow'],
  ] as const)(
    'keeps separate %s page links (%s) and selects only the pages in the requested file',
    (code, kind) => {
      const onPage = (page: number, signatures: number[]): StructuredWarning => ({
        code, message: 'Title', page, informational: false,
        detail: kind === 'added_page_text_overflow'
          ? { kind, added_page_id: 'p1', page_kind: 'dedication', sample: 'Title', signatures }
          : { kind, sample: 'Title', signatures },
      });
      const diagnostics = {
        warnings: [],
        structured_warnings: [onPage(1, [1, 2]), onPage(4, []), onPage(5, [3])],
      };
      const sources = { diagnostics, imposedOutput: diagnostics };
      const pages = (list: { page?: number | null }[]) => list.map((w) => w.page);
      const warnings = (kind: 'reading' | 'imposed', signatureIndex?: number) =>
        exportPreflightEngineWarnings(kind, sources, defaultTranslator,
          signatureIndex ? { type: 'signature', signatureIndex } : undefined);
      expect(collectEngineWarnings(sources, defaultTranslator).map((w) => w.page)).toEqual([1, 4, 5]);
      expect(pages(warnings('reading'))).toEqual([1, 4, 5]);
      expect(pages(warnings('imposed'))).toEqual([1, 5]);
      expect(pages(warnings('imposed', 2))).toEqual([1]);
      expect(pages(warnings('imposed', 3))).toEqual([5]);
      expect(warnings('imposed', 4)).toEqual([]);
    },
  );

  it('uses the current Quick Preview until a full compile, but never to gate exports', async () => {
    const note = CASES.find((w) => w.informational)!;
    const glyph: StructuredWarning = {
      code: 'missing_glyphs',
      message: 'Missing glyph',
      detail: { kind: 'missing_glyphs', distinct_count: 1, samples: "'真' (U+771F)" },
      informational: false,
    };
    const fallback: StructuredWarning = {
      code: 'general',
      message: 'Requested family unavailable',
      detail: { kind: 'font_fallback', requested_font: 'Book Serif', loaded_fonts: 'Other Serif' },
      informational: false,
    };
    const handle = await storeWithImportWarning(note);
    handles.push(handle);
    const { store } = handle;
    const chapterPreview = {
      ...makePreview(1),
      structured_warnings: [
        note,
        glyph,
        fallback,
        { ...fallback, detail: null, message: 'Temporary preview window' },
      ],
    };
    store.setState({ chapterPreview });
    const state = store.getState();
    state.openInspector();
    expect(store.getState().inspectorReveal?.section).toBe('warnings');
    expect(collectCountedEngineWarnings(state, defaultTranslator)).toEqual([
      { ...glyph, uiKind: 'preview' },
      { ...fallback, uiKind: 'preview' },
    ]);
    expect(collectEngineWarnings(state, defaultTranslator)).toHaveLength(3);
    for (const kind of ['reading', 'imposed'] as const) {
      expect(exportPreflightEngineWarnings(kind, state, defaultTranslator)).toEqual([]);
    }

    const clean = { warnings: [], structured_warnings: [] };
    expect(collectCountedEngineWarnings({ chapterPreview, diagnostics: clean }, defaultTranslator)).toEqual([]);
    expect(
      collectCountedEngineWarnings(
        { chapterPreview, diagnostics: { warnings: [], structured_warnings: [glyph] } },
        defaultTranslator,
      ),
    ).toEqual([glyph]);
    expect(collectCountedEngineWarnings({ chapterPreview: makePreview(2) }, defaultTranslator)).toEqual([]);
  });

  it('reads the core flag and nothing else', () => {
    for (const warn of CASES) {
      expect(isInformationalWarning(warn)).toBe(warn.informational);
    }
    // The same kind lands on both sides when the flag differs.
    const summaries = CASES.filter((w) => w.detail?.kind === 'import_structure_summary');
    expect(new Set(summaries.map(isInformationalWarning))).toEqual(new Set([true, false]));
    // A warning the Studio makes itself carries no flag and always counts.
    expect(isInformationalWarning({})).toBe(false);
  });

  it.each(CASES.map((w, i) => [`${i} ${w.detail?.kind ?? w.code}`, w] as const))(
    '%s: the Inspector lists it, and every count, tip, gate, and first-open choice follows the core flag',
    async (_label, warn) => {
      const { tp } = defaultTranslator;
      const counted = !warn.informational;
      const n = counted ? 1 : 0;
      const handle = await storeWithImportWarning(warn);
      handles.push(handle);
      const { store } = handle;
      const structure = store.getState().structure;

      // The Craft Inspector lists every notice; its badge counts only counted ones.
      const listed = collectEngineWarnings({ structure }, defaultTranslator);
      expect(listed).toHaveLength(1);
      expect(countedWarnings(listed)).toHaveLength(n);

      // Status bar total, tip, and the sections its button opens.
      const engine = collectCountedEngineWarnings({ structure }, defaultTranslator);
      expect(engine).toHaveLength(n);
      const tally = statusWarningTally(engine.length, 0, tp);
      expect(tally.total).toBe(n);
      expect(tally.tip).toBe(counted ? tp('status.layoutWarnings', 1) : undefined);
      expect(tally.sections.includes('warnings')).toBe(counted);
      const withImages = statusWarningTally(engine.length, 2, tp);
      expect(withImages.total).toBe(n + 2);
      expect(withImages.reveal).toBe(counted ? 'warnings' : 'images');

      // Export preflight and the export gate read compile diagnostics through the same helper;
      // the Reading PDF is never imposed, so it leaves imposition warnings out.
      const asDiagnostic = { warnings: [warn.message], structured_warnings: [warn] };
      expect(
        exportPreflightEngineWarnings('imposed', { diagnostics: asDiagnostic }, defaultTranslator),
      ).toHaveLength(n);
      expect(
        exportPreflightEngineWarnings('reading', { diagnostics: asDiagnostic }, defaultTranslator),
      ).toHaveLength(isSheetImpositionOnlyWarning(warn) ? 0 : n);

      // The first plain Inspector open picks the warnings section only for a counted warning.
      store.getState().openInspector();
      expect(store.getState().inspectorOpenSections.includes('warnings')).toBe(counted);
      expect(store.getState().inspectorReveal?.section === 'warnings').toBe(counted);

      // Diagnostic reports and the Settings count use the same split.
      const split = splitStructureWarnings(structure!);
      expect(split.warnings).toHaveLength(n);
      expect(split.notes).toHaveLength(1 - n);
      const issue = buildGithubIssueDiagnostics({
        runtime: null,
        structure,
        problems: [],
        traces: [],
        now: new Date(0),
        userAgent: 'test',
      });
      expect(issue).toContain(`Import and structure warnings: ${n}`);
    },
  );
});
