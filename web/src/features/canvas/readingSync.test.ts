import { describe, expect, it } from 'vitest';
import type { BookDiagnostics } from '@/client/types';
import {
  blockIndexToSpreadPage,
  chapterForSpreadPage,
  parseDraftKey,
  pickFirstDraftTarget,
  spreadPageToBlockIndex,
} from './readingSync';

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
});
