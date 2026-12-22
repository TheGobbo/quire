import { readFileSync } from 'node:fs';
import { beforeAll, describe, expect, it, onTestFinished, vi } from 'vitest';
import type { CoreCommand } from '@/client/generated/core';
import { initSync, WasmQuireSession } from '@/wasm-pkg/quire_wasm.js';
import {
  parseErrorDetail,
  QuireError,
  type ChapterView,
  type EditBlockResult,
  type QuireClient,
  type StructureReport,
} from '@/client/types';
import { createStudioStore } from './createStudioStore';
import { extendChapter } from './chapterWindow';
import { createMockClient, createReplyQueue, createShelfClient, makeChapter, makeEpubReport, makeFile } from './testHarness';
import { draftLostTarget } from './textWrites';
import type { StudioStore } from './types';

async function open(client: QuireClient, file = makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04])) {
  const handle = createStudioStore({
    createClient: async () => client, localStorage: null, sessionStorage: null,
  });
  const state = handle.store.getState;
  await state().connectClient();
  await state().importManuscript(file);
  return { state, ...handle };
}

describe('text writes and chapter refreshes', () => {
  const repairs = [
    ['splitParagraph', (s) => s.splitParagraph(1, 0, 3, 0)],
    ['joinParagraph', (s) => s.joinParagraph(1, 1, 0)],
    ['moveFigure', (s) => s.moveFigure(1, 1, 'up', 0)],
  ] as const satisfies ReadonlyArray<[keyof QuireClient, (s: StudioStore) => Promise<boolean>]>;

  it.each(repairs)('blocks %s during a draft or another repair and respects later navigation',
    async (method, repair) => {
      const client = createMockClient();
      const { state, dispose } = await open(client);
      try {
        state().setTextDraft('2:0', 'A draft in another chapter');
        expect(await repair(state())).toBe(false);
        expect(client[method]).not.toHaveBeenCalled();
        state().setTextDraft('2:0', null);
        const queue = createReplyQueue(client);
        const pending = repair(state());
        await queue.settle();
        expect(state().structuralBusy).toBe(true);
        expect(await repair(state())).toBe(false);
        const navigation = state().selectNode(2);
        await queue.drain();
        await navigation;
        expect(await pending).toBe(true);
        expect(queue.calls.filter((call) => call.name === method)).toHaveLength(1);
        expect(state().selectedNodeId).toBe(2);
        expect(state().focusedBlock).toBeNull();
      } finally {
        dispose();
      }
    });

  it.each(repairs)('refuses %s at an older text revision and refreshes the chapter', async (method, repair) => {
    const latest = makeEpubReport({ state_version: 3, review_version: 2 });
    const client = createMockClient({
      inspectStructure: async () => latest,
      readChapter: async () => ({ ...makeChapter(1), state_version: 3 }),
    });
    const { state, store, dispose } = await open(client);
    try {
      store.setState({ structure: latest, activeChapter: { ...makeChapter(1), state_version: 0 } });
      expect(await repair(state())).toBe(false);
      expect(client[method]).not.toHaveBeenCalled();
      expect(state().activeChapter?.state_version).toBe(3);
    } finally {
      dispose();
    }
  });

  const bookWrites = [
    ...repairs,
    ['replaceText', (s) => s.replaceText({
      find: 'First', replace: 'Updated', dryRun: false, caseSensitive: false, includeTitles: false,
    })],
    ['applySmartTypography', (s) => s.applySmartTypography({ dryRun: false })],
    ['appendManuscript', (s) => s.appendManuscript(makeFile('append.md', '# New chapter'))],
    ['applyReplaceManuscript', (s) => s.applyReplaceManuscript({
      stage_id: 'next', expected_state_version: 0, source_digest: 'a'.repeat(64),
    })],
  ] as const satisfies ReadonlyArray<[keyof QuireClient, (s: StudioStore) => Promise<unknown>]>;

  for (const committed of [false, true]) {
    it.each(bookWrites)(`reconciles a lost %s reply when the book ${committed ? 'changed' : 'stayed intact'}`,
      async (method, change) => {
        let version = 0;
        const client = createShelfClient({
          readChapter: async () => ({ ...makeChapter(1), state_version: version }),
          inspectStructure: async () => makeEpubReport({ state_version: version, undo_depth: version }),
        });
        const { state, dispose } = await open(client);
        try {
          await state().compileActiveVolume();
          const pdf = state().compiledPdfBytes;
          expect(pdf).not.toBeNull();
          state().patchEditTool({ skippedKeys: ['1:0:1'], currentOccurrenceKey: '1:0:0' });
          vi.mocked(client[method]).mockImplementationOnce(async () => {
            if (committed) version++;
            throw new QuireError('Lost reply', 'request_timeout');
          });
          await change(state());
          expect(client[method]).toHaveBeenCalledOnce();
          expect(state().compiledPdfBytes).toBe(committed ? null : pdf);
          expect(state().editTool.skippedKeys).toEqual(committed ? [] : ['1:0:1']);
          expect(state().editTool.skipsResetChapter).toBe(committed ? 'Chapter 1' : null);
          expect(state().editTool.currentOccurrenceKey).toBe(committed ? null : '1:0:0');
          expect(state().hasUnsavedChanges).toBe(committed);
          expect(state().activeChapter?.state_version).toBe(version);
          expect(state().structure?.undo_depth).toBe(version);
          expect(state().lastError).toBe('Lost reply');
          expect(state().lastToast).toContain('Check the book');
        } finally {
          dispose();
        }
      });
  }

  it('keeps the unconfirmed write warning after an identical preview failure', async () => {
    const client = createShelfClient();
    const { state, dispose } = await open(client);
    try {
      vi.mocked(client.applySmartTypography).mockRejectedValue(new QuireError('Truncated', 'invalid_response'));
      await state().applySmartTypography({ dryRun: true });
      expect(state().lastToast).toContain("Couldn't read the reply");
      await state().applySmartTypography({ dryRun: false });
      expect(state().lastToast).toContain('Check the book');
      expect(vi.mocked(client.applySmartTypography).mock.calls.map(([opts]) => opts.dryRun))
        .toEqual([true, true, false]);
    } finally {
      dispose();
    }
  });

  for (const method of ['replaceText', 'applySmartTypography'] as const) {
    it.each(['layout', 'text then layout', 'text during refresh'] as const)(
      `${method} keeps only valid review targets after a peer changes %s`,
      async (change) => {
        const layoutOnly = change === 'layout';
        const client = createShelfClient({
          inspectStructure: async (_offset, limit) => {
            const concurrent = change === 'text during refresh' && limit !== 0;
            return makeEpubReport({
              state_version: concurrent ? 4 : 3,
              review_version: concurrent ? 4 : change === 'text then layout' ? 1 : 0,
              undo_depth: 3,
            });
          },
        });
        const { state, dispose } = await open(client);
        try {
          const skipped = ['1:0:1', '2:0:0'];
          state().patchEditTool({ skippedKeys: skipped, currentOccurrenceKey: '1:0:0' });
          vi.mocked(client[method]).mockResolvedValueOnce({
            dry_run: true, state_version: 3, samples: [], samples_total: 1, by_node: [],
            affected_nodes: [1], matches: 1, replacements: 1, substitutions: 1, by_rule: {},
            blocks_modified: 1, titles_modified: 0,
          });
          await state()[method]({ dryRun: true, find: '...', replace: '!', caseSensitive: true, includeTitles: false });
          expect(client[method]).toHaveBeenCalledOnce();
          expect(state().editTool.skippedKeys).toEqual(layoutOnly ? skipped : []);
          expect(state().editTool.currentOccurrenceKey).toBe(layoutOnly ? '1:0:0' : null);
          expect(state().hasUnsavedChanges).toBe(true);
        } finally {
          dispose();
        }
      },
    );

    it(`retries a lost ${method} preview once without issuing a write`, async () => {
      const client = createShelfClient();
      const { state, dispose } = await open(client);
      try {
        vi.mocked(client[method]).mockRejectedValueOnce(new SyntaxError('Truncated'));
        const options = { dryRun: true, find: '...', replace: '!', caseSensitive: true, includeTitles: false };
        expect(await state()[method](options)).not.toBeNull();
        expect(vi.mocked(client[method]).mock.calls).toEqual([[options], [options]]);
        expect(state().hasUnsavedChanges).toBe(false);
      } finally {
        dispose();
      }
    });

    it.each(['apply', 'lost read', 'peer write', 'peer rescan'])(
      `${method} discards shifted ordinal selections after %s`,
      async (outcome) => {
        const peer = outcome.startsWith('peer');
        const dryRun = outcome === 'peer rescan';
        const client = createShelfClient({
          inspectStructure: async () => makeEpubReport({ state_version: 1, undo_depth: 1 }),
        });
        const { state, dispose } = await open(client);
        try {
          const submitted = ['1:0:1', '2:0:0'];
          state().patchEditTool({ skippedKeys: submitted, currentOccurrenceKey: '1:0:0' });
          const report = {
            dry_run: dryRun, state_version: 1, samples: [], samples_total: 1,
            by_node: [{ node_id: 1, title: 'Chapter 1', count: 1, blocks: 1, substitutions: 1, is_container: false }],
            affected_nodes: [1], matches: 1, replacements: 1, substitutions: 1, by_rule: {},
            blocks_modified: 1, titles_modified: 0,
          };
          if (outcome === 'peer write') {
            vi.mocked(client[method]).mockRejectedValueOnce(new QuireError('Stale', 'stale_preview'));
          } else {
            vi.mocked(client[method]).mockResolvedValueOnce(report);
          }
          if (outcome === 'lost read') {
            vi.mocked(client.getVolumeSettings).mockRejectedValueOnce(new SyntaxError('Truncated'));
          }
          const opts = { dryRun, only: [{ node_id: 1, block_index: 0, ordinal: 0 }] };
          await state()[method]({ ...opts, find: '...', replace: '!', caseSensitive: true, includeTitles: false });
          expect(client[method]).toHaveBeenCalledOnce();
          expect(state().structure?.state_version).toBe(1);
          expect(state().editTool.currentOccurrenceKey).toBeNull();
          expect(state().editTool.skippedKeys).toEqual(peer ? [] : ['2:0:0']);
          expect(state().editTool.skipsResetChapter).toBe(peer ? 'Manuscript' : 'Chapter 1');
        } finally {
          dispose();
        }
      },
    );
  }

  it('keeps the latest window during a delayed save, with access to every hidden draft', async () => {
    const total = 5000;
    let saved = false;
    let release!: () => void;
    const response = new Promise<void>((resolve) => { release = resolve; });
    let arrived!: () => void;
    const started = new Promise<void>((resolve) => { arrived = resolve; });
    const client = createMockClient({
      readChapter: async (node, start = 0, count = 80) => {
        if (node !== 1) return makeChapter(node);
        const length = Math.min(count, Math.max(0, total - start));
        const chapter = {
          ...makeChapter(node), total_blocks: total, state_version: saved ? 2 : 1,
          blocks: Array.from({ length }, (_, i) => ({
            index: start + i, kind: 'paragraph', text: saved && start + i === 5 ? 'Saved' : `Block ${start + i}`,
          })),
        };
        if (saved && start === 0) {
          arrived();
          await response;
        }
        return chapter;
      },
      editBlock: async () => {
        saved = true;
        return { changed: true, state_version: 2 };
      },
    });
    const { state, dispose } = await open(client);
    try {
      state().switchCanvasView('edit');
      state().setTextSelection({ nodeId: 1, indices: [6, 8] });
      state().setTextDraft('1:3', 'Opening draft');
      state().setTextDraft('1:5', 'Saved');
      const write = state().editBlock(1, 5, 'Saved');
      await started;
      await state().jumpToBlock(1, 4700);
      expect(state().textSelection).toBeNull();
      expect(state().focusedBlock?.reviewDraft).toBeFalsy();
      release();
      expect((await write)?.changed).toBe(true);
      expect(state().activeChapter?.blocks.some((b) => b.index === 4700)).toBe(true);
      state().setTextDraft('1:5', null);
      state().setTextDraft('1:4700', 'Later draft');
      await state().jumpToTextDraft();
      expect(state().focusedBlock).toMatchObject({ blockIndex: 3, reviewDraft: true });
      expect(state().activeChapter?.blocks[5].text).toBe('Saved');
      await state().jumpToTextDraft();
      expect(state().focusedBlock).toMatchObject({ blockIndex: 4700, reviewDraft: true });
      expect(state().textDrafts['1:4700'].value).toBe('Later draft');
      await state().selectNode(2);
      await state().selectNode(1);
      expect(state().activeChapter?.blocks.some((b) => b.index === 4700)).toBe(true);
    } finally {
      release();
      dispose();
    }
  });

  it('restarts a paged read once instead of mixing blocks from different revisions', async () => {
    const first = makeChapter(1);
    const current = makeChapter(1);
    current.blocks[0].text = 'New opening';
    const client = createMockClient({
      readChapter: async (_, offset = 0) => ({
        ...current, state_version: 3, blocks: current.blocks.slice(offset),
      }),
    });
    const loaded = { ...first, state_version: 2, blocks: first.blocks.slice(0, 1) };
    const result = await extendChapter(client, loaded, false);
    expect(result.blocks).toEqual(current.blocks);
    expect(result.state_version).toBe(3);
  });

  it('keeps a recoverable draft when a peer deletes another block during a deletion', async () => {
    const chapter = makeChapter(1);
    chapter.blocks.push({ index: 2, kind: 'paragraph', text: 'Last' });
    chapter.total_blocks++;
    const client = createMockClient({
      readChapter: async () => ({ ...structuredClone(chapter), state_version: 3 }),
      deleteBlock: async () => {
        chapter.blocks = [{ ...chapter.blocks[2], index: 0 }];
        chapter.total_blocks = 1;
      },
    });
    const { state, dispose } = await open(client);
    try {
      await state().jumpToBlock(1, 0);
      state().setTextDraft('1:2', 'Preserve this');
      expect(await state().deleteBlock(1, 0)).toBe(true);
      expect(state().focusedBlock).toBeNull();
      const draft = state().textDrafts['1:1'];
      expect(draft?.value).toBe('Preserve this');
      expect(draftLostTarget(draft, state().activeChapter!, 1)).toBe(true);
      expect(await state().editBlock(1, 1, draft.value)).toBeNull();
      expect(client.editBlock).not.toHaveBeenCalled();
      state().setTextDraft('1:1', null);
      expect(state().textDrafts).toEqual({});
    } finally {
      dispose();
    }
  });

  describe('paragraph corrections across a Save', () => {
    const outcomes = ['accepted', 'refused', 'timeout before commit', 'timeout after commit'] as const;
    beforeAll(() => {
      initSync({ module: readFileSync('src/wasm-pkg/quire_wasm_bg.wasm') });
    });

    // Only timeouts are injected. The engine decides whether to accept the text.
    async function openParagraphs(outcome?: (typeof outcomes)[number]) {
      const engine = new WasmQuireSession();
      const restored = new WasmQuireSession();
      onTestFinished(() => {
        engine.free();
        restored.free();
      });
      const run = <T>(cmd: CoreCommand, session = engine): T => {
        try {
          return JSON.parse(session.execute_command(JSON.stringify(cmd)));
        } catch (error) {
          const { structured } = error as { structured?: { code: string; message: string } };
          if (!structured) throw error;
          throw new QuireError(structured.message, structured.code, parseErrorDetail(structured));
        }
      };
      const read = (session: WasmQuireSession, node_id = 1, offset = 0, limit = 80) =>
        run<ChapterView>({ read_chapter: { node_id, offset, limit, format: 'markup' } }, session);
      const versions: Array<number | undefined> = [];
      const lost = new QuireError('Lost reply', 'request_timeout');
      const client = createMockClient({
        importManuscript: async (name, bytes) => JSON.parse(engine.import_source_named(name, bytes)),
        readChapter: async (id, offset, limit) => read(engine, id, offset, limit),
        inspectStructure: async (tree_offset = 0, tree_limit = 200) =>
          run<StructureReport>({ inspect_structure: { tree_offset, tree_limit } }),
        editBlock: async (node_id, block_index, patch) => {
          if (typeof patch === 'string') throw new Error('Missing version');
          versions.push(patch.expectedStateVersion);
          if (versions.length === 1 && outcome === 'timeout before commit') throw lost;
          const result = run<EditBlockResult>({ edit_text: { edit_block: {
            node_id, block_index, new_text: patch.newText, format: patch.format,
            expected_state_version: patch.expectedStateVersion,
          } } });
          if (versions.length === 1 && outcome === 'timeout after commit') throw lost;
          return result;
        },
      });
      const { state, dispose } = await open(client, makeFile('book.md', '# One\n\nSeed\n\nSibling'));
      onTestFinished(dispose);
      const expectText = (first: string) => {
        restored.load_project_archive(engine.export_project_archive());
        expect(read(restored).blocks.map((b) => b.text)).toEqual([first, 'Sibling']);
        expect(state().activeChapter?.blocks.map((b) => b.text)).toEqual([first, 'Sibling']);
      };
      const save = () => {
        const { value, format } = state().textDrafts['1:0'];
        return state().editBlock(1, 0, { newText: value, format });
      };
      return { state, queue: createReplyQueue(client), save, expectText, versions, engine };
    }

    for (const [format, value] of [['markup', '<b>Open'], ['plain', 'Two\nlines']] as const) {
      it.each([
        ['same paragraph', 'kept'],
        ['sibling', 'kept'], ['sibling', 'corrected'], ['sibling', 'discarded'], ['sibling', 'recreated'],
      ])(`a queued ${format} refusal belongs only to the submitted draft (after %s, draft %s)`,
        async (previous, change) => {
          const { state, queue, save, expectText, versions } = await openParagraphs();
          const same = previous === 'same paragraph';
          if (same) state().setTextDraft('1:0', 'Submitted');
          const earlier = same ? save() : state().editBlock(1, 1, 'Sibling');
          state().setTextDraft('1:0', { value, format });
          const refused = save();
          if (change === 'discarded' || change === 'recreated') state().setTextDraft('1:0', null);
          if (change === 'recreated') state().setTextDraft('1:0', { value, format });
          if (change === 'corrected') state().setTextDraft('1:0', { value: 'Corrected', format });
          const latest = state().textDrafts['1:0']?.value;
          await queue.drain();
          expect((await earlier)?.changed).toBe(same);
          expect(await refused).toBeNull();
          expect(versions).toHaveLength(2);
          expect(Boolean(state().textBlockErrors['1:0'])).toBe(change === 'kept');
          expect(state().textDrafts['1:0']?.value).toBe(latest);
          expect(state().hasUnsavedChanges).toBe(change !== 'discarded');
          expectText(same ? 'Submitted' : 'Seed');
        },
      );
    }

    for (const order of ['during', 'after']) {
      it.each(outcomes)(`saves a correction typed ${order} the first Save (%s)`, async (outcome) => {
        const { state, queue, save, expectText, versions, engine } = await openParagraphs(outcome);
        const format = outcome === 'refused' ? 'markup' : 'plain';
        const draft = (value: string) => state().setTextDraft('1:0', { value, format });
        const initial = Number(engine.state_version());
        draft(outcome === 'refused' ? '<b>Open' : 'Submitted');
        const first = save();
        while (queue.nextDue()?.name !== 'editBlock') expect(await queue.step()).toBe(true);
        if (order === 'during') {
          if (outcome === 'accepted') {
            await queue.step();
            expect(queue.nextDue()?.name).toBe('readChapter');
            expect(state().savingText['1:0']?.value).toBe('Submitted');
            expect(state().activeChapter?.blocks[0].text).toBe('Seed');
          }
          draft('Corrected');
        }
        await queue.drain();
        const result = await first;
        if (outcome === 'accepted') expect(result?.changed).toBe(true);
        else expect(result).toBeNull();
        expect(state().lastError).toBe(outcome.startsWith('timeout') ? 'Lost reply' : null);
        expect(Boolean(state().textBlockErrors['1:0'])).toBe(outcome === 'refused' && order === 'after');
        expect(state().savingText).toEqual({});
        expect(state().structure?.state_version).toBe(Number(engine.state_version()));
        expect(versions).toEqual([initial]);
        expectText(outcome === 'accepted' || outcome === 'timeout after commit' ? 'Submitted' : 'Seed');

        const latest = Number(engine.state_version());
        if (order === 'after') {
          // TextEditView clears an acknowledged draft before the next edit.
          if (result) state().setTextDraft('1:0', null);
          draft('Corrected');
        }
        if (outcome === 'timeout after commit') {
          const conflict = save();
          await queue.drain();
          expect(await conflict).toBeNull();
          expect(state().textBlockErrors['1:0']).toBeTruthy();
          expect(versions).toEqual([initial]);
        }
        const retry = save();
        await queue.drain();
        expect((await retry)?.changed).toBe(true);
        expect(versions).toEqual([initial, latest]);
        expectText('Corrected');
        expect(state().textBlockErrors).toEqual({});
      });
    }
  });

  it.each(['rejected', 'committed', 'changed by a peer'])(
    'keeps the draft and reconciles the book after a lost reply when the write was %s',
    async (outcome) => {
      const chapter = makeChapter(1);
      let version = 0;
      const client = createShelfClient({
        readChapter: async () => ({ ...structuredClone(chapter), state_version: version }),
        inspectStructure: async () => makeEpubReport({ state_version: version }),
      });
      const { state, dispose } = await open(client);
      try {
        await state().compileActiveVolume();
        const pdf = state().compiledPdfBytes;
        expect(pdf).not.toBeNull();
        vi.mocked(client.editBlock).mockImplementationOnce(async () => {
          if (outcome !== 'rejected') {
            version++;
            chapter.blocks[0].text = outcome === 'committed' ? 'Submitted' : 'Changed elsewhere';
          }
          throw new QuireError('Lost reply', 'network_error');
        });
        state().setTextDraft('1:0', 'Submitted');
        const first = state().editBlock(1, 0, 'Submitted');
        state().setTextDraft('1:0', 'Queued');
        const second = state().editBlock(1, 0, 'Queued');
        expect(await Promise.all([first, second])).toEqual([null, null]);
        expect(client.editBlock).toHaveBeenCalledTimes(1);
        expect(state().activeChapter?.blocks).toEqual(chapter.blocks);
        expect(state().structure?.state_version).toBe(version);
        expect(state().compiledPdfBytes).toEqual(outcome === 'rejected' ? pdf : null);
        expect(state().textDrafts['1:0']?.value).toBe('Queued');
        if (outcome === 'changed by a peer') {
          expect(await state().editBlock(1, 0, 'Queued')).toBeNull();
          expect(state().textBlockErrors['1:0']).toBeTruthy();
          expect(client.editBlock).toHaveBeenCalledTimes(1);
        }
        state().setTextDraft('1:0', null);
        expect(state().hasUnsavedChanges).toBe(outcome !== 'rejected');
      } finally {
        dispose();
      }
    },
  );

  it.each(['deleteBlock', 'deleteBlocks'] as const)(
    'never shifts a draft onto its neighbor after an unconfirmed %s',
    async (method) => {
      const chapter = makeChapter(1);
      const repeated = { ...chapter.blocks[0], index: 1 };
      chapter.blocks = [chapter.blocks[0], repeated, { ...repeated, index: 2 }];
      chapter.total_blocks = 3;
      let version = 0;
      const client = createMockClient({
        readChapter: async () => ({ ...structuredClone(chapter), state_version: version }),
        inspectStructure: async () => makeEpubReport({ state_version: version }),
      });
      const { state, dispose } = await open(client);
      try {
        state().setTextDraft('1:1', 'Still editing');
        vi.mocked(client[method]).mockImplementationOnce(async () => {
          version++;
          chapter.blocks.pop();
          chapter.total_blocks--;
          throw new QuireError('Timeout', 'request_timeout');
        });
        const removed = method === 'deleteBlock'
          ? await state().deleteBlock(1, 0)
          : await state().deleteBlocks(1, [0]);
        expect(removed).toBe(false);
        const draft = state().textDrafts['1:1'];
        expect(draft?.value).toBe('Still editing');
        expect(draftLostTarget(draft, state().activeChapter!, 1)).toBe(true);
        expect(await state().editBlock(1, 1, draft.value)).toBeNull();
        expect(client.editBlock).not.toHaveBeenCalled();
      } finally {
        dispose();
      }
    },
  );

  it.each(['undo', 'redo'] as const)('refreshes text and history after a lost %s reply', async (method) => {
    const chapter = makeChapter(1);
    let version = 0;
    const client = createShelfClient({
      readChapter: async () => ({ ...structuredClone(chapter), state_version: version }),
      inspectStructure: async () => makeEpubReport({ state_version: version }),
    });
    const { state, dispose } = await open(client);
    try {
      vi.mocked(client[method]).mockImplementationOnce(async () => {
        chapter.blocks[0].text = 'After history';
        version++;
        throw new SyntaxError('Truncated reply');
      });
      await state()[method]();
      expect(client[method]).toHaveBeenCalledTimes(1);
      expect(state().activeChapter?.blocks).toEqual(chapter.blocks);
      expect(state().structure?.state_version).toBe(version);
      expect(state().hasUnsavedChanges).toBe(true);
    } finally {
      dispose();
    }
  });

  it('never adopts an intervening edit as the baseline for a queued Save', async () => {
    const chapter = makeChapter(1);
    let version = 1;
    const client = createMockClient({
      readChapter: async () => ({ ...structuredClone(chapter), state_version: version }),
      editBlock: vi.fn(async () => {
        // Studio's write succeeds at version 2 but the next read already sees a peer's text.
        chapter.blocks[0].text = 'Changed elsewhere';
        version = 3;
        return { changed: true, state_version: 2 };
      }),
    });
    const { state, dispose } = await open(client);
    try {
      state().setTextDraft('1:0', 'Submitted');
      const first = state().editBlock(1, 0, 'Submitted');
      state().setTextDraft('1:0', 'Queued');
      const next = state().editBlock(1, 0, 'Queued');
      expect(await Promise.all([first, next])).toEqual([null, null]);
      expect(client.editBlock).toHaveBeenCalledTimes(1);
      expect(state().textDrafts['1:0']?.value).toBe('Queued');
      expect(state().textBlockErrors['1:0']).toBeTruthy();
    } finally {
      dispose();
    }
  });

  it.each([0, 1])('preserves submission order when the next edit targets block %i', async (index) => {
    const chapter = makeChapter(1);
    let version = 5;
    const client = createMockClient({
      readChapter: async () => ({ ...structuredClone(chapter), state_version: version }),
      editBlock: async (_, i, opts) => {
        if (typeof opts === 'string' || opts.expectedStateVersion !== version) {
          throw new QuireError('Unexpected version', 'stale_preview');
        }
        chapter.blocks[i].text = opts.newText!;
        version++;
        return { changed: true };
      },
    });
    const { state, dispose } = await open(client);
    try {
      const queue = createReplyQueue(client);
      const submit = (i: number, value: string) => {
        state().setTextDraft(`1:${i}`, value);
        return state().editBlock(1, i, value);
      };
      const first = submit(0, 'First save');
      expect(queue.nextDue()?.name).toBe('readChapter');
      queue.hold(queue.nextDue()!.index);
      const second = submit(index, 'Second save');
      await queue.drain();
      for (const edit of [first, second]) expect(await edit).toEqual({ changed: true });
      expect(chapter.blocks[index].text).toBe('Second save');
      expect(state().activeChapter?.blocks).toEqual(chapter.blocks);
      expect(state().savingText).toEqual({});
      expect(state().textRewrite).toBeNull();
    } finally {
      dispose();
    }
  });

  it('requires a fresh decision after a conflict, even with another Save already waiting', async () => {
    const latest = makeChapter(1);
    const editBlock = vi.fn(async () => ({ changed: true }));
    const client = createMockClient({
      readChapter: async () => structuredClone(latest), editBlock,
    });
    const { state, dispose } = await open(client);
    try {
      const queue = createReplyQueue(client);
      latest.blocks[0].text = 'Outside change';
      state().setTextDraft('1:0', 'First attempt');
      const first = state().editBlock(1, 0, 'First attempt');
      state().setTextDraft('1:0', 'Second attempt');
      const next = state().editBlock(1, 0, 'Second attempt');
      await queue.drain();
      expect(await Promise.all([first, next])).toEqual([null, null]);
      expect(editBlock).not.toHaveBeenCalled();
      expect(state().textDrafts['1:0']?.value).toBe('Second attempt');
      expect(state().textBlockErrors['1:0']).toBeTruthy();
      const reviewed = state().editBlock(1, 0, 'Second attempt');
      await queue.drain();
      expect(await reviewed).toEqual({ changed: true });
      expect(editBlock).toHaveBeenCalledTimes(1);
    } finally {
      dispose();
    }
  });

  for (const mode of ['native', 'worker'] as const) {
    it.each([
      ['conflict check', 0, 'readChapter'],
      ['write', 1, 'editBlock'],
      ['refresh', 2, 'readChapter'],
    ] as const)('isolates pending drafts across a %s reply after a ' + mode + ' reset',
      async (_, steps, held) => {
        let reset!: (reason: string) => void;
        const listen = (fn: typeof reset) => { reset = fn; return () => {}; };
        const client = mode === 'native'
          ? createShelfClient({ onSessionLost: listen })
          : createMockClient({ onFatalReset: listen });
        const { state, dispose } = await open(client);
        try {
          const queue = createReplyQueue(client);
          const submitted = 'Submitted';
          const latest = 'Latest edit';
          const raw = { value: '<em>مسودة\n', format: 'markup' } as const;
          state().setTextDraft('1:0', submitted);
          const first = state().editBlock(1, 0, submitted);
          for (let step = 0; step < steps; step++) await queue.step();
          expect(queue.nextDue()?.name).toBe(held);
          queue.hold(queue.nextDue()!.index);
          state().setTextDraft('1:0', latest);
          state().setTextDraft('2:1', raw);
          const queued = state().editBlock(2, 1, { newText: raw.value, format: raw.format });
          const check = (event: string) => {
            const s = state();
            const drafts = [...Object.values(s.textDrafts), ...Object.values(s.savingText), ...s.detachedTextDrafts];
            expect(new Set(drafts.map((draft) => draft.value)), event).toEqual(new Set([submitted, latest, raw.value]));
          };
          check('queued');
          reset('Interrupted');
          check('reset');
          const detached = state().detachedTextDrafts;
          expect(detached).toHaveLength(3);
          expect(detached).toContainEqual(expect.objectContaining(raw));
          expect(detached.map((draft) => draft.value)).toEqual([latest, submitted, raw.value]);
          expect(new Set(detached.map((draft) => draft.id)).size).toBe(3);
          expect(state().savingText).toEqual({});
          expect(state().textDrafts).toEqual({});
          reset('Repeated failure');
          check('second reset');

          const opening = state().importManuscript(makeFile('other.md', '# Other'));
          await queue.settle();
          for (let n = 0; queue.nextDue() && n < 32; n++) await queue.step();
          expect(queue.nextDue()).toBeUndefined();
          expect(await opening).toBe(true);
          expect(state().textDrafts).toEqual({});
          check('new book with identical block keys');
          state().setTextDraft('1:0', 'Unrelated');
          await queue.drain();
          await Promise.all([first, queued]);
          expect(queue.calls.filter((call) => call.name === 'editBlock')).toHaveLength(steps ? 1 : 0);
          expect(state().textDrafts['1:0']?.value).toBe('Unrelated');
          expect(state().detachedTextDrafts).toEqual(detached);
          state().discardDetachedTextDraft(detached[0].id);
          expect(state().detachedTextDrafts).toEqual(detached.slice(1));
          expect(state().textDrafts['1:0']?.value).toBe('Unrelated');
        } finally {
          dispose();
        }
      });
  }

  it('keeps repeated book and chapter names separate when ordering recovered paragraphs', async () => {
    const book = makeEpubReport();
    for (const chapter of book.tree) chapter.title = 'Interlude';
    let reset!: (reason: string) => void;
    const client = createMockClient({
      importManuscript: async () => book,
      onFatalReset: (fn) => { reset = fn; return () => {}; },
    });
    const { state, dispose } = await open(client);
    try {
      const expected: string[] = [];
      for (const edition of ['first', 'next']) {
        if (edition === 'next') await state().importManuscript(makeFile('book.md', '# Interlude'));
        for (const key of ['2:1', '1:2', '2:2', '1:0', 'unknown', '2:0']) {
          state().setTextDraft(key, edition + key);
        }
        reset('Interrupted');
        for (const key of ['2:0', '2:1', '2:2', '1:0', '1:2', 'unknown']) expected.push(edition + key);
        expect(state().detachedTextDrafts.map((draft) => draft.value)).toEqual(expected);
      }
    } finally {
      dispose();
    }
  });

  it.each([false, true])('only detaches drafts on an unconfirmed replacement (lost reply: %s)', async (lost) => {
    const client = createShelfClient();
    const { state, dispose } = await open(client);
    try {
      state().setTextDraft('1:0', 'Outgoing');
      if (lost) vi.mocked(client.importManuscript).mockRejectedValueOnce(new SyntaxError('Lost reply'));
      await state().importManuscript(makeFile('incoming.md', '# Incoming'));
      expect(state().pendingReplace).not.toBeNull();
      await state().confirmPendingReplace('discard');
      expect(state().structure === null).toBe(lost);
      expect(state().textDrafts).toEqual({});
      expect(state().detachedTextDrafts.map((draft) => draft.value)).toEqual(lost ? ['Outgoing'] : []);
      expect(client.editBlock).not.toHaveBeenCalled();
    } finally {
      dispose();
    }
  });

  const changes: [string, (state: StudioStore) => Promise<unknown>][] = [
    ['undo', (s) => s.undo()],
    ['redo', (s) => s.redo()],
    ['split', (s) => s.splitChaptersAt([{ node_id: 1, block_index: 1, keep_block: false }])],
    ['merge', (s) => s.mergeNodeWithPrevious(2)],
    ['cleanup', (s) => s.applySmartTypography({ dryRun: false })],
    ['replace', (s) => s.replaceText({
      find: 'First', replace: 'Last', caseSensitive: false, dryRun: false, includeTitles: false,
    })],
  ];

  it.each(changes)('holds the editor across %s until block identities are stable', async (_, run) => {
    const client = createMockClient();
    const { state, dispose } = await open(client);
    try {
      const queue = createReplyQueue(client);
      const change = run(state());
      await queue.settle();
      expect(queue.nextDue()).toBeDefined();
      expect(state().textRewrite).toBe('all');
      state().setTextDraft('1:0', 'Wrong block');
      expect(state().textDrafts).toEqual({});
      expect(await state().editBlock(1, 0, 'Wrong block')).toBeNull();
      await queue.drain();
      await change;
      expect(state().textRewrite).toBeNull();
      state().setTextDraft('1:0', 'Current block');
      expect(state().textDrafts['1:0']?.value).toBe('Current block');
    } finally {
      dispose();
    }
  });
});
