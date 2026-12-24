import { proofingToolOf } from '@/state/store/helpers';
import { describe, expect, it, vi } from 'vitest';
import {
  QuireError,
  type ChapterBreakReport,
  type FindChapterBreaksArgs,
  type QuireClient,
  type SplitLiteraryResult,
  type SplitPoint,
} from '@/client/types';
import { createStudioStore } from './createStudioStore';
import {
  createMockClient,
  makeEpubReport,
  makeChapterBreak as candidate,
  makeChapterBreakReport as report,
  makeFile,
  makeSplitPlan as plan,
} from './testHarness';

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (err: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

const tick = async () => {
  for (let i = 0; i < 20; i += 1) await Promise.resolve();
};

async function openStore(overrides?: Partial<QuireClient>, filename = 'book.epub') {
  const client = createMockClient(overrides);
  const handle = createStudioStore({
    createClient: async () => client,
    localStorage: null,
    sessionStorage: null,
  });
  await handle.store.getState().connectClient();
  const isPdf = filename.endsWith('.pdf');
  const bytes = isPdf ? [0x25, 0x50, 0x44, 0x46] : [0x50, 0x4b, 0x03, 0x04];
  if (isPdf) await handle.store.getState().importPdf(makeFile(filename, bytes));
  else await handle.store.getState().importManuscript(makeFile(filename, bytes));
  return { client, handle, store: handle.store, state: handle.store.getState };
}

const THREE = [candidate(1, 0), candidate(1, 4), candidate(1, 9)];

describe('Split Chapters review', () => {
  it('opens on a manuscript with the default rule and the contract max length, and plans every available break', async () => {
    const found = report([...THREE, candidate(1, 12, { unavailable: 'empty_chapter' })]);
    const { client, handle, state } = await openStore({
      findChapterBreaks: vi.fn(async () => found),
      splitAt: vi.fn(async (points: SplitPoint[]) => plan(points)),
    });
    try {
      state().openSplitChapters();
      await tick();
      expect(proofingToolOf(state())).toBe('chapters');
      expect(state().canvasView).toBe('edit');
      const args = vi.mocked(client.findChapterBreaks).mock.calls[0][0];
      expect(args).toEqual({ rule: 'chapter_label', max_chars: 120, include_headings: true });
      expect(state().splitTool.maxChars).toBe(120);
      expect(state().splitTool.scanReport).toBe(found);
      expect(client.splitAt).toHaveBeenCalledWith(
        THREE.map((c) => ({ node_id: 1, block_index: c.block_index, keep_block: false })),
        0,
        true,
      );
      expect(state().splitTool.dryRunReport?.nodes_created).toBe(2);
    } finally {
      handle.dispose();
    }
  });

  it('stays closed on a pre-typeset PDF', async () => {
    const { client, handle, state } = await openStore(undefined, 'scan.pdf');
    try {
      state().openSplitChapters();
      state().setProofingTool('chapters');
      await tick();
      expect(proofingToolOf(state())).toBeNull();
      expect(client.findChapterBreaks).not.toHaveBeenCalled();
    } finally {
      handle.dispose();
    }
  });

  it('keeps the newest rule list when an older scan replies after it', async () => {
    const replies: Array<ReturnType<typeof deferred<ChapterBreakReport>>> = [];
    const { client, handle, state } = await openStore({
      findChapterBreaks: vi.fn(() => {
        const reply = deferred<ChapterBreakReport>();
        replies.push(reply);
        return reply.promise;
      }),
      splitAt: vi.fn(async (points: SplitPoint[]) => plan(points)),
    });
    try {
      state().openSplitChapters();
      state().setSplitRule('numeral');
      expect(replies).toHaveLength(2);
      expect(vi.mocked(client.findChapterBreaks).mock.calls[1][0].rule).toBe('numeral');
      const newer = report([candidate(1, 5)]);
      replies[1].resolve(newer);
      await tick();
      replies[0].resolve(report(THREE));
      await tick();
      expect(state().splitTool.scanReport).toBe(newer);
      expect(state().splitTool.scanPending).toBe(false);
      expect(state().splitTool.dryRunReport?.nodes_created).toBe(1);
    } finally {
      handle.dispose();
    }
  });

  it('keeps the newest plan when an older dry run replies after it', async () => {
    const dryRuns: Array<{ points: SplitPoint[]; reply: ReturnType<typeof deferred<SplitLiteraryResult>> }> = [];
    const { handle, state } = await openStore({
      findChapterBreaks: vi.fn(async () => report(THREE)),
      splitAt: vi.fn((points: SplitPoint[]) => {
        const reply = deferred<SplitLiteraryResult>();
        dryRuns.push({ points, reply });
        return reply.promise;
      }),
    });
    try {
      state().openSplitChapters();
      await tick();
      state().checkSplitCandidates(['1:4'], false);
      state().checkSplitCandidates(['1:9'], false);
      expect(dryRuns).toHaveLength(3);
      expect(dryRuns[2].points.map((p) => p.block_index)).toEqual([0]);
      dryRuns[2].reply.resolve(plan(dryRuns[2].points));
      await tick();
      dryRuns[1].reply.resolve(plan(dryRuns[1].points));
      dryRuns[0].reply.resolve(plan(dryRuns[0].points));
      await tick();
      expect(state().splitTool.dryRunReport?.nodes_created).toBe(0);
      expect(state().splitTool.dryRunReport?.nodes_retitled).toBe(1);
      expect(state().splitTool.dryRunPending).toBe(false);
    } finally {
      handle.dispose();
    }
  });

  it('drops a scan that replies after the book was closed', async () => {
    const reply = deferred<ChapterBreakReport>();
    const { handle, state } = await openStore({
      findChapterBreaks: vi.fn(() => reply.promise),
    });
    try {
      state().openSplitChapters();
      const gen = state().projectGen;
      await state().closeProject();
      expect(state().projectGen).toBe(gen + 1);
      reply.resolve(report(THREE));
      await tick();
      expect(state().splitTool.scanReport).toBeNull();
      expect(proofingToolOf(state())).toBeNull();
    } finally {
      handle.dispose();
    }
  });

  it('drops a split that replies after the book was closed, without a toast', async () => {
    const reply = deferred<SplitLiteraryResult>();
    const started = deferred<void>();
    const { client, handle, state } = await openStore({
      findChapterBreaks: vi.fn(async () => report(THREE)),
      splitAt: vi.fn((points: SplitPoint[], _version?: number, dryRun?: boolean) => {
        if (dryRun) return Promise.resolve(plan(points));
        started.resolve();
        return reply.promise;
      }),
    });
    try {
      state().openSplitChapters();
      await tick();
      vi.mocked(client.inspectStructure).mockClear();
      const toastsBefore = state().toasts.length;
      const pending = state().splitChaptersAt([{ node_id: 1, block_index: 4, keep_block: false }]);
      await started.promise;
      await state().closeProject();
      reply.resolve(plan([{ node_id: 1, block_index: 4 }]));
      expect(await pending).toBe(false);
      expect(client.inspectStructure).not.toHaveBeenCalled();
      expect(state().toasts.slice(toastsBefore).some((t) => t.tone === 'ok')).toBe(false);
    } finally {
      handle.dispose();
    }
  });

  it('keeps the checks of a refused split and shows only the refusal', async () => {
    const { handle, state } = await openStore({
      findChapterBreaks: vi.fn(async () => report(THREE)),
      splitAt: vi.fn(async (points: SplitPoint[], _version?: number, dryRun?: boolean) => {
        if (dryRun) return plan(points);
        throw new QuireError('split point 1 (node 1, block 4): the split would leave a chapter with no blocks', 'invalid_input');
      }),
    });
    try {
      state().openSplitChapters();
      await tick();
      state().checkSplitCandidates(['1:9'], false);
      await tick();
      const toastsBefore = state().toasts.length;
      const report = state().splitTool.scanReport!;
      expect(await state().splitChaptersAt([{ node_id: 1, block_index: 4, keep_block: false }], report.state_version)).toBe(false);
      await tick();
      expect(state().splitTool.excludedKeys).toEqual(['1:9']);
      const shown = state().toasts.slice(toastsBefore);
      expect(shown.map((t) => t.tone)).toEqual(['danger']);
      expect(proofingToolOf(state())).toBe('chapters');
    } finally {
      handle.dispose();
    }
  });

  it('plans every dry run at the version the scan read, which the core holds several points to', async () => {
    const { client, handle, state } = await openStore({
      findChapterBreaks: vi.fn(async () => report(THREE, 7)),
      splitAt: vi.fn(async (points: SplitPoint[]) => plan(points)),
    });
    try {
      state().openSplitChapters();
      await tick();
      state().checkSplitCandidates(['1:4', '1:9'], false);
      await tick();
      const dryRuns = vi.mocked(client.splitAt).mock.calls.filter(([, , dryRun]) => dryRun === true);
      expect(dryRuns.map(([points]) => points.length)).toEqual([3, 1]);
      expect(dryRuns.map(([, version]) => version)).toEqual([7, 7]);
    } finally {
      handle.dispose();
    }
  });

  it('sends the version the points were chosen at, and the open book version for several points by default', async () => {
    const { client, handle, state } = await openStore();
    try {
      const points: SplitPoint[] = [
        { node_id: 1, block_index: 1, keep_block: false },
        { node_id: 1, block_index: 2, keep_block: false },
      ];
      await state().splitChaptersAt(points, 7);
      expect(vi.mocked(client.splitAt).mock.calls.at(-1)?.[1]).toBe(7);
      await state().splitChaptersAt(points);
      expect(vi.mocked(client.splitAt).mock.calls.at(-1)?.[1]).toBe(state().structure?.state_version);
    } finally {
      handle.dispose();
    }
  });

  it.each([
    ['a renamed opening', [0], 'Renamed the chapter to "Chapter 0"'],
    ['one new chapter', [4], 'Split off "Chapter 4" as a new chapter'],
    ['several new chapters', [0, 4, 9], 'Split off 2 new chapters'],
  ])('names %s in its success toast and rescans the review', async (_name, blocks, toast) => {
    const { client, handle, state } = await openStore({
      findChapterBreaks: vi.fn(async (args: FindChapterBreaksArgs) => report(THREE, args.scope_node_ids ? 1 : 0)),
      splitAt: vi.fn(async (points: SplitPoint[]) => {
        const result = plan(points);
        return points.length === 1 && points[0].block_index === 0
          ? { ...result, chapters: [{ ...result.chapters[0], title: 'Chapter 0' }] }
          : result;
      }),
    });
    try {
      state().openSplitChapters();
      await tick();
      const scansBefore = vi.mocked(client.findChapterBreaks).mock.calls.length;
      const points = blocks.map((block_index) => ({ node_id: 1, block_index, keep_block: false }));
      expect(await state().splitChaptersAt(points, 0)).toBe(true);
      await tick();
      expect(state().lastToast).toBe(toast);
      expect(vi.mocked(client.findChapterBreaks).mock.calls.length).toBeGreaterThan(scansBefore);
    } finally {
      handle.dispose();
    }
  });

  it('asks for text before scanning an empty prefix or pattern, and clears the list of another rule', async () => {
    const { client, handle, state } = await openStore({
      findChapterBreaks: vi.fn(async () => report(THREE)),
      splitAt: vi.fn(async (points: SplitPoint[]) => plan(points)),
    });
    try {
      state().openSplitChapters();
      await tick();
      expect(state().splitTool.scanReport).not.toBeNull();
      vi.mocked(client.findChapterBreaks).mockClear();
      state().setSplitRule({ starts_with: { prefix: '' } });
      await tick();
      expect(client.findChapterBreaks).not.toHaveBeenCalled();
      expect(state().splitTool.scanReport).toBeNull();
      expect(state().splitTool.dryRunReport).toBeNull();
      state().setSplitRule({ starts_with: { prefix: 'Episode ' } });
      await tick();
      expect(vi.mocked(client.findChapterBreaks).mock.calls[0][0].rule).toEqual({ starts_with: { prefix: 'Episode ' } });
      expect(state().splitTool.rulesByKind.starts_with).toEqual({ starts_with: { prefix: 'Episode ' } });
    } finally {
      handle.dispose();
    }
  });

  it('shows a refused pattern in the review instead of a toast', async () => {
    const { handle, state } = await openStore({
      findChapterBreaks: vi.fn(async (args: FindChapterBreaksArgs) => {
        if (typeof args.rule !== 'string' && 'regex' in args.rule) {
          throw new QuireError('pattern is not a valid regular expression', 'invalid_input', {
            reason: 'invalid_pattern',
            causes: ['unclosed group'],
          });
        }
        return report(THREE);
      }),
      splitAt: vi.fn(async (points: SplitPoint[]) => plan(points)),
    });
    try {
      state().openSplitChapters();
      await tick();
      const toastsBefore = state().toasts.length;
      state().setSplitRule({ regex: { pattern: '(Chapter' } });
      await tick();
      expect(state().splitTool.scanError).toEqual({
        message: 'This pattern is not a valid regular expression (unclosed group).',
        pattern: true,
      });
      expect(state().splitTool.scanReport).toBeNull();
      expect(state().toasts.length).toBe(toastsBefore);
    } finally {
      handle.dispose();
    }
  });

  it('forgets the review when the tool closes, so it scans afresh on the next opening', async () => {
    const { client, handle, state } = await openStore({
      findChapterBreaks: vi.fn(async () => report(THREE)),
      splitAt: vi.fn(async (points: SplitPoint[]) => plan(points)),
    });
    try {
      state().openSplitChapters();
      await tick();
      state().checkSplitCandidates(['1:4'], false);
      state().setProofingTool(null);
      expect(state().splitTool.scanReport).toBeNull();
      expect(state().splitTool.excludedKeys).toEqual([]);
      state().openSplitChapters();
      await tick();
      expect(client.findChapterBreaks).toHaveBeenCalledTimes(2);
      expect(state().splitTool.scanReport).not.toBeNull();
    } finally {
      handle.dispose();
    }
  });
});

describe('Split Chapters import offer', () => {
  it.each([true, false])(
    'the import toast offers Split Chapters exactly when the core finds the book worth splitting (%s)',
    async (hint) => {
      const imported = makeEpubReport({ single_chapter_split_hint: hint });
      const { handle, state } = await openStore({
        importManuscript: vi.fn(async () => imported),
        inspectStructure: vi.fn(async () => imported),
      });
      try {
        const toast = state().toasts.at(-1)!;
        expect(toast.tone).toBe('ok');
        expect(toast.action?.label).toBe(hint ? 'Split Chapters' : undefined);
        toast.action?.onClick();
        await tick();
        expect(proofingToolOf(state())).toBe(hint ? 'chapters' : null);
      } finally {
        handle.dispose();
      }
    },
  );
});
