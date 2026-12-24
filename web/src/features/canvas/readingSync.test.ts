import { describe, expect, it } from 'vitest';
import type { BookDiagnostics, SignaturePlan, StructureReport } from '@/client/types';
import {
  blockIndexToSpreadPage,
  chapterForSheetPages,
  chapterForSpreadPage,
  compileLandingPage,
  isAtBookOpening,
  parseDraftKey,
  pickFirstDraftTarget,
  resolveImposedSheetTarget,
  selectionPageInput,
  sheetIndexForTargetPage,
  sourcePagesOnSheet,
  spreadPageToBlockIndex,
  targetPageForSelection,
} from './readingSync';
import { decodeOutputSide } from './spreadMath';

function makeDiagnostics(): BookDiagnostics {
  return {
    total_pages: 12,
    blank_verso_pages: [2, 6],
    estimated_spine_mm: 0.9,
    chapters: [
      {
        node_id: 10,
        title: 'Chapter 1',
        start_page: 3,
        end_page: 5,
        page_span: 3,
        trailing_lines: 18,
        trailing_fill_ratio: 0.7,
      },
      {
        node_id: 20,
        title: 'Chapter 2',
        start_page: 7,
        end_page: 11,
        page_span: 5,
        trailing_lines: 12,
        trailing_fill_ratio: 0.5,
      },
    ],
    short_trailing_pages: [],
    widows_and_orphans: [],
    image_warnings: [],
    signature_plan: {
      logical_pages: 12,
      padded_pages: 16,
      blank_pages: 4,
      leading_blank_pages: 0,
      trailing_blank_pages: 4,
      front_flyleaf_pages: 0,
      back_flyleaf_pages: 0,
      pages_per_sheet: 4,
      minimum_sheets: 3,
      total_sheets: 4,
      sheets_per_sig: [4],
    },
    warnings: [],
    structured_warnings: [],
  };
}

