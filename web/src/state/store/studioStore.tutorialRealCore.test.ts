import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { afterEach, beforeAll, describe, expect, it } from 'vitest';
import { QuireError, type QuireClient } from '@/client/types';
import { SAMPLE_MANIFEST as M } from '@/features/tutorial/manifest';
import { settingsKey } from '@/features/tutorial/stepCheckpoints';
import { TUTORIAL_BOOK_URL } from './helpers';
import { createStudioStore } from './createStudioStore';
import { useInProcessWorker } from './testRealCore';

const WEB_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../..');
const TIMEOUT_MS = 120_000;

type Undo = QuireClient['undo'];
/** Replaces the engine's undo while set; it gets the real one to call. */
let undoHook: ((real: Undo, version?: number) => ReturnType<Undo>) | null = null;

async function realStore() {
  const { WasmWorkerQuireClient } = await import('@/client/wasmClient');
  const bytes = readFileSync(path.join(WEB_ROOT, 'public', TUTORIAL_BOOK_URL));
  const handle = createStudioStore({
    createClient: async () => {
      const client = new WasmWorkerQuireClient();
      const real = client.undo.bind(client);
      client.undo = (version) => (undoHook ? undoHook(real, version) : real(version));
      return client;
    },
    localStorage: null,
    sessionStorage: null,
    fetchTutorialFile: async () => new File([bytes], path.basename(TUTORIAL_BOOK_URL)),
  });
  await handle.store.getState().connectClient();
  return handle;
}

