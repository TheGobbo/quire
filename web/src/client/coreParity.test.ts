import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';
import { DEFAULT_FONT_FAMILY } from '@/client/fontSummary';
import { MEMORY_PROFILE_LIMITS } from '@/client/humanizeError';
import type { DuplexMode, SignaturePlan } from '@/client/types';
import {
  decodeOutputSide,
  encodeOutputSide,
  resolveSelectedPages,
  sheetLocationForPage,
} from '@/features/canvas/spreadMath';
import { IMAGE_RESET_DEFAULTS } from '@/features/panels/ImagesDialog';
import { BOOK_OPTIONS_DEFAULTS } from '@/features/ribbon/BookOptionsDialog';
import { DEFAULT_SEWING, IMPOSE_DIALOG_DEFAULTS } from '@/features/ribbon/ImposeOptionsDialog';
import { ENGINE_MAX_UNDO_DEPTH } from '@/state/store/helpers';
import { estimateSpineThicknessMm } from '@/state/store/renderSlice';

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
  const start = rustSource.indexOf(`const ${constName}: &[FoldCellTemplate]`);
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

function rustOrderSides(
  totalSheets: number,
  duplexMode: DuplexMode,
  reverseManualBacks: boolean,
): Array<{ sheetNum: number; side: 'front' | 'back' }> {
  const all: Array<{ sheetNum: number; side: 'front' | 'back' }> = [];
  for (let s = 1; s <= totalSheets; s++) {
    all.push({ sheetNum: s, side: 'front' }, { sheetNum: s, side: 'back' });
  }
  if (duplexMode === 'duplex') return all;
  if (duplexMode === 'fronts_only') return all.filter((x) => x.side === 'front');
  if (duplexMode === 'backs_only') {
    const backs = all.filter((x) => x.side === 'back');
    if (reverseManualBacks) backs.reverse();
    return backs;
  }
  const fronts = all.filter((x) => x.side === 'front');
  const backs = all.filter((x) => x.side === 'back');
  if (reverseManualBacks) backs.reverse();
  return [...fronts, ...backs];
}