describe('readingSync', () => {
  it('resolves direct chapter pages, falls back across blank versos, and returns null on standalone front matter', () => {
    const diag = makeDiagnostics();

    // Standalone Title Page 1 has no chapter on its spread.
    expect(chapterForSpreadPage(diag, 1)).toBeNull();

    // Blank verso page 2 shares spread [2, 3] with Chapter 1 starting on recto page 3.
    expect(chapterForSpreadPage(diag, 2)).toEqual({ chapter: diag.chapters[0], page: 3 });

    // Direct page inside Chapter 1.
    expect(chapterForSpreadPage(diag, 4)).toEqual({ chapter: diag.chapters[0], page: 4 });

    // Blank verso page 6 shares spread [6, 7] with Chapter 2 starting on recto page 7.
    expect(chapterForSpreadPage(diag, 6)).toEqual({ chapter: diag.chapters[1], page: 7 });

    // Trailing blank page 12 shares spread [12] alone (end page), so returns null.
    expect(chapterForSpreadPage(diag, 12)).toBeNull();
  });

  it('preserves any chapter sharing the target page without following it off the page', () => {
    const diag = makeDiagnostics();
    diag.chapters[1]!.start_page = 5;
    for (const chapter of diag.chapters) {
      expect(chapterForSpreadPage(diag, 5, chapter.node_id)?.chapter).toBe(chapter);
    }
    expect(chapterForSpreadPage(diag, 5, 99)?.chapter).toBe(diag.chapters[0]);
    expect(chapterForSpreadPage(diag, 4, 20)?.chapter).toBe(diag.chapters[0]);
    expect(chapterForSpreadPage(diag, 7, 10)?.chapter).toBe(diag.chapters[1]);
  });

  it('round-trips every page in a multi-page chapter cleanly through block indices', () => {
    for (const [startPage, endPage, totalBlocks] of [
      [3, 6, 20],
      [1, 10, 47],
      [5, 5, 12],
      [1, 4, 4],
    ] as const) {
      for (let page = startPage; page <= endPage; page++) {
        const block = spreadPageToBlockIndex(page, startPage, endPage, totalBlocks);
        expect(block).toBeGreaterThanOrEqual(0);
        expect(block).toBeLessThan(totalBlocks);
        const mappedBack = blockIndexToSpreadPage(block, totalBlocks, startPage, endPage);
        expect(mappedBack).toBe(page);
      }
    }
    // Degenerate inputs stay safely in bounds.
    expect(spreadPageToBlockIndex(5, 1, 5, 0)).toBe(0);
    expect(blockIndexToSpreadPage(10, 0, 3, 8)).toBe(3);
  });

  it('parses valid draft keys and selects draft targets in priority order', () => {
    expect(parseDraftKey('12:4')).toEqual({ nodeId: 12, blockIndex: 4 });
    expect(parseDraftKey('bad')).toBeNull();
    expect(parseDraftKey('12:-1')).toBeNull();
    expect(parseDraftKey(':4')).toBeNull();

    const drafts = {
      '20:7': 'edited',
      '10:5': 'edited',
      '10:2': 'edited',
      '30:1': 'edited',
    };

    // Prefers lowest block in preferredNodeId when present.
    expect(
      pickFirstDraftTarget(drafts, [10, 20, 30], { preferredNodeId: 10 }),
    ).toEqual({ nodeId: 10, blockIndex: 2 });

    // Falls back to earliest chapter in literary order when preferred chapter has no draft.
    expect(
      pickFirstDraftTarget(drafts, [30, 20, 10], { preferredNodeId: 99 }),
    ).toEqual({ nodeId: 30, blockIndex: 1 });

    // Excludes the active chapter when already in Text view and another chapter holds a draft.
    expect(
      pickFirstDraftTarget(drafts, [10, 20, 30], { preferredNodeId: 10, excludeNodeId: 10 }),
    ).toEqual({ nodeId: 20, blockIndex: 7 });
  });

  it('resolves target pages across chapters, dividers, figures, and reading progress', () => {
    const diag: BookDiagnostics = {
      ...makeDiagnostics(),
      special_pages: [{ kind: 'divider_page', page: 6, title: 'Part II', node_id: 99 }],
      image_pages: { '20:4': 9 },
    };
    const structure = {
      title: 'Test',
      authors: [],
      source_kind: 'epub',
      tree_truncated: false,
      total_nodes: 3,
      chapter_count: 2,
      total_words: 1200,
      asset_bytes: 0,
      undo_depth: 0,
      redo_depth: 0,
      max_undo_depth: 30,
      state_version: 1,
      boilerplate_candidates: [],
      tree: [
        { id: 10, title: 'Chapter 1', kind: 'chapter', word_count: 600, block_count: 10, children: [] },
        {
          id: 99,
          title: 'Part II',
          kind: 'part',
          word_count: 600,
          block_count: 0,
          children: [
            { id: 20, title: 'Chapter 2', kind: 'chapter', word_count: 600, block_count: 20, children: [] },
          ],
        },
        { id: 30, title: 'Excluded', kind: 'chapter', word_count: 100, block_count: 2, children: [] },
      ],
      volumes: [
        {
          volume_id: 1,
          title: 'Book 1',
          chapter_count: 2,
          node_count: 2,
          word_count: 1200,
          estimated_pages: 12,
          estimated_spine_mm: 0.9,
          literary_containers: [],
          estimated_signature_plan: diag.signature_plan,
          first_node: 10,
          last_node: 20,
          node_ids: [10, 20],
        },
      ],
    } as unknown as StructureReport;

    // Fresh Book 1 opening stays on Page 1 (Title Page).
    expect(
      isAtBookOpening({
        structure,
        volumeId: 1,
        diagnostics: diag,
        nodeId: 10,
        readingBlock: 0,
        previewSpreadPage: 1,
      }),
    ).toBe(true);
    expect(
      compileLandingPage({
        diagnostics: diag,
        structure,
        volumeId: 1,
        nodeId: 10,
        readingBlock: 0,
        activeSpreadPage: 1,
        previewSpreadPage: 1,
        preservePage: false,
      }),
    ).toBe(1);

    // Non-first chapter lands on its compiled start page (or reading block page).
    expect(
      compileLandingPage({
        diagnostics: diag,
        structure,
        volumeId: 1,
        nodeId: 20,
        chapter: { node_id: 20, total_blocks: 20 },
        readingBlock: 12,
        activeSpreadPage: 1,
        previewSpreadPage: 1,
        preservePage: false,
      }),
    ).toBe(10);

    // Container divider lands on its divider page at block 0, and into Chapter 2 once readingBlock > 0.
    expect(
      targetPageForSelection({ diagnostics: diag, structure, nodeId: 99, readingBlock: 0 }),
    ).toMatchObject({ kind: 'divider', page: 6 });
    expect(
      targetPageForSelection({
        diagnostics: diag,
        structure,
        nodeId: 99,
        chapter: { node_id: 20, total_blocks: 20 },
        readingBlock: 10,
      }),
    ).toMatchObject({ kind: 'chapter', page: 9 });

    // Illustration occurrence overrides chapter start page.
    expect(
      targetPageForSelection({ diagnostics: diag, structure, nodeId: 20, occurrenceKey: '20:4' }),
    ).toMatchObject({ kind: 'figure', page: 9 });

    // Quick Preview page offset on Chapter 1 maps into compiled Chapter 1 pages.
    expect(
      compileLandingPage({
        diagnostics: diag,
        structure,
        volumeId: 1,
        nodeId: 10,
        readingBlock: 0,
        activeSpreadPage: 1,
        previewSpreadPage: 3,
        chapterPreviewNodeId: 10,
        preservePage: false,
      }),
    ).toBe(5);

    // Excluded chapter has no compiled target page.
    expect(targetPageForSelection({ diagnostics: diag, structure, nodeId: 30 })).toBeNull();

    // selectionPageInput suppresses Quick Preview offset by default (explicit selectNode)
    // and applies it only when includePreviewOffset is explicitly requested.
    const snapshot = {
      diagnostics: diag,
      structure,
      activeVolumeId: 1,
      selectedNodeId: 10,
      activeChapter: { node_id: 10, total_blocks: 10 },
      activeSpreadPage: 1,
      previewSpreadPage: 3,
      chapterPreview: { node_id: 10 },
    };
    expect(targetPageForSelection(selectionPageInput(snapshot))).toMatchObject({
      kind: 'chapter',
      page: 3,
    });
    expect(
      targetPageForSelection(selectionPageInput(snapshot, { includePreviewOffset: true })),
    ).toMatchObject({ kind: 'chapter', page: 5 });
  });

  it('resolves exact printed sheet chapters without inventing excluded facing pages (folio range 2,7,10,17)', () => {
    const plan: SignaturePlan = {
      ...makeDiagnostics().signature_plan,
      sheets_per_sig: [1],
      minimum_sheets: 1,
      total_sheets: 1,
      logical_pages: 4,
      padded_pages: 4,
      pages_per_sheet: 4,
      blank_pages: 0,
      trailing_blank_pages: 0,
      // Custom folio range: 2,7,10,17 -> Front has [2, 17], Back has [7, 10].
      source_page_indices: [1, 6, 9, 16],
    };
    const diag: BookDiagnostics = {
      ...makeDiagnostics(),
      total_pages: 20,
      blank_verso_pages: [2, 7, 10],
      signature_plan: plan,
      chapters: [
        {
          node_id: 10,
          title: 'Absent Facing Chapter',
          start_page: 3,
          end_page: 6,
          page_span: 4,
          trailing_lines: 10,
          trailing_fill_ratio: 0.5,
        },
        {
          node_id: 40,
          title: 'Printed Sheet Chapter',
          start_page: 17,
          end_page: 20,
          page_span: 4,
          trailing_lines: 10,
          trailing_fill_ratio: 0.5,
        },
      ],
    };

    const front = sourcePagesOnSheet(plan, 0, 'duplex', true);
    expect(front).toEqual({ sidePages: [2, 17], sheetPages: [2, 7, 10, 17] });
    // Print resolves printed page 17 on Front instead of inventing absent facing page 3.
    expect(chapterForSheetPages(diag, front.sidePages, front.sheetPages)).toEqual({
      chapter: diag.chapters[1],
      page: 17,
    });
    // Back side [7, 10] has no chapter of its own, so it falls back to printed page 17 on the sheet.
    const back = sourcePagesOnSheet(plan, 1, 'duplex', true);
    expect(back).toEqual({ sidePages: [7, 10], sheetPages: [2, 7, 10, 17] });
    expect(chapterForSheetPages(diag, back.sidePages, back.sheetPages)).toEqual({
      chapter: diag.chapters[1],
      page: 17,
    });
    // Design (Spread) keeps its facing-page fallback for blank verso page 2 -> page 3.
    expect(chapterForSpreadPage(diag, 2)).toEqual({
      chapter: diag.chapters[0],
      page: 3,
    });
  });

  it('maps target pages to sheets across duplex modes, source_page_indices (!1), and decodes sheet pages back', () => {
    const plan: SignaturePlan = {
      ...makeDiagnostics().signature_plan,
      logical_pages: 12,
      padded_pages: 16,
      total_sheets: 4,
      sheets_per_sig: [4],
      // Exclude page 1 ("!1"): logical slot 1 carries source page 2, slot 2 carries source page 3, ...
      source_page_indices: [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 11],
    };

    // Excluded page 1 is not printed anywhere in the plan.
    expect(sheetIndexForTargetPage(plan, 1, 'duplex', true, 8)).toBeNull();

    // Source page 3 is at logical position 2 (Sheet 1 Back in a 4-sheet folio sig).
    const backHit = sheetIndexForTargetPage(plan, 3, 'duplex', true, 8);
    expect(backHit).toMatchObject({
      location: { sheetNum: 1, side: 'back' },
      omittedSide: false,
      shownSide: 'back',
    });

    // Under fronts_only, Sheet 1 Back falls back cleanly to Sheet 1 Front and flags omittedSide.
    const frontsFallback = sheetIndexForTargetPage(plan, 3, 'fronts_only', true, 4);
    expect(frontsFallback).toMatchObject({
      sheetIndex: 0,
      location: { sheetNum: 1, side: 'back' },
      omittedSide: true,
      shownSide: 'front',
    });

    // Source page 12 appears twice in source_page_indices (logical 11 on back, logical 12 on front):
    // under fronts_only, it picks the printed front copy instead of falling back!
    const duplicateCopy = sheetIndexForTargetPage(plan, 12, 'fronts_only', true, 4);
    expect(duplicateCopy).not.toBeNull();
    expect(duplicateCopy!.omittedSide).toBe(false);
    expect(duplicateCopy!.shownSide).toBe('front');

    // sourcePagesOnSheet recovers the exact printed source pages on that physical side and sheet.
    const duplexTarget = sheetIndexForTargetPage(plan, 8, 'duplex', true, 8)!;
    const { sidePages, sheetPages } = sourcePagesOnSheet(plan, duplexTarget.sheetIndex, 'duplex', true);
    expect(sidePages).toContain(8);
    expect(sheetPages).toContain(8);
    expect(decodeOutputSide(duplexTarget.sheetIndex, plan.total_sheets, 'duplex', true)).toEqual(
      duplexTarget.location,
    );
  });

  it('resolves shared imposed sheets deterministically and respects openingUntouched on first-chapter picks', () => {
    const diag = makeDiagnostics();
    const plan16: SignaturePlan = {
      ...diag.signature_plan,
      logical_pages: 16,
      padded_pages: 16,
      total_sheets: 4,
      sheets_per_sig: [4],
      blank_pages: 0,
    };
    const diag16: BookDiagnostics = {
      ...diag,
      total_pages: 16,
      signature_plan: plan16,
      chapters: [
        { ...diag.chapters[0], node_id: 1, start_page: 3, end_page: 8, page_span: 6 },
        { ...diag.chapters[1], node_id: 2, start_page: 9, end_page: 12, page_span: 4 },
        { ...diag.chapters[1], node_id: 3, title: 'Chapter 3', start_page: 13, end_page: 16, page_span: 4 },
      ],
    };
    const sheets = {
      plan: plan16,
      imposition: { duplex_mode: 'duplex' as const, reverse_manual_backs: true },
    };

    // Sheet 2 Back (idx 3) holds pages [4, 13] (Chapter 1 and Chapter 3).
    // With preferredNodeId = null (manual sheet turn), always resolves page 4 / Chapter 1.
    expect(resolveImposedSheetTarget(diag16, sheets, 3, null)).toEqual({
      page: 4,
      chapterHit: { page: 4, chapter: diag16.chapters[0] },
    });
    // Sheet 1 Front (idx 0) holds pages [1, 16]: Spread preserves Page 1 (Title Page), while
    // Manuscript opens the printed chapter on that sheet (page 16 / Chapter 3).
    expect(resolveImposedSheetTarget(diag16, sheets, 0, null)).toEqual({
      page: 1,
      chapterHit: { page: 16, chapter: diag16.chapters[2] },
    });
    // With explicit preferredNodeId = 3, resolves page 13 / Chapter 3.
    expect(resolveImposedSheetTarget(diag16, sheets, 3, 3)).toEqual({
      page: 13,
      chapterHit: { page: 13, chapter: diag16.chapters[2] },
    });

    // When openingUntouched is false, first chapter lands on its chapter start page (3), not Page 1.
    expect(
      isAtBookOpening({
        structure: null,
        volumeId: 1,
        diagnostics: diag16,
        nodeId: 1,
        readingBlock: 0,
        previewSpreadPage: 1,
        openingUntouched: false,
      }),
    ).toBe(false);
    expect(
      compileLandingPage({
        diagnostics: diag16,
        structure: null,
        nodeId: 1,
        readingBlock: 0,
        previewSpreadPage: 1,
        volumeId: 1,
        activeSpreadPage: 1,
        preservePage: false,
        openingUntouched: false,
      }),
    ).toBe(3);
  });
});
