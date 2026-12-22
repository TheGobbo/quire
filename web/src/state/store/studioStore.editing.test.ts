import { describe, expect, it, vi } from 'vitest';
import { createBrowserDraftStore } from '@/client/draftStore';
import { createVirtualBrowser } from '@/client/testBrowserStorage';
import { QuireError, type HistoryScope } from '@/client/types';
import { decodeOutputSide } from '@/features/canvas/spreadMath';
import { createStudioStore } from './createStudioStore';
import { LEFT_PANE_DRAWER_MAX_WIDTH } from './helpers';
import { renderedSheets } from './renderedSheets';
import type { StudioStore } from './types';
import { BASE_SIGNATURE_PLAN, makeTestImageDiagnostic, makeTestVolumeSettings, TEST_CONTRACT_BOUNDS } from './testFixtures';
import {
  createMockClient,
  createReplyQueue,
  createShelfClient,
  makeChapter,
  makeEpubReport,
  makeFile,
  makePreview,
} from './testHarness';

describe('createStudioStore (editing, drafts & navigation)', () => {
  const chapterChanges: Array<[string, (s: StudioStore) => Promise<unknown>]> = [
    ['Replace All', (s) => s.replaceText({
      find: 'First', replace: 'Updated', dryRun: false, caseSensitive: false, includeTitles: false,
    })],
    ['Smart Typography', (s) => s.applySmartTypography({ dryRun: false })],
    ['replacing the source', (s) => s.applyReplaceManuscript({
      stage_id: 'next', expected_state_version: 1, source_digest: 'a'.repeat(64),
    })],
    ['renaming', (s) => s.updateNode(1, 'Changed')],
    ['merging', (s) => s.mergeNodeWithPrevious(2)],
    ['splitting', (s) => s.splitChaptersAt([{ node_id: 1, block_index: 1, keep_block: false }])],
    ['editing a block', (s) => s.editBlock(1, 0, 'Updated')],
    ['deleting a block', (s) => s.deleteBlock(1, 0)],
    ['deleting multiple blocks', (s) => s.deleteBlocks(1, [0, 1])],
    ['a caption change', (s) => s.configureImage('picture', { caption_override: 'Updated' })],
  ];

  it.each(chapterChanges)('drops stale text and output if the chapter read fails after %s', async (_, change) => {
    const client = createMockClient();
    const replace = vi.mocked(client.replaceText).getMockImplementation()!;
    const smart = vi.mocked(client.applySmartTypography).getMockImplementation()!;
    vi.mocked(client.replaceText).mockImplementation(async (args) => ({
      ...await replace(args), dry_run: false, replacements: 1, affected_nodes: [1],
    }));
    vi.mocked(client.applySmartTypography).mockImplementation(async (args) => ({
      ...await smart(args), dry_run: false, blocks_modified: 1, affected_nodes: [1],
    }));
    const compile = vi.mocked(client.compileBook).getMockImplementation()!;
    let version = 1;
    vi.mocked(client.compileBook).mockImplementation(async (id) => ({
      ...await compile(id), pdfBytes: new Uint8Array([version]),
    }));
    const triggerDownload = vi.fn();
    const handle = createStudioStore({
      createClient: async () => client, triggerDownload, localStorage: null, sessionStorage: null,
    });
    const state = handle.store.getState;
    try {
      await state().connectClient();
      await state().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));
      await state().compileActiveVolume();
      expect(state().compiledPdfBytes).toEqual(new Uint8Array([1]));
      version += 1;
      vi.mocked(client.readChapter).mockRejectedValueOnce(new Error('Chapter unavailable'));
      await change(state());
      expect(state().hasUnsavedChanges).toBe(true);
      expect(state().compiledPdfBytes).toBeNull();
      expect(state().activeChapter).toBeNull();
      await state().requestExportPdf('reading');
      if (state().exportPreflight) await state().confirmExportPreflight();
      expect(triggerDownload.mock.calls[0]?.[0]).toEqual(new Uint8Array([version]));
    } finally {
      handle.dispose();
    }
  });

  it('hands a refused pattern to the search that asked, and raises a notice for anyone else', async () => {
    const fault = new QuireError('not valid', 'invalid_input', {
      reason: 'invalid_pattern', causes: ['unclosed group'],
    });
    const client = createMockClient();
    vi.mocked(client.replaceText).mockRejectedValue(fault);
    const handle = createStudioStore({ createClient: async () => client, localStorage: null, sessionStorage: null });
    const state = handle.store.getState;
    try {
      await state().connectClient();
      await state().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));
      const search = {
        find: '(', replace: '', regex: true, caseSensitive: false, includeTitles: true, dryRun: true,
      };
      const onPatternFault = vi.fn();
      const { toasts } = state();
      expect(await state().replaceText(search, onPatternFault)).toBeNull();
      expect(onPatternFault.mock.calls).toEqual([[fault]]);
      expect(state().toasts).toBe(toasts);
      expect(state().lastError).toBeNull();

      expect(await state().replaceText(search)).toBeNull();
      expect(state().toasts.at(-1)).toMatchObject({
        tone: 'danger', message: 'This pattern is not a valid regular expression (unclosed group).',
      });

      // Any other refusal is not the pattern's, so the search does not hide it.
      vi.mocked(client.replaceText).mockRejectedValue(new QuireError('fixed pages', 'unsupported_for_pdf'));
      expect(await state().replaceText(search, onPatternFault)).toBeNull();
      expect(onPatternFault).toHaveBeenCalledTimes(1);
      expect(state().toasts).toHaveLength(toasts.length + 2);
    } finally {
      handle.dispose();
    }
  });

  it('tracks textDrafts dirty state and clears hasUnsavedChanges when undoing back to clean depth', async () => {
    const mockClient = createShelfClient();
    const handle = createStudioStore({
      createClient: async () => mockClient,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));

    expect(store.getState().hasUnsavedChanges).toBe(false);
    store.getState().setTextDraft('1:0', 'Edited text');
    expect(store.getState().hasUnsavedChanges).toBe(true);
    store.getState().setTextDraft('1:0', null);
    expect(store.getState().hasUnsavedChanges).toBe(false);

    // Make a committed edit, then undo back to undo_depth === 0 -> clean again!
    await store.getState().updateTypography({ font_size_pt: 13 }, false);
    expect(store.getState().hasUnsavedChanges).toBe(true);
    await store.getState().undo();
    expect(store.getState().hasUnsavedChanges).toBe(false);

    // Save at depth 1, undo to 0, branch forward to depth 1, then undo + redo back to depth 1:
    // the save anchor was invalidated by branching, so depth 1 must NOT report clean!
    await store.getState().updateTypography({ font_size_pt: 12 }, false);
    expect(await store.getState().saveToBookshelf()).toBe(true);
    expect(store.getState().hasUnsavedChanges).toBe(false);
    await store.getState().undo();
    expect(store.getState().hasUnsavedChanges).toBe(true);
    await store.getState().updateTypography({ font_size_pt: 14 }, false);
    expect(store.getState().hasUnsavedChanges).toBe(true);
    await store.getState().undo();
    expect(store.getState().hasUnsavedChanges).toBe(true);
    await store.getState().redo();
    expect(store.getState().structure?.undo_depth).toBe(1);
    expect(store.getState().hasUnsavedChanges).toBe(true);

    // Save at depth 1, push past ENGINE_MAX_UNDO_DEPTH (30) so the save anchor is evicted,
    // then undo all the way back to depth 1 -> must remain dirty because the saved snapshot was evicted.
    expect(await store.getState().saveToBookshelf()).toBe(true);
    expect(store.getState().hasUnsavedChanges).toBe(false);
    for (let i = 0; i < 30; i += 1) {
      await store.getState().updateTypography({ font_size_pt: 10 + (i % 4) }, false);
    }
    expect(store.getState().structure?.undo_depth).toBe(30);
    for (let i = 0; i < 29; i += 1) {
      await store.getState().undo();
    }
    expect(store.getState().structure?.undo_depth).toBe(1);
    expect(store.getState().hasUnsavedChanges).toBe(true);

    handle.dispose();
  });

  it('keeps Text view scroll and selection per chapter, and runs a block jump only once', async () => {
    const mockClient = createMockClient();
    const handle = createStudioStore({
      createClient: async () => mockClient,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));
    const gen = store.getState().projectGen;

    store.getState().setTextScrollTop(gen, 1, 420);
    store.getState().setTextSelection({ nodeId: 1, indices: [0, 1] });
    store.getState().switchCanvasView('spread');
    store.getState().switchCanvasView('edit');
    expect(store.getState().textScrollPositions[1]).toEqual({ top: 420, first: 0 });
    expect(store.getState().textSelection).toEqual({ nodeId: 1, indices: [0, 1] });

    await store.getState().jumpToBlock(1, 1);
    const jump = store.getState().focusedBlock;
    expect(jump).toMatchObject({ nodeId: 1, blockIndex: 1, scrolled: false });
    store.getState().markFocusedBlockScrolled(jump!.token - 1);
    expect(store.getState().focusedBlock?.scrolled).toBe(false);
    store.getState().markFocusedBlockScrolled(jump!.token);
    expect(store.getState().focusedBlock?.scrolled).toBe(true);

    await store.getState().deleteBlock(1, 0);
    expect(store.getState().textSelection).toBeNull();
    expect(store.getState().textScrollPositions[1]).toEqual({ top: 420, first: 0 });

    await store.getState().closeProject();
    expect(store.getState().textScrollPositions).toEqual({});
    store.getState().setTextScrollTop(gen, 1, 999);
    expect(store.getState().textScrollPositions).toEqual({});

    handle.dispose();
  });

  it('syncs Spread and Text reading position cleanly without clobbering uncommitted drafts', async () => {
    const twoChapterReport = makeEpubReport();
    const figure = makeTestImageDiagnostic({
      used_in_node_ids: [1],
      occurrences: [6, 9].map((block_index) => ({
        node_id: 1, node_title: 'Chapter 1', block_index, occurrence_key: `1:${block_index}`,
      })),
    });
    const makeBlocks = (nodeId: number) =>
      Array.from({ length: 20 }, (_, i) => ({
        index: i,
        kind: 'paragraph' as const,
        text: `Chapter ${nodeId} paragraph ${i}`,
      }));
    const mockClient = createMockClient({
      importManuscript: vi.fn(async () => twoChapterReport),
      inspectStructure: vi.fn(async () => twoChapterReport),
      inspectImages: vi.fn(async () => [figure]),
      readChapter: vi.fn(async (nodeId: number, offset = 0, limit = 80) => ({
        node_id: nodeId,
        title: `Chapter ${nodeId}`,
        kind: 'chapter' as const,
        word_count: 800,
        total_blocks: 20,
        blocks: makeBlocks(nodeId).slice(offset, offset + limit),
      })),
      compileBook: vi.fn(async () => ({
        diagnostics: {
          total_pages: 10,
          image_pages: { '1:6': 4, '1:9': 4 },
          blank_verso_pages: [],
          estimated_spine_mm: 0.8,
          chapters: [
            {
              node_id: 1,
              title: 'Chapter 1',
              start_page: 3,
              end_page: 6,
              page_span: 4,
              trailing_lines: 18,
              trailing_fill_ratio: 0.8,
            },
            {
              node_id: 2,
              title: 'Chapter 2',
              start_page: 7,
              end_page: 10,
              page_span: 4,
              trailing_lines: 18,
              trailing_fill_ratio: 0.8,
            },
          ],
          short_trailing_pages: [],
          widows_and_orphans: [],
          image_warnings: [],
          signature_plan: BASE_SIGNATURE_PLAN,
          warnings: [],
          structured_warnings: [],
        },
        pdfBytes: new Uint8Array([0x25, 0x50, 0x44, 0x46]),
      })),
    });
    const handle = createStudioStore({
      createClient: async () => mockClient,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importManuscript(makeFile('sync.epub', [0x50, 0x4b, 0x03, 0x04]));
    await store.getState().compileActiveVolume();

    // Draft an edit in Chapter 1 block 10, switch to Spread -> maps to Chapter 1 page 5 & preserves draft.
    store.getState().switchCanvasView('edit');
    store.getState().setTextDraft('1:10', 'Uncommitted draft in chapter 1');
    store.getState().switchCanvasView('spread');
    expect(store.getState().activeSpreadPage).toBe(5);
    expect(store.getState().textDrafts['1:10']).toEqual({
      value: 'Uncommitted draft in chapter 1',
      format: 'plain',
    });

    // Turn Spread to Chapter 2 page 9, switch to Text -> opens Chapter 2 at block 10 without dropping draft.
    store.getState().setActiveSpreadPage(9);
    store.getState().switchCanvasView('edit');
    await vi.waitFor(() => {
      expect(store.getState().activeChapter?.node_id).toBe(2);
      expect(store.getState().pendingTextScrollBlock?.nodeId).toBe(2);
      expect(store.getState().pendingTextScrollBlock?.blockIndex).toBe(10);
    });
    expect(store.getState().textDrafts['1:10']).toEqual({
      value: 'Uncommitted draft in chapter 1',
      format: 'plain',
    });

    // Inspector-style explicit page jump followed by switchCanvasView('spread') is never overwritten by Text.
    store.getState().setActiveSpreadPage(4);
    store.getState().switchCanvasView('spread');
    expect(store.getState().activeSpreadPage).toBe(4);

    // An exact location accompanies a finding only while it is still the current destination.
    const state = store.getState;
    state().jumpToSpreadPage(4, 1, 8);
    state().switchCanvasView('edit');
    await vi.waitFor(() => expect(state().pendingTextScrollBlock).toMatchObject({ nodeId: 1, blockIndex: 8 }));
    expect(state().focusedBlock).toMatchObject({ nodeId: 1, blockIndex: 8 });
    state().jumpToSpreadPage(4, 1, 8);
    state().setActiveSpreadPage(5);
    state().setActiveSpreadPage(4);
    state().switchCanvasView('edit');
    expect(state().pendingTextScrollBlock).toMatchObject({ nodeId: 1, blockIndex: 5 });
    expect(state().focusedBlock).toBeNull();
    // Both placements share a page. Only the selected one owns the return to Text.
    for (const occurrence of figure.occurrences!) {
      await state().showImageInView(figure.asset_id, 'spread', null, occurrence.occurrence_key);
      expect(state().activeSpreadPage).toBe(4);
      state().switchCanvasView('edit');
      expect(state().focusedBlock).toMatchObject({ nodeId: 1, blockIndex: occurrence.block_index });
    }
    state().switchCanvasView('spread');

    // Clicking the Status Bar draft pill jumps directly back to Chapter 1 block 10 with the draft intact.
    await store.getState().jumpToTextDraft();
    expect(store.getState().canvasView).toBe('edit');
    expect(store.getState().activeChapter?.node_id).toBe(1);
    expect(store.getState().focusedBlock).toMatchObject({ nodeId: 1, blockIndex: 10 });
    expect(store.getState().textDrafts['1:10']).toEqual({
      value: 'Uncommitted draft in chapter 1',
      format: 'plain',
    });

    // In Quick Preview mode, switching to Text before a newly selected chapter's preview finishes
    // must never revert selectedNodeId/activeChapter back to the stale chapterPreview.node_id.
    store.setState({
      compiledPdfBytes: null,
      diagnostics: null,
      canvasView: 'spread',
      selectedNodeId: 2,
      activeChapter: {
        node_id: 2,
        title: 'Chapter 2',
        kind: 'chapter',
        word_count: 800,
        total_blocks: 20,
        blocks: makeBlocks(2),
      },
      chapterPreview: {
        node_id: 1,
        title: 'Chapter 1',
        format: 'svg',
        page_offset: 0,
        total_chapter_pages: 4,
        total_pages_estimated: false,
        rendered_pages: 4,
        truncated: false,
        svgs: ['<svg/>'],
        warnings: [],
      },
    });
    store.getState().switchCanvasView('edit');
    expect(store.getState().selectedNodeId).toBe(2);
    expect(store.getState().activeChapter?.node_id).toBe(2);

    handle.dispose();
  });

  it.each(['plain', 'markup'] as const)('never deletes a selected %s draft, even in a mixed selection', async (format) => {
    const client = createMockClient();
    const handle = createStudioStore({ createClient: async () => client });
    const state = handle.store.getState;
    try {
      await state().connectClient();
      await state().importManuscript(makeFile('drafts.epub', [0x50, 0x4b]));
      const draft = { value: 'Keep my new words', format };
      state().setTextDraft('1:1', draft);
      state().setTextSelection({ nodeId: 1, indices: [0, 1] });
      expect(await state().deleteBlock(1, 1)).toBe(false);
      expect(await state().deleteBlocks(1, [0, 1])).toBe(false);
      expect(state().textDrafts['1:1']).toEqual(draft);
      expect(state().textSelection?.indices).toEqual([0, 1]);
      expect(client.deleteBlock).not.toHaveBeenCalled();
      expect(client.deleteBlocks).not.toHaveBeenCalled();
      expect(state().toasts.at(-1)?.tone).toBe('warn');
      state().setTextDraft('1:1', null);
      expect(await state().deleteBlocks(1, [0, 1])).toBe(true);
      expect(client.deleteBlocks).toHaveBeenCalledTimes(1);
    } finally {
      handle.dispose();
    }
  });

  it('finishes a saving sibling before shifting its block index and prevents stale writes during removal', async () => {
    const client = createMockClient();
    const handle = createStudioStore({ createClient: async () => client });
    const state = handle.store.getState;
    try {
      await state().connectClient();
      await state().importManuscript(makeFile('drafts.epub', [0x50, 0x4b]));
      state().setTextDraft('1:1', 'Save this paragraph');
      const queue = createReplyQueue(client);
      const save = state().editBlock(1, 1, 'Save this paragraph');
      const remove = state().deleteBlock(1, 0);
      expect(queue.calls.some((c) => c.name === 'deleteBlock')).toBe(false);
      const stale = state().editBlock(1, 1, 'Wrong paragraph');
      const second = state().deleteBlocks(1, [0, 2]);
      await queue.drain();
      expect(await save).not.toBeNull();
      expect(await remove).toBe(true);
      expect(await stale).toBeNull();
      expect(await second).toBe(false);
      expect(queue.calls.map((c) => c.name).filter((n) => /^(edit|delete)Blocks?$/.test(n)))
        .toEqual(['editBlock', 'deleteBlock']);
      expect(state().textDrafts['1:0']?.value).toBe('Save this paragraph');
    } finally {
      handle.dispose();
    }
  });

  it('isolates draft formats, captures inline markup parse errors, and supports alignment patches', async () => {
    const editBlock = vi.fn(async (_nodeId: number, _blockIndex: number, patch: unknown) => {
      if (
        typeof patch === 'object' &&
        patch !== null &&
        'format' in patch &&
        (patch as { format?: string; newText?: string }).format === 'markup' &&
        (patch as { newText?: string }).newText?.includes('unclosed')
      ) {
        throw new Error("unclosed '<b>' tag; expected '</b>'");
      }
      return {
        changed: true,
        warnings: [
          {
            code: 'general' as const,
            message: 'edited span crossed 1 inline formatting span(s)',
            informational: false,
            detail: { kind: 'edit_lost_formatting' as const, count: 1 },
          },
        ],
      };
    });

    const mockClient = createMockClient({ editBlock });
    const handle = createStudioStore({
      createClient: async () => mockClient,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importManuscript(makeFile('markup.epub', [0x50, 0x4b, 0x03, 0x04]));

    // 1. Toggling chapter-wide Markup mode preserves an existing plain draft's format.
    store.getState().setTextDraft('1:0', { value: 'Plain edit', format: 'plain' });
    store.getState().setTextEditFormat('markup');
    expect(store.getState().textEditFormat).toBe('markup');
    expect(store.getState().textDrafts['1:0']).toEqual({ value: 'Plain edit', format: 'plain' });

    // 2. Invalid markup populates textBlockErrors without clearing the user's draft or raising lastError.
    store.getState().setTextDraft('1:0', { value: '<b>unclosed', format: 'markup' });
    const badRes = await store
      .getState()
      .editBlock(1, 0, { newText: '<b>unclosed', format: 'markup' });
    expect(badRes).toBeNull();
    expect(store.getState().textBlockErrors['1:0']).toContain("unclosed '<b>'");
    expect(store.getState().textDrafts['1:0']).toEqual({ value: '<b>unclosed', format: 'markup' });
    expect(store.getState().lastError).toBeNull();

    // Editing the draft clears the stale inline error.
    store.getState().setTextDraft('1:0', { value: '<b>closed</b>', format: 'markup' });
    expect(store.getState().textBlockErrors['1:0']).toBeUndefined();

    // 3. Valid alignment-only patch succeeds and localizes structured formatting-loss warnings.
    const alignRes = await store.getState().editBlock(1, 0, { align: 'center' });
    expect(alignRes?.changed).toBe(true);
    expect(editBlock).toHaveBeenLastCalledWith(1, 0, {
      align: 'center', expectedStateVersion: store.getState().structure?.state_version,
    });
    expect(store.getState().toasts.some((t) => t.tone === 'warn' && t.message.includes('Markup'))).toBe(
      true,
    );

    // 4. Invalid markup tag containing "WASM" stays an inline error (never misclassified as transport failure),
    //    and an align-only edit does not wipe that inline markup error.
    editBlock.mockRejectedValueOnce(
      new Error(
        "unsupported tag '<WASM>' at byte 0; allowed tags are <b>, <i>, <sup>, <sub>, <br/>, <fn>, and <ruby>BASE<rt>RT</rt></ruby>",
      ),
    );
    store.getState().setTextDraft('1:0', { value: '<WASM>x</WASM>', format: 'markup' });
    const wasmTagRes = await store
      .getState()
      .editBlock(1, 0, { newText: '<WASM>x</WASM>', format: 'markup' });
    expect(wasmTagRes).toBeNull();
    expect(store.getState().lastError).toBeNull();
    expect(store.getState().textBlockErrors['1:0']).toContain('<WASM>');

    await store.getState().editBlock(1, 0, { align: 'right' });
    expect(store.getState().textBlockErrors['1:0']).toContain('<WASM>');

    // 5. Deleting a block in chapter 2 preserves uncommitted drafts in chapter 1, and deleting
    //    block 0 in chapter 1 remaps surviving higher-index drafts down cleanly.
    store.getState().setTextDraft('1:2', { value: 'Ch1 block 2 draft', format: 'plain' });
    store.getState().setTextDraft('2:0', { value: 'Ch2 draft', format: 'plain' });
    expect(await store.getState().deleteBlock(2, 0)).toBe(false);
    expect(store.getState().textDrafts['2:0']?.value).toBe('Ch2 draft');
    store.getState().setTextDraft('2:0', null);
    expect(await store.getState().deleteBlock(2, 0)).toBe(true);
    expect(store.getState().textDrafts['2:0']).toBeUndefined();
    expect(store.getState().textDrafts['1:0']).toEqual({ value: '<WASM>x</WASM>', format: 'markup' });
    expect(store.getState().textDrafts['1:2']).toEqual({ value: 'Ch1 block 2 draft', format: 'plain' });

    store.getState().setTextDraft('1:0', null);
    expect(await store.getState().deleteBlock(1, 0)).toBe(true);
    expect(store.getState().textDrafts['1:0']).toBeUndefined();
    expect(store.getState().textDrafts['1:1']).toEqual({ value: 'Ch1 block 2 draft', format: 'plain' });
    expect(store.getState().textDrafts['1:2']).toBeUndefined();

    // 5b. Drafts remap atomically with activeChapter (never a frame ahead while readChapter is pending).
    let releaseRead!: () => void;
    const delayedRead = new Promise<void>((resolve) => {
      releaseRead = resolve;
    });
    const origReadChapter = mockClient.readChapter;
    mockClient.readChapter = vi.fn(async (nodeId, offset, limit, opts) => {
      await delayedRead;
      return origReadChapter(nodeId, offset, limit, opts);
    });
    const pendingDel = store.getState().deleteBlock(1, 0);
    await Promise.resolve();
    await Promise.resolve();
    // While readChapter has not resolved yet, the draft still sits at its pre-delete key `1:1`.
    expect(store.getState().textDrafts['1:1']).toEqual({ value: 'Ch1 block 2 draft', format: 'plain' });
    expect(store.getState().textDrafts['1:0']).toBeUndefined();
    releaseRead();
    await pendingDel;
    mockClient.readChapter = origReadChapter;
    expect(store.getState().textDrafts['1:0']).toEqual({ value: 'Ch1 block 2 draft', format: 'plain' });
    expect(store.getState().textDrafts['1:1']).toBeUndefined();
    // Restore draft at `1:1` for the following assertions.
    store.getState().setTextDraft('1:0', null);
    store.getState().setTextDraft('1:1', { value: 'Ch1 block 2 draft', format: 'plain' });

    // 6. <session expired> markup tag stays an inline block error (never misclassified as transport failure).
    editBlock.mockRejectedValueOnce(
      new Error("unsupported tag '<session expired>' at byte 0; allowed tags are <b>, <i>"),
    );
    store.getState().setTextDraft('1:1', { value: '<session expired>', format: 'markup' });
    const sessionTagRes = await store
      .getState()
      .editBlock(1, 1, { newText: '<session expired>', format: 'markup' });
    expect(sessionTagRes).toBeNull();
    expect(store.getState().lastError).toBeNull();
    expect(store.getState().textBlockErrors['1:1']).toContain('<session expired>');

    // Alignment changes preserve the draft. A whole-book cleanup would rewrite it.
    vi.mocked(mockClient.inspectStructure).mockResolvedValueOnce(makeEpubReport({
      undo_scope: { affects_text: true, node_ids: [1], blocks: [] },
    }));
    vi.mocked(mockClient.undo).mockResolvedValueOnce({
      reverted_action: 'edit_block_align',
      scope: { affects_text: true, node_ids: [1], blocks: [] },
      remaining_undo_depth: 2,
      redo_depth: 1,
    });
    await store.getState().undo();
    expect(store.getState().textDrafts['1:1']).toEqual({
      value: '<session expired>',
      format: 'markup',
    });
    expect(store.getState().lastToast).toBe('Undid block alignment');

    vi.mocked(mockClient.inspectStructure).mockResolvedValueOnce(makeEpubReport({
      undo_scope: { affects_text: true },
    }));
    await store.getState().undo();
    expect(store.getState().textDrafts['1:1']?.value).toBe('<session expired>');
    expect(mockClient.undo).toHaveBeenCalledTimes(1);
    handle.dispose();
  });

  it.each(['undo', 'redo'] as const)('protects drafts if the history scope changes before or during %s', async (direction) => {
    const client = createMockClient();
    const handle = createStudioStore({
      createClient: async () => client,
      localStorage: null,
      sessionStorage: null,
    });
    const state = handle.store.getState;
    const inspect = vi.mocked(client.inspectStructure);
    const scopeKey = direction === 'undo' ? 'undo_scope' : 'redo_scope';
    const step = client[direction];
    try {
      await state().connectClient();
      await state().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));
      state().setTextDraft('1:0', 'Further changes');
      state().setTextDraft('2:1', 'Other chapter');
      const drafts = state().textDrafts;

      for (const scope of [
        { affects_text: true, node_ids: [1], blocks: [0] },
        { affects_text: true, node_ids: [2] },
        { affects_text: true },
        null,
      ]) {
        inspect.mockResolvedValueOnce(makeEpubReport({ [scopeKey]: scope, state_version: 4 }));
        await state()[direction]();
        expect(step).not.toHaveBeenCalled();
        expect(state().textDrafts).toBe(drafts);
      }

      inspect.mockRejectedValueOnce(new Error('History unavailable'));
      await state()[direction]();
      expect(step).not.toHaveBeenCalled();
      expect(state().textDrafts).toBe(drafts);

      // A peer changed the history again between the successful check and the write.
      inspect.mockResolvedValueOnce(makeEpubReport({
        [scopeKey]: { affects_text: true, node_ids: [1], blocks: [1] }, state_version: 7,
      }));
      vi.mocked(step).mockRejectedValueOnce(new QuireError('History changed', 'stale_preview'));
      await state()[direction]();
      expect(step).toHaveBeenCalledExactlyOnceWith(7);
      expect(state().textDrafts).toBe(drafts);
      expect(state().textRewrite).toBeNull();
      expect(state().toasts.at(-1)?.tone).toBe('warn');

      inspect.mockResolvedValueOnce(makeEpubReport({
        [scopeKey]: { affects_text: false }, state_version: 9,
      }));
      await state()[direction]();
      expect(step).toHaveBeenLastCalledWith(9);
      expect(state().textDrafts).toBe(drafts);
      expect(state().hasUnsavedChanges).toBe(true);
    } finally {
      handle.dispose();
    }
  });

  it('preserves paginated block window (>80 blocks) across Undo and Rename Chapter', async () => {
    const makeBigChapter = (nodeId: number, offset: number, limit: number, title = 'Long') => {
      const total = 95;
      const end = Math.min(total, offset + limit);
      return {
        node_id: nodeId,
        title,
        kind: 'chapter' as const,
        word_count: total * 5,
        total_blocks: total,
        blocks: Array.from({ length: Math.max(0, end - offset) }, (_, i) => ({
          index: offset + i,
          kind: 'paragraph',
          text: `Block ${offset + i}`,
        })),
      };
    };
    const readChapter = vi.fn(async (nodeId: number, offset = 0, limit = 80) =>
      makeBigChapter(nodeId, offset, limit),
    );
    const client = createMockClient({
      readChapter,
      undo: vi.fn(async () => ({
        reverted_action: 'edit_block',
        scope: { affects_text: true, node_ids: [1], blocks: [0] },
        remaining_undo_depth: 0,
        redo_depth: 1,
      })),
      updateNode: vi.fn(async () => undefined),
    });
    const handle = createStudioStore({
      createClient: async () => client,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importManuscript(makeFile('long.epub', [0x50, 0x4b, 0x03, 0x04]));

    expect(store.getState().activeChapter?.blocks.length).toBe(80);
    await store.getState().loadMoreBlocks();
    expect(store.getState().activeChapter?.blocks.length).toBe(95);

    await store.getState().undo();
    expect(store.getState().activeChapter?.blocks.length).toBe(95);

    await store.getState().updateNode(1, 'Renamed Long');
    expect(store.getState().activeChapter?.blocks.length).toBe(95);

    handle.dispose();
  });

  it('sends a rename that also changes print exclusion as one node update', async () => {
    const mockClient = createMockClient();
    const handle = createStudioStore({
      createClient: async () => mockClient,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));

    expect(await store.getState().updateNode(1, 'Renamed', 'part', true)).toBe(true);
    expect(mockClient.updateNode).toHaveBeenCalledTimes(1);
    expect(mockClient.updateNode).toHaveBeenLastCalledWith(1, 'Renamed', 'part', true);
    expect(mockClient.setNodeExcluded).not.toHaveBeenCalled();

    vi.mocked(mockClient.updateNode).mockRejectedValueOnce(new Error('cannot exclude'));
    expect(await store.getState().updateNode(1, 'Other', undefined, true)).toBe(false);
    expect(mockClient.updateNode).toHaveBeenCalledTimes(2);
    expect(mockClient.setNodeExcluded).not.toHaveBeenCalled();

    handle.dispose();
  });

  it.each([false, true])('pane mode and visibility change in one update with pinned = %s', (pinned) => {
    const handle = createStudioStore({ getViewportWidth: () => LEFT_PANE_DRAWER_MAX_WIDTH + 1 });
    const { store } = handle;
    const { setLeftPaneOpen, fitLeftPaneToWidth } = store.getState();
    expect(store.getState().leftPaneOpen).toBe(true);
    setLeftPaneOpen(pinned);
    const changes: [boolean, boolean | null][] = [];
    const unsubscribe = store.subscribe(({ leftPaneOpen, leftPaneBeforeNarrowing }) => {
      changes.push([leftPaneOpen, leftPaneBeforeNarrowing]);
    });
    fitLeftPaneToWidth(false);
    fitLeftPaneToWidth(false);
    expect(changes).toEqual([[false, pinned]]);
    setLeftPaneOpen(true);
    fitLeftPaneToWidth(false);
    expect(store.getState().leftPaneOpen).toBe(true);
    setLeftPaneOpen(false);
    fitLeftPaneToWidth(true);
    expect(changes).toEqual([[false, pinned], [true, pinned], [false, pinned], [pinned, null]]);
    unsubscribe();
    handle.dispose();
  });

  it('a phone start has no pinned pane to reopen when the window widens', () => {
    const handle = createStudioStore({ getViewportWidth: () => LEFT_PANE_DRAWER_MAX_WIDTH });
    const { store } = handle;
    expect(store.getState().leftPaneOpen).toBe(false);
    store.getState().fitLeftPaneToWidth(true);
    expect(store.getState().leftPaneOpen).toBe(false);
    handle.dispose();
  });

  it('proofing tools preserve the navigator preference across width changes', async () => {
    const mockClient = createMockClient();
    const handle = createStudioStore({
      createClient: async () => mockClient,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));

    store.getState().setLeftPaneOpen(false);
    store.getState().setProofingTool('find');
    expect(store.getState().leftPaneOpen).toBe(false);
    store.getState().setProofingTool('smart');
    expect(store.getState().leftPaneOpen).toBe(false);
    store.getState().setProofingTool(null);

    // Closing proofing while narrow preserves the desktop preference.
    store.getState().setProofingTool('find');
    store.getState().fitLeftPaneToWidth(false);
    store.getState().setProofingTool(null);
    store.getState().fitLeftPaneToWidth(true);
    expect(store.getState().leftPaneOpen).toBe(false);

    // A manual toggle still controls the navigator.
    store.getState().setProofingTool('find');
    store.getState().setLeftPaneOpen(false);
    store.getState().setLeftPaneOpen(true);
    store.getState().setProofingTool(null);
    expect(store.getState().leftPaneOpen).toBe(true);

    handle.dispose();
  });

  it('a rename that also changes print exclusion toasts and guards like the exclusion alone', async () => {
    const mockClient = createMockClient();
    const handle = createStudioStore({
      createClient: async () => mockClient,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));

    for (const exclude of [true, false]) {
      vi.mocked(mockClient.setNodeExcluded).mockResolvedValueOnce(exclude);
      expect(await store.getState().setNodeExcluded(1, exclude)).toBe(true);
      const alone = store.getState().toasts.at(-1);
      expect(await store.getState().updateNode(1, 'Renamed', undefined, exclude)).toBe(true);
      const combined = store.getState().toasts.at(-1);
      expect({ tone: combined?.tone, message: combined?.message }).toEqual({
        tone: alone?.tone,
        message: alone?.message,
      });
    }

    // Either path refuses a second exclusion change on the node while one is in flight.
    let finishExclusion!: () => void;
    vi.mocked(mockClient.setNodeExcluded).mockImplementationOnce(
      () => new Promise<boolean>((resolve) => (finishExclusion = () => resolve(true))),
    );
    const pendingExclusion = store.getState().setNodeExcluded(1, true);
    const callsBefore = vi.mocked(mockClient.updateNode).mock.calls.length;
    expect(await store.getState().updateNode(1, 'Again', undefined, false)).toBe(false);
    expect(mockClient.updateNode).toHaveBeenCalledTimes(callsBefore);
    finishExclusion();
    expect(await pendingExclusion).toBe(true);

    let finishUpdate!: () => void;
    vi.mocked(mockClient.updateNode).mockImplementationOnce(
      () => new Promise<void>((resolve) => (finishUpdate = resolve)),
    );
    const pendingUpdate = store.getState().updateNode(1, 'Again', undefined, true);
    const exclusionCalls = vi.mocked(mockClient.setNodeExcluded).mock.calls.length;
    expect(await store.getState().setNodeExcluded(1, false)).toBe(false);
    expect(mockClient.setNodeExcluded).toHaveBeenCalledTimes(exclusionCalls);
    finishUpdate();
    expect(await pendingUpdate).toBe(true);
    // The guard is released once the update settles.
    expect(await store.getState().setNodeExcluded(1, false)).toBe(true);

    handle.dispose();
  });

  it('guards loadMoreBlocks against double-clicks and stale chapter switches', async () => {
    const makeWindow = (nodeId: number, total: number, offset: number, limit: number) => {
      const end = Math.min(total, offset + limit);
      return {
        node_id: nodeId,
        title: `Chapter ${nodeId}`,
        kind: 'chapter' as const,
        word_count: total * 5,
        total_blocks: total,
        blocks: Array.from({ length: Math.max(0, end - offset) }, (_, i) => ({
          index: offset + i,
          kind: 'paragraph',
          text: `Ch ${nodeId} Block ${offset + i}`,
        })),
      };
    };

    let releaseFirstMore!: () => void;
    let releaseStaleMore!: () => void;
    let moreReadCount = 0;
    const readChapter = vi.fn(async (nodeId: number, offset = 0, limit = 80) => {
      if (nodeId === 1 && offset === 80) {
        moreReadCount += 1;
        await new Promise<void>((resolve) => {
          if (moreReadCount === 1) releaseFirstMore = resolve;
          else releaseStaleMore = resolve;
        });
        return makeWindow(1, 160, offset, limit);
      }
      return makeWindow(nodeId, nodeId === 1 ? 160 : 5, offset, limit);
    });

    const client = createMockClient({ readChapter });
    const handle = createStudioStore({
      createClient: async () => client,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importManuscript(makeFile('long.epub', [0x50, 0x4b, 0x03, 0x04]));
    expect(store.getState().activeChapter?.blocks.length).toBe(80);

    // Double-clicking Load More triggers only one readChapter RPC and never duplicates blocks.
    const p1 = store.getState().loadMoreBlocks();
    const p2 = store.getState().loadMoreBlocks();
    expect(moreReadCount).toBe(1);
    releaseFirstMore();
    await Promise.all([p1, p2]);
    expect(store.getState().activeChapter?.blocks.length).toBe(160);

    // Reset Chapter 1 back to 80 loaded blocks, then switch to Chapter 2 while Load More is in flight.
    store.setState({ activeChapter: makeWindow(1, 160, 0, 80), selectedNodeId: 1 });
    const staleMore = store.getState().loadMoreBlocks();
    expect(moreReadCount).toBe(2);
    await store.getState().selectNode(2);
    expect(store.getState().activeChapter?.node_id).toBe(2);
    expect(store.getState().activeChapter?.blocks.length).toBe(5);

    releaseStaleMore();
    await staleMore;
    expect(store.getState().activeChapter?.node_id).toBe(2);
    expect(store.getState().activeChapter?.blocks.length).toBe(5);

    handle.dispose();
  });

  const saveParagraph = async (s: StudioStore) => {
    expect(await s.editBlock(1, 0, 'Applied')).toMatchObject({ changed: true });
  };
  const edits: Array<{
    action: string;
    refresh: 'readChapter' | 'inspectStructure' | 'inspectImages' | 'getVolumeSettings';
    apply: (s: StudioStore) => Promise<unknown>;
  }> = [
    { action: 'editing a block', refresh: 'readChapter', apply: saveParagraph },
    { action: 'editing a block', refresh: 'inspectStructure', apply: saveParagraph },
    { action: 'editing a block', refresh: 'getVolumeSettings', apply: saveParagraph },
    { action: 'deleting a block', refresh: 'readChapter', apply: (s) => s.deleteBlock(1, 0) },
    { action: 'deleting blocks', refresh: 'readChapter', apply: (s) => s.deleteBlocks(1, [0, 1]) },
    {
      action: 'changing a caption',
      refresh: 'readChapter',
      apply: (s) => s.configureImage('art', { caption_override: 'New caption' }),
    },
    {
      action: 'changing the image width',
      refresh: 'inspectImages',
      apply: (s) => s.configureImage('art', { width_percent: 80 }),
    },
    {
      action: 'replacing an image',
      refresh: 'getVolumeSettings',
      apply: (s) => s.replaceBookAsset('art', makeFile('art.png', [137, 80, 78, 71])),
    },
    {
      action: 'replacing several images',
      refresh: 'inspectStructure',
      apply: (s) => s.applyBookAssetBatch('batch'),
    },
  ];

  it.each(edits)('Home keeps the edit when $refresh fails after $action', async ({ apply, refresh }) => {
    const client = createMockClient();
    client.info.capabilities.draftRecovery = true;
    const browserDraftStore = createBrowserDraftStore(createVirtualBrowser().tabEnv('editor'));
    const handle = createStudioStore({
      createClient: async () => client,
      browserDraftStore,
      localStorage: null,
      sessionStorage: null,
    });
    const state = handle.store.getState;
    try {
      await state().connectClient();
      await state().importManuscript(makeFile('images.epub', [0x50, 0x4b, 0x03, 0x04]));
      await state().compileActiveVolume();
      expect(await handle.flushBrowserSave()).toBe(true);
      const id = state().activeShelfDocId!;
      const edited = new Uint8Array([4, 5, 6]);
      vi.mocked(client.exportProjectArchive).mockResolvedValue(edited);
      vi.mocked(client.applyBookAssetBatch).mockResolvedValue({
        replaced_count: 2,
        replaced_asset_ids: ['art', 'art2'],
        diagnostics: [],
        state_version: 2,
      });
      vi.mocked(client[refresh]).mockRejectedValue(new Error('refresh failed'));
      await apply(state());
      expect(state().lastError).toBe('refresh failed');
      expect(state().hasUnsavedChanges).toBe(true);
      expect(state().browserSave).toBe('pending');
      expect(state().compiledPdfBytes).toBeNull();
      state().requestCloseProject();
      await vi.waitFor(() => expect(state().structure).toBeNull());
      expect(await browserDraftStore.read(id)).toMatchObject({ kind: 'ok', bytes: edited });
    } finally {
      handle.dispose();
      browserDraftStore.dispose();
    }
  });

  it('guards jumpToBlock, editBlock, and deleteBlock against stale chapter selection races', async () => {
    let releaseSlowRead!: () => void;
    let onSlowReadEntered: (() => void) | null = null;
    let holdNode1Read = false;
    const readChapter = vi.fn(async (nodeId: number) => {
      if (nodeId === 1 && holdNode1Read) {
        holdNode1Read = false;
        onSlowReadEntered?.();
        await new Promise<void>((resolve) => {
          releaseSlowRead = resolve;
        });
      }
      return makeChapter(nodeId);
    });

    const client = createMockClient({ readChapter });
    const handle = createStudioStore({
      createClient: async () => client,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importManuscript(makeFile('race.epub', [0x50, 0x4b, 0x03, 0x04]));

    // 1. jumpToBlock superseded by selectNode(2) must not clobber activeChapter or set focusedBlock.
    let entered = new Promise<void>((resolve) => {
      onSlowReadEntered = resolve;
    });
    holdNode1Read = true;
    const staleJump = store.getState().jumpToBlock(1, 1);
    await entered;
    await store.getState().selectNode(2);
    releaseSlowRead();
    await staleJump;
    expect(store.getState().activeChapter?.node_id).toBe(2);
    expect(store.getState().focusedBlock).toBeNull();

    // 2. editBlock whose chapter refresh finishes after switching to Chapter 2 must not clobber activeChapter.
    await store.getState().selectNode(1);
    entered = new Promise<void>((resolve) => {
      onSlowReadEntered = resolve;
    });
    holdNode1Read = true;
    const staleEdit = store.getState().editBlock(1, 0, 'Updated');
    await entered;
    await store.getState().selectNode(2);
    releaseSlowRead();
    await staleEdit;
    expect(store.getState().activeChapter?.node_id).toBe(2);

    // 3. deleteBlock whose chapter refresh finishes after switching to Chapter 2 remaps drafts without clobbering activeChapter.
    await store.getState().selectNode(1);
    store.getState().setTextDraft('1:2', 'Ch1 later draft');
    store.getState().setTextDraft('2:0', 'Ch2 draft');
    entered = new Promise<void>((resolve) => {
      onSlowReadEntered = resolve;
    });
    holdNode1Read = true;
    const staleDelete = store.getState().deleteBlock(1, 0);
    await entered;
    await store.getState().selectNode(2);
    releaseSlowRead();
    await staleDelete;
    expect(store.getState().activeChapter?.node_id).toBe(2);
    expect(store.getState().textDrafts['1:1']).toEqual({ value: 'Ch1 later draft', format: 'plain' });
    expect(store.getState().textDrafts['1:2']).toBeUndefined();
    expect(store.getState().textDrafts['2:0']).toEqual({ value: 'Ch2 draft', format: 'plain' });

    handle.dispose();
  });

  it('preserves sibling-block and other-chapter drafts on undo/redo and refuses to drop conflicting drafts', async () => {
    // Models the engine's history: each entry carries the scope the core reports for it.
    const undoStack: HistoryScope[] = [];
    const redoStack: HistoryScope[] = [];
    const push = (scope: HistoryScope) => {
      undoStack.push(scope);
      redoStack.length = 0;
    };
    const client = createMockClient({
      editBlock: vi.fn(async (nodeId: number, blockIndex: number) => {
        push({
          affects_text: true,
          node_ids: [nodeId],
          blocks: [blockIndex],
        });
        return { changed: true, warnings: [] };
      }),
      deleteBlock: vi.fn(async (nodeId: number) => {
        push({ affects_text: true, node_ids: [nodeId] });
      }),
      inspectStructure: vi.fn(async () =>
        makeEpubReport({
          undo_depth: undoStack.length,
          redo_depth: redoStack.length,
          undo_scope: undoStack.at(-1) ?? null,
          redo_scope: redoStack.at(-1) ?? null,
        }),
      ),
      undo: vi.fn(async () => {
        const scope = undoStack.pop()!;
        redoStack.push(scope);
        return {
          reverted_action: 'edit_block',
          scope,
          remaining_undo_depth: undoStack.length,
          redo_depth: redoStack.length,
        };
      }),
      redo: vi.fn(async () => {
        const scope = redoStack.pop()!;
        undoStack.push(scope);
        return {
          reapplied_action: 'edit_block',
          scope,
          undo_depth: undoStack.length,
          remaining_redo_depth: redoStack.length,
        };
      }),
    });

    const handle = createStudioStore({
      createClient: async () => client,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importManuscript(makeFile('undo-drafts.epub', [0x50, 0x4b, 0x03, 0x04]));

    // Undoing edit_block on 1:0 preserves unsaved drafts on sibling block 1:1 AND unrelated chapter 2:0.
    await store.getState().editBlock(1, 0, 'Edited ch 1');
    store.getState().setTextDraft('1:1', 'Ch 1 sibling block draft');
    store.getState().setTextDraft('2:0', 'Unrelated ch 2 draft');

    await store.getState().undo();
    expect(client.undo).toHaveBeenCalledTimes(1);
    expect(store.getState().textDrafts['1:1']).toEqual({
      value: 'Ch 1 sibling block draft',
      format: 'plain',
    });
    expect(store.getState().textDrafts['2:0']).toEqual({
      value: 'Unrelated ch 2 draft',
      format: 'plain',
    });
    expect(store.getState().hasUnsavedChanges).toBe(true);
    expect(store.getState().toasts.some((t) => t.message.includes('Discarded'))).toBe(false);

    // Drafting on the exact conflicting block 1:0 blocks Redo without calling client.redo() or losing the draft.
    store.getState().setTextDraft('1:0', 'Conflicting ch 1 block 0 draft');
    await store.getState().redo();
    expect(client.redo).not.toHaveBeenCalled();
    expect(store.getState().textDrafts['1:0']).toEqual({
      value: 'Conflicting ch 1 block 0 draft',
      format: 'plain',
    });
    expect(store.getState().toasts.at(-1)?.tone).toBe('warn');

    // Clearing the conflicting draft lets Redo proceed while still preserving 1:1 and 2:0.
    store.getState().setTextDraft('1:0', null);
    await store.getState().redo();
    expect(client.redo).toHaveBeenCalledTimes(1);
    expect(store.getState().textDrafts['1:1']).toEqual({
      value: 'Ch 1 sibling block draft',
      format: 'plain',
    });
    expect(store.getState().textDrafts['2:0']).toEqual({
      value: 'Unrelated ch 2 draft',
      format: 'plain',
    });

    // An index-shifting delete_block in chapter 1 blocks Undo while chapter 1 has an open draft.
    await store.getState().deleteBlock(1, 0);
    await store.getState().undo();
    expect(client.undo).toHaveBeenCalledTimes(1);
    expect(store.getState().textDrafts['1:0']).toEqual({
      value: 'Ch 1 sibling block draft',
      format: 'plain',
    });
    expect(store.getState().toasts.at(-1)?.tone).toBe('warn');

    handle.dispose();
  });

  it('jumps to the first printed occurrence and distinguishes omitted sides from unselected pages', async () => {
    const client = createMockClient();
    const handle = createStudioStore({
      createClient: async () => client,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importManuscript(makeFile('range.epub', [0x50, 0x4b, 0x03, 0x04]));

    const settings = makeTestVolumeSettings();
    settings.imposition.page_range = '9-16';
    const plan = { ...BASE_SIGNATURE_PLAN, source_page_indices: [8, 9, 10, 11, 12, 13, 14, 15] };
    store.setState({
      canvasView: 'imposed',
      ribbonTab: 'print',
      activeSheetIndex: 0,
      volumeSettings: settings,
      compiledPdfBytes: new Uint8Array([0x25, 0x50, 0x44, 0x46]),
      diagnostics: {
        total_pages: 16,
        blank_verso_pages: [],
        estimated_spine_mm: 0.5,
        signature_plan: plan,
        chapters: [
          {
            node_id: 1,
            title: 'Chapter 1',
            start_page: 2,
            end_page: 8,
            page_span: 7,
            trailing_lines: 18,
            trailing_fill_ratio: 0.8,
          },
          {
            node_id: 2,
            title: 'Chapter 2',
            start_page: 11,
            end_page: 16,
            page_span: 6,
            trailing_lines: 18,
            trailing_fill_ratio: 0.8,
          },
        ],
        short_trailing_pages: [],
        widows_and_orphans: [],
        image_warnings: [],
        warnings: [],
        structured_warnings: [],
      },
      imposedOutput: renderedSheets(settings, {
        pdfBytes: new Uint8Array([0x25, 0x50, 0x44, 0x46]),
        warnings: [],
        outputPdfPages: 4,
        plan,
      }),
    });

    // Source page 2 is outside page_range "9-16" -> stays on sheet index 0 and reports out of range.
    await store.getState().selectNode(1);
    expect(store.getState().activeSheetIndex).toBe(0);
    expect(store.getState().lastToast).toContain('9-16');

    // Source page 11 is logical page 3 of "9-16" -> Sheet 2 front -> duplex output side index 2.
    await store.getState().selectNode(2);
    expect(store.getState().activeSheetIndex).toBe(2);
    expect(store.getState().lastToast).toContain('11');

    // Source p. 11 occurs twice. The two-sheet folio places logical pages 1 and 3 on
    // fronts, 2 and 4 on backs. When neither copy prints, show the first sheet's other side.
    const output = store.getState().imposedOutput!;
    for (const [mode, reverse, pages, expected, omitted] of [
      ['fronts_only', false, [9, 11, 11, 12, 13, 14, 15, 16], 1, false],
      ['backs_only', false, [11, 9, 10, 11, 12, 13, 14, 15], 1, false],
      ['backs_only', true, [11, 9, 10, 11, 12, 13, 14, 15], 0, false],
      ['manual_duplex', true, [9, 11, 11, 12, 13, 14, 15, 16], 3, false],
      ['duplex', false, [9, 11, 11, 12, 13, 14, 15, 16], 1, false],
      ['fronts_only', false, [9, 11, 10, 11, 12, 13, 14, 15], 0, true],
      ['backs_only', true, [11, 9, 11, 10, 12, 13, 14, 15], 1, true],
    ] as const) {
      const imposition = {
        ...settings.imposition,
        page_range: pages.map((page) => `+${page}`).join(','),
        duplex_mode: mode,
        reverse_manual_backs: reverse,
      };
      store.setState({
        volumeSettings: { ...settings, imposition },
        imposedOutput: {
          ...output,
          imposition,
          plan: { ...BASE_SIGNATURE_PLAN, source_page_indices: pages.map((page) => page - 1) },
          outputPdfPages: mode === 'duplex' || mode === 'manual_duplex' ? 4 : 2,
        },
        activeSheetIndex: expected === 0 ? 1 : 0,
      });
      await store.getState().selectNode(2);
      const { activeSheetIndex, lastToast } = store.getState();
      expect(activeSheetIndex, mode).toBe(expected);
      expect(lastToast, mode).toContain('11');
      expect(lastToast?.includes('omitted'), mode).toBe(omitted);
    }

    handle.dispose();
  });

  describe('picking an item from Sheets', () => {
    const PDF = new Uint8Array([0x25, 0x50, 0x44, 0x46]);
    const PART = 10;
    const EXCLUDED = 3;
    const occurrence = { occurrence_key: 'figure:1', node_id: 2, node_title: 'Chapter 2', block_index: 1 };
    const STALE_PAGE = 3;

    async function openSheets() {
      const base = makeEpubReport();
      const leaf = (id: number) => ({ ...base.tree[0], id, title: `Chapter ${id}` });
      const report = makeEpubReport({
        tree: [
          leaf(1),
          { ...base.tree[1], id: PART, kind: 'part', title: 'Part', block_count: 0, children: [leaf(2)] },
          leaf(EXCLUDED),
        ],
      });
      const client = createMockClient({
        inspectStructure: vi.fn(async () => report),
        previewChapterSvg: vi.fn(async (_vol: number, nodeId = 1) => makePreview(nodeId)),
      });
      const handle = createStudioStore({
        createClient: async () => client, localStorage: null, sessionStorage: null,
        triggerDownload: vi.fn(),
      });
      const state = handle.store.getState;
      await state().connectClient();
      await state().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));
      const settings = makeTestVolumeSettings();
      const metric = { page_span: 4, trailing_lines: 18, trailing_fill_ratio: 0.8 };
      handle.store.setState({
        structure: report,
        canvasView: 'imposed',
        ribbonTab: 'print',
        selectedNodeId: 1,
        chapterPreview: null,
        activeSpreadPage: STALE_PAGE,
        activeSheetIndex: 0,
        volumeSettings: settings,
        compileState: 'ready',
        compiledPdfBytes: PDF,
        diagnostics: {
          total_pages: 8,
          blank_verso_pages: [],
          estimated_spine_mm: 0.5,
          signature_plan: BASE_SIGNATURE_PLAN,
          chapters: [
            { node_id: 1, title: 'Chapter 1', start_page: 1, end_page: 4, ...metric },
            { node_id: 2, title: 'Chapter 2', start_page: 7, end_page: 8, ...metric },
          ],
          special_pages: [{ kind: 'divider_page', page: 5, title: 'Part', node_id: PART }],
          image_pages: { [occurrence.occurrence_key]: 8 },
          short_trailing_pages: [],
          widows_and_orphans: [],
          image_warnings: [],
          warnings: [],
          structured_warnings: [],
        },
        imposedOutput: renderedSheets(settings, {
          pdfBytes: PDF, warnings: [], outputPdfPages: 4, plan: BASE_SIGNATURE_PLAN,
        }),
        reimposeOwed: false,
        impositionPending: false,
      });
      vi.mocked(client.previewChapterSvg).mockClear();
      return { client, handle, state };
    }

    const noCurrentSheets = [
      ['never imposed', { imposedOutput: null }],
      ['a re-impose owed', { reimposeOwed: true }],
      ['an imposition change pending', { impositionPending: true }],
    ] as const;
    const items = [
      ['a chapter', 2, undefined, 7],
      ['a divider', PART, undefined, 5],
      ['an illustration', 2, { occurrence }, 8],
    ] as const;
    const cases = noCurrentSheets.flatMap(([sheets, patch]) =>
      items.flatMap(([item, nodeId, opts, page]) =>
        [PDF, null].map((pdf) => ({
          sheets, patch, item, nodeId, opts, page, pdf, reading: pdf ? 'loaded' : 'released',
        }))));

    it.each(cases)('opens $item on its Spread page with $sheets and the reading PDF $reading', async ({
      patch, nodeId, opts, page, pdf,
    }) => {
      const { client, handle, state } = await openSheets();
      try {
        handle.store.setState({ ...patch, compiledPdfBytes: pdf });
        await state().selectNode(nodeId, false, opts);
        expect(state()).toMatchObject({
          canvasView: 'spread', ribbonTab: 'design', selectedNodeId: nodeId,
          activeSpreadPage: page,
        });
        // With the PDF at hand, an illustration's chapter is read only when Text opens.
        if (!pdf || !opts) expect(state().activeChapter?.node_id).toBe(2);
        // A released reading PDF takes time to return, so the item's own preview stands in.
        if (pdf) expect(client.previewChapterSvg).not.toHaveBeenCalled();
        else expect(state().chapterPreview?.node_id).toBe(nodeId);
      } finally {
        handle.dispose();
      }
    });

    it.each([PDF, null])('stays on current sheets whether or not the reading PDF is held', async (pdf) => {
      const { client, handle, state } = await openSheets();
      try {
        handle.store.setState({ compiledPdfBytes: pdf });
        await state().selectNode(2);
        expect(state()).toMatchObject({
          canvasView: 'imposed', ribbonTab: 'print', selectedNodeId: 2, activeSpreadPage: 7,
        });
        expect(state().activeSheetIndex).not.toBe(0);
        expect(client.previewChapterSvg).not.toHaveBeenCalled();
      } finally {
        handle.dispose();
      }
    });

    it.each(noCurrentSheets)('stayOnCanvas changes only the selection with %s', async (_, patch) => {
      const { client, handle, state } = await openSheets();
      try {
        handle.store.setState(patch);
        await state().selectNode(2, false, { stayOnCanvas: true });
        expect(state()).toMatchObject({
          canvasView: 'imposed', selectedNodeId: 2, activeSpreadPage: STALE_PAGE, activeSheetIndex: 0,
        });
        expect(client.previewChapterSvg).not.toHaveBeenCalled();
      } finally {
        handle.dispose();
      }
    });

    it.each([
      ['an excluded chapter beside current sheets', EXCLUDED, {}],
      ['an excluded chapter without sheets', EXCLUDED, { imposedOutput: null }],
      ['a chapter of an uncompiled book', 2, {
        imposedOutput: null, diagnostics: null, compiledPdfBytes: null, compileState: 'idle',
      }],
    ] as const)('previews %s in Spread', async (_, nodeId, patch) => {
      const { handle, state } = await openSheets();
      try {
        handle.store.setState(patch);
        await state().selectNode(nodeId);
        expect(state()).toMatchObject({
          canvasView: 'spread', selectedNodeId: nodeId, activeSpreadPage: STALE_PAGE,
          chapterPreview: { node_id: nodeId },
        });
      } finally {
        handle.dispose();
      }
    });
  });

  it('opens a chapter preview on its last spread with atEnd and drops it when a newer selection wins', async () => {
    const totalPages: Record<number, number> = { 1: 9, 2: 3 };
    let holdEndWindow = false;
    let onEndWindowEntered: (() => void) | null = null;
    let releaseEndWindow!: () => void;
    const previewChapterSvg = vi.fn(
      async (_volId: number, nodeId = 1, maxPages = 6, pageOffset = 0) => {
        if (holdEndWindow && pageOffset > 0) {
          holdEndWindow = false;
          onEndWindowEntered?.();
          await new Promise<void>((resolve) => {
            releaseEndWindow = resolve;
          });
        }
        const total = totalPages[nodeId];
        const start = Math.min(pageOffset, total - 1);
        const count = Math.min(maxPages, total - start);
        return {
          ...makePreview(nodeId),
          page_offset: start,
          rendered_pages: count,
          total_chapter_pages: total,
          svgs: Array.from({ length: count }, () => '<svg></svg>'),
        };
      },
    );
    const client = createMockClient({ previewChapterSvg });
    const handle = createStudioStore({
      createClient: async () => client,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importManuscript(makeFile('paging.epub', [0x50, 0x4b, 0x03, 0x04]));
    expect(store.getState().memoryProfile).toBe('balanced');

    // 9 pages in 6-page windows: the last window starts on spread [4, 5] and lands on page 9.
    previewChapterSvg.mockClear();
    await store.getState().selectNode(1, false, { atEnd: true });
    expect(previewChapterSvg.mock.calls.map((call) => call.slice(1, 4))).toEqual([
      [1, 6, 0],
      [1, 6, 3],
    ]);
    expect(store.getState().chapterPreview).toMatchObject({ node_id: 1, page_offset: 3 });
    expect(store.getState().previewSpreadPage).toBe(9);

    // A chapter that fits one window lands on its last page without a second render.
    previewChapterSvg.mockClear();
    await store.getState().selectNode(2, false, { atEnd: true });
    expect(previewChapterSvg).toHaveBeenCalledTimes(1);
    expect(store.getState().previewSpreadPage).toBe(3);

    await store.getState().selectNode(1);
    expect(store.getState().chapterPreview).toMatchObject({ node_id: 1, page_offset: 0 });
    expect(store.getState().previewSpreadPage).toBe(1);

    // Selecting Chapter 2 while Chapter 1's last window renders keeps Chapter 2 on screen.
    const entered = new Promise<void>((resolve) => {
      onEndWindowEntered = resolve;
    });
    holdEndWindow = true;
    const stale = store.getState().selectNode(1, false, { atEnd: true });
    await entered;
    await store.getState().selectNode(2);
    releaseEndWindow();
    await stale;
    expect(store.getState().chapterPreview).toMatchObject({ node_id: 2, page_offset: 0 });
    expect(store.getState().previewSpreadPage).toBe(1);

    handle.dispose();
  });

  it('routes typed transport QuireError codes out of markup editBlock while keeping invalid_input inline', async () => {
    const mockClient = createMockClient();
    const handle = createStudioStore({
      createClient: async () => mockClient,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));

    // Markup syntax rejection (`invalid_input`) stays inline on the block without logging a global problem.
    vi.mocked(mockClient.editBlock).mockRejectedValueOnce(
      new QuireError('unclosed <b> tag', 'invalid_input'),
    );
    const inlineRes = await store.getState().editBlock(1, 0, {
      newText: '<b>broken',
      format: 'markup',
    });
    expect(inlineRes).toBeNull();
    expect(store.getState().textBlockErrors['1:0']).toBe('unclosed <b> tag');
    expect(store.getState().problemLog).toHaveLength(0);

    // Typed transport errors rethrow to global problem handling even when message text has no transport keywords.
    for (const code of [
      'wasm_panic',
      'wasm_oom',
      'session_expired',
      'server_busy',
      'request_timeout',
      'network_error',
      'internal',
    ] as const) {
      const before = store.getState().problemLog.length;
      const msg = `opaque failure (${code})`;
      vi.mocked(mockClient.editBlock).mockRejectedValueOnce(new QuireError(msg, code));
      await store.getState().editBlock(1, 0, { newText: 'ok', format: 'markup' });
      expect(store.getState().problemLog.length, `code=${code} must report globally`).toBe(
        before + 1,
      );
      expect(store.getState().textBlockErrors['1:0']).not.toBe(msg);
    }

    handle.dispose();
  });

  it('prunes stale edit-review skip keys on block edit/delete and clears skips across every review-close transition', async () => {
    const mockClient = createMockClient();
    const handle = createStudioStore({
      createClient: async () => mockClient,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importManuscript(makeFile('skips.epub', [0x50, 0x4b, 0x03, 0x04]));

    // Open Smart Typography review with skips across blocks and chapters.
    store.getState().setProofingTool('smart');
    store.getState().patchEditTool({
      skippedKeys: ['1:0:0', '1:2:0', '2:0:0'],
      skipsResetChapter: null,
    });

    // Editing block 0 in node 1 drops 1:0:0 (preventing ordinal shift), keeps 1:2:0 & 2:0:0, and records chapter title.
    await store.getState().editBlock(1, 0, 'Updated paragraph');
    expect(store.getState().editTool.skippedKeys).toEqual(['1:2:0', '2:0:0']);
    expect(store.getState().editTool.skipsResetChapter).toBe('Chapter 1');
    expect(store.getState().editTool.rescanNodeId).toBe(1);

    // Deleting block 1 in node 1 drops shifted block >= 1 (1:2:0) while preserving chapter 2.
    store.getState().patchEditTool({ skipsResetChapter: null });
    await store.getState().deleteBlock(1, 1);
    expect(store.getState().editTool.skippedKeys).toEqual(['2:0:0']);
    expect(store.getState().editTool.skipsResetChapter).toBe('Chapter 1');

    // Undoing delete_blocks in node 1 drops stale skips in node 1 while preserving chapter 2.
    store.getState().patchEditTool({
      skippedKeys: ['1:0:0', '2:0:0'],
      skipsResetChapter: null,
    });
    vi.mocked(mockClient.undo).mockResolvedValueOnce({
      reverted_action: 'delete_blocks',
      scope: { affects_text: true, node_ids: [1] },
      remaining_undo_depth: 1,
      redo_depth: 1,
    });
    await store.getState().undo();
    expect(store.getState().editTool.skippedKeys).toEqual(['2:0:0']);
    expect(store.getState().editTool.skipsResetChapter).toBe('Chapter 1');

    // Switching from Smart review to Find review clears skips.
    store.getState().setProofingTool('find');
    expect(store.getState().editTool.skippedKeys).toEqual([]);

    // Closing review via every close path clears skips consistently.
    for (const closeAction of [
      () => store.getState().setProofingTool(null),
      () => store.getState().setCanvasView('spread'),
      () => store.getState().setRibbonTab('design'),
    ]) {
      store.getState().setProofingTool('find');
      store.getState().patchEditTool({ skippedKeys: ['2:0:0'], skipsResetChapter: 'Chapter 2' });
      closeAction();
      expect(store.getState().editTool.skippedKeys).toEqual([]);
      expect(store.getState().editTool.skipsResetChapter).toBeNull();
    }

    handle.dispose();
  });

  it('keeps drafts across append undo, keeps combine files across a cancelled replace prompt, and invalidates savedUndoDepth on budget eviction', async () => {
    let undoDepth = 0;
    const mockClient = createShelfClient({
      inspectStructure: vi.fn(async () => makeEpubReport({
        undo_depth: undoDepth, undo_scope: { affects_text: true, node_ids: [3] },
      })),
      appendManuscript: vi.fn(async () => {
        undoDepth += 1;
        return makeEpubReport({ undo_depth: undoDepth, chapter_count: 3 });
      }),
      editBlock: vi.fn(async () => {
        undoDepth += 1;
        return { changed: true, warnings: [] };
      }),
      undo: vi.fn(async () => {
        undoDepth = Math.max(0, undoDepth - 1);
        return {
          reverted_action: 'append_manuscript',
          scope: { affects_text: true, node_ids: [3] },
          remaining_undo_depth: undoDepth,
          redo_depth: 1,
        };
      }),
    });
    const handle = createStudioStore({
      createClient: async () => mockClient,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importManuscript(makeFile('base.epub', [0x50, 0x4b, 0x03, 0x04]));

    // editBlock -> appendManuscript -> open text draft -> undo appendManuscript keeps
    // undo scope alignment so unrelated text drafts stay intact and next undo knows edit_block.
    await store.getState().editBlock(1, 0, 'Saved edit');
    expect(await store.getState().saveToBookshelf()).toBe(true);
    expect(store.getState().hasUnsavedChanges).toBe(false);
    expect(store.getState().structure?.undo_depth).toBe(1);

    const ok = await store.getState().appendManuscript(makeFile('bonus.md', [35, 32, 66]));
    expect(ok).toBe(true);
    expect(store.getState().structure?.undo_depth).toBe(2);
    expect(store.getState().hasUnsavedChanges).toBe(true);

    // Keep an open draft on chapter 1; undoing append_manuscript must preserve it cleanly.
    store.getState().setTextDraft('1:0', 'Unrelated draft');
    await store.getState().undo();
    expect(store.getState().textDrafts['1:0']?.value).toBe('Unrelated draft');
    store.getState().setTextDraft('1:0', null);
    // Undid cleanly back to saved undo depth (1) -> clean again.
    expect(store.getState().hasUnsavedChanges).toBe(false);

    // With unsaved work, submitting Combine opens replace confirmation WITHOUT clearing
    // pendingCombineFiles; cancelling preserves pendingCombineFiles, confirming clears it!
    await store.getState().editBlock(1, 0, 'Unsaved edit 2');
    expect(store.getState().hasUnsavedChanges).toBe(true);
    const f1 = makeFile('01.md', [35, 32, 65]);
    const f2 = makeFile('02.md', [35, 32, 66]);
    store.getState().openCombineImport([f1, f2]);
    expect(store.getState().pendingCombineFiles).toEqual([f1, f2]);

    const submitted = await store
      .getState()
      .importManuscripts([f2, f1], { mode: 'auto', title: 'Custom Saga' });
    expect(submitted).toBe(false);
    expect(store.getState().pendingReplace?.kind).toBe('replace');
    expect(store.getState().pendingCombineFiles).toEqual([f1, f2]);

    store.getState().cancelPendingReplace();
    expect(store.getState().pendingReplace).toBeNull();
    expect(store.getState().pendingCombineFiles).toEqual([f1, f2]);

    await store.getState().importManuscripts([f2, f1], { mode: 'auto', title: 'Custom Saga' });
    expect(store.getState().pendingReplace?.kind).toBe('replace');
    await store.getState().confirmPendingReplace('discard');
    expect(store.getState().pendingCombineFiles).toBeNull();

    // Budget eviction during undo (remaining_undo_depth !== prevUndoDepth - 1) must
    // invalidate savedUndoDepth so evicted unsaved edits are NEVER falsely marked clean!
    undoDepth = 1;
    await store.getState().importManuscript(makeFile('fresh.epub', [0x50, 0x4b, 0x03, 0x04]));
    expect(await store.getState().saveToBookshelf()).toBe(true); // saves at undoDepth === 1
    expect(store.getState().hasUnsavedChanges).toBe(false);

    // Perform two edits -> undoDepth === 3 (saved anchor was at depth 1).
    await store.getState().editBlock(1, 0, 'Edit A');
    await store.getState().editBlock(1, 0, 'Edit B');
    expect(store.getState().structure?.undo_depth).toBe(3);
    expect(store.getState().hasUnsavedChanges).toBe(true);

    // Simulate budget eviction on undo: popping edit B AND evicting oldest entry drops
    // remaining_undo_depth from 3 straight to 1 (matching old savedUndoDepth = 1, even though
    // Edit A is still unsaved!).
    vi.mocked(mockClient.undo).mockImplementationOnce(async () => {
      undoDepth = 1;
      return {
        reverted_action: 'edit_block',
        scope: { affects_text: true, node_ids: [1], blocks: [0] },
        remaining_undo_depth: 1,
        redo_depth: 1,
      };
    });
    await store.getState().undo();
    expect(store.getState().structure?.undo_depth).toBe(1);
    expect(store.getState().hasUnsavedChanges).toBe(true);

    handle.dispose();
  });

  it('invalidates savedUndoDepth when text-budget eviction holds depth steady (6 -> 6) on generic edits', async () => {
    let undoDepth = 0;
    let evictNextEdit = false;
    const mockClient = createShelfClient({
      inspectStructure: vi.fn(async () => makeEpubReport({ undo_depth: undoDepth })),
      editBlock: vi.fn(async () => {
        if (!evictNextEdit) {
          undoDepth += 1;
        }
        evictNextEdit = false;
        return { changed: true, warnings: [] };
      }),
      undo: vi.fn(async () => {
        undoDepth = Math.max(0, undoDepth - 1);
        return {
          reverted_action: 'edit_block',
          scope: { affects_text: true, node_ids: [1], blocks: [0] },
          remaining_undo_depth: undoDepth,
          redo_depth: 1,
        };
      }),
    });
    const handle = createStudioStore({
      createClient: async () => mockClient,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));

    for (let i = 1; i <= 5; i += 1) {
      await store.getState().editBlock(1, 0, `Edit ${i}`);
    }
    expect(store.getState().structure?.undo_depth).toBe(5);
    expect(await store.getState().saveToBookshelf()).toBe(true);
    expect(store.getState().hasUnsavedChanges).toBe(false);

    // Edit 6 advances undo_depth 5 -> 6 (saved anchor is still at depth 5).
    await store.getState().editBlock(1, 0, 'Edit 6');
    expect(store.getState().structure?.undo_depth).toBe(6);
    expect(store.getState().hasUnsavedChanges).toBe(true);

    // Edit 7 triggers text-budget eviction: pushes 1 and pops 1 oldest entry, keeping depth 6 -> 6
    // (does not drop <= 5, yet shifts the saved snapshot down from 5 to 4!).
    evictNextEdit = true;
    await store.getState().editBlock(1, 0, 'Edit 7');
    expect(store.getState().structure?.undo_depth).toBe(6);
    expect(store.getState().hasUnsavedChanges).toBe(true);

    // Undoing Edit 7 lands on depth 5 (which is now Edit 6, NOT the saved Edit 5!).
    await store.getState().undo();
    expect(store.getState().structure?.undo_depth).toBe(5);
    expect(store.getState().hasUnsavedChanges).toBe(true);

    handle.dispose();
  });

  it('keeps combine files when combine fails after replace confirmation, awaits pending patches before append, and protects drafts on appended chapters', async () => {
    let undoDepth = 0;
    let hasAppendedNode = false;
    const events: string[] = [];
    let releaseTypography!: () => void;
    const typographyBlocker = new Promise<void>((resolve) => {
      releaseTypography = resolve;
    });

    const buildReport = () => {
      const base = makeEpubReport({ undo_depth: undoDepth });
      if (!hasAppendedNode) return base;
      return {
        ...base,
        chapter_count: base.chapter_count + 1,
        undo_scope: { affects_text: true, node_ids: [99] },
        total_nodes: base.total_nodes + 1,
        tree: [
          ...base.tree,
          {
            id: 99,
            kind: 'chapter' as const,
            title: 'Appended Chapter',
            word_count: 100,
            block_count: 1,
            can_merge_with_previous: true,
            children: [],
          },
        ],
        volumes: base.volumes.map((v, idx) =>
          idx === 0 ? { ...v, node_ids: [...(v.node_ids ?? []), 99] } : v,
        ),
      };
    };

    const mockClient = createMockClient({
      inspectStructure: vi.fn(async () => buildReport()),
      setTypography: vi.fn(async (_volId, patch) => {
        events.push('typo:start');
        await typographyBlocker;
        undoDepth += 1;
        events.push('typo:done');
        return {
          ...makeTestVolumeSettings(),
          layout: {
            ...makeTestVolumeSettings().layout,
            font_size_pt: patch.font_size_pt ?? makeTestVolumeSettings().layout.font_size_pt,
          },
        };
      }),
      appendManuscript: vi.fn(async () => {
        events.push('append:start');
        undoDepth += 1;
        hasAppendedNode = true;
        return buildReport();
      }),
      undo: vi.fn(async () => {
        undoDepth = Math.max(0, undoDepth - 1);
        hasAppendedNode = false;
        return {
          reverted_action: 'append_manuscript',
          scope: { affects_text: true, node_ids: [99] },
          remaining_undo_depth: undoDepth,
          redo_depth: 1,
        };
      }),
    });

    const handle = createStudioStore({
      createClient: async () => mockClient,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importManuscript(makeFile('base.epub', [0x50, 0x4b, 0x03, 0x04]));

    // appendManuscript must wait for in-flight typography patches first.
    const typoPromise = store.getState().updateTypography({ font_size_pt: 13 }, false);
    const appendPromise = store.getState().appendManuscript(makeFile('extra.md', [35, 32, 65]));
    await Promise.resolve();
    expect(events).toEqual(['typo:start']);
    releaseTypography();
    const [typoOk, appendOk] = await Promise.all([typoPromise, appendPromise]);
    expect(typoOk).toBe(true);
    expect(appendOk).toBe(true);
    expect(events).toEqual(['typo:start', 'typo:done', 'append:start']);

    // Undo can remove an appended chapter only after the user releases its draft.
    store.getState().setTextDraft('1:0', 'Keep me');
    store.getState().setTextDraft('99:0', 'Appended draft');
    await store.getState().undo();
    expect(mockClient.undo).not.toHaveBeenCalled();
    expect(store.getState().textDrafts['99:0']?.value).toBe('Appended draft');
    store.getState().setTextDraft('99:0', null);
    await store.getState().undo();
    expect(mockClient.undo).toHaveBeenCalledTimes(1);
    expect(store.getState().textDrafts['1:0']?.value).toBe('Keep me');

    // Confirming replace for a failing combine import must keep pendingCombineFiles open.
    const f1 = makeFile('01.md', [35, 32, 65]);
    const f2 = makeFile('02.md', [35, 32, 66]);
    store.getState().openCombineImport([f1, f2]);
    vi.mocked(mockClient.importManuscripts).mockRejectedValueOnce(new Error('corrupt file'));
    await store.getState().importManuscripts([f2, f1], { mode: 'auto', title: 'Retry Saga' });
    expect(store.getState().pendingReplace?.kind).toBe('replace');
    await store.getState().confirmPendingReplace('discard');
    expect(store.getState().pendingCombineFiles).toEqual([f1, f2]);

    handle.dispose();
  });

  it('blocks Find & Replace and Smart Typography over conflicting drafts and flags stale draft saves', async () => {
    let ch1Block0Text = 'Original teh text.';
    const readChapter = vi.fn(async (nodeId: number, offset = 0, limit = 80) => ({
      node_id: nodeId,
      title: `Chapter ${nodeId}`,
      kind: 'chapter' as const,
      word_count: 50,
      total_blocks: 2,
      blocks: [
        {
          index: 0,
          kind: 'paragraph',
          text: nodeId === 1 ? ch1Block0Text : `Chapter ${nodeId} block 0`,
          markup: nodeId === 1 ? ch1Block0Text : `Chapter ${nodeId} block 0`,
        },
        {
          index: 1,
          kind: 'paragraph',
          text: `Chapter ${nodeId} block 1`,
          markup: `Chapter ${nodeId} block 1`,
        },
      ].slice(offset, offset + limit),
    }));
    const replaceText = vi.fn(async (opts: { dryRun?: boolean }) => ({
      dry_run: Boolean(opts.dryRun),
      matches: 1,
      replacements: 1,
      affected_nodes: [1],
      by_node: [{ node_id: 1, title: 'Chapter 1', count: 1, is_container: false }],
      samples: [],
      samples_total: 1,
      state_version: 1,
    }));
    const applySmartTypography = vi.fn(async (opts: { dryRun?: boolean }) => ({
      dry_run: Boolean(opts.dryRun),
      blocks_modified: 1,
      titles_modified: 0,
      substitutions: 1,
      by_rule: {},
      by_node: [{ node_id: 1, title: 'Chapter 1', blocks: 1, substitutions: 1, is_container: false }],
      samples: [],
      samples_total: 1,
      state_version: 1,
    }));
    const editBlock = vi.fn(async () => ({ changed: true, warnings: [] }));
    const mockClient = createMockClient({
      readChapter,
      replaceText,
      applySmartTypography,
      editBlock,
    });
    const handle = createStudioStore({
      createClient: async () => mockClient,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importManuscript(makeFile('drafts.epub', [0x50, 0x4b, 0x03, 0x04]));
    await store.getState().selectNode(1);

    // Open an unsaved draft on chapter 1, block 0.
    store.getState().setTextDraft('1:0', { value: 'DRAFTMARK Original teh text.', format: 'plain' });

    // 1. Dry-run previews are still allowed while drafts are open.
    const dryFind = await store.getState().replaceText({
      find: 'teh',
      replace: 'the',
      caseSensitive: false,
      includeTitles: false,
      dryRun: true,
    });
    expect(dryFind?.replacements).toBe(1);
    const drySmart = await store.getState().applySmartTypography({ dryRun: true });
    expect(drySmart?.blocks_modified).toBe(1);
    expect(replaceText).toHaveBeenCalledTimes(1);
    expect(applySmartTypography).toHaveBeenCalledTimes(1);

    // 2. Book-wide and chapter-1 real applies are blocked with a warning toast.
    const blockedFind = await store.getState().replaceText({
      find: 'teh',
      replace: 'the',
      caseSensitive: false,
      includeTitles: false,
      dryRun: false,
    });
    expect(blockedFind).toBeNull();
    expect(replaceText).toHaveBeenCalledTimes(1);
    expect(store.getState().toasts.at(-1)?.tone).toBe('warn');

    const blockedSmart = await store
      .getState()
      .applySmartTypography({ scopeNodeIds: [1], dryRun: false });
    expect(blockedSmart).toBeNull();
    expect(applySmartTypography).toHaveBeenCalledTimes(1);
    expect(store.getState().toasts.at(-1)?.tone).toBe('warn');

    // 3. Single-occurrence apply targeting a different block (1:1) or different chapter (2) succeeds.
    const siblingBlockRes = await store.getState().replaceText({
      find: 'block',
      replace: 'para',
      caseSensitive: false,
      includeTitles: false,
      scopeNodeIds: [1],
      only: [{ node_id: 1, block_index: 1, ordinal: 0 }],
      dryRun: false,
    });
    expect(siblingBlockRes?.replacements).toBe(1);
    expect(replaceText).toHaveBeenCalledTimes(2);

    const otherChapterRes = await store
      .getState()
      .applySmartTypography({ scopeNodeIds: [2], dryRun: false });
    expect(otherChapterRes?.blocks_modified).toBe(1);
    expect(applySmartTypography).toHaveBeenCalledTimes(2);

    // 4. Defensive stale-draft conflict check: if engine block 1:0 changed underneath the open
    //    draft (e.g. via external MCP), first Save refuses with inline conflict error + warn toast
    //    instead of silently reverting newer text; second Save after review proceeds.
    ch1Block0Text = 'Original the text.';
    const conflictRes = await store
      .getState()
      .editBlock(1, 0, { newText: 'DRAFTMARK Original teh text.', format: 'plain' });
    expect(conflictRes).toBeNull();
    expect(editBlock).not.toHaveBeenCalled();
    expect(store.getState().textBlockErrors['1:0']).toBeTruthy();
    expect(store.getState().toasts.at(-1)?.tone).toBe('warn');
    expect(store.getState().activeChapter?.blocks[0]?.text).toBe('Original the text.');

    // Second explicit save after reviewing succeeds.
    const retryRes = await store
      .getState()
      .editBlock(1, 0, { newText: 'DRAFTMARK Original the text.', format: 'plain' });
    expect(retryRes?.changed).toBe(true);
    expect(editBlock).toHaveBeenCalledTimes(1);

    handle.dispose();
  });

  it('honors structure.bounds.edit.max_undo_depth when capping undo depth and evicting save anchors', async () => {
    const customMaxUndo = 4;
    let undoDepth = 0;
    const reportWithCustomMax = () =>
      makeEpubReport({
        undo_depth: undoDepth,
        bounds: {
          ...TEST_CONTRACT_BOUNDS,
          edit: { ...TEST_CONTRACT_BOUNDS.edit, max_undo_depth: customMaxUndo },
        },
      });
    const baseSettings = makeTestVolumeSettings();
    let currentSettings = baseSettings;
    const mockClient = createShelfClient({
      importManuscript: vi.fn(async () => reportWithCustomMax()),
      inspectStructure: vi.fn(async () => reportWithCustomMax()),
      setTypography: vi.fn(async (_volId, patch) => {
        undoDepth = Math.min(customMaxUndo, undoDepth + 1);
        currentSettings = {
          ...currentSettings,
          layout: {
            ...currentSettings.layout,
            ...(patch.chapter_after_space_mm !== undefined
              ? { chapter_after_space_mm: patch.chapter_after_space_mm }
              : {}),
          },
        };
        return currentSettings;
      }),
      undo: vi.fn(async () => {
        undoDepth = Math.max(0, undoDepth - 1);
        return {
          reverted_action: 'set_typography',
          scope: { affects_text: false },
          remaining_undo_depth: undoDepth,
          redo_depth: 1,
        };
      }),
    });

    const handle = createStudioStore({
      createClient: async () => mockClient,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));

    // Make 1 edit and save at depth 1.
    await store.getState().updateTypography({ chapter_after_space_mm: 10 }, false);
    expect(await store.getState().saveToBookshelf()).toBe(true);
    expect(store.getState().hasUnsavedChanges).toBe(false);
    expect(store.getState().structure?.undo_depth).toBe(1);

    // Push non-structure-inspecting edits up to and past customMaxUndo (4): optimistic undo_depth
    // must cap at 4 (not 30) and hitting 4 must evict the saved anchor so undoing back to 1 stays dirty.
    for (let i = 0; i < customMaxUndo + 1; i += 1) {
      await store.getState().updateTypography({ chapter_after_space_mm: 11 + i }, false);
    }
    expect(store.getState().structure?.undo_depth).toBe(customMaxUndo);

    for (let i = 0; i < customMaxUndo - 1; i += 1) {
      await store.getState().undo();
    }
    expect(store.getState().structure?.undo_depth).toBe(1);
    expect(store.getState().hasUnsavedChanges).toBe(true);
    handle.dispose();
  });

  it('keeps reading position synced across Manuscript, Design, and Print after edits, compiles, fresh imposes, and lazy PDF fetches', async () => {
    const base = makeEpubReport();
    const leaf = (id: number) => ({
      ...base.tree[0]!,
      id,
      title: `Chapter ${id}`,
      block_count: 20,
    });
    // Two books: Book 1 has Chapters 1..2; Book 2 has Chapters 86..89 (modeling Book 5 Chapter 89).
    const book1Ids = [1, 2];
    const book2Ids = [86, 87, 88, 89];
    const sigPlanFor = (pages: number) => ({
      ...BASE_SIGNATURE_PLAN,
      logical_pages: pages,
      padded_pages: Math.ceil(pages / 16) * 16,
      blank_pages: Math.ceil(pages / 16) * 16 - pages,
      trailing_blank_pages: Math.ceil(pages / 16) * 16 - pages,
      pages_per_sheet: 4,
      minimum_sheets: Math.ceil(pages / 4),
      total_sheets: Math.ceil(pages / 16) * 4,
      sheets_per_sig: Array.from({ length: Math.ceil(pages / 16) }, () => 4),
    });
    const report = makeEpubReport({
      total_nodes: book1Ids.length + book2Ids.length,
      chapter_count: book1Ids.length + book2Ids.length,
      tree: [...book1Ids, ...book2Ids].map(leaf),
      volumes: [
        {
          ...base.volumes[0]!,
          volume_id: 1,
          title: 'Book 1',
          chapter_count: book1Ids.length,
          node_count: book1Ids.length,
          first_node: book1Ids[0],
          last_node: book1Ids[book1Ids.length - 1],
          node_ids: book1Ids,
          estimated_signature_plan: sigPlanFor(16),
        },
        {
          ...base.volumes[0]!,
          volume_id: 2,
          title: 'Book 2',
          chapter_count: book2Ids.length,
          node_count: book2Ids.length,
          first_node: book2Ids[0],
          last_node: book2Ids[book2Ids.length - 1],
          node_ids: book2Ids,
          estimated_signature_plan: sigPlanFor(32),
        },
      ],
    });
    const makeBlocks = (nodeId: number) =>
      Array.from({ length: 20 }, (_, i) => ({
        index: i,
        kind: 'paragraph' as const,
        text: `Chapter ${nodeId} paragraph ${i}`,
      }));
    const compileFor = (volId: number) => {
      const ids = volId === 1 ? book1Ids : book2Ids;
      // Page 1 = Title Page, Page 2 = Blank verso, chapters take 6 pages each starting at page 3.
      const totalPages = 2 + ids.length * 6;
      const plan = sigPlanFor(totalPages);
      return {
        totalPages,
        plan,
        chapters: ids.map((id, idx) => ({
          node_id: id,
          title: `Chapter ${id}`,
          start_page: 3 + idx * 6,
          end_page: 8 + idx * 6,
          page_span: 6,
          trailing_lines: 14,
          trailing_fill_ratio: 0.6,
        })),
      };
    };
    const settingsByVol = new Map<number, ReturnType<typeof makeTestVolumeSettings>>([
      [1, { ...makeTestVolumeSettings(), volume_id: 1 }],
      [2, { ...makeTestVolumeSettings(), volume_id: 2 }],
    ]);
    let pageRangeOverride: string | null = null;
    const mockClient = createMockClient({
      importManuscript: vi.fn(async () => report),
      inspectStructure: vi.fn(async () => report),
      getVolumeSettings: vi.fn(async (volId: number) => ({
        ...settingsByVol.get(volId)!,
        imposition: {
          ...settingsByVol.get(volId)!.imposition,
          page_range: pageRangeOverride,
        },
      })),
      readChapter: vi.fn(async (nodeId: number, offset = 0, limit = 80) => ({
        node_id: nodeId,
        title: `Chapter ${nodeId}`,
        kind: 'chapter' as const,
        word_count: 1000,
        total_blocks: 20,
        blocks: makeBlocks(nodeId).slice(offset, offset + limit),
      })),
      compileBook: vi.fn(async (volId: number, opts?: { fetchPdf?: boolean }) => {
        const info = compileFor(volId);
        return {
          diagnostics: {
            total_pages: info.totalPages,
            blank_verso_pages: [2],
            estimated_spine_mm: 1.5,
            chapters: info.chapters,
            short_trailing_pages: [],
            widows_and_orphans: [],
            image_warnings: [],
            signature_plan: info.plan,
            warnings: [],
            structured_warnings: [],
          },
          pdfBytes: opts?.fetchPdf === false ? null : new Uint8Array([0x25, 0x50, 0x44, 0x46]),
        };
      }),
      imposePdf: vi.fn(async (volId: number) => {
        const info = compileFor(volId);
        const imp = settingsByVol.get(volId)!.imposition;
        const plan = pageRangeOverride === '!1'
          ? {
              ...info.plan,
              logical_pages: info.totalPages - 1,
              source_page_indices: Array.from({ length: info.totalPages - 1 }, (_, i) => i + 1),
            }
          : info.plan;
        return {
          plan,
          warnings: [],
          pdfBytes: new Uint8Array([0x25, 0x50, 0x44, 0x46]),
          outputPdfPages: imp.duplex_mode.endsWith('_only') ? plan.total_sheets : plan.total_sheets * 2,
        };
      }),
      setImposition: vi.fn(async (volId: number, patch) => {
        const prev = settingsByVol.get(volId)!;
        const next = { ...prev, imposition: { ...prev.imposition, ...patch } };
        settingsByVol.set(volId, next);
        return next;
      }),
    });

    const handle = createStudioStore({
      createClient: async () => mockClient,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const state = handle.store.getState;
    try {
      await state().connectClient();
      await state().importManuscript(makeFile('epic.epub', [0x50, 0x4b, 0x03, 0x04]));

      // (e) Fresh Book 1 initial compile at Chapter 1 block 0 still lands on Page 1 (Title Page),
      // and fresh impose lands on Sheet 1 Front.
      await state().compileActiveVolume();
      expect(state().activeSpreadPage).toBe(1);
      await state().imposeActiveVolume();
      expect(state().activeSheetIndex).toBe(0);

      // Navigate to Book 2 Chapter 89 (pages 21..26), edit block 12 in Manuscript -> invalidates compile.
      await state().selectNode(89, true);
      expect(state().activeVolumeId).toBe(2);
      expect(state().selectedNodeId).toBe(89);
      state().setTextDraft('89:12', 'Revised block 12 in Chapter 89');
      expect(await state().applyTextDraft('89:12')).toBe(true);
      expect(state().diagnostics).toBeNull();
      expect(state().imposedOutput).toBeNull();

      // (a) Compiling after the Manuscript edit lands directly on Chapter 89's page for block 12
      // (21 + floor(12 * 6 / 20) = 24), NOT Page 1!
      await state().compileActiveVolume();
      expect(state().activeSpreadPage).toBe(24);

      // Edit block 12 again so diagnostics & imposedOutput are cleared (prior === null).
      state().setTextDraft('89:12', 'Second revision in Chapter 89');
      expect(await state().applyTextDraft('89:12')).toBe(true);
      expect(state().diagnostics).toBeNull();
      expect(state().imposedOutput).toBeNull();

      // (b) Switching Manuscript -> Print and imposing fresh sheets lands directly on Chapter 89's
      // imposed sheet AND updates activeSpreadPage to 24 (even though fetchPdf was false!).
      state().setRibbonTab('print');
      expect(state().canvasView).toBe('imposed');
      const sheets = await state().imposeActiveVolume();
      expect(sheets).not.toBeNull();
      expect(state().compiledPdfBytes).toBeNull();
      expect(state().activeSpreadPage).toBe(24);
      const book2Plan = sheets!.plan!;
      // Page 24 in a 32-page 4-sheets-per-sig folio plan lives in Signature 2, Sheet 8 Back.
      expect(
        decodeOutputSide(state().activeSheetIndex, book2Plan.total_sheets, 'duplex', true),
      ).toEqual({ sheetNum: 8, side: 'back' });

      // (c) Switching Print -> Design while compiledPdfBytes is still null (lazily fetched by
      // StudioLifecycle) keeps activeSpreadPage on Chapter 89 (24)!
      state().setRibbonTab('design');
      expect(state().canvasView).toBe('spread');
      expect(state().compiledPdfBytes).toBeNull();
      expect(state().activeSpreadPage).toBe(24);

      // Even if activeSpreadPage was stale (1) while diagnostics exist and compiledPdfBytes is null
      // and textMoved is false, switching Manuscript -> Design still syncs to Chapter 89 (24)!
      state().setRibbonTab('manuscript');
      handle.store.setState({ activeSpreadPage: 1, compiledPdfBytes: null });
      state().setRibbonTab('design');
      expect(state().activeSpreadPage).toBe(24);

      // (d) Turning Design to Chapter 86 (page 5) and switching Design -> Print jumps activeSheetIndex
      // to the sheet holding page 5 (Sheet 3 Front in Signature 1).
      state().setActiveSpreadPage(5);
      state().setRibbonTab('print');
      expect(
        decodeOutputSide(state().activeSheetIndex, book2Plan.total_sheets, 'duplex', true),
      ).toEqual({ sheetNum: 3, side: 'front' });

      // Clicking Chapter 87 in Print jumps activeSheetIndex to page 9's sheet, then switching
      // Print -> Design (with compiledPdfBytes === null) updates activeSpreadPage to Chapter 87 (9).
      await state().selectNode(87);
      expect(state().canvasView).toBe('imposed');
      state().setRibbonTab('design');
      expect(state().activeSpreadPage).toBe(9);

      // Navigating signatures in Print (jumpToSignature(2)) and switching Print -> Design -> Print -> Design
      // preserves page 17 instead of snapping back to stale Chapter 87 on page 9!
      state().setRibbonTab('print');
      await state().jumpToSignature(2);
      const sig2SheetIndex = state().activeSheetIndex;
      state().setRibbonTab('design');
      expect(state().activeSpreadPage).toBe(17);
      state().setRibbonTab('print');
      expect(state().activeSheetIndex).toBe(sig2SheetIndex);
      state().setRibbonTab('design');
      expect(state().activeSpreadPage).toBe(17);

      // Low Memory re-imposition after Print (Sig 2, p. 17) -> Design (drops imposedOutput) -> Print
      // lands back on Sig 2 / p. 17 instead of snapping back to stale selectedNodeId (Ch 87, p. 9).
      await state().setMemoryProfile('low_memory');
      handle.store.setState({ imposedOutput: null });
      state().setRibbonTab('print');
      const reimposedLowMem = await state().imposeActiveVolume();
      expect(reimposedLowMem).not.toBeNull();
      expect(state().activeSpreadPage).toBe(17);
      expect(state().activeSheetIndex).toBe(sig2SheetIndex);
      await state().setMemoryProfile('balanced');

      // Same-chapter page turn in Design -> Print -> Manuscript preserves the page turn until Manuscript consumes it.
      state().setRibbonTab('design');
      await state().selectNode(86);
      expect(state().activeSpreadPage).toBe(3);
      state().setActiveSpreadPage(7);
      state().setRibbonTab('print');
      state().setRibbonTab('manuscript');
      // Page 7 inside Chapter 86 (pages 3..8, 20 blocks) maps to block ceil((7 - 3) * 20 / 6) = 14.
      await vi.waitFor(() =>
        expect(state().pendingTextScrollBlock).toMatchObject({ nodeId: 86, blockIndex: 14 }),
      );

      // Explicit chapter selection (selectNode) never inherits a stale Quick Preview page offset.
      state().setRibbonTab('design');
      handle.store.setState({
        chapterPreview: makePreview(86),
        previewSpreadPage: 2,
      });
      await state().selectNode(86);
      expect(state().activeSpreadPage).toBe(3);

      // Print -> Manuscript resolves exact printed pages on the visible side first (Sheet 1 Front
      // prints Title Page 1 and Chapter 88 page 16; Sheet 2 Front prints Chapter 86 page 3).
      state().setRibbonTab('print');
      await state().jumpToSignature(1);
      state().setRibbonTab('manuscript');
      await vi.waitFor(() => expect(state().activeChapter?.node_id).toBe(88));
      state().setRibbonTab('print');
      state().setActiveSheetIndex(2); // Sheet 2 Front: pages [3, 14]
      state().setRibbonTab('manuscript');
      await vi.waitFor(() => expect(state().activeChapter?.node_id).toBe(86));

      // Fresh impose with source_page_indices (!1) + fronts_only fallback still lands cleanly on
      // Chapter 89's printed sheet without resetting to Sheet 1.
      await state().selectNode(89, true);
      state().setTextDraft('89:12', 'Third revision');
      expect(await state().applyTextDraft('89:12')).toBe(true);
      pageRangeOverride = '!1';
      await state().updateImposition({ duplex_mode: 'fronts_only', page_range: '!1' });
      state().setRibbonTab('print');
      const frontsSheets = await state().imposeActiveVolume();
      expect(frontsSheets).not.toBeNull();
      expect(state().activeSpreadPage).toBe(24);
      // With !1, source page 24 shifts to logical page 23 -> Signature 2, Sheet 8 Front (index 7).
      expect(
        decodeOutputSide(state().activeSheetIndex, frontsSheets!.plan!.total_sheets, 'fronts_only', true),
      ).toEqual({ sheetNum: 8, side: 'front' });
    } finally {
      handle.dispose();
    }
  });

  it('keeps live navAuthority accurate across Quick Preview precedence, deferred async Text commit, state-versioned duplex changes, unchanged sheet exports, preceding-chapter exclusions, chapter splits, passive round trips, and Low Memory re-imposition', async () => {
    const sigPlan16 = {
      sheets_per_sig: [4],
      minimum_sheets: 4,
      total_sheets: 4,
      logical_pages: 16,
      padded_pages: 16,
      pages_per_sheet: 4,
      blank_pages: 0,
      leading_blank_pages: 0,
      trailing_blank_pages: 0,
      front_flyleaf_pages: 0,
      back_flyleaf_pages: 0,
    };
    const makeBlocks20 = (nodeId: number) =>
      Array.from({ length: 20 }, (_, i) => ({
        index: i,
        kind: 'paragraph' as const,
        text: `Chapter ${nodeId} block ${i}`,
      }));

    let structureVersion = 1;
    let splitDone = false;
    const excludedNodes = new Set<number>();
    const currentReport = () => {
      const baseNodes = [
        {
          id: 1,
          title: 'Chapter 1',
          kind: 'chapter' as const,
          word_count: 900,
          block_count: 20,
          can_merge_with_previous: false,
          children: [],
        },
        ...(splitDone
          ? [
              {
                id: 100,
                title: 'Chapter 1B',
                kind: 'chapter' as const,
                word_count: 450,
                block_count: 10,
                can_merge_with_previous: true,
                children: [],
              },
            ]
          : []),
        {
          id: 2,
          title: 'Chapter 2',
          kind: 'chapter' as const,
          word_count: 900,
          block_count: 20,
          can_merge_with_previous: true,
          children: [],
        },
        {
          id: 3,
          title: 'Chapter 3',
          kind: 'chapter' as const,
          word_count: 900,
          block_count: 20,
          can_merge_with_previous: true,
          children: [],
        },
      ];
      const includedIds = baseNodes.map((n) => n.id).filter((id) => !excludedNodes.has(id));
      return makeEpubReport({
        state_version: structureVersion,
        chapter_count: baseNodes.length,
        total_nodes: baseNodes.length,
        tree: baseNodes,
        volumes: [
          {
            volume_id: 1,
            title: 'Book 1',
            chapter_count: includedIds.length,
            node_count: includedIds.length,
            word_count: includedIds.length * 900,
            estimated_pages: 16,
            estimated_spine_mm: 1.0,
            literary_containers: [],
            estimated_signature_plan: sigPlan16,
            first_node: includedIds[0] ?? 1,
            last_node: includedIds[includedIds.length - 1] ?? 3,
            node_ids: includedIds,
          },
        ],
      });
    };

    let volSettings = makeTestVolumeSettings();
    let holdReadNode: number | null = null;
    let releaseRead!: () => void;
    let onReadEntered: (() => void) | null = null;
    const mockClient = createMockClient({
      importManuscript: vi.fn(async () => currentReport()),
      inspectStructure: vi.fn(async () => currentReport()),
      getVolumeSettings: vi.fn(async () => ({ ...volSettings, state_version: structureVersion })),
      setImposition: vi.fn(async (_volId: number, patch) => {
        // Mirror core behavior: every imposition write advances state_version.
        structureVersion += 1;
        volSettings = {
          ...volSettings,
          state_version: structureVersion,
          imposition: { ...volSettings.imposition, ...patch },
        };
        return volSettings;
      }),
      setNodeExcluded: vi.fn(async (nodeId: number, exclude: boolean) => {
        structureVersion += 1;
        if (exclude) excludedNodes.add(nodeId);
        else excludedNodes.delete(nodeId);
        return exclude;
      }),
      previewChapterSvg: vi.fn(async (_volId: number, nodeId = 1) => ({
        ...makePreview(nodeId),
        rendered_pages: 6,
        total_chapter_pages: 6,
        svgs: Array.from({ length: 6 }, () => '<svg></svg>'),
      })),
      readChapter: vi.fn(async (nodeId: number, offset = 0, limit = 80) => {
        if (holdReadNode === nodeId) {
          holdReadNode = null;
          onReadEntered?.();
          await new Promise<void>((resolve) => {
            releaseRead = resolve;
          });
        }
        return {
          node_id: nodeId,
          title: nodeId === 100 ? 'Chapter 1B' : `Chapter ${nodeId}`,
          kind: 'chapter' as const,
          word_count: 900,
          total_blocks: 20,
          blocks: makeBlocks20(nodeId).slice(offset, offset + limit),
        };
      }),
      compileBook: vi.fn(async (_volId: number, opts?: { fetchPdf?: boolean }) => {
        const chapters = splitDone
          ? [
              { node_id: 1, title: 'Chapter 1', start_page: 3, end_page: 6, page_span: 4, trailing_lines: 10, trailing_fill_ratio: 0.5 },
              { node_id: 100, title: 'Chapter 1B', start_page: 7, end_page: 10, page_span: 4, trailing_lines: 10, trailing_fill_ratio: 0.5 },
              { node_id: 2, title: 'Chapter 2', start_page: 11, end_page: 13, page_span: 3, trailing_lines: 10, trailing_fill_ratio: 0.5 },
              { node_id: 3, title: 'Chapter 3', start_page: 14, end_page: 16, page_span: 3, trailing_lines: 10, trailing_fill_ratio: 0.5 },
            ]
          : excludedNodes.has(1)
            ? [
                { node_id: 2, title: 'Chapter 2', start_page: 3, end_page: 8, page_span: 6, trailing_lines: 10, trailing_fill_ratio: 0.5 },
                { node_id: 3, title: 'Chapter 3', start_page: 9, end_page: 16, page_span: 8, trailing_lines: 10, trailing_fill_ratio: 0.5 },
              ]
            : [
                { node_id: 1, title: 'Chapter 1', start_page: 3, end_page: 8, page_span: 6, trailing_lines: 10, trailing_fill_ratio: 0.5 },
                { node_id: 2, title: 'Chapter 2', start_page: 9, end_page: 12, page_span: 4, trailing_lines: 10, trailing_fill_ratio: 0.5 },
                // Chapter 3 starts on page 13, sharing Sheet 2 Back [4, 13] with Chapter 1's page 4.
                { node_id: 3, title: 'Chapter 3', start_page: 13, end_page: 16, page_span: 4, trailing_lines: 10, trailing_fill_ratio: 0.5 },
              ];
        return {
          diagnostics: {
            total_pages: 16,
            blank_verso_pages: [2],
            estimated_spine_mm: 1.0,
            chapters,
            short_trailing_pages: [],
            widows_and_orphans: [],
            image_warnings: [],
            signature_plan: sigPlan16,
            warnings: [],
            structured_warnings: [],
          },
          pdfBytes: opts?.fetchPdf === false ? null : new Uint8Array([0x25, 0x50, 0x44, 0x46]),
        };
      }),
      imposePdf: vi.fn(async () => ({
        plan: sigPlan16,
        warnings: [],
        pdfBytes: new Uint8Array([0x25, 0x50, 0x44, 0x46]),
        outputPdfPages: volSettings.imposition.duplex_mode.endsWith('_only') ? 4 : 8,
      })),
      splitAt: vi.fn(async () => {
        splitDone = true;
        structureVersion += 1;
        return {
          state_version: structureVersion,
          nodes_created: 1,
          nodes_retitled: 0,
          created_node_ids: [100],
          retitled_node_ids: [],
          first_affected_node_id: 100,
          chapters: [
            { node_id: 1, title: 'Chapter 1', words: 450, blocks: 10, created: false },
            { node_id: 100, title: 'Chapter 1B', words: 450, blocks: 10, created: true },
          ],
        };
      }),
    });

    const handle = createStudioStore({
      createClient: async () => mockClient,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const state = handle.store.getState;
    try {
      await state().connectClient();
      await state().importManuscript(makeFile('invariants.epub', [0x50, 0x4b, 0x03, 0x04]));

      // 1) Older Manuscript scroll (block 10 -> page 6) followed by Quick Preview turn to page 2
      //    must let Quick Preview win compile (page 4, not page 6) and sync Manuscript to page 4's block.
      state().setRibbonTab('manuscript');
      state().setTextReadingBlock(state().projectGen, 1, 10);
      state().setRibbonTab('design');
      state().setPreviewSpreadPage(2);
      await state().compileActiveVolume();
      expect(state().activeSpreadPage).toBe(4);
      state().setRibbonTab('manuscript');
      // Page 4 inside Chapter 1 (pages 3..8, 20 blocks) -> ceil((4-3)*20/6) = 4 (not block 10).
      expect(state().pendingTextScrollBlock).toMatchObject({ nodeId: 1, blockIndex: 4 });

      // 2) Interleaved async Manuscript read: leaving before readChapter(2) finishes keeps
      //    edit sync unacknowledged until returning to Manuscript.
      state().setRibbonTab('design');
      state().setActiveSpreadPage(11); // inside Chapter 2 (pages 9..12, 20 blocks) -> ceil((11-9)*20/4) = 10
      const readEntered = new Promise<void>((resolve) => {
        onReadEntered = resolve;
      });
      holdReadNode = 2;
      state().setRibbonTab('manuscript');
      await readEntered;
      state().setRibbonTab('design');
      expect(state().activeSpreadPage).toBe(11);
      releaseRead();
      await vi.waitFor(() => expect(state().activeChapter?.node_id).toBe(2));
      expect(state().pendingTextScrollBlock).toBeNull();
      state().setRibbonTab('manuscript');
      expect(state().pendingTextScrollBlock).toMatchObject({ nodeId: 2, blockIndex: 10 });

      // 3) Real state_version increment on duplex -> fronts_only keeps Sheet 2 Front remapped
      //    (idx 2 -> idx 1) and syncs passive Print -> Design -> Print -> Design and Print -> Manuscript.
      state().setRibbonTab('print');
      await state().imposeActiveVolume();
      state().setActiveSheetIndex(2); // duplex Sheet 2 Front (pages 3 & 14)
      const versionBeforeDuplex = state().structure?.state_version ?? 0;
      await state().updateImposition({ duplex_mode: 'fronts_only' });
      expect(state().structure?.state_version).toBeGreaterThan(versionBeforeDuplex);
      await state().imposeActiveVolume();
      expect(state().activeSheetIndex).toBe(1); // fronts_only Sheet 2 Front
      state().setRibbonTab('design');
      expect(state().activeSpreadPage).toBe(3);
      state().setRibbonTab('print');
      expect(state().activeSheetIndex).toBe(1);
      state().setRibbonTab('design');
      expect(state().activeSpreadPage).toBe(3);
      state().setRibbonTab('print');
      state().setRibbonTab('manuscript');
      await vi.waitFor(() => expect(state().activeChapter?.node_id).toBe(1));

      // Reset to duplex for shared-sheet export, Low Memory, exclusion, and split checks.
      await state().updateImposition({ duplex_mode: 'duplex' });
      state().setRibbonTab('print');
      await state().imposeActiveVolume();

      // 4) Selecting Chapter 3 (page 13 on shared Sheet 2 Back [4, 13]) in Print, then re-imposing
      //    unchanged sheets (as during export), must preserve page 13 when switching to Design.
      await state().selectNode(3, false);
      expect(
        decodeOutputSide(state().activeSheetIndex, sigPlan16.total_sheets, 'duplex', true),
      ).toEqual({ sheetNum: 2, side: 'back' });
      expect(state().activeSpreadPage).toBe(13);
      await state().imposeActiveVolume();
      state().setRibbonTab('design');
      expect(state().activeSpreadPage).toBe(13);
      state().setRibbonTab('print');
      state().setRibbonTab('design');
      expect(state().activeSpreadPage).toBe(13);

      // 5) Low Memory re-imposition: turn to Sheet 3 Front (page 5) in Print, drop imposedOutput
      //    while on Design, then return to Print and re-impose -> lands back on Sheet 3 Front.
      state().setMemoryProfile('low_memory');
      state().setRibbonTab('print');
      await state().imposeActiveVolume();
      state().setActiveSheetIndex(4); // duplex Sheet 3 Front (pages 5 & 12)
      state().setRibbonTab('design');
      expect(state().activeSpreadPage).toBe(5);
      handle.store.setState({ imposedOutput: null });
      state().setRibbonTab('print');
      const lowMemSheets = await state().imposeActiveVolume();
      expect(lowMemSheets).not.toBeNull();
      expect(
        decodeOutputSide(state().activeSheetIndex, sigPlan16.total_sheets, 'duplex', true),
      ).toEqual({ sheetNum: 3, side: 'front' });
      state().setMemoryProfile('balanced');

      // 6) Preceding-chapter exclusion: select Chapter 3 in compiled Design (turn to page 15),
      //    exclude Chapter 1 -> invalidates stale compiled page authority -> fresh impose lands on
      //    Chapter 3's NEW page 9 (Sheet 4 Back), not stale page 15 (Sheet 1 Back).
      state().setRibbonTab('design');
      await state().selectNode(3, false);
      state().setActiveSpreadPage(15);
      expect(await state().setNodeExcluded(1, true)).toBe(true);
      state().setRibbonTab('print');
      const afterExcludeSheets = await state().imposeActiveVolume();
      expect(afterExcludeSheets).not.toBeNull();
      expect(state().activeSpreadPage).toBe(9);
      expect(
        decodeOutputSide(state().activeSheetIndex, sigPlan16.total_sheets, 'duplex', true),
      ).toEqual({ sheetNum: 4, side: 'back' });

      // Re-include Chapter 1 for the chapter split check.
      expect(await state().setNodeExcluded(1, false)).toBe(true);

      // 7) Chapter split: select Chapter 1 in Manuscript, split at block 10 (selecting successor
      //    Chapter 1B, node 100) -> switch to Print and impose fresh sheets -> lands on Chapter 1B's
      //    page 7 (Sheet 4 Front), not stale Chapter 1.
      await state().selectNode(1, true);
      state().setTextReadingBlock(state().projectGen, 1, 10);
      expect(await state().splitChaptersAt([{ node_id: 1, block_index: 10 }])).toBe(true);
      expect(state().selectedNodeId).toBe(100);
      state().setRibbonTab('print');
      const afterSplitSheets = await state().imposeActiveVolume();
      expect(afterSplitSheets).not.toBeNull();
      expect(state().activeSpreadPage).toBe(7);
      expect(
        decodeOutputSide(state().activeSheetIndex, sigPlan16.total_sheets, 'duplex', true),
      ).toEqual({ sheetNum: 4, side: 'front' });
    } finally {
      handle.dispose();
    }
  });

  it('distinguishes explicit chapter picks from untouched book opening, defers sheet sync across pending re-imposition and side changes, and resolves shared sheets identically across Design and Manuscript', async () => {
    const sigPlan16 = {
      sheets_per_sig: [4],
      minimum_sheets: 4,
      total_sheets: 4,
      logical_pages: 16,
      padded_pages: 16,
      pages_per_sheet: 4,
      blank_pages: 0,
      leading_blank_pages: 0,
      trailing_blank_pages: 0,
      front_flyleaf_pages: 0,
      back_flyleaf_pages: 0,
    };
    const makeBlocks20 = (nodeId: number) =>
      Array.from({ length: 20 }, (_, i) => ({
        index: i,
        kind: 'paragraph' as const,
        text: `Chapter ${nodeId} block ${i}`,
      }));

    let structureVersion = 1;
    const excludedNodes = new Set<number>();
    const currentReport = () => {
      const baseNodes = [
        {
          id: 1,
          title: 'Chapter 1',
          kind: 'chapter' as const,
          word_count: 900,
          block_count: 20,
          can_merge_with_previous: false,
          children: [],
        },
        {
          id: 2,
          title: 'Chapter 2',
          kind: 'chapter' as const,
          word_count: 900,
          block_count: 20,
          can_merge_with_previous: true,
          children: [],
        },
        {
          id: 3,
          title: 'Chapter 3',
          kind: 'chapter' as const,
          word_count: 900,
          block_count: 20,
          can_merge_with_previous: true,
          children: [],
        },
      ];
      const includedIds = baseNodes.map((n) => n.id).filter((id) => !excludedNodes.has(id));
      return makeEpubReport({
        state_version: structureVersion,
        chapter_count: baseNodes.length,
        total_nodes: baseNodes.length,
        tree: baseNodes,
        volumes: [
          {
            volume_id: 1,
            title: 'Book 1',
            chapter_count: includedIds.length,
            node_count: includedIds.length,
            word_count: includedIds.length * 900,
            estimated_pages: 16,
            estimated_spine_mm: 1.0,
            literary_containers: [],
            estimated_signature_plan: sigPlan16,
            first_node: includedIds[0] ?? 1,
            last_node: includedIds[includedIds.length - 1] ?? 3,
            node_ids: includedIds,
          },
        ],
      });
    };

    let volSettings = makeTestVolumeSettings();
    let holdImpose = false;
    let onImposeEntered: (() => void) | null = null;
    let releaseImpose!: () => void;
    const mockClient = createMockClient({
      importManuscript: vi.fn(async () => currentReport()),
      inspectStructure: vi.fn(async () => currentReport()),
      getVolumeSettings: vi.fn(async () => ({ ...volSettings, state_version: structureVersion })),
      setImposition: vi.fn(async (_volId: number, patch) => {
        structureVersion += 1;
        volSettings = {
          ...volSettings,
          state_version: structureVersion,
          imposition: { ...volSettings.imposition, ...patch },
        };
        return volSettings;
      }),
      setNodeExcluded: vi.fn(async (nodeId: number, exclude: boolean) => {
        structureVersion += 1;
        if (exclude) excludedNodes.add(nodeId);
        else excludedNodes.delete(nodeId);
        return exclude;
      }),
      previewChapterSvg: vi.fn(async (_volId: number, nodeId = 1) => ({
        ...makePreview(nodeId),
        rendered_pages: 4,
        total_chapter_pages: 4,
        svgs: Array.from({ length: 4 }, () => '<svg></svg>'),
      })),
      readChapter: vi.fn(async (nodeId: number, offset = 0, limit = 80) => ({
        node_id: nodeId,
        title: `Chapter ${nodeId}`,
        kind: 'chapter' as const,
        word_count: 900,
        total_blocks: 20,
        blocks: makeBlocks20(nodeId).slice(offset, offset + limit),
      })),
      compileBook: vi.fn(async (_volId: number, opts?: { fetchPdf?: boolean }) => ({
        diagnostics: {
          total_pages: 16,
          blank_verso_pages: [2],
          estimated_spine_mm: 1.0,
          chapters: excludedNodes.has(1)
            ? [
                { node_id: 2, title: 'Chapter 2', start_page: 3, end_page: 8, page_span: 6, trailing_lines: 10, trailing_fill_ratio: 0.5 },
                { node_id: 3, title: 'Chapter 3', start_page: 9, end_page: 16, page_span: 8, trailing_lines: 10, trailing_fill_ratio: 0.5 },
              ]
            : [
                { node_id: 1, title: 'Chapter 1', start_page: 3, end_page: 8, page_span: 6, trailing_lines: 10, trailing_fill_ratio: 0.5 },
                { node_id: 2, title: 'Chapter 2', start_page: 9, end_page: 12, page_span: 4, trailing_lines: 10, trailing_fill_ratio: 0.5 },
                { node_id: 3, title: 'Chapter 3', start_page: 13, end_page: 16, page_span: 4, trailing_lines: 10, trailing_fill_ratio: 0.5 },
              ],
          short_trailing_pages: [],
          widows_and_orphans: [],
          image_warnings: [],
          signature_plan: sigPlan16,
          warnings: [],
          structured_warnings: [],
        },
        pdfBytes: opts?.fetchPdf === false ? null : new Uint8Array([0x25, 0x50, 0x44, 0x46]),
      })),
      imposePdf: vi.fn(async () => {
        if (holdImpose) {
          holdImpose = false;
          onImposeEntered?.();
          await new Promise<void>((resolve) => {
            releaseImpose = resolve;
          });
        }
        return {
          plan: sigPlan16,
          warnings: [],
          pdfBytes: new Uint8Array([0x25, 0x50, 0x44, 0x46]),
          outputPdfPages: volSettings.imposition.duplex_mode.endsWith('_only') ? 4 : 8,
        };
      }),
    });

    const handle = createStudioStore({
      createClient: async () => mockClient,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const state = handle.store.getState;
    try {
      await state().connectClient();
      await state().importManuscript(makeFile('opening-and-sheets.epub', [0x50, 0x4b, 0x03, 0x04]));

      // 1a) Untouched fresh book compile still lands on Page 1 (Title Page).
      await state().compileActiveVolume();
      expect(state().activeSpreadPage).toBe(1);

      // 1b) Explicitly clicking Chapter 1 on an already-compiled book awaiting its first imposition
      //     marks opening as touched, so first impose lands on Chapter 1's sheet (Sheet 2 Front), not Sheet 1 Front.
      await state().selectNode(1, false);
      expect(state().activeSpreadPage).toBe(3);
      state().setRibbonTab('print');
      await state().imposeActiveVolume();
      expect(state().activeSpreadPage).toBe(3);
      expect(
        decodeOutputSide(state().activeSheetIndex, sigPlan16.total_sheets, 'duplex', true),
      ).toEqual({ sheetNum: 2, side: 'front' });

      // 1c) Selecting Chapter 2 then excluding Chapter 1 makes Chapter 2 the new first_node;
      //     opening remains touched so imposing lands on Chapter 2's page 3 (Sheet 2 Front), not Page 1.
      state().setRibbonTab('design');
      await state().selectNode(2, false);
      expect(await state().setNodeExcluded(1, true)).toBe(true);
      state().setRibbonTab('print');
      await state().imposeActiveVolume();
      expect(state().activeSpreadPage).toBe(3);
      expect(
        decodeOutputSide(state().activeSheetIndex, sigPlan16.total_sheets, 'duplex', true),
      ).toEqual({ sheetNum: 2, side: 'front' });

      // Re-include Chapter 1 and establish compiled + duplex sheets for sheet-sync checks.
      expect(await state().setNodeExcluded(1, false)).toBe(true);
      state().setRibbonTab('print');
      await state().imposeActiveVolume();

      // 2) Shared sheet [4, 13] determinism: keep Chapter 3 (page 13) selected, manually turn away
      //    and back to Sheet 2 Back (idx 3) -> BOTH direct Print -> Manuscript and Print -> Design
      //    resolve page 4 / Chapter 1 identically regardless of which tab is clicked first.
      await state().selectNode(3, false);
      expect(state().selectedNodeId).toBe(3);
      state().setActiveSheetIndex(0);
      state().setActiveSheetIndex(3); // Sheet 2 Back [4, 13]
      state().setRibbonTab('manuscript');
      await vi.waitFor(() => expect(state().activeChapter?.node_id).toBe(1));
      expect(state().pendingTextScrollBlock).toMatchObject({ nodeId: 1, blockIndex: 4 });

      state().setRibbonTab('print');
      await state().selectNode(3, false);
      state().setActiveSheetIndex(0);
      state().setActiveSheetIndex(3); // Sheet 2 Back [4, 13]
      state().setRibbonTab('design');
      expect(state().activeSpreadPage).toBe(4);

      // 3a) Side-change invalidation: view Sheet 2 Back -> Design (consumes page 4) -> return to Print
      //     -> switch duplex_mode to fronts_only (moves displayed side to Sheet 2 Front [3, 14])
      //     -> switch to Design -> lands on Sheet 2 Front's page 3 (not stale back-side page 4).
      state().setRibbonTab('print');
      expect(state().activeSheetIndex).toBe(3); // Sheet 2 Back
      await state().updateImposition({ duplex_mode: 'fronts_only' });
      await state().imposeActiveVolume();
      expect(
        decodeOutputSide(state().activeSheetIndex, sigPlan16.total_sheets, 'fronts_only', true),
      ).toEqual({ sheetNum: 2, side: 'front' });
      state().setRibbonTab('design');
      expect(state().activeSpreadPage).toBe(3);

      // Reset to duplex and place Design on page 11 so stale Spread page is visibly distinct from page 3.
      await state().updateImposition({ duplex_mode: 'duplex' });
      state().setRibbonTab('print');
      await state().imposeActiveVolume();
      state().setRibbonTab('design');
      state().setActiveSpreadPage(11);

      // 3b) Deferred sync across pending re-imposition: turn to Sheet 2 Front -> start delayed
      //     fronts_only re-imposition -> switch to Design BEFORE re-imposition settles -> once
      //     re-imposition settles, Design lands immediately on Sheet 2 Front's page 3 (not stale 11).
      state().setRibbonTab('print');
      state().setActiveSheetIndex(2); // Sheet 2 Front [3, 14]
      const imposeEntered = new Promise<void>((resolve) => {
        onImposeEntered = resolve;
      });
      holdImpose = true;
      await state().updateImposition({ duplex_mode: 'fronts_only' });
      const pendingImpose = state().imposeActiveVolume();
      await imposeEntered;
      // Switch to Design while selectCurrentSheets(s) is null (re-imposition still in flight).
      state().setRibbonTab('design');
      expect(state().activeSpreadPage).toBe(11);
      releaseImpose();
      await pendingImpose;
      expect(state().activeSpreadPage).toBe(3);
    } finally {
      handle.dispose();
    }
  });

  it('dispatches view sync by live authority across chained Print -> Design -> Manuscript transitions, preserves unacknowledged page_range landings and Low Memory mid-flight remaps, and cancels superseded deferred chapter reads', async () => {
    const sigPlan16 = {
      sheets_per_sig: [4],
      minimum_sheets: 4,
      total_sheets: 4,
      logical_pages: 16,
      padded_pages: 16,
      pages_per_sheet: 4,
      blank_pages: 0,
      leading_blank_pages: 0,
      trailing_blank_pages: 0,
      front_flyleaf_pages: 0,
      back_flyleaf_pages: 0,
    };
    const sigPlan1To8 = {
      sheets_per_sig: [2],
      minimum_sheets: 2,
      total_sheets: 2,
      logical_pages: 8,
      padded_pages: 8,
      pages_per_sheet: 4,
      blank_pages: 0,
      leading_blank_pages: 0,
      trailing_blank_pages: 0,
      front_flyleaf_pages: 0,
      back_flyleaf_pages: 0,
      source_page_indices: [0, 1, 2, 3, 4, 5, 6, 7],
    };
    const makeBlocks20 = (nodeId: number) =>
      Array.from({ length: 20 }, (_, i) => ({
        index: i,
        kind: 'paragraph' as const,
        text: `Chapter ${nodeId} block ${i}`,
      }));

    let structureVersion = 1;
    let samePageOverlap = true;
    const baseNodes = [
      {
        id: 1,
        title: 'Chapter 1',
        kind: 'chapter' as const,
        word_count: 900,
        block_count: 20,
        can_merge_with_previous: false,
        children: [],
      },
      {
        id: 2,
        title: 'Chapter 2',
        kind: 'chapter' as const,
        word_count: 900,
        block_count: 20,
        can_merge_with_previous: true,
        children: [],
      },
      {
        id: 3,
        title: 'Chapter 3',
        kind: 'chapter' as const,
        word_count: 900,
        block_count: 20,
        can_merge_with_previous: true,
        children: [],
      },
    ];
    const currentReport = () =>
      makeEpubReport({
        state_version: structureVersion,
        chapter_count: baseNodes.length,
        total_nodes: baseNodes.length,
        tree: baseNodes,
        volumes: [
          {
            volume_id: 1,
            title: 'Book 1',
            chapter_count: baseNodes.length,
            node_count: baseNodes.length,
            word_count: 2700,
            estimated_pages: 16,
            estimated_spine_mm: 1.0,
            literary_containers: [],
            estimated_signature_plan: sigPlan16,
            first_node: 1,
            last_node: 3,
            node_ids: [1, 2, 3],
          },
        ],
      });

    let volSettings = makeTestVolumeSettings();
    let holdImpose = false;
    let onImposeEntered: (() => void) | null = null;
    let releaseImpose!: () => void;
    let holdReadNode: number | null = null;
    let onReadEntered: (() => void) | null = null;
    let releaseRead!: () => void;

    const mockClient = createMockClient({
      importManuscript: vi.fn(async () => currentReport()),
      inspectStructure: vi.fn(async () => currentReport()),
      getVolumeSettings: vi.fn(async () => ({ ...volSettings, state_version: structureVersion })),
      setImposition: vi.fn(async (_volId: number, patch) => {
        structureVersion += 1;
        volSettings = {
          ...volSettings,
          state_version: structureVersion,
          imposition: { ...volSettings.imposition, ...patch },
        };
        return volSettings;
      }),
      previewChapterSvg: vi.fn(async (_volId: number, nodeId = 1) => ({
        ...makePreview(nodeId),
        rendered_pages: 4,
        total_chapter_pages: 4,
        svgs: Array.from({ length: 4 }, () => '<svg></svg>'),
      })),
      readChapter: vi.fn(async (nodeId: number, offset = 0, limit = 80) => {
        if (holdReadNode === nodeId) {
          holdReadNode = null;
          onReadEntered?.();
          await new Promise<void>((resolve) => {
            releaseRead = resolve;
          });
        }
        return {
          node_id: nodeId,
          title: `Chapter ${nodeId}`,
          kind: 'chapter' as const,
          word_count: 900,
          total_blocks: 20,
          blocks: makeBlocks20(nodeId).slice(offset, offset + limit),
        };
      }),
      compileBook: vi.fn(async (_volId: number, opts?: { fetchPdf?: boolean }) => ({
        diagnostics: {
          total_pages: 16,
          blank_verso_pages: [2],
          estimated_spine_mm: 1.0,
          chapters: samePageOverlap
            ? [
                // Chapters 1 and 2 share page 4 (same_page layout) on Sheet 2 Back [4, 13].
                { node_id: 1, title: 'Chapter 1', start_page: 3, end_page: 4, page_span: 2, trailing_lines: 10, trailing_fill_ratio: 0.5 },
                { node_id: 2, title: 'Chapter 2', start_page: 4, end_page: 12, page_span: 9, trailing_lines: 10, trailing_fill_ratio: 0.5 },
                { node_id: 3, title: 'Chapter 3', start_page: 13, end_page: 16, page_span: 4, trailing_lines: 10, trailing_fill_ratio: 0.5 },
              ]
            : [
                { node_id: 1, title: 'Chapter 1', start_page: 3, end_page: 8, page_span: 6, trailing_lines: 10, trailing_fill_ratio: 0.5 },
                { node_id: 2, title: 'Chapter 2', start_page: 9, end_page: 12, page_span: 4, trailing_lines: 10, trailing_fill_ratio: 0.5 },
                { node_id: 3, title: 'Chapter 3', start_page: 13, end_page: 16, page_span: 4, trailing_lines: 10, trailing_fill_ratio: 0.5 },
              ],
          short_trailing_pages: [],
          widows_and_orphans: [],
          image_warnings: [],
          signature_plan: sigPlan16,
          warnings: [],
          structured_warnings: [],
        },
        pdfBytes: opts?.fetchPdf === false ? null : new Uint8Array([0x25, 0x50, 0x44, 0x46]),
      })),
      imposePdf: vi.fn(async () => {
        if (holdImpose) {
          holdImpose = false;
          onImposeEntered?.();
          await new Promise<void>((resolve) => {
            releaseImpose = resolve;
          });
        }
        const limited = volSettings.imposition.page_range === '1-8';
        const plan = limited ? sigPlan1To8 : sigPlan16;
        const fullSides = plan.total_sheets * 2;
        return {
          plan,
          warnings: [],
          pdfBytes: new Uint8Array([0x25, 0x50, 0x44, 0x46]),
          outputPdfPages: volSettings.imposition.duplex_mode.endsWith('_only')
            ? plan.total_sheets
            : fullSides,
        };
      }),
    });

    const handle = createStudioStore({
      createClient: async () => mockClient,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const state = handle.store.getState;
    try {
      await state().connectClient();
      await state().importManuscript(makeFile('authority-dispatch.epub', [0x50, 0x4b, 0x03, 0x04]));
      await state().compileActiveVolume();

      // 1) Page-range exclusion leaves first-imposition landing unacknowledged:
      //    select Chapter 3 (page 13) while page_range is '1-8', run first impose (page 13 omitted),
      //    then restore page_range to null and re-impose -> lands on Chapter 3's Sheet 2 Back!
      await state().updateImposition({ page_range: '1-8' });
      state().setRibbonTab('design');
      await state().selectNode(3, false);
      expect(state().activeSpreadPage).toBe(13);
      state().setRibbonTab('print');
      await state().imposeActiveVolume();
      expect(state().activeSheetIndex).toBe(0);
      await state().updateImposition({ page_range: null });
      await state().imposeActiveVolume();
      expect(
        decodeOutputSide(state().activeSheetIndex, sigPlan16.total_sheets, 'duplex', true),
      ).toEqual({ sheetNum: 2, side: 'back' });

      // 2a) Chained Print -> Design -> Manuscript matches direct Print -> Manuscript on a same_page
      //     layout where Chapters 1 and 2 share page 4 on Sheet 2 Back [4, 13] with Chapter 2 selected.
      await state().selectNode(2, false);
      expect(state().selectedNodeId).toBe(2);
      state().setActiveSheetIndex(3); // Sheet 2 Back [4, 13]
      state().setRibbonTab('manuscript');
      await vi.waitFor(() => expect(state().activeChapter?.node_id).toBe(1));

      state().setRibbonTab('print');
      await state().selectNode(2, false);
      state().setActiveSheetIndex(3); // Sheet 2 Back [4, 13]
      state().setRibbonTab('design');
      expect(state().activeSpreadPage).toBe(4);
      state().setRibbonTab('manuscript');
      await vi.waitFor(() => expect(state().activeChapter?.node_id).toBe(1));

      // Explicitly turning a page in Design transfers authority to 'spread' (honoring selectedNodeId).
      state().setRibbonTab('design');
      await state().selectNode(2, false);
      state().setActiveSpreadPage(4);
      state().setRibbonTab('manuscript');
      await vi.waitFor(() => expect(state().activeChapter?.node_id).toBe(2));

      // 2b) Chained Print -> Design -> Manuscript matches direct Print -> Manuscript on Sheet 1 Front
      //     [1, 16] where page 1 is front matter and page 16 belongs to Chapter 3.
      state().setRibbonTab('print');
      await state().selectNode(1, false);
      state().setActiveSheetIndex(0); // Sheet 1 Front [1, 16]
      state().setRibbonTab('manuscript');
      await vi.waitFor(() => expect(state().activeChapter?.node_id).toBe(3));

      state().setRibbonTab('print');
      await state().selectNode(1, false);
      state().setActiveSheetIndex(0); // Sheet 1 Front [1, 16]
      state().setRibbonTab('design');
      expect(state().activeSpreadPage).toBe(1);
      state().setRibbonTab('manuscript');
      await vi.waitFor(() => expect(state().activeChapter?.node_id).toBe(3));

      // Switch to non-overlapping chapters for delayed re-imposition and superseded-read checks.
      samePageOverlap = false;
      await state().compileActiveVolume();
      state().setRibbonTab('print');
      await state().imposeActiveVolume();

      // 3a) Normal mode delayed re-imposition with Print -> Design -> Manuscript before settlement:
      //     must NOT consume stale Design page 11 (Chapter 2) and must land on Chapter 1 once settled.
      state().setRibbonTab('design');
      state().setActiveSpreadPage(11); // Chapter 2
      state().setRibbonTab('manuscript');
      await vi.waitFor(() => expect(state().activeChapter?.node_id).toBe(2));
      if (state().pendingTextScrollBlock) {
        state().clearPendingTextScroll(state().pendingTextScrollBlock!.token);
      }
      state().setRibbonTab('design');
      state().setActiveSpreadPage(11);
      state().setRibbonTab('print');
      state().setActiveSheetIndex(2); // Sheet 2 Front [3, 14] -> Chapter 1
      const normalImposeEntered = new Promise<void>((resolve) => {
        onImposeEntered = resolve;
      });
      holdImpose = true;
      await state().updateImposition({ duplex_mode: 'fronts_only' });
      const normalPending = state().imposeActiveVolume();
      await normalImposeEntered;
      state().setRibbonTab('design');
      expect(state().activeSpreadPage).toBe(11);
      state().setRibbonTab('manuscript');
      // Still on Chapter 2 with no premature scroll to stale page 11 while re-imposition is in flight.
      expect(state().selectedNodeId).toBe(2);
      expect(state().activeChapter?.node_id).toBe(2);
      expect(state().pendingTextScrollBlock).toBeNull();
      releaseImpose();
      await normalPending;
      await vi.waitFor(() => expect(state().activeChapter?.node_id).toBe(1));
      expect(state().pendingTextScrollBlock).toMatchObject({ nodeId: 1, blockIndex: 0 });

      // 3b) Low Memory mode: switching Print -> Design while re-imposition is in flight clears
      //     imposedOutput mid-flight (simulating getCompiledPdf); settling MUST still remap from the
      //     prior Print sheet instead of falling back into freshSheetLanding with stale page 11!
      await state().updateImposition({ duplex_mode: 'duplex' });
      state().setMemoryProfile('low_memory');
      state().setRibbonTab('print');
      await state().imposeActiveVolume();
      state().setRibbonTab('design');
      state().setActiveSpreadPage(11);
      state().setRibbonTab('manuscript');
      await vi.waitFor(() => expect(state().activeChapter?.node_id).toBe(2));
      state().setRibbonTab('design');
      state().setActiveSpreadPage(11);
      state().setRibbonTab('print');
      await state().imposeActiveVolume();
      state().setActiveSheetIndex(2); // Sheet 2 Front [3, 14] -> Chapter 1
      const lowMemImposeEntered = new Promise<void>((resolve) => {
        onImposeEntered = resolve;
      });
      holdImpose = true;
      await state().updateImposition({ duplex_mode: 'fronts_only' });
      const lowMemPending = state().imposeActiveVolume();
      await lowMemImposeEntered;
      state().setRibbonTab('design');
      // Simulate Low Memory StudioLifecycle getCompiledPdf releasing imposedOutput mid-flight.
      handle.store.setState({ imposedOutput: null });
      state().setRibbonTab('manuscript');
      expect(state().activeChapter?.node_id).toBe(2);
      releaseImpose();
      await lowMemPending;
      expect(
        decodeOutputSide(state().activeSheetIndex, sigPlan16.total_sheets, 'fronts_only', true),
      ).toEqual({ sheetNum: 2, side: 'front' });
      await vi.waitFor(() => expect(state().activeChapter?.node_id).toBe(1));
      state().setMemoryProfile('balanced');

      // 4) Deferred openChapterForPage superseded by manual Manuscript scroll before readChapter
      //    resolves: must NOT replace activeChapter, overwrite textReadingBlockByNode, or schedule
      //    an obsolete pendingTextScrollBlock.
      await state().updateImposition({ duplex_mode: 'duplex' });
      state().setRibbonTab('print');
      await state().imposeActiveVolume();
      await state().selectNode(2, true);
      expect(state().activeChapter?.node_id).toBe(2);
      state().setRibbonTab('print');
      state().setActiveSheetIndex(2); // Sheet 2 Front [3, 14] -> Chapter 1
      const supImposeEntered = new Promise<void>((resolve) => {
        onImposeEntered = resolve;
      });
      holdImpose = true;
      await state().updateImposition({ duplex_mode: 'fronts_only' });
      const supPending = state().imposeActiveVolume();
      await supImposeEntered;
      state().setRibbonTab('manuscript');
      expect(state().activeChapter?.node_id).toBe(2);

      const readEntered = new Promise<void>((resolve) => {
        onReadEntered = resolve;
      });
      holdReadNode = 1;
      releaseImpose();
      await supPending;
      await readEntered;
      expect(state().previewBusyLabel).not.toBeNull();

      // User manually scrolls Chapter 2 to block 17 before deferred readChapter(1) returns.
      state().setTextReadingBlock(state().projectGen, 2, 17);
      releaseRead();
      await vi.waitFor(() => expect(state().previewBusyLabel).toBeNull());

      expect(state().selectedNodeId).toBe(2);
      expect(state().activeChapter?.node_id).toBe(2);
      expect(state().pendingTextScrollBlock).toBeNull();
      // Switching to Design confirms the user's manual scroll in Chapter 2 (block 17 -> page 12)
      // won rather than the superseded Chapter 1 (page 3).
      state().setRibbonTab('design');
      expect(state().activeSpreadPage).toBe(12);
    } finally {
      handle.dispose();
    }
  });

  it('retains lightweight sheet metadata across Low Memory release and routes deferred and explicit chapter-page opens through selection tracking', async () => {
    const sigPlan16 = {
      sheets_per_sig: [4],
      minimum_sheets: 4,
      total_sheets: 4,
      logical_pages: 16,
      padded_pages: 16,
      pages_per_sheet: 4,
      blank_pages: 0,
      leading_blank_pages: 0,
      trailing_blank_pages: 0,
      front_flyleaf_pages: 0,
      back_flyleaf_pages: 0,
    };
    const sigPlan9To16 = {
      sheets_per_sig: [2],
      minimum_sheets: 2,
      total_sheets: 2,
      logical_pages: 8,
      padded_pages: 8,
      pages_per_sheet: 4,
      blank_pages: 0,
      leading_blank_pages: 0,
      trailing_blank_pages: 0,
      front_flyleaf_pages: 0,
      back_flyleaf_pages: 0,
      source_page_indices: [8, 9, 10, 11, 12, 13, 14, 15],
    };
    const makeBlocks = (nodeId: number, count: number) =>
      Array.from({ length: count }, (_, i) => ({
        index: i,
        kind: 'paragraph' as const,
        text: `Chapter ${nodeId} block ${i}`,
      }));

    const blockCounts: Record<number, number> = { 1: 500, 2: 20, 3: 20 };
    let structureVersion = 1;
    const baseNodes = [
      {
        id: 1,
        title: 'Chapter 1',
        kind: 'chapter' as const,
        word_count: 6000,
        block_count: blockCounts[1],
        can_merge_with_previous: false,
        children: [],
      },
      {
        id: 2,
        title: 'Chapter 2',
        kind: 'chapter' as const,
        word_count: 900,
        block_count: blockCounts[2],
        can_merge_with_previous: true,
        children: [],
      },
      {
        id: 3,
        title: 'Chapter 3',
        kind: 'chapter' as const,
        word_count: 900,
        block_count: blockCounts[3],
        can_merge_with_previous: true,
        children: [],
      },
    ];
    const currentReport = () =>
      makeEpubReport({
        state_version: structureVersion,
        chapter_count: baseNodes.length,
        total_nodes: baseNodes.length,
        tree: baseNodes,
        volumes: [
          {
            volume_id: 1,
            title: 'Book 1',
            chapter_count: baseNodes.length,
            node_count: baseNodes.length,
            word_count: 7800,
            estimated_pages: 16,
            estimated_spine_mm: 1.0,
            literary_containers: [],
            estimated_signature_plan: sigPlan16,
            first_node: 1,
            last_node: 3,
            node_ids: [1, 2, 3],
          },
        ],
      });

    let volSettings = makeTestVolumeSettings();
    let imposeCalls = 0;
    let onImposeCompleted: (() => void) | null = null;
    let holdSetImposition: { onEntered: () => void; release?: () => void } | null = null;
    let holdInspectStructure: { onEntered: () => void; release?: () => void } | null = null;
    let holdImposePdf: { onEntered: () => void; release?: () => void } | null = null;
    const heldReads = new Map<
      number,
      { onEntered: () => void; release?: () => void }
    >();

    const mockClient = createMockClient({
      importManuscript: vi.fn(async () => currentReport()),
      inspectStructure: vi.fn(async () => {
        if (holdInspectStructure) {
          const held = holdInspectStructure;
          holdInspectStructure = null;
          held.onEntered();
          await new Promise<void>((resolve) => {
            held.release = resolve;
          });
        }
        return currentReport();
      }),
      getVolumeSettings: vi.fn(async () => ({ ...volSettings, state_version: structureVersion })),
      setImposition: vi.fn(async (_volId: number, patch) => {
        if (holdSetImposition) {
          const held = holdSetImposition;
          holdSetImposition = null;
          held.onEntered();
          await new Promise<void>((resolve) => {
            held.release = resolve;
          });
        }
        structureVersion += 1;
        const nextImposition = { ...volSettings.imposition, ...patch };
        volSettings = {
          ...volSettings,
          state_version: structureVersion,
          imposition: nextImposition,
          non_default: {
            ...volSettings.non_default,
            imposition: nextImposition.page_range ? ['page_range'] : [],
          },
        };
        return volSettings;
      }),
      resetSettings: vi.fn(async (_volId: number, fields) => {
        structureVersion += 1;
        const nextImposition = { ...volSettings.imposition };
        if (fields.imposition?.includes('page_range')) nextImposition.page_range = null;
        volSettings = {
          ...volSettings,
          state_version: structureVersion,
          imposition: nextImposition,
          non_default: {
            ...volSettings.non_default,
            imposition: nextImposition.page_range ? ['page_range'] : [],
          },
        };
        return volSettings;
      }),
      previewChapterSvg: vi.fn(async (_volId: number, nodeId = 1) => ({
        ...makePreview(nodeId),
        rendered_pages: 4,
        total_chapter_pages: 4,
        svgs: Array.from({ length: 4 }, () => '<svg></svg>'),
      })),
      readChapter: vi.fn(async (nodeId: number, offset = 0, limit = 80) => {
        const held = heldReads.get(nodeId);
        if (held) {
          heldReads.delete(nodeId);
          held.onEntered();
          await new Promise<void>((resolve) => {
            held.release = resolve;
          });
        }
        const total = blockCounts[nodeId] ?? 20;
        return {
          node_id: nodeId,
          title: `Chapter ${nodeId}`,
          kind: 'chapter' as const,
          word_count: total * 30,
          total_blocks: total,
          blocks: makeBlocks(nodeId, total).slice(offset, offset + limit),
        };
      }),
      compileBook: vi.fn(async (_volId: number, opts?: { fetchPdf?: boolean }) => ({
        diagnostics: {
          total_pages: 16,
          blank_verso_pages: [2],
          estimated_spine_mm: 1.0,
          chapters: [
            { node_id: 1, title: 'Chapter 1', start_page: 3, end_page: 8, page_span: 6, trailing_lines: 10, trailing_fill_ratio: 0.5 },
            { node_id: 2, title: 'Chapter 2', start_page: 9, end_page: 12, page_span: 4, trailing_lines: 10, trailing_fill_ratio: 0.5 },
            { node_id: 3, title: 'Chapter 3', start_page: 13, end_page: 16, page_span: 4, trailing_lines: 10, trailing_fill_ratio: 0.5 },
          ],
          short_trailing_pages: [],
          widows_and_orphans: [],
          image_warnings: [],
          signature_plan: sigPlan16,
          warnings: [],
          structured_warnings: [],
        },
        pdfBytes: opts?.fetchPdf === false ? null : new Uint8Array([0x25, 0x50, 0x44, 0x46]),
      })),
      imposePdf: vi.fn(async () => {
        imposeCalls += 1;
        const plan = volSettings.imposition.page_range === '9-16' ? sigPlan9To16 : sigPlan16;
        const outputPdfPages = volSettings.imposition.duplex_mode.endsWith('_only')
          ? plan.total_sheets
          : plan.total_sheets * 2;
        if (holdImposePdf) {
          const held = holdImposePdf;
          holdImposePdf = null;
          held.onEntered();
          await new Promise<void>((resolve) => {
            held.release = resolve;
          });
        }
        const result = {
          plan,
          warnings: [],
          pdfBytes: new Uint8Array([0x25, 0x50, 0x44, 0x46]),
          outputPdfPages,
        };
        queueMicrotask(() => onImposeCompleted?.());
        return result;
      }),
    });

    const handle = createStudioStore({
      createClient: async () => mockClient,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const state = handle.store.getState;
    try {
      await state().connectClient();
      await state().importManuscript(makeFile('lowmem-and-selection.epub', [0x50, 0x4b, 0x03, 0x04]));
      await state().compileActiveVolume();

      // 1) Low Memory release during the 160ms auto-impose debounce BEFORE imposePdf starts:
      //    retains lightweight sheet metadata so debounced re-imposition still remaps Sheet 2 Front
      //    and moves Design from stale page 11 to page 3.
      state().setMemoryProfile('low_memory');
      state().setRibbonTab('design');
      state().setActiveSpreadPage(11); // stale page in Chapter 2
      state().setRibbonTab('print');
      await state().imposeActiveVolume();
      state().setActiveSheetIndex(2); // duplex Sheet 2 Front [3, 14] -> Chapter 1

      const callsBeforeDebounce = imposeCalls;
      const debouncedDone = new Promise<void>((resolve) => {
        onImposeCompleted = resolve;
      });
      await state().updateImposition({ duplex_mode: 'fronts_only' });
      expect(state().reimposeOwed).toBe(true);
      expect(imposeCalls).toBe(callsBeforeDebounce);

      // Leave Print during the debounce window and simulate Low Memory freeing imposedOutput
      // BEFORE scheduleAutoImpose invokes imposePdf.
      state().setRibbonTab('design');
      expect(state().activeSpreadPage).toBe(11);
      handle.store.setState({ imposedOutput: null });
      expect(state().imposedOutput).toBeNull();
      expect(imposeCalls).toBe(callsBeforeDebounce);

      await debouncedDone;
      onImposeCompleted = null;
      await vi.waitFor(() => expect(state().reimposeOwed).toBe(false));
      expect(
        decodeOutputSide(state().activeSheetIndex, sigPlan16.total_sheets, 'fronts_only', true),
      ).toEqual({ sheetNum: 2, side: 'front' });
      expect(state().activeSpreadPage).toBe(3);

      // 2) Settled Low Memory Print -> Design (releases imposedOutput) -> Manuscript:
      //    must still resolve Chapter 1 for Sheet 2 Front [3, 14] AND Chapter 3 for Sheet 1 Front
      //    [1, 16] (where Design stays on front matter page 1) via lightweight sheet metadata.
      await state().updateImposition({ duplex_mode: 'duplex' });
      await state().imposeActiveVolume();
      await state().selectNode(2, true);
      expect(state().activeChapter?.node_id).toBe(2);
      state().setRibbonTab('print');
      state().setActiveSheetIndex(2); // Sheet 2 Front [3, 14]
      state().setRibbonTab('design');
      expect(state().activeSpreadPage).toBe(3);
      handle.store.setState({ imposedOutput: null });
      expect(state().impositionPending).toBe(false);
      expect(state().reimposeOwed).toBe(false);
      state().setRibbonTab('manuscript');
      await vi.waitFor(() => expect(state().activeChapter?.node_id).toBe(1));
      expect(state().selectedNodeId).toBe(1);

      state().setRibbonTab('print');
      await state().imposeActiveVolume();
      state().setActiveSheetIndex(0); // Sheet 1 Front [1, 16] (p. 1 front matter, p. 16 Ch 3)
      state().setRibbonTab('design');
      expect(state().activeSpreadPage).toBe(1);
      handle.store.setState({ imposedOutput: null });
      state().setRibbonTab('manuscript');
      await vi.waitFor(() => expect(state().activeChapter?.node_id).toBe(3));
      expect(state().selectedNodeId).toBe(3);
      // Page 16 inside Chapter 3 (pages 13..16, 20 blocks) maps to block ceil((16-13)*20/4) = 15.
      expect(state().pendingTextScrollBlock).toMatchObject({ nodeId: 3, blockIndex: 15 });

      // 2b) Low Memory page_range change while leaving Print and releasing imposedOutput before
      //     layout settles marks retained sheet metadata stale so entering Manuscript does NOT
      //     trigger a readChapter for excluded Chapter 1 from stale full-book metadata.
      await state().selectNode(2, true);
      expect(state().activeChapter?.node_id).toBe(2);
      if (state().pendingTextScrollBlock) {
        state().clearPendingTextScroll(state().pendingTextScrollBlock!.token);
      }
      state().setRibbonTab('print');
      await state().imposeActiveVolume();
      state().setActiveSheetIndex(2); // Sheet 2 Front [3, 14] -> Chapter 1

      const rangeHold = { onEntered: () => {}, release: undefined as (() => void) | undefined };
      const rangeEntered = new Promise<void>((resolve) => {
        rangeHold.onEntered = resolve;
      });
      holdSetImposition = rangeHold;
      const rangeWrite = state().updateImposition({ page_range: '9-16' });
      await rangeEntered;
      // Leave Print and release imposedOutput before setImposition settles.
      state().setRibbonTab('design');
      handle.store.setState({ imposedOutput: null });
      rangeHold.release?.();
      expect(await rangeWrite).toBe(true);
      expect(state().impositionPending).toBe(false);
      expect(state().reimposeOwed).toBe(false);
      vi.mocked(mockClient.readChapter).mockClear();
      state().setRibbonTab('manuscript');
      await Promise.resolve();
      await Promise.resolve();
      expect(state().previewBusyLabel).toBeNull();
      expect(mockClient.readChapter).not.toHaveBeenCalled();
      expect(state().activeChapter?.node_id).toBe(2);
      expect(state().selectedNodeId).toBe(2);
      expect(state().pendingTextScrollBlock).toBeNull();

      // 2b-i) resetSettings marks retained metadata stale synchronously BEFORE await inspectAfterWrite:
      //       impose range '9-16' (Sheet 1 Front [9, 16] -> Ch 2), leave to Design, release imposedOutput,
      //       start resetSettings with inspectStructure held, and enter Manuscript while held ->
      //       retired '9-16' metadata is rejected without calling readChapter for Chapter 2.
      await state().selectNode(1, true);
      expect(state().activeChapter?.node_id).toBe(1);
      if (state().pendingTextScrollBlock) {
        state().clearPendingTextScroll(state().pendingTextScrollBlock!.token);
      }
      state().setRibbonTab('print');
      const rangeSheets = await state().imposeActiveVolume();
      expect(rangeSheets?.plan?.source_page_indices).toEqual(sigPlan9To16.source_page_indices);
      state().setActiveSheetIndex(0); // 9-16 Sheet 1 Front [9, 16] -> Chapter 2
      state().setRibbonTab('design');
      handle.store.setState({ imposedOutput: null });

      const resetInspectHold1 = { onEntered: () => {}, release: undefined as (() => void) | undefined };
      const resetInspectEntered1 = new Promise<void>((resolve) => {
        resetInspectHold1.onEntered = resolve;
      });
      holdInspectStructure = resetInspectHold1;
      const resetPending1 = state().resetSettings({ imposition: ['page_range'] });
      await resetInspectEntered1;
      vi.mocked(mockClient.readChapter).mockClear();
      state().setRibbonTab('manuscript');
      await Promise.resolve();
      await Promise.resolve();
      expect(state().previewBusyLabel).toBeNull();
      expect(mockClient.readChapter).not.toHaveBeenCalled();
      expect(state().activeChapter?.node_id).toBe(1);
      expect(state().selectedNodeId).toBe(1);
      expect(state().pendingTextScrollBlock).toBeNull();
      resetInspectHold1.release?.();
      expect(await resetPending1).toBe(true);
      expect(mockClient.readChapter).not.toHaveBeenCalled();

      // 2b-ii) Opposite reply order: while resetSettings's inspectAfterWrite is still held, fresh
      //        imposition publishes under the reset settings (full book) and Low Memory releases its
      //        PDF; completing inspectAfterWrite must NOT mark the fresh metadata stale, so entering
      //        Manuscript opens the fresh sheet's Chapter 1.
      await state().updateImposition({ page_range: '9-16' });
      await state().selectNode(2, true);
      expect(state().activeChapter?.node_id).toBe(2);
      state().setRibbonTab('print');
      await state().imposeActiveVolume();
      state().setActiveSheetIndex(0);
      state().setRibbonTab('design');
      handle.store.setState({ imposedOutput: null });

      const resetInspectHold2 = { onEntered: () => {}, release: undefined as (() => void) | undefined };
      const resetInspectEntered2 = new Promise<void>((resolve) => {
        resetInspectHold2.onEntered = resolve;
      });
      holdInspectStructure = resetInspectHold2;
      const resetPending2 = state().resetSettings({ imposition: ['page_range'] });
      await resetInspectEntered2;

      // Fresh full-book imposition publishes under the reset settings while inspectAfterWrite is held.
      state().setRibbonTab('print');
      const freshFullSheets = await state().imposeActiveVolume();
      expect(freshFullSheets?.plan?.total_sheets).toBe(sigPlan16.total_sheets);
      state().setActiveSheetIndex(2); // full-book Sheet 2 Front [3, 14] -> Chapter 1
      state().setRibbonTab('design');
      expect(state().activeSpreadPage).toBe(3);
      handle.store.setState({ imposedOutput: null });

      // Completing inspectAfterWrite must leave the fresh full-book metadata non-stale.
      resetInspectHold2.release?.();
      expect(await resetPending2).toBe(true);
      state().setRibbonTab('manuscript');
      await vi.waitFor(() => expect(state().activeChapter?.node_id).toBe(1));
      expect(state().selectedNodeId).toBe(1);
      expect(state().pendingTextScrollBlock).toMatchObject({ nodeId: 1, blockIndex: 0 });

      // 2b-iii) Pre-commit render rejection on resetSettings: hold a pre-reset '9-16' imposePdf
      //         response in Low Memory, call resetSettings and hold inspectAfterWrite, then release
      //         the pre-reset imposePdf during inspectAfterWrite -> must be rejected cleanly so it
      //         never publishes retired '9-16' sheets or flips retained metadata back to non-stale.
      await state().updateImposition({ page_range: '9-16' });
      await state().selectNode(1, true);
      expect(state().activeChapter?.node_id).toBe(1);
      if (state().pendingTextScrollBlock) {
        state().clearPendingTextScroll(state().pendingTextScrollBlock!.token);
      }
      state().setRibbonTab('print');
      handle.store.setState({ imposedOutput: null });
      const preResetImposeHold = { onEntered: () => {}, release: undefined as (() => void) | undefined };
      const preResetImposeEntered = new Promise<void>((resolve) => {
        preResetImposeHold.onEntered = resolve;
      });
      holdImposePdf = preResetImposeHold;
      const preResetImpose = state().imposeActiveVolume();
      await preResetImposeEntered;
      expect(state().compileState).toBe('imposing');

      const resetInspectHold3 = { onEntered: () => {}, release: undefined as (() => void) | undefined };
      const resetInspectEntered3 = new Promise<void>((resolve) => {
        resetInspectHold3.onEntered = resolve;
      });
      holdInspectStructure = resetInspectHold3;
      const resetPending3 = state().resetSettings({ imposition: ['page_range'] });
      await resetInspectEntered3;

      preResetImposeHold.release?.();
      expect(await preResetImpose).toBeNull();
      expect(state().imposedOutput).toBeNull();
      expect(state().compileState).toBe('ready');

      resetInspectHold3.release?.();
      expect(await resetPending3).toBe(true);
      vi.mocked(mockClient.readChapter).mockClear();
      state().setRibbonTab('manuscript');
      await Promise.resolve();
      await Promise.resolve();
      expect(state().previewBusyLabel).toBeNull();
      expect(mockClient.readChapter).not.toHaveBeenCalled();
      expect(state().activeChapter?.node_id).toBe(1);
      expect(state().selectedNodeId).toBe(1);

      // 2b-iv) Symmetric pre-commit render rejection on updateImposition: a pre-write full-book
      //        imposePdf resolving while updateImposition({ page_range: '9-16' }) awaits
      //        inspectAfterWrite is likewise rejected without publishing stale full-book sheets.
      await state().selectNode(2, true);
      expect(state().activeChapter?.node_id).toBe(2);
      if (state().pendingTextScrollBlock) {
        state().clearPendingTextScroll(state().pendingTextScrollBlock!.token);
      }
      state().setRibbonTab('print');
      handle.store.setState({ imposedOutput: null });
      const preWriteImposeHold = { onEntered: () => {}, release: undefined as (() => void) | undefined };
      const preWriteImposeEntered = new Promise<void>((resolve) => {
        preWriteImposeHold.onEntered = resolve;
      });
      holdImposePdf = preWriteImposeHold;
      const preWriteImpose = state().imposeActiveVolume();
      await preWriteImposeEntered;

      const writeInspectHold = { onEntered: () => {}, release: undefined as (() => void) | undefined };
      const writeInspectEntered = new Promise<void>((resolve) => {
        writeInspectHold.onEntered = resolve;
      });
      holdInspectStructure = writeInspectHold;
      const writePending = state().updateImposition({ page_range: '9-16' });
      await writeInspectEntered;

      preWriteImposeHold.release?.();
      expect(await preWriteImpose).toBeNull();
      expect(state().imposedOutput).toBeNull();
      expect(state().compileState).toBe('ready');

      writeInspectHold.release?.();
      expect(await writePending).toBe(true);
      vi.mocked(mockClient.readChapter).mockClear();
      state().setRibbonTab('manuscript');
      await Promise.resolve();
      await Promise.resolve();
      expect(state().previewBusyLabel).toBeNull();
      expect(mockClient.readChapter).not.toHaveBeenCalled();
      expect(state().activeChapter?.node_id).toBe(2);
      expect(state().selectedNodeId).toBe(2);
      await state().updateImposition({ page_range: null });

      // 2c) Caliper-only adjustment with manual creep committed while fronts_only re-imposition is
      //     owed must NEVER overwrite retained duplex geometry: releasing imposedOutput during the
      //     debounce still decodes index 2 as duplex Sheet 2 Front and lands on fronts_only idx 1
      //     (Sheet 2 Front), NOT idx 2 (Sheet 3 Front).
      await state().updateImposition({ duplex_mode: 'duplex', creep_mode: 'manual' });
      state().setRibbonTab('print');
      await state().imposeActiveVolume();
      state().setActiveSheetIndex(2); // duplex Sheet 2 Front [3, 14]

      const caliperDone = new Promise<void>((resolve) => {
        onImposeCompleted = resolve;
      });
      await state().updateImposition({ duplex_mode: 'fronts_only' });
      expect(state().reimposeOwed).toBe(true);
      await state().updateImposition({ paper_caliper_mm: 0.14 });
      state().setRibbonTab('design');
      handle.store.setState({ imposedOutput: null });

      await caliperDone;
      onImposeCompleted = null;
      await vi.waitFor(() => expect(state().reimposeOwed).toBe(false));
      expect(state().activeSheetIndex).toBe(1);
      expect(
        decodeOutputSide(state().activeSheetIndex, sigPlan16.total_sheets, 'fronts_only', true),
      ).toEqual({ sheetNum: 2, side: 'front' });
      expect(state().activeSpreadPage).toBe(3);

      await state().updateImposition({ duplex_mode: 'duplex' });
      state().setMemoryProfile('balanced');

      // 3a) Earlier delayed selectNode(2) superseded by deferred Design -> Manuscript landing on
      //     cached Chapter 1: delayed selectNode(2) reply is rejected and cannot clobber Chapter 1.
      await state().selectNode(1, true);
      expect(state().activeChapter?.node_id).toBe(1);
      state().setRibbonTab('design');
      const cachedSelectHold = { onEntered: () => {}, release: undefined as (() => void) | undefined };
      const cachedSelectEntered = new Promise<void>((resolve) => {
        cachedSelectHold.onEntered = resolve;
      });
      heldReads.set(2, cachedSelectHold);
      const pendingSelectCached = state().selectNode(2, false);
      await cachedSelectEntered;

      state().setActiveSpreadPage(3); // Chapter 1 opening page (block 0, inside cached window)
      state().setRibbonTab('manuscript');
      expect(state().selectedNodeId).toBe(1);
      expect(state().activeChapter?.node_id).toBe(1);
      cachedSelectHold.release?.();
      await pendingSelectCached;
      expect(state().selectedNodeId).toBe(1);
      expect(state().activeChapter?.node_id).toBe(1);

      // 3b) Earlier delayed selectNode(2) superseded by deferred Design -> Manuscript landing on
      //     freshly fetched Chapter 1: delayed selectNode(2) reply is rejected after fetch commits.
      await state().selectNode(3, true);
      expect(state().activeChapter?.node_id).toBe(3);
      state().setRibbonTab('design');
      const fetchedSelectHold = { onEntered: () => {}, release: undefined as (() => void) | undefined };
      const fetchedSelectEntered = new Promise<void>((resolve) => {
        fetchedSelectHold.onEntered = resolve;
      });
      heldReads.set(2, fetchedSelectHold);
      const pendingSelectFetched = state().selectNode(2, false);
      await fetchedSelectEntered;

      state().setActiveSpreadPage(4); // Chapter 1 (must be fetched since activeChapter is Ch 3)
      state().setRibbonTab('manuscript');
      await vi.waitFor(() => expect(state().activeChapter?.node_id).toBe(1));
      expect(state().selectedNodeId).toBe(1);
      fetchedSelectHold.release?.();
      await pendingSelectFetched;
      expect(state().selectedNodeId).toBe(1);
      expect(state().activeChapter?.node_id).toBe(1);

      // 4) Deferred window replacement inside a long chapter prunes hidden textSelection cleanly.
      await state().selectNode(1, true);
      expect(state().activeChapter?.blocks[0]?.index).toBe(0);
      state().setTextSelection({ nodeId: 1, indices: [0, 1] });
      expect(state().textSelection).toEqual({ nodeId: 1, indices: [0, 1] });
      state().setRibbonTab('design');
      state().setActiveSpreadPage(8); // end of Chapter 1 (pages 3..8, 500 blocks -> distant window)
      state().setRibbonTab('manuscript');
      await vi.waitFor(() =>
        expect(state().activeChapter?.blocks[0]?.index ?? 0).toBeGreaterThan(1),
      );
      expect(state().textSelection).toBeNull();

      // 5) Explicit jumpToPageChapter from Chapter 2 to Chapter 1 with delayed readChapter and a
      //    stale manual scroll on outgoing Chapter 2 never leaves selectedNodeId=1 paired with
      //    activeChapter=2.
      await state().selectNode(2, true);
      expect(state().activeChapter?.node_id).toBe(2);
      state().setRibbonTab('design');
      const jumpHold = { onEntered: () => {}, release: undefined as (() => void) | undefined };
      const jumpEntered = new Promise<void>((resolve) => {
        jumpHold.onEntered = resolve;
      });
      heldReads.set(1, jumpHold);
      const jumpPending = state().jumpToPageChapter(4); // Chapter 1
      await jumpEntered;
      expect(state().selectedNodeId).toBe(1);
      expect(state().activeChapter).toBeNull();

      // Outgoing Chapter 2 scroll event arrives while Chapter 1 read is still in flight.
      state().setTextReadingBlock(state().projectGen, 2, 5);
      jumpHold.release?.();
      await jumpPending;
      expect(state().selectedNodeId).toBe(1);
      expect(state().activeChapter?.node_id).toBe(1);
      expect(state().pendingTextScrollBlock).toMatchObject({ nodeId: 1 });
    } finally {
      handle.dispose();
    }
  });

  it('never reuses pre-reset sheets when an imposed export runs during resetSettings inspectAfterWrite', async () => {
    const sigPlan16 = {
      ...BASE_SIGNATURE_PLAN,
      sheets_per_sig: [4],
      minimum_sheets: 4,
      total_sheets: 4,
      logical_pages: 16,
      padded_pages: 16,
      pages_per_sheet: 4,
      blank_pages: 0,
      leading_blank_pages: 0,
      trailing_blank_pages: 0,
      front_flyleaf_pages: 0,
      back_flyleaf_pages: 0,
    };
    const sigPlan9To16 = {
      ...sigPlan16,
      sheets_per_sig: [2],
      minimum_sheets: 2,
      total_sheets: 2,
      logical_pages: 8,
      padded_pages: 8,
      source_page_indices: [8, 9, 10, 11, 12, 13, 14, 15],
    };
    const rangeBytes = new Uint8Array([0x25, 0x50, 0x44, 0x46, 0x09]);
    const fullBytes = new Uint8Array([0x25, 0x50, 0x44, 0x46, 0x16]);

    let structureVersion = 1;
    let volSettings = { ...makeTestVolumeSettings(), state_version: structureVersion };
    let holdCheckLibrary: { onEntered: () => void; release?: () => void } | null = null;
    let holdInspectStructure: { onEntered: () => void; release?: () => void } | null = null;

    const report = () => makeEpubReport({ state_version: structureVersion });
    const triggerDownload = vi.fn();
    const mockClient = createMockClient({
      importManuscript: vi.fn(async () => report()),
      inspectStructure: vi.fn(async () => {
        if (holdInspectStructure) {
          const held = holdInspectStructure;
          holdInspectStructure = null;
          held.onEntered();
          await new Promise<void>((resolve) => {
            held.release = resolve;
          });
        }
        return report();
      }),
      checkLibrary: vi.fn(async () => {
        if (holdCheckLibrary) {
          const held = holdCheckLibrary;
          holdCheckLibrary = null;
          held.onEntered();
          await new Promise<void>((resolve) => {
            held.release = resolve;
          });
        }
      }),
      getVolumeSettings: vi.fn(async () => ({ ...volSettings })),
      setImposition: vi.fn(async (_volId: number, patch) => {
        structureVersion += 1;
        const nextImposition = { ...volSettings.imposition, ...patch };
        volSettings = {
          ...volSettings,
          state_version: structureVersion,
          imposition: nextImposition,
          non_default: {
            ...volSettings.non_default,
            imposition: nextImposition.page_range ? ['page_range'] : [],
          },
        };
        return volSettings;
      }),
      resetSettings: vi.fn(async (_volId: number, fields) => {
        structureVersion += 1;
        const nextImposition = { ...volSettings.imposition };
        if (fields.imposition?.includes('page_range')) nextImposition.page_range = null;
        volSettings = {
          ...volSettings,
          state_version: structureVersion,
          imposition: nextImposition,
          non_default: {
            ...volSettings.non_default,
            imposition: nextImposition.page_range ? ['page_range'] : [],
          },
        };
        return volSettings;
      }),
      compileBook: vi.fn(async () => ({
        diagnostics: {
          total_pages: 16,
          blank_verso_pages: [],
          estimated_spine_mm: 1.0,
          chapters: [],
          short_trailing_pages: [],
          widows_and_orphans: [],
          image_warnings: [],
          signature_plan: sigPlan16,
          warnings: [],
          structured_warnings: [],
        },
        pdfBytes: new Uint8Array([0x25, 0x50, 0x44, 0x46]),
      })),
      imposePdf: vi.fn(async () => {
        const isRange = volSettings.imposition.page_range === '9-16';
        const plan = isRange ? sigPlan9To16 : sigPlan16;
        return {
          plan,
          warnings: [],
          pdfBytes: isRange ? rangeBytes : fullBytes,
          outputPdfPages: plan.total_sheets * 2,
        };
      }),
    });

    const handle = createStudioStore({
      createClient: async () => mockClient,
      localStorage: null,
      sessionStorage: null,
      triggerDownload,
    });
    const state = handle.store.getState;
    try {
      await state().connectClient();
      await state().importManuscript(makeFile('export-reset.epub', [0x50, 0x4b, 0x03, 0x04]));
      await state().updateImposition({ page_range: '9-16' });
      state().setRibbonTab('print');
      const rangeSheets = await state().imposeActiveVolume();
      expect(rangeSheets?.plan?.total_sheets).toBe(2);
      expect(rangeSheets?.pdfBytes).toEqual(rangeBytes);

      // Start an imposed export before resetSettings commits and pause inside checkLibrary.
      const libHold = { onEntered: () => {}, release: undefined as (() => void) | undefined };
      const libEntered = new Promise<void>((resolve) => {
        libHold.onEntered = resolve;
      });
      holdCheckLibrary = libHold;
      const exportPending = state().requestExportPdf('imposed');
      await libEntered;

      // Commit resetSettings and pause on inspectAfterWrite before reimposeOwed is set.
      const inspectHold = { onEntered: () => {}, release: undefined as (() => void) | undefined };
      const inspectEntered = new Promise<void>((resolve) => {
        inspectHold.onEntered = resolve;
      });
      holdInspectStructure = inspectHold;
      const resetPending = state().resetSettings({ imposition: ['page_range'] });
      await inspectEntered;
      expect(state().volumeSettings?.imposition.page_range).toBeNull();

      // Resume export while inspectAfterWrite is still pending: it must render fresh full-book
      // sheets under the restored settings rather than reusing the pre-reset 9-16 sheets.
      libHold.release?.();
      await exportPending;
      expect(state().exportPreflight?.kind).toBe('imposed');
      expect(state().exportPreflight?.imposed?.output.plan?.total_sheets).toBe(4);
      expect(state().exportPreflight?.imposed?.output.pdfBytes).toEqual(fullBytes);

      await state().confirmExportPreflight();
      expect(triggerDownload).toHaveBeenCalledTimes(1);
      expect(triggerDownload.mock.calls[0]?.[0]).toEqual(fullBytes);

      inspectHold.release?.();
      expect(await resetPending).toBe(true);
    } finally {
      handle.dispose();
    }
  });

  it('does not let a delayed Book 1 resetSettings reply cancel Book 2 debounced auto-imposition', async () => {
    const base = makeEpubReport();
    const report = makeEpubReport({
      total_nodes: 2,
      chapter_count: 2,
      volumes: [
        {
          ...base.volumes[0]!,
          volume_id: 1,
          title: 'Book 1',
          chapter_count: 1,
          node_count: 1,
          first_node: 1,
          last_node: 1,
          node_ids: [1],
        },
        {
          ...base.volumes[0]!,
          volume_id: 2,
          title: 'Book 2',
          chapter_count: 1,
          node_count: 1,
          first_node: 2,
          last_node: 2,
          node_ids: [2],
        },
      ],
    });
    let structureVersion = 1;
    const settingsByVol = new Map<number, ReturnType<typeof makeTestVolumeSettings>>([
      [1, { ...makeTestVolumeSettings(), volume_id: 1, state_version: structureVersion }],
      [2, { ...makeTestVolumeSettings(), volume_id: 2, state_version: structureVersion }],
    ]);
    let holdReset: { onEntered: () => void; release?: () => void } | null = null;
    let book2ImposeCalls = 0;

    const mockClient = createMockClient({
      importManuscript: vi.fn(async () => ({ ...report, state_version: structureVersion })),
      inspectStructure: vi.fn(async () => ({ ...report, state_version: structureVersion })),
      getVolumeSettings: vi.fn(async (volId: number) => ({
        ...settingsByVol.get(volId)!,
        state_version: structureVersion,
      })),
      setImposition: vi.fn(async (volId: number, patch) => {
        structureVersion += 1;
        const prev = settingsByVol.get(volId)!;
        const nextImposition = { ...prev.imposition, ...patch };
        const next = {
          ...prev,
          state_version: structureVersion,
          imposition: nextImposition,
          non_default: {
            ...prev.non_default,
            imposition: nextImposition.page_range ? (['page_range'] as ('page_range')[]) : [],
          },
        };
        settingsByVol.set(volId, next);
        return next;
      }),
      resetSettings: vi.fn(async (volId: number, fields) => {
        if (holdReset) {
          const held = holdReset;
          holdReset = null;
          held.onEntered();
          await new Promise<void>((resolve) => {
            held.release = resolve;
          });
        }
        structureVersion += 1;
        const prev = settingsByVol.get(volId)!;
        const nextImposition = { ...prev.imposition };
        if (fields.imposition?.includes('page_range')) nextImposition.page_range = null;
        const next = {
          ...prev,
          state_version: structureVersion,
          imposition: nextImposition,
          non_default: {
            ...prev.non_default,
            imposition: nextImposition.page_range ? (['page_range'] as ('page_range')[]) : [],
          },
        };
        settingsByVol.set(volId, next);
        return next;
      }),
      imposePdf: vi.fn(async (volId: number) => {
        if (volId === 2) book2ImposeCalls += 1;
        const imp = settingsByVol.get(volId)!.imposition;
        return {
          plan: BASE_SIGNATURE_PLAN,
          warnings: [],
          pdfBytes: new Uint8Array([0x25, 0x50, 0x44, 0x46]),
          outputPdfPages: imp.duplex_mode.endsWith('_only')
            ? BASE_SIGNATURE_PLAN.total_sheets
            : BASE_SIGNATURE_PLAN.total_sheets * 2,
        };
      }),
    });

    const handle = createStudioStore({
      createClient: async () => mockClient,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const state = handle.store.getState;
    try {
      await state().connectClient();
      await state().importManuscript(makeFile('two-books-reset.epub', [0x50, 0x4b, 0x03, 0x04]));
      await state().updateImposition({ page_range: '1-4' });

      // Start resetting Book 1 and hold its reply while switching to Book 2.
      const resetHold = { onEntered: () => {}, release: undefined as (() => void) | undefined };
      const resetEntered = new Promise<void>((resolve) => {
        resetHold.onEntered = resolve;
      });
      holdReset = resetHold;
      const book1Reset = state().resetSettings({ imposition: ['page_range'] });
      await resetEntered;

      await state().selectVolume(2);
      state().setRibbonTab('print');
      await state().imposeActiveVolume();
      expect(state().activeVolumeId).toBe(2);
      expect(state().imposedOutput?.imposition.duplex_mode).toBe('duplex');

      // Queue Book 2's debounced auto-imposition, then let Book 1's delayed reset reply settle.
      const callsBefore = book2ImposeCalls;
      await state().updateImposition({ duplex_mode: 'fronts_only' });
      expect(state().reimposeOwed).toBe(true);

      resetHold.release?.();
      expect(await book1Reset).toBe(true);

      // Book 2's debounced auto-imposition must still run and publish fronts_only sheets.
      await vi.waitFor(() => expect(state().reimposeOwed).toBe(false));
      expect(state().activeVolumeId).toBe(2);
      expect(book2ImposeCalls).toBeGreaterThan(callsBefore);
      expect(state().imposedOutput?.imposition.duplex_mode).toBe('fronts_only');
    } finally {
      handle.dispose();
    }
  });

  it('keeps loadInitialSheets imposing when a retired imposePrepared resolves after A -> B -> A and rejects pre-reset initial sheets', async () => {
    const base = makeEpubReport();
    const report = makeEpubReport({
      total_nodes: 2,
      chapter_count: 2,
      volumes: [
        {
          ...base.volumes[0]!,
          volume_id: 1,
          title: 'Book 1',
          chapter_count: 1,
          node_count: 1,
          first_node: 1,
          last_node: 1,
          node_ids: [1],
        },
        {
          ...base.volumes[0]!,
          volume_id: 2,
          title: 'Book 2',
          chapter_count: 1,
          node_count: 1,
          first_node: 2,
          last_node: 2,
          node_ids: [2],
        },
      ],
    });
    const sigPlanRange = {
      ...BASE_SIGNATURE_PLAN,
      sheets_per_sig: [1],
      minimum_sheets: 1,
      total_sheets: 1,
      logical_pages: 4,
      padded_pages: 4,
      source_page_indices: [4, 5, 6, 7],
    };
    let structureVersion = 1;
    const settingsByVol = new Map<number, ReturnType<typeof makeTestVolumeSettings>>([
      [1, { ...makeTestVolumeSettings(), volume_id: 1, state_version: structureVersion }],
      [2, { ...makeTestVolumeSettings(), volume_id: 2, state_version: structureVersion }],
    ]);
    const heldImposesByVol = new Map<number, { onEntered: () => void; release?: () => void }>();
    let holdInspectStructure: { onEntered: () => void; release?: () => void } | null = null;

    const mockClient = createMockClient({
      importManuscript: vi.fn(async () => ({ ...report, state_version: structureVersion })),
      inspectStructure: vi.fn(async () => {
        if (holdInspectStructure) {
          const held = holdInspectStructure;
          holdInspectStructure = null;
          held.onEntered();
          await new Promise<void>((resolve) => {
            held.release = resolve;
          });
        }
        return { ...report, state_version: structureVersion };
      }),
      getVolumeSettings: vi.fn(async (volId: number) => ({
        ...settingsByVol.get(volId)!,
        state_version: structureVersion,
      })),
      setImposition: vi.fn(async (volId: number, patch) => {
        structureVersion += 1;
        const prev = settingsByVol.get(volId)!;
        const nextImposition = { ...prev.imposition, ...patch };
        const next = {
          ...prev,
          state_version: structureVersion,
          imposition: nextImposition,
          non_default: {
            ...prev.non_default,
            imposition: nextImposition.page_range ? (['page_range'] as ('page_range')[]) : [],
          },
        };
        settingsByVol.set(volId, next);
        return next;
      }),
      resetSettings: vi.fn(async (volId: number, fields) => {
        structureVersion += 1;
        const prev = settingsByVol.get(volId)!;
        const nextImposition = { ...prev.imposition };
        if (fields.imposition?.includes('page_range')) nextImposition.page_range = null;
        const next = {
          ...prev,
          state_version: structureVersion,
          imposition: nextImposition,
          non_default: {
            ...prev.non_default,
            imposition: nextImposition.page_range ? (['page_range'] as ('page_range')[]) : [],
          },
        };
        settingsByVol.set(volId, next);
        return next;
      }),
      imposePdf: vi.fn(async (volId: number) => {
        const isRange = settingsByVol.get(volId)!.imposition.page_range === '5-8';
        const plan = isRange ? sigPlanRange : BASE_SIGNATURE_PLAN;
        const held = heldImposesByVol.get(volId);
        if (held) {
          heldImposesByVol.delete(volId);
          held.onEntered();
          await new Promise<void>((resolve) => {
            held.release = resolve;
          });
        }
        return {
          plan,
          warnings: [],
          pdfBytes: new Uint8Array([0x25, 0x50, 0x44, 0x46]),
          outputPdfPages: plan.total_sheets * 2,
        };
      }),
    });

    const handle = createStudioStore({
      createClient: async () => mockClient,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const state = handle.store.getState;
    try {
      await state().connectClient();
      await state().importManuscript(makeFile('switch-impose.epub', [0x50, 0x4b, 0x03, 0x04]));
      state().setRibbonTab('print');
      await state().imposeActiveVolume();

      // Hold an imposePrepared call on Book 1 across A -> B -> A.
      const oldHold = { onEntered: () => {}, release: undefined as (() => void) | undefined };
      const oldEntered = new Promise<void>((resolve) => {
        oldHold.onEntered = resolve;
      });
      heldImposesByVol.set(1, oldHold);
      const oldImpose = state().imposeActiveVolume();
      await oldEntered;

      // Switch to Book 2 (loads initial sheets cleanly so hadSheets stays true), then back to Book 1.
      await state().selectVolume(2);
      expect(state().activeVolumeId).toBe(2);
      expect(state().imposedOutput).not.toBeNull();

      const initialHold = { onEntered: () => {}, release: undefined as (() => void) | undefined };
      const initialEntered = new Promise<void>((resolve) => {
        initialHold.onEntered = resolve;
      });
      heldImposesByVol.set(1, initialHold);
      const returnToBook1 = state().selectVolume(1);
      await initialEntered;
      expect(state().activeVolumeId).toBe(1);
      expect(state().diagnostics).not.toBeNull();
      expect(state().compileState).toBe('imposing');

      // Releasing the retired Book 1 imposePrepared must NOT clear loadInitialSheets's imposing state.
      oldHold.release?.();
      expect(await oldImpose).toBeNull();
      expect(state().compileState).toBe('imposing');

      initialHold.release?.();
      await returnToBook1;
      expect(state().compileState).toBe('ready');
      expect(state().imposedOutput).not.toBeNull();

      // Symmetric state_version guard in loadInitialSheets: a pre-reset initial impose resolving
      // during resetSettings's inspectAfterWrite is rejected and triggers a clean re-impose.
      await state().updateImposition({ page_range: '5-8' });
      await state().imposeActiveVolume();
      await state().selectVolume(2);

      const staleInitialHold = { onEntered: () => {}, release: undefined as (() => void) | undefined };
      const staleInitialEntered = new Promise<void>((resolve) => {
        staleInitialHold.onEntered = resolve;
      });
      heldImposesByVol.set(1, staleInitialHold);
      const reopenBook1 = state().selectVolume(1);
      await staleInitialEntered;

      const inspectHold = { onEntered: () => {}, release: undefined as (() => void) | undefined };
      const inspectEntered = new Promise<void>((resolve) => {
        inspectHold.onEntered = resolve;
      });
      holdInspectStructure = inspectHold;
      const resetPending = state().resetSettings({ imposition: ['page_range'] });
      await inspectEntered;

      staleInitialHold.release?.();
      await reopenBook1;
      expect(state().imposedOutput).toBeNull();

      inspectHold.release?.();
      expect(await resetPending).toBe(true);
      await vi.waitFor(() =>
        expect(state().imposedOutput?.plan?.total_sheets).toBe(BASE_SIGNATURE_PLAN.total_sheets),
      );
      expect(state().compileState).toBe('ready');
    } finally {
      handle.dispose();
    }
  });

  it('keeps undo dirty when a native save starts while resetSettings inspectAfterWrite is pending', async () => {
    let undoDepth = 0;
    let structureVersion = 1;
    let volSettings = { ...makeTestVolumeSettings(), state_version: structureVersion };
    let holdInspectStructure: { onEntered: () => void; release?: () => void } | null = null;
    let holdSave: { onEntered: () => void; release?: () => void } | null = null;

    const currentReport = () =>
      makeEpubReport({
        state_version: structureVersion,
        undo_depth: undoDepth,
      });
    const entry = {
      project_id: 'book',
      title: 'Bindery Test Book',
      authors: ['Jane Binder'],
      volume_count: 1,
      total_words: 1200,
      archive_bytes: 2048,
      saved_at_unix: 1_700_000_000,
      checkpoints: [],
    };
    const mockClient = createShelfClient({
      importManuscript: vi.fn(async () => currentReport()),
      inspectStructure: vi.fn(async () => {
        if (holdInspectStructure) {
          const held = holdInspectStructure;
          holdInspectStructure = null;
          held.onEntered();
          await new Promise<void>((resolve) => {
            held.release = resolve;
          });
        }
        return currentReport();
      }),
      getVolumeSettings: vi.fn(async () => ({ ...volSettings })),
      setImposition: vi.fn(async (_volId: number, patch) => {
        undoDepth += 1;
        structureVersion += 1;
        const nextImposition = { ...volSettings.imposition, ...patch };
        volSettings = {
          ...volSettings,
          state_version: structureVersion,
          imposition: nextImposition,
          non_default: {
            ...volSettings.non_default,
            imposition: nextImposition.page_range ? ['page_range'] : [],
          },
        };
        return volSettings;
      }),
      resetSettings: vi.fn(async (_volId: number, fields) => {
        undoDepth += 1;
        structureVersion += 1;
        const nextImposition = { ...volSettings.imposition };
        if (fields.imposition?.includes('page_range')) nextImposition.page_range = null;
        volSettings = {
          ...volSettings,
          state_version: structureVersion,
          imposition: nextImposition,
          non_default: {
            ...volSettings.non_default,
            imposition: nextImposition.page_range ? ['page_range'] : [],
          },
        };
        return volSettings;
      }),
      saveToBookshelf: vi.fn(async () => {
        if (holdSave) {
          const held = holdSave;
          holdSave = null;
          held.onEntered();
          await new Promise<void>((resolve) => {
            held.release = resolve;
          });
        }
        return entry;
      }),
      undo: vi.fn(async () => {
        undoDepth = Math.max(0, undoDepth - 1);
        structureVersion += 1;
        volSettings = {
          ...volSettings,
          state_version: structureVersion,
          imposition: { ...volSettings.imposition, page_range: '9-16' },
          non_default: { ...volSettings.non_default, imposition: ['page_range'] },
        };
        return {
          reverted_action: 'reset_settings',
          scope: { affects_text: false },
          remaining_undo_depth: undoDepth,
          redo_depth: 1,
        };
      }),
    });

    const handle = createStudioStore({
      createClient: async () => mockClient,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const state = handle.store.getState;
    try {
      await state().connectClient();
      await state().importManuscript(makeFile('native-save-reset.epub', [0x50, 0x4b, 0x03, 0x04]));

      expect(await state().updateImposition({ page_range: '9-16' })).toBe(true);
      expect(state().structure?.undo_depth).toBe(1);
      expect(state().hasUnsavedChanges).toBe(true);

      // Start resetSettings and pause on inspectAfterWrite while structure.undo_depth is still 1.
      const inspectHold = { onEntered: () => {}, release: undefined as (() => void) | undefined };
      const inspectEntered = new Promise<void>((resolve) => {
        inspectHold.onEntered = resolve;
      });
      holdInspectStructure = inspectHold;
      const resetPending = state().resetSettings({ imposition: ['page_range'] });
      await inspectEntered;
      expect(state().structure?.undo_depth).toBe(1);

      // Start a native save while inspectAfterWrite is still pending so it reads undo_depth 1.
      const saveHold = { onEntered: () => {}, release: undefined as (() => void) | undefined };
      const saveEntered = new Promise<void>((resolve) => {
        saveHold.onEntered = resolve;
      });
      holdSave = saveHold;
      const savePending = state().saveToBookshelf();
      await saveEntered;

      // Finish resetSettings (updating structure.undo_depth to 2 and bumping editRevision), then
      // let saveToBookshelf finish: it must retire the stale save anchor instead of binding depth 1.
      inspectHold.release?.();
      expect(await resetPending).toBe(true);
      expect(state().structure?.undo_depth).toBe(2);

      saveHold.release?.();
      expect(await savePending).toBe(false);
      expect(state().hasUnsavedChanges).toBe(true);

      // Undoing back to depth 1 must stay dirty because depth 1 was never the saved revision.
      await state().undo();
      expect(state().structure?.undo_depth).toBe(1);
      expect(state().hasUnsavedChanges).toBe(true);
    } finally {
      handle.dispose();
    }
  });
});
