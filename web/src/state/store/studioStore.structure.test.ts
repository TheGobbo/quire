import { describe, expect, it, vi } from 'vitest';
import type { LiteraryMergeResult, QuireClient } from '@/client/types';
import { createStudioStore } from './createStudioStore';
import { createMockClient, makeFile } from './testHarness';

async function openStore(overrides?: Partial<QuireClient>, filename = 'book.epub') {
  const client = createMockClient(overrides);
  const handle = createStudioStore({
    createClient: async () => client,
    localStorage: null,
    sessionStorage: null,
    triggerDownload: vi.fn(),
  });
  await handle.store.getState().connectClient();
  const bytes = filename.endsWith('.pdf') ? [0x25, 0x50, 0x44, 0x46] : [0x50, 0x4b, 0x03, 0x04];
  if (filename.endsWith('.pdf')) {
    await handle.store.getState().importPdf(makeFile(filename, bytes));
  } else {
    await handle.store.getState().importManuscript(makeFile(filename, bytes));
  }
  return { client, handle, store: handle.store };
}

describe('createStudioStore (chapter boundaries)', () => {
  it('sends the saved pattern through Split Here and boilerplate exclusion without freezing a generated line', async () => {
    const { client, handle, store } = await openStore();
    const structure = store.getState().structure!;
    const [book] = structure.volumes;
    const pattern = 'Band {n}/{total}';
    const volumes = [
      { ...book, subtitle: 'Book 2' },
      { ...book, volume_id: 2, node_ids: [3, 4], subtitle: 'Band 2/2', subtitle_pattern: pattern },
    ];
    store.setState({ structure: { ...structure, volumes } });
    expect(await store.getState().splitVolumeAtNode(2)).toBe(true);
    const [specs, options] = vi.mocked(client.setPhysicalSplits).mock.calls[0];
    expect(options?.subtitlePattern).toBe(pattern);
    expect(specs.map((s) => s.node_ids)).toEqual([[1], [2], [3, 4]]);
    expect(specs.map((s) => s.subtitle)).toEqual(['Book 2', undefined, undefined]);

    store.setState({ structure: {
      ...structure,
      volumes,
      boilerplate_candidates: [{ node_id: 3, title: 'Front', reason: 'copyright', kind: 'front_matter', word_count: 10 }],
    } });
    await store.getState().excludeBoilerplate();
    const [cleaned, exclusion] = vi.mocked(client.setPhysicalSplits).mock.calls[1];
    expect(exclusion?.subtitlePattern).toBe(pattern);
    expect(cleaned.map((s) => s.node_ids)).toEqual([[1, 2], [4]]);
    expect(cleaned.map((s) => s.subtitle)).toEqual(['Book 2', undefined]);
    handle.dispose();
  });

  it('merges into the previous chapter and selects the merge target with its text reloaded', async () => {
    const { client, handle, store } = await openStore();
    store.getState().setCanvasView('edit');
    await store.getState().selectNode(2);
    vi.mocked(client.readChapter).mockClear();
    vi.mocked(client.inspectStructure).mockClear();

    expect(await store.getState().mergeNodeWithPrevious(2)).toBe(true);
    expect(client.mergeLiteraryWithPrevious).toHaveBeenCalledWith(2);
    expect(client.inspectStructure).toHaveBeenCalled();
    expect(store.getState().selectedNodeId).toBe(1);
    expect(vi.mocked(client.readChapter).mock.calls[0]?.[0]).toBe(1);
    expect(store.getState().activeChapter?.node_id).toBe(1);
    expect(store.getState().hasUnsavedChanges).toBe(true);
    expect(store.getState().lastToast).toBe('Merged into the previous chapter');
    handle.dispose();
  });

  it('splits at a heading and selects the new chapter', async () => {
    const { client, handle, store } = await openStore();
    store.getState().setCanvasView('edit');

    expect(await store.getState().splitChapterAtHeading(1, 2)).toBe(true);
    expect(client.splitLiteraryAtHeading).toHaveBeenCalledWith(1, 2);
    expect(store.getState().selectedNodeId).toBe(99);
    expect(store.getState().activeChapter?.node_id).toBe(99);
    expect(store.getState().lastToast).toBe('Split off "Second Half" as a new chapter');
    handle.dispose();
  });

  it('refuses both boundary changes on a pre-typeset PDF without calling the engine', async () => {
    const { client, handle, store } = await openStore(undefined, 'scan.pdf');
    expect(store.getState().capabilities.can_typeset).toBe(false);

    expect(await store.getState().mergeNodeWithPrevious(2)).toBe(false);
    expect(await store.getState().splitChapterAtHeading(1, 0)).toBe(false);
    expect(client.mergeLiteraryWithPrevious).not.toHaveBeenCalled();
    expect(client.splitLiteraryAtHeading).not.toHaveBeenCalled();
    handle.dispose();
  });

  it('refuses while a text draft is open, so no draft points at a moved block', async () => {
    const { client, handle, store } = await openStore();
    store.getState().setTextDraft('2:0', 'Unsaved edit');

    expect(await store.getState().mergeNodeWithPrevious(2)).toBe(false);
    expect(await store.getState().splitChapterAtHeading(1, 2)).toBe(false);
    expect(client.mergeLiteraryWithPrevious).not.toHaveBeenCalled();
    expect(client.splitLiteraryAtHeading).not.toHaveBeenCalled();
    expect(store.getState().textDrafts).toEqual({ '2:0': expect.anything() });
    expect(store.getState().lastToast).toBe(
      'Save or discard unsaved text drafts before changing chapter boundaries',
    );
    handle.dispose();
  });

  it('drops a merge result that lands after the project was replaced', async () => {
    let release!: () => void;
    let started!: () => void;
    const startedPromise = new Promise<void>((resolve) => {
      started = resolve;
    });
    const { client, handle, store } = await openStore({
      mergeLiteraryWithPrevious: vi.fn(
        () =>
          new Promise<LiteraryMergeResult>((resolve) => {
            started();
            release = () => resolve({ merged_node_id: 2, target_node_id: 1 });
          }),
      ),
    });
    vi.mocked(client.inspectStructure).mockClear();
    const genBefore = store.getState().projectGen;

    const pending = store.getState().mergeNodeWithPrevious(2);
    await startedPromise;
    await store.getState().closeProject();
    expect(store.getState().projectGen).toBe(genBefore + 1);
    release();

    expect(await pending).toBe(false);
    expect(client.inspectStructure).not.toHaveBeenCalled();
    expect(store.getState().structure).toBeNull();
    expect(store.getState().selectedNodeId).toBeNull();
    handle.dispose();
  });

  it('prunes skipped review keys on affected chapters and triggers a rescan on merge and split', async () => {
    const { handle, store } = await openStore();
    store.getState().setRightToolPanel('find');
    store.getState().patchEditTool({
      skippedKeys: ['1:0:0', '2:1:0', '7:0:0'],
      skipsResetChapter: null,
    });
    const rescanBefore = store.getState().editTool.rescanToken;

    expect(await store.getState().mergeNodeWithPrevious(2)).toBe(true);
    expect(store.getState().editTool.skippedKeys).toEqual(['7:0:0']);
    expect(store.getState().editTool.skipsResetChapter).toBe('Chapter 1');
    expect(store.getState().editTool.rescanToken).toBe(rescanBefore + 1);

    store.getState().patchEditTool({
      skippedKeys: ['1:2:0', '99:0:0', '7:0:0'],
      skipsResetChapter: null,
    });
    expect(await store.getState().splitChapterAtHeading(1, 2)).toBe(true);
    expect(store.getState().editTool.skippedKeys).toEqual(['7:0:0']);
    expect(store.getState().editTool.rescanToken).toBe(rescanBefore + 2);
    handle.dispose();
  });

  it('announces when merging chapters empties and removes a physical book', async () => {
    const { handle, store } = await openStore({
      mergeLiteraryWithPrevious: vi.fn(async (nodeId: number) => ({
        merged_node_id: nodeId,
        target_node_id: 1,
        removed_volume_id: 2,
      })),
    });

    expect(await store.getState().mergeNodeWithPrevious(2)).toBe(true);
    expect(store.getState().lastToast).toBe(
      'Merged into the previous chapter and removed empty Book 2',
    );
    handle.dispose();
  });
});