describe('the tutorial sample on the real engine', () => {
  let dispose: (() => void) | null = null;
  beforeAll(() => useInProcessWorker());
  afterEach(() => {
    undoHook = null;
    dispose?.();
    dispose = null;
  });

  it('opens with the widow guard off, no Undo entry and nothing unsaved, on start and on restart', async () => {
    const handle = await realStore();
    dispose = handle.dispose;
    const state = handle.store.getState;
    const expectFreshSample = () => {
      expect(state().tutorialBookOpen).toBe(true);
      expect(state().tutorialStep).toBe(0);
      expect(state().volumeSettings?.layout.widow_orphan_control).toBe(false);
      expect(state().structure?.undo_depth).toBe(0);
      expect(state().structure?.redo_depth).toBe(0);
      expect(state().hasUnsavedChanges).toBe(false);
    };
    await state().startTutorial();
    expectFreshSample();

    expect(await state().updateTypography({ widow_orphan_control: true }, false)).toBe(true);
    expect(state().volumeSettings?.layout.widow_orphan_control).toBe(true);
    expect(state().structure?.undo_depth).toBe(1);

    await state().startTutorial();
    expectFreshSample();
  }, TIMEOUT_MS);

  it('reports Undo and Redo as history moves, and each other rise in depth as one new change', async () => {
    const handle = await realStore();
    dispose = handle.dispose;
    const state = handle.store.getState;
    await state().startTutorial();
    const first = state().structure!.volumes[0].first_node!;
    const moves: string[] = [];
    let depth = state().structure!.undo_depth;
    const stop = handle.store.subscribe((s) => {
      const next = s.structure?.undo_depth;
      if (next === undefined || next === depth) return;
      moves.push(next < depth ? 'undo' : s.structureFromHistory ? 'redo' : 'edit');
      depth = next;
    });
    try {
      expect(await state().editBlock(first, M.targets.markerBlock, M.markerParagraph.replace(`${M.markerText} `, ''))).toBeTruthy();
      // A layout write that leaves pagination alone shows its depth before the engine confirms it.
      expect(await state().updateTypography({ page_number_position: M.expected.pageNumberPosition }, false)).toBe(true);
      await state().undo();
      await state().redo();
      await state().undo();
      await state().undo();
      await state().redo();
      // One step below the top, as before the Redo above: only the store tells the two apart.
      expect(await state().updateTypography({ widow_orphan_control: true }, false)).toBe(true);
      expect(state().structure!.redo_depth).toBe(0);
      await state().redo();
      expect(await state().rewindHistory(0)).toBe('done');
      expect(moves).toEqual(['edit', 'edit', 'undo', 'redo', 'undo', 'undo', 'redo', 'edit', 'undo']);
    } finally {
      stop();
    }
  }, TIMEOUT_MS);

  describe('rewinding history to where a step began', () => {
    type State = ReturnType<Awaited<ReturnType<typeof realStore>>['store']['getState']>;
    interface Snapshot { depth: number; settings: string; text: string }

    async function snapshot(s: State): Promise<Snapshot> {
      const client = s.client!;
      const ids: number[] = [];
      const walk = (nodes: NonNullable<State['structure']>['tree']) => {
        for (const node of nodes) {
          ids.push(node.id);
          walk(node.children);
        }
      };
      walk(s.structure!.tree);
      const chapters = await Promise.all(ids.map((id) => client.readChapter(id)));
      const live = await client.inspectStructure(0, 0);
      expect(s.structure!.undo_depth).toBe(live.undo_depth);
      return {
        depth: live.undo_depth,
        settings: settingsKey(s),
        text: JSON.stringify(chapters.map((c) => c.blocks.map((b) => b.markup ?? b.text))),
      };
    }

    /** The tutorial's writes, one per step that changes the book, through the store. */
    async function walkTutorial(state: () => State) {
      const first = state().structure!.volumes[0].first_node!;
      const tasks: (() => Promise<unknown>)[] = [
        () => state().editBlock(first, M.targets.markerBlock, M.markerParagraph.replace(`${M.markerText} `, '')),
        () => state().applySmartTypography({ dryRun: false }),
        () => state().updateTypography({ page_number_position: M.expected.pageNumberPosition }, false),
        () => state().updateTypography({ widow_orphan_control: true }, false),
        () => {
          const { nudge } = state().structure!.bounds;
          return state().nudgeTrailingPages({
            maxLeadingDeltaPt: nudge.max_leading_delta_pt.default,
            maxTrackingEm: nudge.max_tracking_em.default,
            dryRun: false,
          });
        },
        () => state().updateImposition({
          sewing_marks: { ...state().volumeSettings!.imposition.sewing_marks, mode: M.expected.sewingMode },
        }),
      ];
      const starts: Snapshot[] = [];
      for (const task of tasks) {
        starts.push(await snapshot(state()));
        const depth = state().structure!.undo_depth;
        expect(await task()).toBeTruthy();
        expect(state().structure!.undo_depth).toBeGreaterThan(depth);
      }
      return { starts, end: await snapshot(state()) };
    }

    it('returns settings and text to every step start, and Redo brings each change back', async () => {
      const handle = await realStore();
      dispose = handle.dispose;
      const state = handle.store.getState;
      await state().startTutorial();
      const { starts, end } = await walkTutorial(state);
      for (const start of starts) {
        expect(await state().rewindHistory(start.depth)).toBe('done');
        expect(await snapshot(state())).toEqual(start);
        expect(state().structure!.redo_depth).toBe(end.depth - start.depth);
        for (let i = start.depth; i < end.depth; i += 1) await state().redo();
        expect(await snapshot(state())).toEqual(end);
      }
      // Nothing above the start: nothing to undo.
      expect(await state().rewindHistory(end.depth)).toBe('refused');
      expect(await snapshot(state())).toEqual(end);
    }, TIMEOUT_MS * 2);

    it('runs one rewind at a time when replies are slow, and a second press finds nothing to undo', async () => {
      const handle = await realStore();
      dispose = handle.dispose;
      const state = handle.store.getState;
      await state().startTutorial();
      const { starts } = await walkTutorial(state);
      undoHook = async (real, version) => {
        await new Promise((resolve) => setTimeout(resolve, 20));
        return real(version);
      };
      const target = starts[1];
      const outcomes = await Promise.all([state().rewindHistory(target.depth), state().rewindHistory(target.depth)]);
      expect(outcomes).toEqual(['done', 'refused']);
      expect(await snapshot(state())).toEqual(target);
    }, TIMEOUT_MS * 2);

    it('stops on a lost reply and keeps the state the engine reports', async () => {
      const handle = await realStore();
      dispose = handle.dispose;
      const state = handle.store.getState;
      await state().startTutorial();
      const { starts, end } = await walkTutorial(state);
      let calls = 0;
      undoHook = async (real, version) => {
        calls += 1;
        const report = await real(version);
        if (calls === 2) throw new QuireError('reply lost', 'network_error');
        return report;
      };
      expect(await state().rewindHistory(starts[0].depth)).toBe('failed');
      undoHook = null;
      // Two changes were undone, though only one reply arrived. The store reads the true state.
      const now = await snapshot(state());
      expect(now.depth).toBe(end.depth - 2);
      const engine = await state().client!.getVolumeSettings(state().activeVolumeId!);
      expect(now.settings).toBe(settingsKey({ volumeSettings: engine }));
      expect(now).not.toEqual(starts[0]);
    }, TIMEOUT_MS * 2);
  });
});
