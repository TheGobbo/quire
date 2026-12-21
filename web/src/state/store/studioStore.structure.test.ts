import { describe, expect, it, vi } from 'vitest';
import { QuireError, type LiteraryMergeResult, type QuireClient } from '@/client/types';
import { bulkBoilerplateIds } from '@/state/structureTree';
import { createStudioStore } from './createStudioStore';
import { answerPrintCheck, createMockClient, createReplyQueue, makeFile } from './testHarness';
import type { StudioStore } from './types';

async function openStore(overrides?: Partial<QuireClient>, filename = 'book.epub') {
  const client = createMockClient(overrides);
  const triggerDownload = vi.fn();
  const handle = createStudioStore({
    createClient: async () => client,
    localStorage: null,
    sessionStorage: null,
    triggerDownload,
  });
  await handle.store.getState().connectClient();
  const bytes = filename.endsWith('.pdf') ? [0x25, 0x50, 0x44, 0x46] : [0x50, 0x4b, 0x03, 0x04];
  if (filename.endsWith('.pdf')) {
    await handle.store.getState().importPdf(makeFile(filename, bytes));
  } else {
    await handle.store.getState().importManuscript(makeFile(filename, bytes));
  }
  return { client, handle, store: handle.store, triggerDownload };
}

describe('structural writes', () => {
  const changes = [
    ['setNodeExcluded', (s) => s.setNodeExcluded(2, true)],
    ['updateNode', (s) => s.updateNode(1, 'Renamed')],
    ['organizeLiteraryGroup', (s) => s.organizeGroup('part', 'Part', [1, 2])],
    ['ungroupLiterary', (s) => s.ungroupLiterary(3)],
    ['mergeLiteraryWithPrevious', (s) => s.mergeNodeWithPrevious(2)],
    ['splitAt', (s) => s.splitChaptersAt([{ node_id: 1, block_index: 1, keep_block: false }])],
    ['setPhysicalSplits', (s) => s.setPhysicalSplits([{ title: 'Book', node_ids: [1] }])],
  ] as const satisfies ReadonlyArray<[keyof QuireClient, (s: StudioStore) => Promise<unknown>]>;

  it.each(changes)('retires the old proof without replaying %s after a lost reply', async (method, change) => {
    const { client, handle, store } = await openStore();
    const state = store.getState;
    try {
      await state().compileActiveVolume();
      expect(state().compiledPdfBytes).not.toBeNull();
      const before = state().structure!;
      vi.mocked(client.inspectStructure).mockResolvedValue({
        ...before, state_version: before.state_version + 1, undo_depth: 1,
      });
      vi.mocked(client[method]).mockRejectedValueOnce(new QuireError('lost reply', 'network_error'));
      expect(await change(state())).not.toBe(true);
      expect(client[method]).toHaveBeenCalledTimes(1);
      expect(state().structure?.undo_depth).toBe(1);
      expect(state().hasUnsavedChanges).toBe(true);
      expect(state().compiledPdfBytes).toBeNull();
      expect(state().lastError).toBe('lost reply');
      await state().downloadReadingPdf();
      expect(client.compileBook).toHaveBeenCalledTimes(2);
    } finally {
      handle.dispose();
    }
  });

  it('does not replay or continue a bulk exclusion after a lost reply', async () => {
    const { client, handle, store } = await openStore();
    try {
      const before = store.getState().structure!;
      vi.mocked(client.inspectStructure).mockResolvedValue({
        ...before, state_version: before.state_version + 1, undo_depth: 1,
      });
      const change = vi.mocked(client.setNodeExcluded)
        .mockResolvedValueOnce(true)
        .mockRejectedValueOnce(new QuireError('lost reply', 'network_error'));
      expect(await store.getState().setNodeExcluded([1, 2, 3], true)).toBe(false);
      expect(change.mock.calls).toEqual([[1, true], [2, true]]);
      expect(store.getState().structure?.undo_depth).toBe(1);
      expect(store.getState().lastError).toBe('lost reply');
      expect(client.setPhysicalSplits).not.toHaveBeenCalled();
    } finally {
      handle.dispose();
    }
  });

  it('holds the selected chapters during a bulk write and stops if another project opens', async () => {
    const { client, handle, store } = await openStore();
    try {
      let finish!: () => void;
      const change = vi.mocked(client.setNodeExcluded).mockImplementationOnce(() =>
        new Promise((resolve) => { finish = () => resolve(true); }),
      );
      const pending = store.getState().setNodeExcluded([1, 2], true);
      expect(await store.getState().setNodeExcluded(2, true)).toBe(false);
      store.setState((s) => ({ projectGen: s.projectGen + 1 }));
      finish();
      expect(await pending).toBe(false);
      expect(change).toHaveBeenCalledExactlyOnceWith(1, true);
    } finally {
      handle.dispose();
    }
  });

  it.each(['split here', 'exclude boilerplate'] as const)(
    'guards %s with the version that supplied its chapter list',
    async (path) => {
      const { client, handle, store } = await openStore();
      try {
        const before = store.getState().structure!;
        store.setState({ structure: {
          ...before, state_version: 1,
          boilerplate_candidates: [{ node_id: 1, title: 'Front', reason: 'copyright', kind: 'front_matter', word_count: 10, skip_in_bulk_exclusion: false }],
        } });
        vi.mocked(client.inspectStructure).mockResolvedValueOnce(store.getState().structure!).mockResolvedValue({
          ...before, state_version: 2, undo_depth: 1, volumes: [{ ...before.volumes[0], node_ids: [1] }],
        });
        vi.mocked(client.setPhysicalSplits).mockRejectedValueOnce(new QuireError('stale partition', 'stale_preview'));
        if (path === 'split here') await store.getState().splitVolumeAtNode(2);
        else await store.getState().excludeBoilerplate();
        expect(client.setPhysicalSplits).toHaveBeenCalledExactlyOnceWith(
          expect.any(Array), expect.objectContaining({ expectedStateVersion: 1 }),
        );
        expect(store.getState().structure?.volumes[0].node_ids).toEqual([1]);
      } finally {
        handle.dispose();
      }
    },
  );

  it.each(['split here', 'exclude boilerplate'] as const)(
    'uses current layout revisions for %s without overwriting unseen chapter changes',
    async (path) => {
      for (const changed of [false, true]) {
        const { client, handle, store } = await openStore();
        try {
          const state = store.getState;
          const shown = state().structure!;
          const candidates = [{ node_id: 1, title: 'Front', reason: 'copyright', kind: 'front_matter' as const, word_count: 10, skip_in_bulk_exclusion: false }];
          store.setState({ structure: { ...shown, boilerplate_candidates: candidates } });
          const live = {
            ...state().structure!, state_version: 2,
            volumes: changed ? [{ ...shown.volumes[0], node_ids: [1] }] : shown.volumes,
          };
          vi.mocked(client.inspectStructure).mockResolvedValue(live);
          if (path === 'split here') await state().splitVolumeAtNode(2);
          else await state().excludeBoilerplate();
          if (changed) {
            expect(client.setPhysicalSplits).not.toHaveBeenCalled();
            expect(state().structure?.volumes[0].node_ids).toEqual([1]);
          } else {
            expect(client.setPhysicalSplits).toHaveBeenCalledExactlyOnceWith(
              expect.any(Array), expect.objectContaining({ expectedStateVersion: 2 }),
            );
          }
        } finally {
          handle.dispose();
        }
      }
    },
  );

  it('uses the complete dialog tree even when the sidebar last refreshed before a font or layout change', async () => {
    const { client, handle, store } = await openStore();
    try {
      const state = store.getState;
      const version = state().structure!.state_version + 1;
      const specs = [{ title: 'Book', node_ids: [1, 2] }];
      expect(await state().setPhysicalSplits(specs, { expectedStateVersion: version }, version)).toBe(true);
      expect(client.setPhysicalSplits).toHaveBeenCalledExactlyOnceWith(specs, { expectedStateVersion: version });
    } finally {
      handle.dispose();
    }
  });

  it.each([[1, 2], [2, 1]])('rejects a partition based on tree %i and preview %i', async (tree, preview) => {
    const { client, handle, store } = await openStore();
    try {
      const before = store.getState().structure!;
      const live = { ...before, state_version: 2, undo_depth: 1, volumes: [{ ...before.volumes[0], node_ids: [1] }] };
      store.setState({ structure: tree === 2 ? live : { ...before, state_version: tree } });
      vi.mocked(client.inspectStructure).mockResolvedValue(live);
      expect(await store.getState().setPhysicalSplits(
        [{ title: 'Book', node_ids: [1, 2] }], { expectedStateVersion: preview },
      )).toBe(false);
      expect(client.setPhysicalSplits).not.toHaveBeenCalled();
      expect(store.getState().structure?.volumes[0].node_ids).toEqual([1]);
    } finally {
      handle.dispose();
    }
  });

  it.each(['reading', 'imposed'] as const)(
    'requires the new book of the selected chapter before exporting the %s PDF',
    async (kind) => {
      const { client, handle, store, triggerDownload } = await openStore();
      const state = store.getState;
      try {
        await state().selectNode(2);
        const before = state().structure!;
        const settings = state().volumeSettings!;
        const volumes = [1, 2].map((id) => ({
          ...before.volumes[0], volume_id: id, node_ids: [id], first_node: id, last_node: id,
          chapter_count: 1, node_count: 1,
        }));
        vi.mocked(client.setPhysicalSplits).mockResolvedValue(volumes);
        vi.mocked(client.getVolumeSettings).mockImplementation(async (volume_id) => ({
          ...settings, volume_id, state_version: 1,
        }));
        const inspect = vi.mocked(client.inspectStructure).mockResolvedValueOnce(before).mockRejectedValue(
          new QuireError('No chapter list', 'network_error'),
        );
        await state().splitVolumeAtNode(2);
        await state().requestExportPdf(kind);
        expect(client.compileBook).not.toHaveBeenCalled();
        expect(triggerDownload).not.toHaveBeenCalled();

        inspect.mockResolvedValue({ ...before, volumes, state_version: 1, undo_depth: 1 });
        await state().requestExportPdf(kind);
        expect(state().activeVolumeId).toBe(2);
        expect(triggerDownload).not.toHaveBeenCalled();
        await state().requestExportPdf(kind);
        await answerPrintCheck(state);
        expect(triggerDownload).toHaveBeenCalledTimes(1);
        expect(vi.mocked(client.compileBook).mock.calls.map(([id]) => id)).toEqual([2]);
        expect(client.setPhysicalSplits).toHaveBeenCalledTimes(1);
      } finally {
        handle.dispose();
      }
    },
  );

  it.each(['loadAllTreeNodes', 'loadMoreTreeNodes'] as const)(
    'keeps newer edits and already loaded chapters when %s returns late',
    async (load) => {
      const { client, handle, store } = await openStore();
      try {
        const full = store.getState().structure!;
        const partial = { ...full, tree: full.tree.slice(0, 1), tree_truncated: true };
        for (const newer of [false, true]) {
          store.setState({ structure: partial });
          vi.mocked(client.inspectStructure).mockResolvedValueOnce(partial);
          const request = store.getState()[load]();
          const live = newer ? { ...full, state_version: full.state_version + 1, undo_depth: 1 } : full;
          store.setState({ structure: live });
          await request;
          expect(store.getState().structure).toEqual(live);
        }
      } finally {
        handle.dispose();
      }
    },
  );

  it.each([false, true])(
    'recovers the partition before opening its editor and respects a newer modal (interrupted=%s)',
    async (interrupted) => {
      const { client, handle, store } = await openStore();
      const state = store.getState;
      try {
        const before = state().structure!;
        const inspect = vi.mocked(client.inspectStructure).mockRejectedValue(
          new QuireError('No chapter list', 'network_error'),
        );
        await state().setNodeExcluded(2, true);
        await state().openSplitEditor();
        expect(state().activeModal).toBeNull();

        inspect.mockResolvedValue({
          ...before, state_version: 1, undo_depth: 1, volumes: [{ ...before.volumes[0], node_ids: [1] }],
        });
        const queue = createReplyQueue(client);
        state().openSplitEditor(150);
        expect(state().activeModal).toBeNull();
        if (interrupted) state().setBookOptionsOpen(true);
        await queue.drain();
        expect(state().structure?.volumes[0].node_ids).toEqual([1]);
        expect(state().activeModal).toEqual(
          interrupted ? { kind: 'bookOptions' } : { kind: 'splitBooks', targetPages: 150 },
        );
      } finally {
        handle.dispose();
      }
    },
  );

  it.each(['unchanged', 'unavailable'])(
    'keeps a clean proof when the split preview fails and its source is %s',
    async (source) => {
      const { client, handle, store } = await openStore();
      const state = store.getState;
      try {
        await state().compileActiveVolume();
        const proof = state().compiledPdfBytes;
        expect(proof).not.toBeNull();
        if (source === 'unavailable') vi.mocked(client.inspectStructure).mockRejectedValue(new TypeError('offline'));
        await state().checkSplitSource(state().structure!.state_version);
        expect(state().hasUnsavedChanges).toBe(false);
        expect(state().compiledPdfBytes).toBe(proof);
      } finally {
        handle.dispose();
      }
    },
  );

  it('keeps both exclusions when the first chapter list arrives last', async () => {
    const { client, handle, store } = await openStore();
    try {
      const before = store.getState().structure!;
      const report = (version: number, ids: number[]) => ({
        ...before, state_version: version, undo_depth: version,
        volumes: [{ ...before.volumes[0], node_ids: ids }],
      });
      store.setState({ structure: report(0, [1, 2, 3]) });
      vi.mocked(client.inspectStructure)
        .mockResolvedValueOnce(report(1, [1, 3]))
        .mockResolvedValue(report(2, [1]));
      const queue = createReplyQueue(client);
      const first = store.getState().setNodeExcluded(2, true);
      await queue.step();
      expect(queue.nextDue()?.name).toBe('inspectStructure');
      queue.hold(queue.nextDue()!.index);
      const second = store.getState().setNodeExcluded(3, true);
      await queue.drain();
      await Promise.all([first, second]);
      expect(store.getState().structure?.volumes[0].node_ids).toEqual([1]);
      expect(store.getState().structure?.undo_depth).toBe(2);
    } finally {
      handle.dispose();
    }
  });
});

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
    vi.mocked(client.inspectStructure).mockResolvedValueOnce(store.getState().structure!);
    expect(await store.getState().splitVolumeAtNode(2)).toBe(true);
    const [specs, options] = vi.mocked(client.setPhysicalSplits).mock.calls[0];
    expect(options?.subtitlePattern).toBe(pattern);
    expect(specs.map((s) => s.node_ids)).toEqual([[1], [2], [3, 4]]);
    expect(specs.map((s) => s.subtitle)).toEqual(['Book 2', undefined, undefined]);

    store.setState({ structure: {
      ...structure,
      volumes,
      boilerplate_candidates: [{ node_id: 3, title: 'Front', reason: 'copyright', kind: 'front_matter', word_count: 10, skip_in_bulk_exclusion: false }],
    } });
    vi.mocked(client.inspectStructure).mockResolvedValueOnce(store.getState().structure!);
    await store.getState().excludeBoilerplate();
    const [cleaned, exclusion] = vi.mocked(client.setPhysicalSplits).mock.calls[1];
    expect(exclusion?.subtitlePattern).toBe(pattern);
    expect(cleaned.map((s) => s.node_ids)).toEqual([[1, 2], [4]]);
    expect(cleaned.map((s) => s.subtitle)).toEqual(['Book 2', undefined]);
    handle.dispose();
  });

  it('keeps every title page put back in its book when all boilerplate is left out in one go', async () => {
    // Nodes 1 to 3 are title pages from the source, 4 and 5 other boilerplate, 6 the story. Put
    // back any of them: the bulk action takes only the other boilerplate, and its count agrees.
    const titlePages = [1, 2, 3];
    const candidates = [1, 2, 3, 4, 5].map((node_id) => ({
      node_id, title: titlePages.includes(node_id) ? 'Title Page' : 'Copyright', reason: 'left out',
      kind: 'front_matter' as const, word_count: 3, skip_in_bulk_exclusion: titlePages.includes(node_id),
    }));
    for (let mask = 0; mask < 32; mask += 1) {
      const { client, handle, store } = await openStore();
      try {
        const putBack = [1, 2, 3, 4, 5].filter((id) => mask & (1 << (id - 1)));
        const structure = store.getState().structure!;
        const volumes = [{ ...structure.volumes[0], node_ids: [...putBack, 6] }];
        store.setState({ structure: { ...structure, volumes, boilerplate_candidates: candidates } });
        vi.mocked(client.inspectStructure).mockResolvedValue(store.getState().structure!);
        await store.getState().excludeBoilerplate();
        const calls = vi.mocked(client.setPhysicalSplits).mock.calls;
        const kept = calls.length ? calls[0][0].flatMap((spec) => spec.node_ids) : volumes[0].node_ids;
        expect(kept, `put back ${putBack}`).toEqual([...putBack.filter((id) => titlePages.includes(id)), 6]);
        expect(bulkBoilerplateIds(candidates)).toEqual(new Set([4, 5]));
      } finally {
        handle.dispose();
      }
    }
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

    expect(await store.getState().splitChaptersAt([{ node_id: 1, block_index: 2, keep_block: false }])).toBe(true);
    expect(client.splitAt).toHaveBeenCalledWith([{ node_id: 1, block_index: 2, keep_block: false }], undefined);
    expect(store.getState().selectedNodeId).toBe(99);
    expect(store.getState().activeChapter?.node_id).toBe(99);
    expect(store.getState().lastToast).toBe('Split off "Second Half" as a new chapter');
    handle.dispose();
  });

  it('refuses both boundary changes on a pre-typeset PDF without calling the engine', async () => {
    const { client, handle, store } = await openStore(undefined, 'scan.pdf');
    expect(store.getState().capabilities.can_typeset).toBe(false);

    expect(await store.getState().mergeNodeWithPrevious(2)).toBe(false);
    expect(await store.getState().splitChaptersAt([{ node_id: 1, block_index: 0, keep_block: false }])).toBe(false);
    expect(client.mergeLiteraryWithPrevious).not.toHaveBeenCalled();
    expect(client.splitAt).not.toHaveBeenCalled();
    handle.dispose();
  });

  it('refuses while a text draft is open, so no draft points at a moved block', async () => {
    const { client, handle, store } = await openStore();
    store.getState().setTextDraft('2:0', 'Unsaved edit');

    expect(await store.getState().mergeNodeWithPrevious(2)).toBe(false);
    expect(await store.getState().splitChaptersAt([{ node_id: 1, block_index: 2, keep_block: false }])).toBe(false);
    expect(client.mergeLiteraryWithPrevious).not.toHaveBeenCalled();
    expect(client.splitAt).not.toHaveBeenCalled();
    expect(store.getState().textDrafts).toEqual({ '2:0': expect.anything() });
    expect(store.getState().lastToast).toBe(
      'Apply or discard text drafts before changing chapter boundaries',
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
    store.getState().setProofingTool('find');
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
    expect(await store.getState().splitChaptersAt([{ node_id: 1, block_index: 2, keep_block: false }])).toBe(true);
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
