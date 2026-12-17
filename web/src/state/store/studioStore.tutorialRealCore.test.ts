import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { afterEach, beforeAll, describe, expect, it } from 'vitest';
import { TUTORIAL_BOOK_URL } from './helpers';
import { createStudioStore } from './createStudioStore';
import { useInProcessWorker } from './testRealCore';

const WEB_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../..');
const TIMEOUT_MS = 120_000;

async function realStore() {
  const { WasmWorkerQuireClient } = await import('@/client/wasmClient');
  const bytes = readFileSync(path.join(WEB_ROOT, 'public', TUTORIAL_BOOK_URL));
  const handle = createStudioStore({
    createClient: async () => new WasmWorkerQuireClient(),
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
});
