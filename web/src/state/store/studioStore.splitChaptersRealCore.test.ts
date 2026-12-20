import { afterEach, beforeAll, describe, expect, it } from 'vitest';
import { createStudioStore } from './createStudioStore';
import { checkedSplitPoints } from './helpers';
import { makeFile } from './testHarness';
import { useInProcessWorker } from './testRealCore';

const TIMEOUT_MS = 120_000;

/** One body chapter that holds three chapter labels, the shape Split Chapters exists for. */
const COLLAPSED_BOOK = [
  'Chapter 1',
  'The lamp was lit before the snow began.',
  'Chapter 2',
  'By morning the road had gone under the drifts.',
  'Chapter 3',
  'They dug a path to the gate and waited for the post.',
].join('\n\n');

describe('Split Chapters on the real engine', () => {
  let dispose: (() => void) | null = null;
  beforeAll(() => useInProcessWorker());
  afterEach(() => {
    dispose?.();
    dispose = null;
  });

  it('splits a collapsed book at its chapter labels in one step that Undo takes back', async () => {
    const { WasmWorkerQuireClient } = await import('@/client/wasmClient');
    const handle = createStudioStore({
      createClient: async () => new WasmWorkerQuireClient(),
      localStorage: null,
      sessionStorage: null,
    });
    dispose = handle.dispose;
    const state = handle.store.getState;
    await state().connectClient();
    await state().importManuscript(makeFile('collapsed.txt', COLLAPSED_BOOK));
    expect(state().structure?.chapter_count).toBe(1);
    expect(state().structure?.single_chapter_split_hint).toBe(true);

    state().openSplitChapters();
    await expect.poll(() => state().splitTool.dryRunReport, { timeout: TIMEOUT_MS }).not.toBeNull();
    const report = state().splitTool.scanReport!;
    expect(report.candidates.map((c) => c.title)).toEqual(['Chapter 1', 'Chapter 2', 'Chapter 3']);
    expect(state().splitTool.dryRunReport?.chapters).toHaveLength(3);

    const points = checkedSplitPoints(report, state().splitTool.excludedKeys);
    expect(await state().splitChaptersAt(points, report.state_version)).toBe(true);
    expect(state().structure?.chapter_count).toBe(3);
    expect(state().structure?.tree.map((node) => node.title)).toEqual(['Chapter 1', 'Chapter 2', 'Chapter 3']);

    await state().undo();
    expect(state().structure?.chapter_count).toBe(1);
  }, TIMEOUT_MS);
});
