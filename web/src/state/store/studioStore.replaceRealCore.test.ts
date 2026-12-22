import { afterEach, beforeAll, describe, expect, it } from 'vitest';
import { createStudioStore } from './createStudioStore';
import { makeFile } from './testHarness';
import { useInProcessWorker } from './testRealCore';

const TIMEOUT_MS = 120_000;

describe('Find & Replace on the real engine', () => {
  let dispose: (() => void) | null = null;
  beforeAll(() => useInProcessWorker());
  afterEach(() => {
    dispose?.();
    dispose = null;
  });

  it('keeps Redo, the compiled book and the notices when a replacement puts back what it found', async () => {
    const { WasmWorkerQuireClient } = await import('@/client/wasmClient');
    const handle = createStudioStore({
      createClient: async () => new WasmWorkerQuireClient(),
      localStorage: null,
      sessionStorage: null,
    });
    dispose = handle.dispose;
    const state = handle.store.getState;
    await state().connectClient();
    await state().importManuscript(makeFile('pier.md', '# Pier\n\nThe *tide* turned.\n\nA lamp burned.'));
    await state().editBlock(1, 1, { newText: 'A lamp went out.' });
    await state().undo();
    await state().compileActiveVolume();

    const client = state().client!;
    const engine = async () => {
      const { state_version, undo_depth, redo_depth } = await client.inspectStructure(0, 0);
      return { state_version, undo_depth, redo_depth };
    };
    const book = await engine();
    expect(book.redo_depth).toBe(1);
    const { toasts, compiledPdfBytes } = state();
    expect(compiledPdfBytes).not.toBeNull();

    const apply = (find: string, replace: string, regex: boolean) => state().replaceText({
      find, replace, regex, caseSensitive: false, includeTitles: true, dryRun: false,
    });
    for (const [find, replace, regex] of [
      ['(.+)', '$0', true], ['(.+)', '$1', true], [String.raw`(\w+) (\w+)`, '$1 $2', true],
      [String.raw`\s+`, ' ', true], [' ', ' ', false], ['lamp', 'lamp', false],
    ] as const) {
      const report = await apply(find, replace, regex);
      expect(report!.matches, find).toBeGreaterThan(0);
      expect(report!.replacements, find).toBe(0);
      expect(await engine(), find).toEqual(book);
      expect(state().toasts, find).toBe(toasts);
      expect(state().compiledPdfBytes, find).toBe(compiledPdfBytes);
      expect(await client.getCompiledPdf!(1), find).toEqual(compiledPdfBytes);
    }

    // The step that was undone is still there to take.
    await state().redo();
    expect((await client.readChapter(1)).blocks.map((block) => block.text)).toEqual([
      'The tide turned.', 'A lamp went out.',
    ]);
    await state().undo();
    expect((await apply('lamp', 'lantern', false))!.replacements).toBe(1);
    expect(await engine()).toMatchObject({ redo_depth: 0 });
    expect(state().toasts.at(-1)).toMatchObject({ tone: 'ok' });
    expect(state().compiledPdfBytes).toBeNull();
  }, TIMEOUT_MS);
});
