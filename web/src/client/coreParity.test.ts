import { readdirSync, readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';
import { buildSampleFontZip, buildSamplePdf } from '../../e2e/fixtures';
import { DEFAULT_FONT_FAMILY } from '@/client/fontSummary';
import { matchedSheetPresetId, SHEET_PRESETS } from '@/client/sheetPresets';
import { buildSignatureRuns, signatureSlot } from '@/features/canvas/signatureRuns';
import type { CoreCommand } from '@/client/generated/core';
import type {
  BookDiagnostics,
  ChapterBreakReport,
  ChapterPreview,
  ChapterView,
  DuplexMode,
  ImpositionPreviewResult,
  PageOrnamentPatch,
  ReplaceReport,
  SettingFields,
  SettingResetFields,
  SignaturePlan,
  SplitLiteraryResult,
  StructuredWarning,
  StructureReport,
  VolumeSettingsView,
} from '@/client/types';
import {
  decodeOutputSide,
  encodeOutputSide,
  sheetLocationForPage,
} from '@/features/canvas/spreadMath';
import { MISSING_GLYPH_SAMPLE_CAP } from '@/features/canvas/textViewCues';
import { imageResetDefaults } from '@/features/illustrations';
import {
  buildBookOptionsSections,
  computeBookPreviewNotes,
} from '@/features/bookOptions';
import { BOOK_OPTIONS_RESET_FIELDS } from '@/features/bookOptions/bookOptions.options';
import { accentPresetFor, customInkInput, usesDefaultTocTitle } from '@/features/bookOptions/bookOptionsModel';
import { chapterLabelText, labelLineType, labelWordFor } from '@/features/bookOptions/previewType';
import { BOOK_PAGES_RESET_FIELDS } from '@/features/bookPages/bookPages.options';
import { pageStackHasGap } from '@/features/bookPages/bookPagesModel';
import { makeTestVolumeSettings } from '@/state/store/testFixtures';
import { getOptionsBound, walkSectionFields } from '@/ui';
import { buildDefaultSewing, buildImposeOptionsSections } from '@/features/imposeOptions';
import { IMPOSE_OPTIONS_RESET_FIELDS } from '@/features/imposeOptions/imposeOptions.options';
import { PAGE_PAPER_RESET_FIELDS } from '@/features/pagePaper/pagePaper.options';
import { markDash, markInk } from '@/features/imposeFigures/ImposePreview';
import { frameAt } from '@/features/imposeFigures/imposePreviewStage';
import { collectEngineWarnings } from '@/features/panels/inspectorWarnings';
import { buildSignaturesSections } from '@/features/signatures/signatures.options';
import { SIGNATURES_RESET_FIELDS } from '@/features/signatures/signaturesModel';
import { defaultTranslator } from '@/i18n';
import { BOOKLESS_IMPOSITION, BOOKLESS_SHEET_RANGE } from '@/features/ribbon/booklessImposition';
import {
  DEFAULT_IMPORT_BOUNDS,
  ENGINE_MAX_UNDO_DEPTH,
  MANUSCRIPT_ACCEPT,
  sheetSizeSlug,
  sniffDroppedFileKind,
} from '@/state/store/helpers';
import { estimateSpineThicknessMm } from '@/state/store/renderSlice';
import { TEST_CONTRACT_BOUNDS } from '@/state/store/testFixtures';
import {
  WasmQuireSession,
  find_colliding_asset_name,
  font_mime_for_name,
  font_upload_name,
  initSync,
  normalized_asset_key,
  resettable_settings,
  validate_font_upload,
} from '@/wasm-pkg/quire_wasm.js';

const REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../..');

function readRust(relPath: string): string {
  return readFileSync(path.join(REPO_ROOT, relPath), 'utf8');
}

function parseRustNumber(raw: string): number {
  return Number(raw.replace(/_/g, ''));
}

interface RustFoldCell {
  half: 'Front' | 'Back';
  offset: number;
}

function parseFoldTable(rustSource: string, constName: string): RustFoldCell[] {
  const start = rustSource.indexOf(`const ${constName}:`);
  if (start < 0) throw new Error(`Missing Rust fold table: ${constName}`);
  const end = rustSource.indexOf('];', start);
  const block = rustSource.slice(start, end);
  const cells: RustFoldCell[] = [];
  const cellRe = /half:\s*SheetHalf::(Front|Back),\s*offset:\s*(\d+)/g;
  for (const m of block.matchAll(cellRe)) {
    cells.push({
      half: m[1] as 'Front' | 'Back',
      offset: Number(m[2]),
    });
  }
  return cells;
}

describe('quire-core mirror parity', () => {
  it('keeps the compile limits test fixture equal to crates/quire-core/src/typeset/mod.rs', () => {
    const rust = readRust('crates/quire-core/src/typeset/mod.rs');
    const bounds = readRust('crates/quire-core/src/model/bounds.rs');
    const maxWords = /pub const MAX_COMPILE_WORDS: usize = ([0-9_]+);/.exec(rust);
    const maxPages = /pub const MAX_COMPILE_EST_PAGES: usize = ([0-9_]+);/.exec(rust);
    const lowWords = /fn max_compile_words[\s\S]*?Self::LowMemory => ([0-9_]+),/.exec(rust);
    const lowPages = /fn max_compile_est_pages[\s\S]*?Self::LowMemory => ([0-9_]+),/.exec(rust);
    const perPage = /pub const WORDS_PER_OVERRIDE_PAGE: usize = ([0-9_]+);/.exec(bounds);
    const full = {
      max_words: parseRustNumber(maxWords![1]),
      max_pages: parseRustNumber(maxPages![1]),
    };

    expect(TEST_CONTRACT_BOUNDS.compile).toEqual({
      low_memory: {
        max_words: parseRustNumber(lowWords![1]),
        max_pages: parseRustNumber(lowPages![1]),
      },
      balanced: full,
      fast: full,
      words_per_override_page: parseRustNumber(perPage![1]),
    });
  });

  it('matches ENGINE_MAX_UNDO_DEPTH against crates/quire-core/src/policy.rs', () => {
    const rust = readRust('crates/quire-core/src/policy.rs');
    const match = /pub const MAX_UNDO_DEPTH: usize = ([0-9_]+);/.exec(rust);
    expect(match).not.toBeNull();
    expect(ENGINE_MAX_UNDO_DEPTH).toBe(parseRustNumber(match![1]));
    expect(TEST_CONTRACT_BOUNDS.edit.max_undo_depth).toBe(parseRustNumber(match![1]));
  });

  it('matches estimateSpineThicknessMm against crates/quire-core/src/structure/mod.rs', () => {
    const rust = readRust('crates/quire-core/src/structure/mod.rs');
    const fnSlice = rust.slice(rust.indexOf('pub fn estimate_spine_thickness_mm'));
    expect(fnSlice).toContain('let leaves = padded_pages.div_ceil(2) as f64;');
    expect(fnSlice).toContain('((leaves * paper_caliper_mm) * 10.0).round() / 10.0');

    for (const [pages, caliper, expected] of [
      [0, 0.105, 0],
      [1, 0.105, 0.1],
      [16, 0.105, 0.8],
      [200, 0.105, 10.5],
      [201, 0.105, 10.6],
      [128, 0.08, 5.1],
    ] as const) {
      expect(estimateSpineThicknessMm(pages, caliper)).toBe(expected);
    }
  });

  it('matches spreadMath sheetLocationForPage against every Rust fold table', () => {
    const rust = readRust('crates/quire-core/src/impose/fold/cells.rs');
    const formats = [
      { name: 'FOLIO', pps: 4, sheetsPerSig: [4, 3] },
      { name: 'QUARTO', pps: 8, sheetsPerSig: [2, 2] },
      { name: 'OCTAVO', pps: 16, sheetsPerSig: [2, 1] },
      { name: 'SEXTODECIMO', pps: 32, sheetsPerSig: [1, 1] },
    ] as const;

    for (const fmt of formats) {
      const frontCells = parseFoldTable(rust, `${fmt.name}_FRONT_LTR`);
      const backCells = parseFoldTable(rust, `${fmt.name}_BACK_LTR`);
      expect(frontCells.length).toBe(fmt.pps / 2);
      expect(backCells.length).toBe(fmt.pps / 2);

      const totalSheets = fmt.sheetsPerSig.reduce((a, b) => a + b, 0);
      const paddedPages = totalSheets * fmt.pps;
      const frontFlyleaves = 2;
      const leadingBlanks = 1;
      const logicalPages = paddedPages - frontFlyleaves - leadingBlanks - 2;
      const plan: SignaturePlan = {
        logical_pages: logicalPages,
        padded_pages: paddedPages,
        blank_pages: 3,
        pages_per_sheet: fmt.pps,
        front_flyleaf_pages: frontFlyleaves,
        back_flyleaf_pages: 0,
        leading_blank_pages: leadingBlanks,
        trailing_blank_pages: 2,
        sheets_per_sig: [...fmt.sheetsPerSig],
        minimum_sheets: totalSheets,
        total_sheets: totalSheets,
      };

      const expectedByPhysicalPage = new Map<number, { sheetNum: number; side: 'front' | 'back' }>();
      let pageBase = 1;
      let sheetBase = 0;
      const half = fmt.pps / 2;
      for (const sheets of fmt.sheetsPerSig) {
        const sigPages = sheets * fmt.pps;
        for (let s = 0; s < sheets; s++) {
          const sheetNum = sheetBase + s + 1;
          for (const [side, cells] of [
            ['front', frontCells],
            ['back', backCells],
          ] as const) {
            for (const cell of cells) {
              const rel =
                cell.half === 'Front'
                  ? half * s + cell.offset
                  : sigPages - half - half * s + cell.offset;
              expectedByPhysicalPage.set(pageBase + rel, { sheetNum, side });
            }
          }
        }
        pageBase += sigPages;
        sheetBase += sheets;
      }

      for (let logical = 1; logical <= logicalPages; logical++) {
        const physical = frontFlyleaves + leadingBlanks + logical;
        expect(sheetLocationForPage(plan, logical), `${fmt.name} p.${logical}`).toEqual(
          expectedByPhysicalPage.get(physical),
        );
      }
    }
  });

  it('locates both sides of each sheet in the PDF actually emitted by every duplex pass', async () => {
    const { getDocument } = await import('pdfjs-dist/legacy/build/pdf.mjs');
    initSync({ module: readFileSync(path.join(REPO_ROOT, 'web/src/wasm-pkg/quire_wasm_bg.wasm')) });
    const s = new WasmQuireSession();
    try {
      const run = (cmd: object) => JSON.parse(s.execute_command(JSON.stringify(cmd)));
      s.import_source_named('sides.pdf', buildSamplePdf({ title: 'Probe', pages: 20 }));
      const modes: DuplexMode[] = ['duplex', 'fronts_only', 'backs_only', 'manual_duplex'];
      for (const mode of modes) {
        for (const reverse of [true, false]) {
          const patch = {
            format: 'folio', sheets_per_signature: 3, duplex_mode: mode, reverse_manual_backs: reverse,
          };
          run({ set_imposition: { volume_id: 1, patch } });
          const { plan } = run({ impose_pdf: { volume_id: 1 } }) as { plan: SignaturePlan };
          const task = getDocument({ data: s.last_imposed_pdf(), useSystemFonts: true });
          try {
            const pdf = await task.promise;
            const sheets = plan.total_sheets;
            const single = mode === 'fronts_only' || mode === 'backs_only';
            expect(pdf.numPages).toBe(sheets * (single ? 1 : 2));
            for (let idx = 0; idx < pdf.numPages; idx++) {
              const page = await pdf.getPage(idx + 1);
              const { items } = await page.getTextContent();
              const text = items.map(item => 'str' in item ? item.str : '').join(' ');
              const labels = Array.from(text.matchAll(/Page (\d+)/g), m => Number(m[1]));
              expect(labels, mode).toHaveLength(2);
              const side = decodeOutputSide(idx, sheets, mode, reverse);
              for (const number of labels) {
                expect(sheetLocationForPage(plan, number), mode).toEqual(side);
              }
              expect(encodeOutputSide(side.sheetNum, side.side, sheets, mode, reverse)).toBe(idx);
            }
          } finally {
            await task.destroy();
          }
        }
      }
    } finally {
      s.free();
    }
  });

  it('finds and splits chapter breaks in a manuscript and refuses both on a PDF, as native does', () => {
    initSync({ module: readFileSync(path.join(REPO_ROOT, 'web/src/wasm-pkg/quire_wasm_bg.wasm')) });
    const book = new WasmQuireSession();
    const pdf = new WasmQuireSession();
    try {
      const run = <T,>(s: WasmQuireSession, cmd: CoreCommand) =>
        JSON.parse(s.execute_command(JSON.stringify(cmd))) as T;
      book.import_source_named(
        'serial.md',
        new TextEncoder().encode('# Serial\n\nOpening words.\n\nChapter 2\n\nMore words.\n'),
      );
      const report = run<ChapterBreakReport>(book, { find_chapter_breaks: { rule: 'chapter_label' } });
      expect(report.candidates.map((c) => [c.block_index, c.title, c.unavailable ?? null])).toEqual([
        [1, 'Chapter 2', null],
      ]);
      const splitAt = (dryRun: boolean) =>
        run<SplitLiteraryResult>(book, {
          organize_literary: {
            split_at: {
              points: [{ node_id: report.candidates[0]!.node_id, block_index: 1 }],
              expected_state_version: report.state_version,
              dry_run: dryRun,
            },
          },
        });
      const preview = splitAt(true);
      expect(preview.state_version).toBe(report.state_version);
      const split = splitAt(false);
      expect(split.chapters.map((c) => c.title)).toEqual(['Serial', 'Chapter 2']);
      expect(split.chapters).toEqual(preview.chapters);
      expect(() => run(book, { find_chapter_breaks: { rule: { regex: { pattern: '(' } } } })).toThrow(
        expect.objectContaining({
          structured: expect.objectContaining({ code: 'invalid_input', reason: 'invalid_pattern' }),
        }),
      );

      pdf.import_source_named('scan.pdf', buildSamplePdf({ title: 'Scan', pages: 4 }));
      for (const cmd of [
        { split_paragraph: { node_id: 1, block_index: 0, char_offset: 3 } },
        { join_paragraph: { node_id: 1, block_index: 1 } },
        { move_figure: { node_id: 1, block_index: 1, direction: 'up' } },
        { find_chapter_breaks: { rule: 'chapter_label' } },
        {
          organize_literary: {
            split_at: { points: [{ node_id: 1, block_index: 1, keep_block: false }] },
          },
        },
      ] satisfies CoreCommand[]) {
        expect(() => run(pdf, cmd)).toThrow(
          expect.objectContaining({
            structured: expect.objectContaining({ code: 'unsupported_for_pdf' }),
          }),
        );
      }
    } finally {
      book.free();
      pdf.free();
    }
  });

  it('previews and applies a pattern replace as one step, and refuses a broken one or a PDF, as native does', () => {
    initSync({ module: readFileSync(path.join(REPO_ROOT, 'web/src/wasm-pkg/quire_wasm_bg.wasm')) });
    const book = new WasmQuireSession();
    const pdf = new WasmQuireSession();
    try {
      const run = <T,>(s: WasmQuireSession, cmd: CoreCommand) =>
        JSON.parse(s.execute_command(JSON.stringify(cmd))) as T;
      const replace = (s: WasmQuireSession, find: string, dry_run: boolean, regex = true) =>
        run<ReplaceReport>(s, { edit_text: { replace: {
          find, replace: '$2 $1 ($$)', dry_run, options: { case_sensitive: true, include_titles: true, regex },
        } } });
      const runs = () => run<ChapterView>(book, {
        read_chapter: { node_id: 1, offset: 0, limit: 10, include_inlines: true },
      }).blocks[0]!.inlines;
      book.import_source_named(
        'names.md',
        new TextEncoder().encode('# Names\n\nSmith, John and *Doe, Jane* met.\n'),
      );
      const written = runs();

      // The same characters are a pattern only where the option says so.
      expect(replace(book, String.raw`(\w+), (\w+)`, true, false).replacements).toBe(0);
      const preview = replace(book, String.raw`(\w+), (\w+)`, true);
      expect(preview.replacements).toBe(2);
      expect(preview.samples[0]!.segments!.flatMap((s) => s.after ?? [])).toEqual(['John Smith ($)', 'Jane Doe ($)']);
      expect(runs()).toEqual(written);
      expect(replace(book, String.raw`(\w+), (\w+)`, false).replacements).toBe(2);
      expect(runs()).toEqual([
        { type: 'text', data: 'John Smith ($) and ' },
        { type: 'emphasis', data: [{ type: 'text', data: 'Jane Doe ($)' }] },
        { type: 'text', data: ' met.' },
      ]);
      run(book, 'undo');
      expect(runs()).toEqual(written);

      for (const [pattern, reason] of [
        ['Chapter (', 'invalid_pattern'],
        [String.raw`(\w{100}){100}`, 'pattern_too_complex'],
      ] as const) {
        expect(() => replace(book, pattern, true), pattern).toThrow(
          expect.objectContaining({
            structured: expect.objectContaining({ code: 'invalid_input', reason }),
          }),
        );
      }
      pdf.import_source_named('scan.pdf', buildSamplePdf({ title: 'Scan', pages: 4 }));
      expect(() => replace(pdf, String.raw`\d+`, true)).toThrow(
        expect.objectContaining({
          structured: expect.objectContaining({ code: 'unsupported_for_pdf' }),
        }),
      );
    } finally {
      book.free();
      pdf.free();
    }
  });

  it('shows the source references the engine actually placed, including repeated and fallback pages', () => {
    initSync({ module: readFileSync(path.join(REPO_ROOT, 'web/src/wasm-pkg/quire_wasm_bg.wasm')) });
    const session = new WasmQuireSession();
    try {
      const all = Array.from({ length: 12 }, (_, index) => index + 1);
      for (const [page_range, expected] of [
        [null, all],
        ['+7-+8, +3, 5-6', [7, 8, 3, 5, 6]],
        ['10-, 5, 5-7, 7', [10, 11, 12, 5, 5, 6, 7, 7]],
        ['2-13', all],
        ['2-,'.repeat(1000) + '2-', all],
      ] as const) {
        for (const format of ['folio', 'quarto', 'octavo', 'sextodecimo']) {
          const spec = {
            ...makeTestVolumeSettings().imposition,
            format, page_range, sheets_per_signature: 1, front_flyleaves: 1, back_flyleaves: 2,
            blank_placement: 'split',
          };
          const { plan } = JSON.parse(session.execute_command(JSON.stringify({
            preview_imposition: { spec, query: { logical_pages: all.length } },
          }))) as ImpositionPreviewResult;
          const runs = buildSignatureRuns(plan, { emptyLabel: 'blank' });
          const slots = runs.flatMap((run) => {
            const cells = Array.from({ length: run.pageCount }, (_, i) => signatureSlot(plan, run.pageOffset + i));
            const pages = cells.filter((slot) => typeof slot === 'number');
            expect(run.startPage).toBe(pages[0] ?? null);
            return cells;
          });
          expect(slots.filter((slot) => typeof slot === 'number')).toEqual(expected);
          expect(slots.filter((slot) => slot === 'blank')).toHaveLength(plan.blank_pages);
          expect(slots.filter((slot) => slot === 'front_flyleaf')).toHaveLength(plan.front_flyleaf_pages);
          expect(slots.filter((slot) => slot === 'back_flyleaf')).toHaveLength(plan.back_flyleaf_pages);
        }
      }
    } finally {
      session.free();
    }
  });

  it('matches DEFAULT_FONT_FAMILY and the image and sewing defaults against quire-core Default impls', () => {
    const layoutRust = readRust('crates/quire-core/src/model/layout.rs');
    const impositionRust = readRust('crates/quire-core/src/model/imposition.rs');

    expect(layoutRust).toContain(`pub const BUNDLED_DEFAULT_FONT: &str = "${DEFAULT_FONT_FAMILY}";`);
    const imageDefault = layoutRust.slice(
      layoutRust.indexOf('impl Default for ImageSpec'),
      layoutRust.indexOf('pub struct LayoutSpec'),
    );
    const resetDefaults = imageResetDefaults(TEST_CONTRACT_BOUNDS);
    expect(imageDefault).toContain('placement: ImagePlacement::Inline');
    expect(imageDefault).toContain(`grayscale: ${resetDefaults.grayscale}`);
    expect(imageDefault).toContain(`contrast: ${resetDefaults.contrast}.0`);
    expect(imageDefault).toContain(`brightness: ${resetDefaults.brightness}.0`);
    expect(imageDefault).toContain(`width_percent: ${resetDefaults.width_percent}.0`);
    expect(imageDefault).toContain(
      `cap_to_natural_size: ${resetDefaults.cap_to_natural_size}`,
    );
    expect(imageDefault).toContain('caption_override: None');
    expect(imageDefault).toContain('rotation: ImageRotation::Deg0');
    expect(imageDefault).toContain('alignment: ImageAlignment::Center');
    expect(imageDefault).toContain('plate_fit: PageArtworkFit::Margins');
    expect(imageDefault).toContain(`zoom: ${resetDefaults.zoom}.0`);
    expect(imageDefault).toContain(`offset_x: ${resetDefaults.offset_x}.0`);
    expect(imageDefault).toContain(`offset_y: ${resetDefaults.offset_y}.0`);

    const defaultSewing = buildDefaultSewing(TEST_CONTRACT_BOUNDS.imposition);
    const sewingDefault = impositionRust.slice(
      impositionRust.indexOf('impl Default for SewingMarksSpec'),
      impositionRust.indexOf('impl SewingMarksSpec'),
    );
    expect(sewingDefault).toContain('BOUNDS.imposition.default_sewing_mode');
    expect(sewingDefault).toContain(`stations: ${defaultSewing.stations}`);
    expect(sewingDefault).toContain(`margin_mm: ${defaultSewing.margin_mm}.0`);
    expect(sewingDefault).toContain(`tape_width_mm: ${defaultSewing.tape_width_mm}.0`);
    expect(sewingDefault).toContain('BOUNDS.imposition.default_sewing_style');
  });

  it('keeps release WASM stubs aligned with named imports in the worker and typechecked tests', () => {
    const releaseYml = readRust('.github/workflows/release.yml');
    const realDts = readRust('web/src/wasm-pkg/quire_wasm.d.ts');

    // The release build runs tsc over all of src, including tests that initialize WASM synchronously.
    const src = path.join(REPO_ROOT, 'web/src');
    const namedImports = new Set<string>();
    const wasmImports = /import\s+(?:\w+\s*,\s*)?\{([^{}]+)\}\s*from\s*['"][^'"]+\/wasm-pkg\/quire_wasm\.js['"]/g;
    for (const file of readdirSync(src, { recursive: true, encoding: 'utf8' })) {
      if (!/\.tsx?$/.test(file)) continue;
      const source = readFileSync(path.join(src, file), 'utf8');
      for (const [, names] of source.matchAll(wasmImports)) {
        for (const name of names.split(',')) {
          const symbol = name.trim().split(/\s+as\s+/)[0];
          if (symbol && !symbol.startsWith('type ')) namedImports.add(symbol);
        }
      }
    }
    expect(namedImports).toContain('initSync');
    expect(namedImports).toContain('quire_version');

    const jsStubMatch = /cat <<'EOF' > src\/wasm-pkg\/quire_wasm\.js\n([\s\S]*?)\n\s*EOF/.exec(
      releaseYml,
    );
    const dtsStubMatch = /cat <<'EOF' > src\/wasm-pkg\/quire_wasm\.d\.ts\n([\s\S]*?)\n\s*EOF/.exec(
      releaseYml,
    );
    expect(jsStubMatch).not.toBeNull();
    expect(dtsStubMatch).not.toBeNull();

    for (const sym of namedImports) {
      const exportRe = new RegExp(`export\\s+(?:function|class|const)\\s+${sym}\\b`);
      expect(jsStubMatch![1], `quire_wasm.js stub missing export ${sym}`).toMatch(exportRe);
      expect(dtsStubMatch![1], `quire_wasm.d.ts stub missing export ${sym}`).toMatch(exportRe);

      // Verify function return types in release.yml's .d.ts stub match the real wasm-bindgen output.
      const realFn = new RegExp(`export\\s+function\\s+${sym}\\s*\\([^)]*\\)\\s*:\\s*([^;]+);`).exec(
        realDts,
      );
      if (realFn) {
        const stubFn = new RegExp(
          `export\\s+function\\s+${sym}\\s*\\([^)]*\\)\\s*:\\s*([^;]+);`,
        ).exec(dtsStubMatch![1]);
        expect(stubFn, `quire_wasm.d.ts stub missing typed signature for ${sym}`).not.toBeNull();
        const realRet = realFn[1].trim();
        const stubRet = stubFn![1].trim();
        if (realRet === 'any') {
          expect(['any', 'unknown']).toContain(stubRet);
        } else {
          expect(stubRet, `return type drift for ${sym} in release.yml`).toBe(realRet);
        }
      }
    }
  });

  it('takes the chapter label word and the custom ink verdict from quire-core through WASM', () => {
    initSync({ module: readFileSync(path.join(REPO_ROOT, 'web/src/wasm-pkg/quire_wasm_bg.wasm')) });
    const s = new WasmQuireSession();
    try {
      const book = '---\ntitle: Livre\nlang: fr\n---\n\n# Un\n\nTexte.\n';
      s.import_source_named('livre.md', new TextEncoder().encode(book));
      const run = (cmd: object) => JSON.parse(s.execute_command(JSON.stringify(cmd))) as VolumeSettingsView;

      // A French book previews its own word even in an English Studio.
      const settings = run({ get_volume_settings: { volume_id: 1 } });
      expect(settings.default_chapter_label).toEqual({ before: 'Chapitre ', after: '' });
      const word = labelWordFor(settings.layout.chapter_label_text, settings.default_chapter_label);
      expect(chapterLabelText('labeled_roman', word, 12)).toBe('Chapitre XII');

      // Core is the one validator: the typed form the field sends is accepted or refused there.
      const setInk = (typed: string) =>
        run({ set_typography: { volume_id: 1, patch: { accent_color: customInkInput(typed) } } });
      expect(setInk(' 7a1f5c ').layout.accent_color).toBe('#7A1F5C');
      for (const bad of ['#zzz', 'red', '#12345', '#1234567', '#8B2626FF']) {
        let reason: unknown = null;
        try {
          setInk(bad);
        } catch (err) {
          reason = (err as { structured?: { reason?: string } }).structured?.reason;
        }
        expect(reason, bad).toBe('invalid_color');
      }
      const after = run({ get_volume_settings: { volume_id: 1 } });
      expect(after.layout.accent_color).toBe('#7A1F5C');
      expect(accentPresetFor(after.layout.accent_color)).toBeNull();
    } finally {
      s.free();
    }
  });

  it('resets settings through reset_settings as one undo step, the same call an MCP agent makes', () => {
    initSync({ module: readFileSync(path.join(REPO_ROOT, 'web/src/wasm-pkg/quire_wasm_bg.wasm')) });
    const fresh = new WasmQuireSession();
    const s = new WasmQuireSession();
    try {
      const book = new TextEncoder().encode('# One\n\nPlain prose for the reset.\n');
      fresh.import_source_named('book.md', book);
      s.import_source_named('book.md', book);
      const run = (session: WasmQuireSession, cmd: unknown) => JSON.parse(session.execute_command(JSON.stringify(cmd)));
      const depth = (session: WasmQuireSession) =>
        (run(session, { inspect_structure: { tree_offset: 0, tree_limit: 1 } }) as { undo_depth: number }).undo_depth;
      const start = run(fresh, { get_volume_settings: { volume_id: 1 } }) as VolumeSettingsView;
      expect(start.non_default).toEqual({ typography: [], imposition: [] });
      expect(usesDefaultTocTitle(start.toc.title)).toBe(true);
      // The fresh book with the two settings Paper & Fit does not reset, its margins and its
      // opener: the reset must give it.
      const expected = run(fresh, {
        set_typography: { volume_id: 1, patch: { margin_inner_mm: 12, chapter_start: 'next_page' } },
      }) as VolumeSettingsView;

      // The margins are set on the same page as in the fresh book, so they anchor alike.
      run(s, { set_typography: { volume_id: 1, patch: { margin_inner_mm: 12, chapter_start: 'next_page' } } });
      const changed = run(s, {
        set_imposition: {
          volume_id: 1,
          patch: { format: 'octavo', sheet_width_mm: 279.4, sheet_height_mm: 215.9, sheet_margin_mm: 8 },
        },
      }) as VolumeSettingsView;
      expect(changed.non_default.typography).toEqual(expect.arrayContaining(['margin_inner_mm', 'chapter_start']));
      expect(changed.non_default.imposition).toEqual(
        expect.arrayContaining(['sheet_width_mm', 'sheet_height_mm', 'format', 'sheet_margin_mm']),
      );

      // Paper & Fit's reset leaves the margins and the opener to their own sections.
      const before = depth(s);
      const paperFit = PAGE_PAPER_RESET_FIELDS.paper;
      const reset = run(s, { reset_settings: { volume_id: 1, ...paperFit } }) as VolumeSettingsView;
      expect(depth(s)).toBe(before + 1);
      expect(reset.layout.page_size).toBe('fit_sheet');
      expect({ ...reset.non_default, typography: [...reset.non_default.typography].sort() }).toEqual({
        // The core reports the four margins together.
        typography: ['chapter_start', 'margin_bottom_mm', 'margin_inner_mm', 'margin_outer_mm', 'margin_top_mm'],
        imposition: [],
      });
      expect(reset.layout).toEqual(expected.layout);
      expect(reset.imposition).toEqual(expected.imposition);
      expect((run(s, 'undo') as { reverted_action: string }).reverted_action).toBe('reset_settings');
      expect(depth(s)).toBe(before);

      // A reset of settings already at their default leaves the book and its history alone.
      run(s, 'redo');
      const redone = run(s, { get_volume_settings: { volume_id: 1 } }) as VolumeSettingsView;
      const again = run(s, { reset_settings: { volume_id: 1, ...paperFit } }) as VolumeSettingsView;
      expect(again.state_version).toBe(redone.state_version);
      expect(depth(s)).toBe(before + 1);
    } finally {
      fresh.free();
      s.free();
    }

    // A right-to-left book's Paper & Fit reset puts both directions back to right to left.
    const rtl = new WasmQuireSession();
    try {
      rtl.import_source_named('book.md', new TextEncoder().encode('---\nlang: he\n---\n\n# One\n\nText.\n'));
      const run = (cmd: unknown) => JSON.parse(rtl.execute_command(JSON.stringify(cmd))) as VolumeSettingsView;
      const start = run({ get_volume_settings: { volume_id: 1 } });
      expect([start.layout.text_direction, start.imposition.page_direction]).toEqual(['rtl', 'rtl']);
      run({ set_typography: { volume_id: 1, patch: { text_direction: 'ltr' } } });
      run({ set_imposition: { volume_id: 1, patch: { page_direction: 'ltr' } } });
      const back = run({ reset_settings: { volume_id: 1, ...PAGE_PAPER_RESET_FIELDS.paper } });
      expect([back.layout.text_direction, back.imposition.page_direction]).toEqual(['rtl', 'rtl']);
      expect(back.non_default).toEqual({ typography: [], imposition: [] });
    } finally {
      rtl.free();
    }

    // Both clients send that one call: the browser as a core command, Local Native as the MCP tool.
    expect(readRust('web/src/client/wasmClient.ts')).toContain('reset_settings: {');
    expect(readRust('web/src/client/httpClient.ts')).toContain("callTool<VolumeSettingsView>('reset_settings', {");
  });

  it('reports text against the binding from the volume settings before a compile, and lists it once after', () => {
    initSync({ module: readFileSync(path.join(REPO_ROOT, 'web/src/wasm-pkg/quire_wasm_bg.wasm')) });
    const s = new WasmQuireSession();
    try {
      s.add_font_bytes(readFileSync(path.join(REPO_ROOT, 'web/public/fonts/LiberationSerif-Regular.ttf')));
      s.import_source_named('book.md', new TextEncoder().encode('# One\n\nPlain prose.\n'));
      const run = <T,>(cmd: unknown) => JSON.parse(s.execute_command(JSON.stringify(cmd))) as T;
      const settings = () => run<VolumeSettingsView>({ get_volume_settings: { volume_id: 1 } });
      const mismatches = (warnings: readonly Pick<StructuredWarning, 'detail'>[] | undefined) =>
        (warnings ?? []).filter((w) => w.detail?.kind === 'text_page_direction_mismatch');
      expect(mismatches(settings().structured_warnings)).toEqual([]);
      for (const [text, page, rtlText] of [['rtl', 'ltr', true], ['ltr', 'rtl', false]] as const) {
        run({ set_typography: { volume_id: 1, patch: { text_direction: text } } });
        run({ set_imposition: { volume_id: 1, patch: { page_direction: page } } });
        const view = settings();
        expect(view.compiled_structured_warnings ?? null, `${text}/${page}: not compiled`).toBeNull();
        expect(mismatches(view.structured_warnings).map((w) => w.detail), `${text}/${page}`).toEqual([
          { kind: 'text_page_direction_mismatch', rtl_text: rtlText },
        ]);
      }
      // After a compile the book's diagnostics carry the same warning; the Inspector lists it once.
      const diagnostics = run<BookDiagnostics>({ compile_book: { volume_id: 1 } });
      expect(mismatches(diagnostics.structured_warnings)).toHaveLength(1);
      const structure = run<StructureReport>({ inspect_structure: { tree_offset: 0, tree_limit: 10 } });
      const listed = collectEngineWarnings({ structure, volumeSettings: settings(), diagnostics }, defaultTranslator);
      expect(mismatches(listed)).toHaveLength(1);
      // Agreeing directions clear it from the settings at once.
      run({ set_typography: { volume_id: 1, patch: { text_direction: 'rtl' } } });
      expect(mismatches(settings().structured_warnings)).toEqual([]);
    } finally {
      s.free();
    }
  });

  it('resets every dialog setting in core, and names the settings no dialog resets yet', () => {
    initSync({ module: readFileSync(path.join(REPO_ROOT, 'web/src/wasm-pkg/quire_wasm_bg.wasm')) });
    const core: Record<keyof SettingFields, string[]> = JSON.parse(resettable_settings());
    // Paper & Fit resets the same imposition for a manuscript and a PDF, which also has its
    // source rotation, and only a manuscript's typography.
    const { paper, paperPdf, margins } = PAGE_PAPER_RESET_FIELDS;
    expect(paperPdf.imposition.filter((key) => key !== 'source_rotation')).toEqual(paper.imposition);
    expect(paperPdf.typography).toEqual([]);
    const dialogs: SettingResetFields[] = [
      paperPdf,
      { typography: paper.typography },
      margins,
      ...Object.values(BOOK_OPTIONS_RESET_FIELDS),
      ...Object.values(BOOK_PAGES_RESET_FIELDS),
      ...Object.values(IMPOSE_OPTIONS_RESET_FIELDS),
      ...Object.values(SIGNATURES_RESET_FIELDS),
    ];
    const named = {
      typography: new Set<string>(dialogs.flatMap((fields) => fields.typography ?? [])),
      imposition: new Set<string>(dialogs.flatMap((fields) => fields.imposition ?? [])),
    };
    // Every name a dialog sends is one core resets.
    for (const side of ['typography', 'imposition'] as const) {
      expect([...named[side]].filter((key) => !core[side].includes(key)), side).toEqual([]);
    }
    // The Design ribbon sets body type inline.
    expect(core.typography.filter((key) => !named.typography.has(key)).sort()).toEqual([
      'font_family', 'font_size_pt', 'hyphenate', 'indent_em', 'justify', 'leading_pt', 'widow_orphan_control',
    ]);
    expect(core.imposition.filter((key) => !named.imposition.has(key))).toEqual([]);
    // Each setting has one home, so one section resets it.
    const twice = (side: 'typography' | 'imposition') => {
      const seen = new Map<string, number>();
      for (const key of dialogs.flatMap((fields) => fields[side] ?? [])) seen.set(key, (seen.get(key) ?? 0) + 1);
      return [...seen].filter(([, count]) => count > 1).map(([key]) => key).sort();
    };
    expect(twice('typography')).toEqual([]);
    expect(twice('imposition')).toEqual([]);
  });

  it('offers the gap of a page ornament exactly when it moves what core prints on that page', () => {
    initSync({ module: readFileSync(path.join(REPO_ROOT, 'web/src/wasm-pkg/quire_wasm_bg.wasm')) });
    const s = new WasmQuireSession();
    try {
      s.add_font_bytes(readFileSync(path.join(REPO_ROOT, 'web/public/fonts/LiberationSerif-Regular.ttf')));
      s.import_source_named('book.md', new TextEncoder().encode('# One\n\nPlain prose.\n'));
      const run = <T,>(cmd: CoreCommand) => JSON.parse(s.execute_command(JSON.stringify(cmd))) as T;
      const { created_node_id: divider } = run<{ created_node_id: number }>({
        organize_literary: { group: { kind: 'part', title: 'Part I', member_ids: [1] } },
      });
      const art = '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 40 10"><path d="M0 0h40v10H0z"/></svg>';
      s.add_custom_asset('vine', 'image/svg+xml', new TextEncoder().encode(art));
      const pages = [
        ['title_page', 'title_page_ornament', undefined],
        ['divider_page', 'divider_ornament', divider],
        ['end_page', 'end_page_ornament', undefined],
      ] as const;
      for (const [page_kind, field, node_id] of pages) {
        const print = (ornament: PageOrnamentPatch) => {
          const { layout } = run<VolumeSettingsView>({
            set_typography: { volume_id: 1, patch: { [field]: ornament }, dry_run: false },
          });
          const { svgs } = run<ChapterPreview>({
            preview_chapter: {
              volume_id: 1, node_id, max_pages: 1, page_offset: 0, allow_unassigned: true,
              format: 'svg', page_kind,
            },
          });
          expect(svgs).toHaveLength(1);
          return { ornament: layout[field], page: svgs![0] };
        };
        for (const asset of [null, 'vine']) {
          for (const position of ['above', 'below', 'behind'] as const) {
            for (const show_rule of [true, false]) {
              const look = { asset, position, show_rule };
              const near = print({ ...look, gap_mm: 2 });
              const far = print({ gap_mm: 12 });
              expect(pageStackHasGap(far.ornament), `${page_kind}: ${JSON.stringify(look)}`)
                .toBe(near.page !== far.page);
            }
          }
        }
      }
    } finally {
      s.free();
    }
  });

  it('withholds oversized rasters from WASM previews while retaining the original files', () => {
    initSync({ module: readFileSync(path.join(REPO_ROOT, 'web/src/wasm-pkg/quire_wasm_bg.wasm')) });
    const s = new WasmQuireSession();
    try {
      // A one-pixel frame on a 9000 x 9000 GIF canvas.
      const gif = 'R0lGODlhKCMoI4AAAAAAAP///ywAAAAAAQABAAACAUwAOw==';
      // The PNG header describes a 16-bit RGBA frame too large for wasm32.
      // The limit must be recognized before sizing the buffer or reading pixels.
      const png = 'iVBORw0KGgoAAAANSUhEUgAAQHQAAEB0EAYAAACWSaby';
      const embedded = (mime: string, data: string) => Buffer.from(
        `<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><image href="data:${mime};base64,${data}"/></svg>`,
      );
      for (const [mime, bytes, side] of [
        ['image/gif', Buffer.from(gif, 'base64'), 9000],
        ['image/png', Buffer.from(png, 'base64'), 16500],
        ['image/svg+xml', embedded('image/gif', gif), 9000],
        ['image/svg+xml', embedded('image/png', png), 16500],
      ] as const) {
        const book = `# Maps\n\n![Map](data:${mime};base64,${bytes.toString('base64')} "Plate 1")\n`;
        s.import_source_named('maps.md', new TextEncoder().encode(book));
        const images = JSON.parse(
          s.execute_command(JSON.stringify({ inspect_images: { volume_id: 1 } })),
        ) as Array<{ asset_id: string }>;
        expect(images).toHaveLength(1);
        expect(images[0]).toMatchObject({ raster_overflow: { width_px: side, height_px: side } });
        const id = images[0].asset_id;
        expect(s.get_asset_mime(id)).toBe(mime);
        expect(s.get_asset_bytes(id, true)).toBeUndefined();
        expect(s.get_asset_bytes(id, false)).toEqual(new Uint8Array(bytes));
      }
    } finally {
      s.free();
    }
  });

  it('reports distinct font and archive admission failures with the native wire spellings', () => {
    initSync({ module: readFileSync(path.join(REPO_ROOT, 'web/src/wasm-pkg/quire_wasm_bg.wasm')) });
    const session = new WasmQuireSession();
    try {
      // One table entry with no usable face reaches the OpenType parser.
      const sparse = new Uint8Array(28);
      sparse.set([0, 1, 0, 0, 0, 1]);
      sparse.set([90, 90, 90, 90], 12);
      for (const [run, code] of [
        [() => validate_font_upload(new Uint8Array([1, 2, 3])), 'invalid_container'],
        [() => validate_font_upload(sparse), 'open_type_parse_failed'],
        [() => session.extract_fonts_from_zip(sparse, [], [], false), 'zip_rejected'],
      ] as const) {
        expect(run).toThrow(expect.objectContaining({
          structured: expect.objectContaining({ code: 'invalid_input', font_admission_code: code }),
        }));
      }
    } finally {
      session.free();
    }
  });

  it('runs browser asset-library keys and rules through the quire-core WASM exports', () => {
    initSync({ module: readFileSync(path.join(REPO_ROOT, 'web/src/wasm-pkg/quire_wasm_bg.wasm')) });
    const cases = JSON.parse(
      readRust('crates/quire-core/tests/fixtures/asset_keys.json'),
    ) as Array<{ name: string; key: string }>;
    for (const { name, key } of cases) {
      expect(normalized_asset_key(name), JSON.stringify(name)).toBe(key);
    }
    expect(find_colliding_asset_name(['FLEURON', 'fleuron'], 'fleuron')).toBe('fleuron');
    expect(find_colliding_asset_name(['FLEURON', 'Cafe\u0301'], 'café')).toBe('Cafe\u0301');
    expect(find_colliding_asset_name(['vine'], 'fleuron')).toBeUndefined();

    const codeOf = (run: () => unknown) => {
      try {
        run();
      } catch (err) {
        return (err as { code?: string }).code;
      }
      return 'ok';
    };

    for (const [ext, mime] of [
      ['otc', 'font/collection'],
      ['ttc', 'font/collection'],
      ['otf', 'font/otf'],
      ['ttf', 'font/ttf'],
    ] as const) {
      expect(font_mime_for_name(`Book.${ext}`)).toBe(mime);
      expect(font_mime_for_name(`Book.${ext.toUpperCase()}`)).toBe(mime);
    }

    const signatures: Record<string, number[]> = {
      ttf: [0, 1, 0, 0],
      otf: [0x4f, 0x54, 0x54, 0x4f],
      ttc: [0x74, 0x74, 0x63, 0x66],
      none: [0x89, 0x50, 0x4e, 0x47],
    };
    const uploads = JSON.parse(
      readRust('crates/quire-core/tests/fixtures/font_upload_names.json'),
    ) as Array<{ name: string; magic: string; stored?: string; code?: string }>;
    for (const { name, magic, stored, code } of uploads) {
      const bytes = new Uint8Array(signatures[magic]);
      if (stored !== undefined) {
        expect(font_upload_name(name, bytes), JSON.stringify(name)).toBe(stored);
      } else {
        expect(() => font_upload_name(name, bytes), JSON.stringify(name)).toThrow(expect.objectContaining({
          structured: expect.objectContaining({
            code, font_admission_code: magic === 'none' ? 'invalid_container' : 'invalid_filename',
          }),
        }));
      }
    }

    const s = new WasmQuireSession();
    try {
      const regular = readFileSync(path.join(REPO_ROOT, 'web/public/fonts/LiberationSerif-Regular.ttf'));
      const zip = buildSampleFontZip('Book');
      const check = (names: string[], aliases: string[], overwrite: boolean) =>
        s.check_font_upload_capacity('Book-Regular.ttf', regular, names, aliases, overwrite);
      const extract = (names: string[], aliases: string[], overwrite: boolean) =>
        s.extract_fonts_from_zip(zip, names, aliases, overwrite) as {
          fonts: Array<{ filename: string; bytes: Uint8Array; replaced?: string }>;
        };
      for (const run of [check, extract]) {
        expect(codeOf(() => run(['old.bin'], [], true))).toBe('invalid_input');
        expect(codeOf(() => run(['old.bin'], ['Book-Regular.ttf'], false))).toBe('asset_exists');
        expect(codeOf(() => run(['BOOK-regular.TTF'], ['legacy.ttf'], false))).toBe('asset_exists');
      }
      const names = ['old.bin', 'BOOK-Italic.ttf'];
      const aliases = ['Book-Regular.ttf', 'Book-Italic.ttf'];
      expect(check([], [], false)).toBeUndefined();
      expect(check(names, aliases, true)).toBe('old.bin');
      expect(check([...names, 'Book-Regular.ttf'], [...aliases, 'other.ttf'], true)).toBe('Book-Regular.ttf');
      const entries = extract(names, aliases, true).fonts;
      expect(entries.map((e) => [e.filename, e.replaced])).toEqual([
        ['Book-Italic.ttf', 'BOOK-Italic.ttf'],
        ['Book-Regular.ttf', 'old.bin'],
      ]);
      expect(entries[0].bytes.buffer).not.toBe(entries[1].bytes.buffer);
      expect(Buffer.from(entries[1].bytes).equals(regular)).toBe(true);
      for (const { bytes } of entries) expect(bytes.byteLength).toBe(bytes.buffer.byteLength);
      expect(s.archive_font_key()).toBe('[]');

      const stored = JSON.stringify({ ornaments: ['con'], initials: ['fleuron'] });
      const notAnImage = new Uint8Array([1, 2, 3]);
      // An invalid ID or image is reported before the collision it also has.
      expect(
        codeOf(() =>
          s.check_craft_upload('ornaments', 'CON', 'image/png', notAnImage, false, stored),
        ),
      ).toBe('invalid_input');
      const svg = new TextEncoder().encode(
        '<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"/>',
      );
      expect(
        codeOf(() => s.check_craft_upload('ornaments', 'Con', 'image/svg+xml', svg, false, stored)),
      ).toBe('invalid_input');
      expect(
        codeOf(() =>
          s.check_craft_upload('ornaments', 'fleuron', 'image/svg+xml', svg, true, stored),
        ),
      ).toBe('invalid_input');
      expect(
        codeOf(() =>
          s.check_craft_upload(
            'ornaments',
            'vine',
            'image/svg+xml',
            svg,
            false,
            JSON.stringify({ ornaments: ['Vine'] }),
          ),
        ),
      ).toBe('asset_exists');
      expect(
        s.check_craft_upload(
          'ornaments',
          'vine',
          'image/svg+xml',
          svg,
          true,
          JSON.stringify({ ornaments: ['Vine'] }),
        ),
      ).toBe('Vine');
    } finally {
      s.free();
    }

    const workerSrc = readRust('web/src/client/quire.worker.ts');
    expect(workerSrc).not.toContain('// mirrors crates/quire-cli');
    expect(workerSrc).not.toContain(".normalize('NFC')");
  });

  it('matches ImposePreview marks, side CTM, and BookOptionsPreview declared mirrors against quire-core', () => {
    const markupRust = readRust('crates/quire-core/src/typeset/markup/mod.rs');
    const bookPreviewSrc = [
      'web/src/features/bookOptions/BookOptionsPreview.tsx',
      'web/src/features/bookOptions/previewType.ts',
    ]
      .map(readRust)
      .join('\n');
    expect(bookPreviewSrc).toContain('// mirrors crates/quire-core/src/typeset/markup/mod.rs');
    expect(bookPreviewSrc).toContain('// mirrors crates/quire-core/src/typeset/toc.rs');
    // Declared mirrors: chapter-opening header suppression, top-outer folio -> bottom-center,
    // and dotted TOC leaders for Classic (none for Clean).
    expect(markupRust).toContain('TocStyle::Clean');
    expect(markupRust).toContain('PageNumberPosition::TopOuter');
    expect(markupRust).toContain('running_headers');

    // Declared mirror in Book Options type helpers: label line derived from title settings.
    expect(markupRust).toContain('let label_size = (title_size * 0.52).clamp(8.0, 11.0);');
    expect(markupRust).toContain('TextCase::AsWritten | TextCase::Uppercase => TextCase::Uppercase');
    expect(markupRust).toContain('(title_tracking_em + 0.12).min(CHAPTER_TITLE_TRACKING_MAX_EM)');
    const defaultLayout = makeTestVolumeSettings().layout;
    const derived1 = labelLineType(
      { ...defaultLayout, chapter_title_size_pt: 20, chapter_title_case: 'as_written', chapter_title_tracking_em: 0.05 },
      0.3,
    );
    expect(derived1.sizePt).toBeCloseTo(10.4, 6);
    expect(derived1.textCase).toBe('uppercase');
    expect(derived1.trackEm).toBeCloseTo(0.17, 6);
    const derived2 = labelLineType(
      { ...defaultLayout, chapter_title_size_pt: 30, chapter_title_case: 'small_caps', chapter_title_tracking_em: 0.25 },
      0.3,
    );
    expect(derived2.sizePt).toBe(11);
    expect(derived2.textCase).toBe('small_caps');
    expect(derived2.trackEm).toBeCloseTo(0.3, 6);

    // Behavioral parity for true-mm preview notes mirroring `quire-fit-head` (0.85 scale floor)
    // and `build_heading_rules` chapter stack overflow in `crates/quire-core/src/typeset/markup/mod.rs`.
    expect(markupRust).toContain('w * 0.85 <= region.width');
    const sampleTexts = {
      bookTitle: 'The Canterville Ghost',
      authorLine: 'Oscar Wilde',
      versoHead: 'Oscar Wilde',
      chapterTitle: 'The Ghost',
      inlineTitle: 'The Garden',
      partTitle: null,
      labelWord: { before: 'Chapter ', after: '' },
      tocHeading: 'Contents',
      sampleDropLetter: 'T',
    };
    const bodyHeadFit = computeBookPreviewNotes(
      'body',
      { ...defaultLayout, trim_width_mm: 100, margin_inner_mm: 15, margin_outer_mm: 15, running_head_size_pt: 10 },
      TEST_CONTRACT_BOUNDS.layout,
      12,
      { ...sampleTexts, versoHead: 'A Very Long Running Head Measuring Exactly Eighty Millimetres' },
      false,
      () => 80, // 80 * 0.85 = 68 <= 70mm block: fits cleanly after 85% shrink.
    );
    expect(bodyHeadFit).toEqual([]);
    const bodyHeadClip = computeBookPreviewNotes(
      'body',
      { ...defaultLayout, trim_width_mm: 100, margin_inner_mm: 15, margin_outer_mm: 15, running_head_size_pt: 10 },
      TEST_CONTRACT_BOUNDS.layout,
      12,
      { ...sampleTexts, versoHead: 'Overflowing Running Head' },
      false,
      () => 86, // 86 * 0.85 = 73.1 > 70mm block: exceeds 85% shrink floor -> warns.
    );
    expect(bodyHeadClip).toEqual(['headWide']);
    const cjkWrappedTitle = computeBookPreviewNotes(
      'chapter',
      { ...defaultLayout, trim_width_mm: 100, margin_inner_mm: 15, margin_outer_mm: 15, chapter_title_size_pt: 16 },
      TEST_CONTRACT_BOUNDS.layout,
      12,
      { ...sampleTexts, chapterTitle: '吾輩は猫である名前はまだ無いどこで生れたか' },
      false,
    );
    // CJK breaks cleanly between glyphs rather than falsely firing `titleWide`.
    expect(cjkWrappedTitle).not.toContain('titleWide');

    const impRust = readRust('crates/quire-core/src/model/imposition.rs');
    expect(impRust).toContain('Self::Black => 0.0');
    expect(impRust).toContain('Self::DarkGray => 0.35');
    expect(impRust).toContain('Self::LightGray => 0.62');
    expect(markInk('black')).toBe('rgb(0, 0, 0)');
    expect(markInk('dark_gray')).toBe(`rgb(${Math.round(0.35 * 255)}, ${Math.round(0.35 * 255)}, ${Math.round(0.35 * 255)})`);
    expect(markInk('light_gray')).toBe(`rgb(${Math.round(0.62 * 255)}, ${Math.round(0.62 * 255)}, ${Math.round(0.62 * 255)})`);
    expect(impRust).toContain('Self::Solid => "[] 0 d"');
    expect(impRust).toContain('Self::Dashed => "[2.5 2] 0 d"');
    expect(impRust).toContain('Self::Dotted => "[0.7 1.5] 0 d"');
    // The preview draws its mark strokes with these CSS px dashes, scaled up for legibility; the
    // variant semantics match the PDF:
    // solid has no dasharray, dashed has dash > gap, dotted has dash < gap.
    expect(markDash('solid')).toBeUndefined();
    const parseDash = (pattern: string | undefined) => {
      const m = /^([0-9.]+)\s+([0-9.]+)$/.exec(pattern ?? '');
      expect(m, `unexpected SVG dash pattern: ${pattern}`).not.toBeNull();
      return [Number(m![1]), Number(m![2])] as const;
    };
    const [dashedOn, dashedOff] = parseDash(markDash('dashed'));
    const [dottedOn, dottedOff] = parseDash(markDash('dotted'));
    expect(dashedOn).toBeGreaterThan(dashedOff);
    expect(dottedOn).toBeLessThan(dottedOff);

    const renderRust = readRust('crates/quire-core/src/impose/render.rs');
    expect(renderRust).toContain('"-1 0 0 -1 {:.4} {:.4} cm",\n                sheet_w - off_x,\n                sheet_h - off_y');
    expect(renderRust).toContain('"1 0 0 1 {:.4} {:.4} cm", off_x, off_y');
    const baseModel = {
      sheet_w: 297,
      sheet_h: 210,
      cols: 2,
      rows: 1,
      margin: 0,
      rotate_180: false,
      off_x: 3.5,
      off_y: -2.0,
      cells: [],
      vertical_folds: [],
      horizontal_folds: [],
      marks: {
        fold: [],
        trim: [],
        spine_bounds: [],
        collation: [],
        sewing_lines: [],
        sewing_dots: [],
      },
    };
    const upright = frameAt(baseModel, 1, 0, 0);
    expect(upright.cx(10)).toBeCloseTo(13.5, 6);
    expect(upright.cy(20)).toBeCloseTo(18.0, 6);
    const flipped = frameAt({ ...baseModel, rotate_180: true }, 1, 0, 0);
    expect(flipped.cx(10)).toBeCloseTo(297 - 3.5 - 10, 6);
    expect(flipped.cy(20)).toBeCloseTo(210 - -2.0 - 20, 6);

    // Both sides take their translation from `side_offset_mm`: a print correction moves the
    // front by itself, and the back by its offset less the correction's X.
    expect(renderRust).toContain('let (off_x, off_y) = spec.side_offset_mm(side.is_back);');
    initSync({ module: readFileSync(path.join(REPO_ROOT, 'web/src/wasm-pkg/quire_wasm_bg.wasm')) });
    const session = new WasmQuireSession();
    try {
      const sideOf = (is_back: boolean, flip_edge: 'short_edge' | 'long_edge') => {
        const result: ImpositionPreviewResult = JSON.parse(session.execute_command(JSON.stringify({
          preview_imposition: {
            spec: {
              ...makeTestVolumeSettings().imposition,
              sheet_width_mm: 297,
              sheet_height_mm: 210,
              flip_edge,
              print_offset_x_mm: 2,
              print_offset_y_mm: -1.5,
              back_offset_x_mm: 0.5,
              back_offset_y_mm: 1,
            },
            query: { logical_pages: 8, is_back },
          },
        })));
        return result.sheet;
      };
      for (const flip of ['short_edge', 'long_edge'] as const) {
        const front = sideOf(false, flip);
        expect([front.off_x, front.off_y], flip).toEqual([2, -1.5]);
        expect(front.rotate_180, flip).toBe(false);
        const frontFrame = frameAt(front, 1, 0, 0);
        expect(frontFrame.cx(10)).toBeCloseTo(12, 6);
        expect(frontFrame.cy(20)).toBeCloseTo(18.5, 6);
        const back = sideOf(true, flip);
        expect([back.off_x, back.off_y], flip).toEqual([0.5 - 2, 1 + -1.5]);
        const backFrame = frameAt(back, 1, 0, 0);
        expect(backFrame.cx(10)).toBeCloseTo(back.rotate_180 ? 297 - -1.5 - 10 : 10 - 1.5, 6);
        expect(backFrame.cy(20)).toBeCloseTo(back.rotate_180 ? 210 - -0.5 - 20 : 20 - 0.5, 6);
      }
    } finally {
      session.free();
    }
  });

  it('keeps the bookless Print ribbon placeholders equal to the core defaults and sheet range', () => {
    initSync({ module: readFileSync(path.join(REPO_ROOT, 'web/src/wasm-pkg/quire_wasm_bg.wasm')) });
    const session = new WasmQuireSession();
    try {
      session.import_source_named('bookless.md', new TextEncoder().encode('# Page\n\nText'));
      const settings: VolumeSettingsView = JSON.parse(
        session.execute_command(JSON.stringify({ get_volume_settings: { volume_id: 1 } })),
      );
      // A new book starts at the core's defaults.
      expect(settings.non_default).toEqual({ typography: [], imposition: [] });
      const { sheet_width_mm, sheet_height_mm, format, duplex_mode, flip_edge } = settings.imposition;
      expect(BOOKLESS_IMPOSITION).toEqual({ sheet_width_mm, sheet_height_mm, format, duplex_mode, flip_edge });
      for (const bound of [settings.bounds.imposition.sheet_width_mm, settings.bounds.imposition.sheet_height_mm]) {
        expect({ min: bound.min, max: bound.max }).toEqual(BOOKLESS_SHEET_RANGE);
      }
    } finally {
      session.free();
    }
  });

  it('keeps the layout ranges exercised by the Studio controls equal to the engine contract', () => {
    initSync({ module: readFileSync(path.join(REPO_ROOT, 'web/src/wasm-pkg/quire_wasm_bg.wasm')) });
    const session = new WasmQuireSession();
    try {
      session.import_source_named('layout.md', new TextEncoder().encode('# Page\n\nText'));
      const settings: VolumeSettingsView = JSON.parse(
        session.execute_command(JSON.stringify({ get_volume_settings: { volume_id: 1 } })),
      );
      expect(TEST_CONTRACT_BOUNDS.layout).toEqual(settings.bounds.layout);
    } finally {
      session.free();
    }
  });

  it('keeps Studio numeric input bounds aligned with quire-core validate()', () => {
    const impRust = readRust('crates/quire-core/src/model/imposition.rs');
    const boundsRust = readRust('crates/quire-core/src/model/bounds.rs');
    const boundConst = (name: string): number => {
      const m = new RegExp(`pub const ${name}: f64 = (-?[0-9.]+);`).exec(boundsRust);
      expect(m, `bounds.rs missing ${name}`).not.toBeNull();
      return Number(m![1]);
    };
    const validatedRange = (
      src: string,
      field: string,
      minConst: string,
      maxConst: string,
    ): [number, number] => {
      expect(
        src.replace(/\s+/g, ''),
        `validate() should check ${field} against its ContractBounds entry`,
      ).toContain(`.${field}.check("${field}",self.${field},`);
      expect(
        boundsRust.replace(/\s+/g, ''),
        `ContractBounds.${field} should span ${minConst}..=${maxConst}`,
      ).toContain(`${field}:NumericBound{min:${minConst},max:${maxConst},`);
      return [boundConst(minConst), boundConst(maxConst)];
    };

    // ContractBounds binding: Book Options binds every numeric field through QOptionsField +
    // ContractBounds['layout'], while Inspector and Split bind them directly on their inputs.
    const optionsFieldSrc = readRust('web/src/ui/options/QOptionsField.tsx');
    expect(optionsFieldSrc).toContain('min={bound?.min}');
    expect(optionsFieldSrc).toContain('max={bound?.max}');
    const titleOrnamentSrc = readRust('web/src/features/bookOptions/titleOrnament.tsx');
    expect(titleOrnamentSrc).toContain('bound={bounds.opacity}');
    expect(titleOrnamentSrc).toContain('min={Math.round(bound.min * 100)}');
    expect(titleOrnamentSrc).toContain('max={Math.round(bound.max * 100)}');
    const noopTextField = { draft: null, error: null, setDraft: () => {}, commit: async () => {}, cancel: () => {} };
    const bookSections = buildBookOptionsSections({
      bounds: TEST_CONTRACT_BOUNDS.layout,
      fontFamilies: ['Liberation Serif'],
      ornaments: ['vine'],
      initialsByLetter: { A: 'A' },
      artworkDiagnostics: [],
      defaultChapterLabel: { before: 'Chapter ', after: '' },
      defaultTocTitle: 'Contents',
      language: null,
      locale: 'en',
      bookHasGroups: false,
      maxTocLevel: 2,
      customPageCount: 0,
      labelTextField: noopTextField,
      inkField: noopTextField,
      sceneBreakField: noopTextField,
      tocTitleField: noopTextField,
      t: (k) => k,
      tp: (k) => k,
      onOpenAssets: () => {},
      onOpenBookPages: () => {},
    });
    const numericBookBounds: string[] = [];
    walkSectionFields(bookSections, ({ field }) => {
      if (field.control === 'number' || field.boundKey) {
        const key = field.boundKey ?? field.id;
        expect(getOptionsBound(TEST_CONTRACT_BOUNDS.layout, key), `Book Options bound ${key}`).toBeDefined();
        numericBookBounds.push(key);
      }
    });
    expect(numericBookBounds).toEqual(
      expect.arrayContaining([
        'chapter_top_space_mm',
        'chapter_break_space_mm',
        'chapter_heading_ornament_height_mm',
        'chapter_heading_ornament_opacity',
        'scene_break_height_mm',
        'drop_cap_lines',
        'drop_cap_gap_mm',
        'chapter_after_space_mm',
        'chapter_title_size_pt',
        'chapter_title_tracking_em',
        'chapter_ornament_gap_mm',
        'running_head_size_pt',
        'running_head_tracking_em',
        'opening_lead_in_words',
      ]),
    );
    const assertReadsContractBound = (relPath: string, testId: string, boundExpr: string) => {
      const src = readRust(relPath);
      const idx = src.indexOf(testId);
      expect(idx, `${relPath} missing ${testId}`).toBeGreaterThan(-1);
      const windowStart = Math.max(0, src.lastIndexOf('<Q', idx));
      const slice = src.slice(windowStart, idx + 80);
      expect(slice, `${relPath} ${testId} should bind min from ${boundExpr}`).toContain(
        `min={${boundExpr}.min}`,
      );
      expect(slice, `${relPath} ${testId} should bind max from ${boundExpr}`).toContain(
        `max={${boundExpr}.max}`,
      );
    };
    assertReadsContractBound(
      'web/src/features/inspector/InspectorTrailingSection.tsx',
      'inspector-max-leading',
      'bounds.max_leading_delta_pt',
    );
    assertReadsContractBound(
      'web/src/features/inspector/InspectorTrailingSection.tsx',
      'inspector-max-tracking',
      'bounds.max_tracking_em',
    );
    assertReadsContractBound(
      'web/src/features/inspector/InspectorOverridesSection.tsx',
      'override-leading-input',
      'bounds.leading_delta_pt',
    );
    assertReadsContractBound(
      'web/src/features/inspector/InspectorOverridesSection.tsx',
      'override-tracking-input',
      'bounds.tracking_em',
    );
    const splitsOptionsSrc = readRust('web/src/features/splits/splits.options.ts');
    expect(splitsOptionsSrc).toContain("boundKey: 'split_target_pages'");
    expect(splitsOptionsSrc).not.toMatch(/\b(?:min|max):\s*\d/);
    expect(readRust('web/src/features/splits/SplitBooksDialog.tsx')).toContain(
      'bounds={structure.bounds}',
    );
    assertReadsContractBound(
      'web/src/features/panels/AssetsDialog.tsx',
      'assets-ornament-height-',
      'sceneBreakBounds',
    );
    const assetsSrc = readRust('web/src/features/panels/AssetsDialog.tsx');
    expect(assetsSrc).toContain(
      'const sceneBreakBounds = volumeSettings?.bounds.layout.scene_break_height_mm;',
    );
    const ornamentIdx = assetsSrc.indexOf('assets-ornament-height-');
    const ornamentInput = assetsSrc.slice(assetsSrc.lastIndexOf('<Q', ornamentIdx), ornamentIdx);
    expect(ornamentInput, 'ornament height default should come from ContractBounds').toContain(
      '?? sceneBreakBounds.default}',
    );
    expect(ornamentInput, 'ornament height input should not hardcode numeric bounds').not.toMatch(
      /\b(?:value|min|max)=\{[^}]*?\b\d+(?:\.\d+)?\}/,
    );

    // SheetControls.tsx reads sheet_width_mm and sheet_height_mm from ContractBounds['imposition'],
    // while Impose Options & Signatures bind every core numeric field through QOptionsField.
    const sheetControlsSrc = readRust('web/src/features/ribbon/SheetControls.tsx');
    expect(sheetControlsSrc).toContain('bounds?.sheet_width_mm.min');
    expect(sheetControlsSrc).toContain('bounds?.sheet_width_mm.max');
    expect(sheetControlsSrc).toContain('bounds?.sheet_height_mm.min');
    expect(sheetControlsSrc).toContain('bounds?.sheet_height_mm.max');
    expect(validatedRange(impRust, 'sheet_width_mm', 'SHEET_DIM_MIN_MM', 'SHEET_DIM_MAX_MM')).toEqual([
      TEST_CONTRACT_BOUNDS.imposition.sheet_width_mm.min,
      TEST_CONTRACT_BOUNDS.imposition.sheet_width_mm.max,
    ]);
    expect(validatedRange(impRust, 'sheet_height_mm', 'SHEET_DIM_MIN_MM', 'SHEET_DIM_MAX_MM')).toEqual([
      TEST_CONTRACT_BOUNDS.imposition.sheet_height_mm.min,
      TEST_CONTRACT_BOUNDS.imposition.sheet_height_mm.max,
    ]);
    const imposeSections = buildImposeOptionsSections({
      bounds: TEST_CONTRACT_BOUNDS.imposition,
      summary: null,
      stackSheets: 500,
      stackMm: 52.5,
      stackNote: null,
      t: (k) => k,
      formatNumber: (n) => String(n),
      onEditStack: () => {},
      onCaliperChange: () => {},
      outputHeld: false,
      onDownloadCalibrationSheet: () => {},
      onPrinterTrue: () => {},
    });
    const numericImposeBounds: string[] = [];
    walkSectionFields(imposeSections, ({ field }) => {
      if (field.control === 'number' || field.boundKey) {
        const key = field.boundKey ?? field.id;
        expect(
          getOptionsBound(TEST_CONTRACT_BOUNDS.imposition, key),
          `Impose Options bound ${key}`,
        ).toBeDefined();
        numericImposeBounds.push(key);
      }
    });
    expect(numericImposeBounds).toEqual(
      expect.arrayContaining([
        'print_offset_x_mm',
        'print_offset_y_mm',
        'back_offset_x_mm',
        'back_offset_y_mm',
        'paper_caliper_mm',
        'creep_mm',
        'sewing_stations',
        'sewing_margin_mm',
        'sewing_tape_width_mm',
      ]),
    );
    const signaturesSections = buildSignaturesSections({
      bounds: TEST_CONTRACT_BOUNDS.imposition,
      minimumSheets: 8,
      previewFresh: true,
      customSigsField: noopTextField,
      pageRangeField: noopTextField,
      t: (k) => k,
      onSelectPreset: () => {},
      onCustomSigsDraftChange: () => {},
    });
    const numericSignaturesBounds: string[] = [];
    walkSectionFields(signaturesSections, ({ field }) => {
      if (field.control === 'number' || field.boundKey) {
        const key = field.boundKey ?? field.id;
        expect(
          getOptionsBound(TEST_CONTRACT_BOUNDS.imposition, key),
          `Signatures bound ${key}`,
        ).toBeDefined();
        numericSignaturesBounds.push(key);
      }
    });
    expect(numericSignaturesBounds.sort()).toEqual(['back_flyleaves', 'front_flyleaves', 'sheets_per_signature']);
    const imposeControlsSrc = readRust('web/src/features/imposeOptions/ImposeOptionsControls.tsx');
    expect(imposeControlsSrc).toContain('min={bounds.creep_mm.min}');
    expect(imposeControlsSrc).toContain('max={bounds.creep_mm.max}');
    expect(readRust('web/src/features/signatures/signaturesModel.ts')).toContain(
      'if (n < sheetsBounds.min || n > sheetsBounds.max)',
    );
    const imposeDialogSrc = readRust('web/src/features/imposeOptions/ImposeOptionsDialog.tsx');
    expect(imposeDialogSrc).toContain('summary?.max_sewing_stations ?? bounds.sewing_stations.max');

    // Illustrations & Book Pages read numeric bounds from ContractBounds (no hardcoded mirrors).
    const illustrationsOptionsSrc = readRust('web/src/features/illustrations/illustrations.options.ts');
    expect(illustrationsOptionsSrc).toContain("boundKey: 'contrast'");
    expect(illustrationsOptionsSrc).toContain("boundKey: 'brightness'");
    const widthTrackSrc = readRust('web/src/features/illustrations/WidthTrackControl.tsx');
    expect(widthTrackSrc).toContain('widthBounds.min');
    expect(widthTrackSrc).toContain('widthBounds.max');
    const bookPagesControlsSrc = readRust('web/src/features/bookPages/bookPages.options.ts');
    expect(bookPagesControlsSrc).toContain('bounds.page_artwork');
  });

  it('uses exact Rust paper dimensions for selectors and download names in either orientation', () => {
    for (const { id, long, short } of SHEET_PRESETS) {
      for (const [w, h] of [[long, short], [short, long]]) {
        const sheet = { sheet_width_mm: w, sheet_height_mm: h };
        expect(matchedSheetPresetId(sheet)).toBe(id);
        expect(sheetSizeSlug(sheet)).toBe(w === long ? id : `${id}-portrait`);
        for (const [x, y] of [[w - 0.4, h], [w, h + 0.5], [w + 0.125, h - 0.125]]) {
          const custom = { sheet_width_mm: x, sheet_height_mm: y };
          expect(matchedSheetPresetId(custom)).toBe('custom');
          expect(sheetSizeSlug(custom)).toBe(`${x}x${y}mm`);
        }
      }
    }
  });

  it('matches MISSING_GLYPH_SAMPLE_CAP against crates/quire-core/src/typeset/preflight.rs', () => {
    const preflightRust = readRust('crates/quire-core/src/typeset/preflight.rs');
    const match = /self\.missing_chars\.len\(\)\s*<\s*(\d+)/.exec(preflightRust);
    expect(match, 'missing sample cap in MissingGlyphTracker::check_char').not.toBeNull();
    expect(MISSING_GLYPH_SAMPLE_CAP).toBe(Number(match![1]));
  });

  it('keeps sniffDroppedFileKind aligned with ImporterRegistry::sniff declared extensions and magic bytes', () => {
    const importerRust = readRust('crates/quire-core/src/importer/mod.rs');
    const helpersSrc = readRust('web/src/state/store/helpers.ts');
    expect(helpersSrc).toContain('// mirrors crates/quire-core/src/importer/mod.rs (ImporterRegistry::sniff)');
    for (const ext of ['quire', 'pdf', 'docm', 'doc', 'odt', 'epub', 'docx', 'html', 'xhtml', 'htm', 'md', 'markdown', 'txt']) {
      expect(importerRust, `mod.rs handles .${ext}`).toContain(`"${ext}"`);
    }
    const enc = (s: string) => new TextEncoder().encode(s);
    for (const ext of ['epub', 'docx', 'doc', 'docm', 'odt', 'html', 'xhtml', 'htm', 'md', 'markdown', 'txt']) {
      expect(sniffDroppedFileKind(`sample.${ext}`, enc('%PDF-1.7\n')), `.${ext}`).toBe('manuscript');
    }
    expect(sniffDroppedFileKind('sample.quire', enc('%PDF-1.7\n'))).toBe('archive');
    expect(sniffDroppedFileKind('sample.pdf', enc('PK\x03\x04'))).toBe('pdf');
  });

  it('keeps DEFAULT_IMPORT_BOUNDS and startup bounds wiring aligned with core', () => {
    const boundsRust = readRust('crates/quire-core/src/model/bounds.rs');
    const policyRust = readRust('crates/quire-core/src/policy.rs');
    const wasmRust = readRust('crates/quire-wasm/src/lib.rs');
    const routerRust = readRust('crates/quire-cli/src/http/router.rs');
    const maxFilesMatch = /pub const MAX_COMBINE_FILES:\s*usize\s*=\s*([\d_]+);/.exec(boundsRust);
    const maxBytesMatch =
      /pub const MAX_ARCHIVE_TOTAL_BYTES:\s*usize\s*=\s*(\d+)\s*\*\s*1024\s*\*\s*1024;/.exec(
        policyRust,
      );
    const maxPresetMatch = /pub const MAX_PRESET_JSON_BYTES:\s*usize\s*=\s*(\d+)\s*\*\s*1024;/.exec(
      policyRust,
    );
    expect(boundsRust).toContain(
      'pub const MAX_COMBINE_INPUT_BYTES: usize = crate::policy::MAX_ARCHIVE_TOTAL_BYTES;',
    );
    expect(maxFilesMatch).not.toBeNull();
    expect(maxBytesMatch).not.toBeNull();
    expect(maxPresetMatch).not.toBeNull();
    expect(DEFAULT_IMPORT_BOUNDS.max_combine_files).toBe(parseRustNumber(maxFilesMatch![1]!));
    expect(DEFAULT_IMPORT_BOUNDS.max_combine_input_bytes).toBe(
      Number(maxBytesMatch![1]!) * 1024 * 1024,
    );
    expect(DEFAULT_IMPORT_BOUNDS.max_preset_json_bytes).toBe(Number(maxPresetMatch![1]!) * 1024);
    expect(wasmRust).toContain('pub fn contract_import_bounds_json()');
    expect(routerRust).toContain('"import_bounds": quire_core::model::ContractBounds::current().import');
    expect(MANUSCRIPT_ACCEPT).toContain('.docx');
    expect(MANUSCRIPT_ACCEPT).toContain(
      'application/vnd.openxmlformats-officedocument.wordprocessingml.document',
    );
  });

  it('keeps HttpQuireClient MCP wire names aligned with crates/quire-cli/src/mcp', () => {
    const argsRust = readRust('crates/quire-cli/src/mcp/args.rs');
    const outputRust = readRust('crates/quire-cli/src/mcp/tools/output.rs');
    const httpClientTs = readRust('web/src/client/httpClient.ts');
    const typesTs = readRust('web/src/client/types.ts');

    // `combine_mode` is standardized across both import_manuscripts and append_manuscript.
    const combineModeFields = argsRust.match(/pub\(super\)\s+combine_mode:\s*Option<CombineMode>/g);
    expect(combineModeFields?.length).toBe(2);
    expect(httpClientTs).toContain('args.combine_mode = options.mode');
    expect(httpClientTs).not.toMatch(/callTool\([^)]*'append_manuscript'[\s\S]{0,120}\bmode\s*:/);

    // `structure_policy` rides on import_source, import_manuscripts, append_manuscript, and
    // stage_replace_manuscript.
    const policyFields = argsRust.match(/pub\(super\)\s+structure_policy:\s*Option<StructurePolicy>/g);
    expect(policyFields?.length).toBe(4);
    expect(httpClientTs.match(/\.structure_policy = /g)?.length).toBe(4);

    // Every tool the HTTP client calls is one the MCP server dispatches, with no `action` selector.
    const toolsModRust = readRust('crates/quire-cli/src/mcp/tools/mod.rs');
    const dispatched = new Set(
      [...toolsModRust.matchAll(/^\s*"([a-z_]+)" => self\.tool_/gm)].map((m) => m[1]),
    );
    const called = [
      ...httpClientTs.matchAll(/callTool(?:<[\s\S]*?>)?\(\s*'([a-z_]+)'/g),
      ...httpClientTs.matchAll(/\{ name: '([a-z_]+)', arguments:/g),
    ].map((m) => m[1]);
    expect(called.length).toBeGreaterThanOrEqual(50);
    for (const name of called) {
      expect(dispatched.has(name), `MCP server dispatches '${name}'`).toBe(true);
    }
    expect(httpClientTs).not.toMatch(/\b(?:action|batch_action): '|\bmode: '(?:explicit|auto)'/);
    expect(httpClientTs).toContain('block_index: blockIndex');

    // `compile_book` returns `download_url` and `export_manuscript` returns `bytes` + `download_url`.
    expect(outputRust).toContain('"download_url".into()');
    expect(outputRust).toContain('"bytes": bytes.len()');
    expect(httpClientTs).toContain('diag.download_url');
    expect(httpClientTs).toContain('res.bytes');
    expect(typesTs).toContain('download_url?: string');

    // Retired legacy wire names must not reappear in the HTTP client or its types.
    for (const retired of ['reading_pdf_download_url', 'write_raw_pdf_path', 'write_path']) {
      expect(httpClientTs).not.toContain(retired);
      expect(typesTs).not.toContain(retired);
    }
  });
});