describe('quire-core mirror parity', () => {
  it('matches MEMORY_PROFILE_LIMITS against crates/quire-core/src/typeset/mod.rs', () => {
    const rust = readRust('crates/quire-core/src/typeset/mod.rs');
    const maxWords = /pub const MAX_COMPILE_WORDS: usize = ([0-9_]+);/.exec(rust);
    const maxPages = /pub const MAX_COMPILE_EST_PAGES: usize = ([0-9_]+);/.exec(rust);
    const lowWords = /fn max_compile_words[\s\S]*?Self::LowMemory => ([0-9_]+),/.exec(rust);
    const lowPages = /fn max_compile_est_pages[\s\S]*?Self::LowMemory => ([0-9_]+),/.exec(rust);

    expect(maxWords).not.toBeNull();
    expect(maxPages).not.toBeNull();
    expect(lowWords).not.toBeNull();
    expect(lowPages).not.toBeNull();

    expect(MEMORY_PROFILE_LIMITS.low_memory).toMatchObject({
      maxWords: parseRustNumber(lowWords![1]),
      maxPages: parseRustNumber(lowPages![1]),
    });
    expect(MEMORY_PROFILE_LIMITS.balanced).toMatchObject({
      maxWords: parseRustNumber(maxWords![1]),
      maxPages: parseRustNumber(maxPages![1]),
    });
    expect(MEMORY_PROFILE_LIMITS.fast).toMatchObject({
      maxWords: parseRustNumber(maxWords![1]),
      maxPages: parseRustNumber(maxPages![1]),
    });
  });

  it('matches ENGINE_MAX_UNDO_DEPTH against crates/quire-core/src/session/mod.rs', () => {
    const rust = readRust('crates/quire-core/src/session/mod.rs');
    const match = /const MAX_UNDO_DEPTH: usize = ([0-9_]+);/.exec(rust);
    expect(match).not.toBeNull();
    expect(ENGINE_MAX_UNDO_DEPTH).toBe(parseRustNumber(match![1]));
  });

  it('matches estimateSpineThicknessMm against crates/quire-core/src/structure.rs', () => {
    const rust = readRust('crates/quire-core/src/structure.rs');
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

  it('matches spreadMath sheetLocationForPage against every Rust fold table in fold.rs', () => {
    const rust = readRust('crates/quire-core/src/impose/fold.rs');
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

  it('matches decodeOutputSide, encodeOutputSide, and resolveSelectedPages against fold.rs and plan.rs', () => {
    const foldRust = readRust('crates/quire-core/src/impose/fold.rs');
    const orderFn = foldRust.slice(
      foldRust.indexOf('pub fn order_sides_for_output'),
      foldRust.indexOf('pub(super) fn primary_spine_fold_x'),
    );
    expect(orderFn).toContain('DuplexMode::Duplex => filtered');
    expect(orderFn).toContain('DuplexMode::FrontsOnly => filtered.into_iter().filter(|s| !s.is_back)');
    expect(orderFn).toContain('DuplexMode::BacksOnly =>');
    expect(orderFn).toContain('DuplexMode::ManualDuplex =>');

    const duplexModes: DuplexMode[] = ['duplex', 'fronts_only', 'backs_only', 'manual_duplex'];
    for (const mode of duplexModes) {
      for (const reverseBacks of [true, false]) {
        const ordered = rustOrderSides(5, mode, reverseBacks);
        ordered.forEach((entry, idx) => {
          expect(decodeOutputSide(idx, 5, mode, reverseBacks)).toEqual(entry);
          expect(encodeOutputSide(entry.sheetNum, entry.side, 5, mode, reverseBacks)).toBe(idx);
        });
      }
    }

    const planRust = readRust('crates/quire-core/src/impose/plan.rs');
    expect(planRust).toContain('pub fn parse_page_range(raw: &str, total_pages: usize)');
    expect(planRust).toContain('let end = seg.end.unwrap_or(total_pages);');
    expect(resolveSelectedPages('2-4, 7-', 9)).toEqual([2, 3, 4, 7, 8, 9]);
    expect(resolveSelectedPages('bad-range', 5)).toEqual([1, 2, 3, 4, 5]);
    expect(resolveSelectedPages('', 4)).toEqual([1, 2, 3, 4]);
  });

  it('matches dialog Reset Defaults and DEFAULT_FONT_FAMILY against quire-core Default impls', () => {
    const layoutRust = readRust('crates/quire-core/src/model/layout.rs');
    const impositionRust = readRust('crates/quire-core/src/model/imposition.rs');

    const layoutDefault = layoutRust.slice(layoutRust.indexOf('impl Default for LayoutSpec'));
    expect(layoutDefault).toContain(`font_family: "${DEFAULT_FONT_FAMILY}".to_string()`);
    expect(layoutDefault).toContain('chapter_start: ChapterStart::Recto');
    expect(layoutDefault).toContain('chapter_heading_style: ChapterHeadingStyle::Centered');
    expect(layoutDefault).toContain('page_direction: PageDirection::Ltr');
    expect(layoutDefault).toContain('text_direction: TextDirection::Ltr');
    expect(layoutDefault).toContain('page_number_position: PageNumberPosition::BottomCenter');
    expect(layoutDefault).toContain(
      `scene_break_glyph: "${BOOK_OPTIONS_DEFAULTS.scene_break_glyph}".to_string()`,
    );
    expect(layoutDefault).toContain('scene_break_asset: None');
    expect(layoutDefault).toContain('drop_cap: DropCapStyle::None');
    expect(layoutDefault).toContain(`running_headers: ${BOOK_OPTIONS_DEFAULTS.running_headers}`);
    expect(layoutDefault).toContain(
      `include_title_page: ${BOOK_OPTIONS_DEFAULTS.include_title_page}`,
    );
    expect(layoutDefault).toContain(
      `include_end_page: ${BOOK_OPTIONS_DEFAULTS.include_end_page}`,
    );
    expect(layoutRust).toContain(
      `fn default_chapter_top_space() -> f64 {\n    ${BOOK_OPTIONS_DEFAULTS.chapter_top_space_mm}.0`,
    );
    expect(layoutRust).toContain(
      `fn default_chapter_break_space() -> f64 {\n    ${BOOK_OPTIONS_DEFAULTS.chapter_break_space_mm}.0`,
    );
    expect(layoutRust).toContain(
      `fn default_scene_break_height_mm() -> f64 {\n    ${BOOK_OPTIONS_DEFAULTS.scene_break_height_mm}.0`,
    );

    const tocDefault = layoutRust.slice(
      layoutRust.indexOf('impl Default for TocConfig'),
      layoutRust.indexOf('impl TocConfig'),
    );
    expect(tocDefault).toContain(`enabled: ${BOOK_OPTIONS_DEFAULTS.toc.enabled}`);
    expect(tocDefault).toContain('style: TocStyle::Classic');
    expect(tocDefault).toContain(`depth: ${BOOK_OPTIONS_DEFAULTS.toc.depth}`);
    expect(layoutRust).toContain(`"${BOOK_OPTIONS_DEFAULTS.toc.title}".to_string()`);

    const imageDefault = layoutRust.slice(
      layoutRust.indexOf('impl Default for ImageSpec'),
      layoutRust.indexOf('pub struct LayoutSpec'),
    );
    expect(imageDefault).toContain('placement: ImagePlacement::Inline');
    expect(imageDefault).toContain(`grayscale: ${IMAGE_RESET_DEFAULTS.grayscale}`);
    expect(imageDefault).toContain(`contrast: ${IMAGE_RESET_DEFAULTS.contrast}.0`);
    expect(imageDefault).toContain(`brightness: ${IMAGE_RESET_DEFAULTS.brightness}.0`);
    expect(imageDefault).toContain(`width_percent: ${IMAGE_RESET_DEFAULTS.width_percent}.0`);
    expect(imageDefault).toContain(
      `cap_to_natural_size: ${IMAGE_RESET_DEFAULTS.cap_to_natural_size}`,
    );
    expect(imageDefault).toContain('caption_override: None');
    expect(imageDefault).toContain('rotation: ImageRotation::Deg0');
    expect(imageDefault).toContain('alignment: ImageAlignment::Center');
    expect(imageDefault).toContain('plate_fit: PageArtworkFit::Margins');
    expect(imageDefault).toContain(`zoom: ${IMAGE_RESET_DEFAULTS.zoom}.0`);
    expect(imageDefault).toContain(`offset_x: ${IMAGE_RESET_DEFAULTS.offset_x}.0`);
    expect(imageDefault).toContain(`offset_y: ${IMAGE_RESET_DEFAULTS.offset_y}.0`);

    const sewingDefault = impositionRust.slice(
      impositionRust.indexOf('impl Default for SewingMarksSpec'),
      impositionRust.indexOf('impl SewingMarksSpec'),
    );
    expect(sewingDefault).toContain('mode: SewingMarksMode::None');
    expect(sewingDefault).toContain(`stations: ${DEFAULT_SEWING.stations}`);
    expect(sewingDefault).toContain(`margin_mm: ${DEFAULT_SEWING.margin_mm}.0`);
    expect(sewingDefault).toContain(`tape_width_mm: ${DEFAULT_SEWING.tape_width_mm}.0`);
    expect(sewingDefault).toContain('style: SewingMarkStyle::Crosshair');

    const imposeDefault = impositionRust.slice(
      impositionRust.indexOf('impl Default for ImpositionSpec'),
      impositionRust.indexOf('pub struct SignaturePlan'),
    );
    expect(imposeDefault).toContain(
      `sheets_per_signature: ${IMPOSE_DIALOG_DEFAULTS.sheets_per_signature}`,
    );
    expect(imposeDefault).toContain('custom_signatures: None');
    expect(imposeDefault).toContain('page_range: None');
    expect(imposeDefault).toContain('page_direction: PageDirection::Ltr');
    expect(imposeDefault).toContain('duplex_mode: DuplexMode::Duplex');
    expect(imposeDefault).toContain(
      `reverse_manual_backs: ${IMPOSE_DIALOG_DEFAULTS.reverse_manual_backs}`,
    );
    expect(imposeDefault).toContain('flip_edge: FlipEdge::ShortEdge');
    expect(imposeDefault).toContain(
      `back_offset_x_mm: ${IMPOSE_DIALOG_DEFAULTS.back_offset_x_mm}.0`,
    );
    expect(imposeDefault).toContain(
      `back_offset_y_mm: ${IMPOSE_DIALOG_DEFAULTS.back_offset_y_mm}.0`,
    );
    expect(imposeDefault).toContain(`creep_mm: ${IMPOSE_DIALOG_DEFAULTS.creep_mm}.0`);
    expect(IMPOSE_DIALOG_DEFAULTS.creep_mode).toBe('manual');
    expect(imposeDefault).toContain('creep_mode: CreepMode::Manual');
    expect(imposeDefault).toContain('scaling_mode: ScalingMode::Original');
    expect(imposeDefault).toContain('page_positioning: PagePositioning::SpineAligned');
    expect(imposeDefault).toContain(
      `sheet_margin_mm: ${IMPOSE_DIALOG_DEFAULTS.sheet_margin_mm}.0`,
    );
    expect(imposeDefault).toContain('source_rotation: SourceRotation::None');
    expect(imposeDefault).toContain(
      `spine_bounds_marks: ${IMPOSE_DIALOG_DEFAULTS.spine_bounds_marks}`,
    );
    expect(imposeDefault).toContain('mark_tone: MarkTone::Black');
    expect(imposeDefault).toContain('mark_line_style: MarkLineStyle::Solid');
  });

  it('keeps release.yml WASM stubs aligned with every quire.worker.ts import and signature', () => {
    const workerSrc = readRust('web/src/client/quire.worker.ts');
    const releaseYml = readRust('.github/workflows/release.yml');
    const realDts = readRust('web/src/wasm-pkg/quire_wasm.d.ts');

    const importMatch = /import\s+\w+\s*,\s*\{([\s\S]*?)\}\s+from\s+['"]\.\.\/wasm-pkg\/quire_wasm\.js['"]/.exec(
      workerSrc,
    );
    expect(importMatch).not.toBeNull();
    const namedImports = importMatch![1]
      .split(',')
      .map((s) => s.trim())
      .filter(Boolean);
    expect(namedImports.length).toBeGreaterThanOrEqual(4);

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

  it('keeps browser craft asset_id validation aligned with crates/quire-cli/src/host.rs', () => {
    const workerSrc = readRust('web/src/client/quire.worker.ts');
    const hostRust = readRust('crates/quire-cli/src/host.rs');
    const assetsRust = readRust('crates/quire-cli/src/assets/mod.rs');

    expect(assetsRust).toContain('validate_safe_path_segment(asset_id, 80, false)');
    expect(assetsRust).toContain("asset_id.contains('.')");
    expect(workerSrc).toContain('// mirrors crates/quire-cli/src/host.rs::validate_safe_path_segment');
    expect(workerSrc).toContain('UTF8_ENCODER.encode(trimmed).byteLength > 80');
    expect(workerSrc).toContain("trimmed.includes('.')");
    const extErr =
      "asset_id for initials/ornaments/pages should be an identifier without a file extension (e.g. 'fleuron', not 'fleuron.png')";
    expect(assetsRust).toContain(extErr);
    expect(workerSrc).toContain(extErr);
    expect(hostRust).toContain('base.eq_ignore_ascii_case("CON")');
    expect(hostRust).toContain('base.eq_ignore_ascii_case("NUL")');
    expect(hostRust).toContain("'\\u{00B9}' | '\\u{00B2}' | '\\u{00B3}'");
    expect(workerSrc).toContain('con|prn|aux|nul|conin\\$|conout\\$|(?:com|lpt)[0-9\\u00B9\\u00B2\\u00B3]');
  });
});
