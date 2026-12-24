import { afterEach, beforeAll, describe, expect, it } from 'vitest';
import type { StructurePolicy } from '@/client/types';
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

  /** A Studio with `source` as its book. */
  async function open(source: string, structure?: StructurePolicy) {
    const { WasmWorkerQuireClient } = await import('@/client/wasmClient');
    const client = new WasmWorkerQuireClient();
    const importManuscript = client.importManuscript.bind(client);
    client.importManuscript = (name, bytes) => importManuscript(name, bytes, structure);
    const importManuscriptFile = client.importManuscriptFile.bind(client);
    client.importManuscriptFile = (file) => importManuscriptFile(file, structure);
    const handle = createStudioStore({ createClient: async () => client, localStorage: null, sessionStorage: null });
    dispose = handle.dispose;
    const state = handle.store.getState;
    await state().connectClient();
    await state().importManuscript(makeFile('pier.md', source));
    return state;
  }

  it('keeps Redo, the compiled book and the notices when a replacement puts back what it found', async () => {
    const state = await open('# Pier\n\nThe *tide* turned.\n\nA lamp burned.');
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

  it('edits the text of a part alone while a chapter below it has an unsaved draft', async () => {
    const state = await open('# Pier\n\nLow tide...\n\n## Lamp\n\nHigh tide...', 'h1_parts_h2_chapters');
    await state().selectNode(2, true);
    const draft = { value: 'High water.', format: 'plain' } as const;
    state().setTextDraft('2:0', draft);
    const texts = async () => Promise.all([1, 2].map(async (node) =>
      (await state().client!.readChapter(node)).blocks.map((block) => block.text)));
    const scope = { scopeNodeIds: [1], dryRun: false };
    const edits = [
      (ownOnly?: boolean) => state().replaceText({
        ...scope, ownOnly, find: 'tide', replace: 'sea', caseSensitive: false, includeTitles: true,
      }),
      (ownOnly?: boolean) => state().applySmartTypography({ ...scope, ownOnly }),
    ];
    for (const [i, left] of ['Low sea...', 'Low sea…'].entries()) {
      // The whole part would write under the draft.
      expect(await edits[i]!()).toBeNull();
      expect(state().toasts.at(-1)).toMatchObject({ tone: 'warn' });
      expect(await edits[i]!(true)).not.toBeNull();
      expect(await texts()).toEqual([[left], ['High tide...']]);
      expect(state().textDrafts['2:0']).toMatchObject(draft);
    }
  }, TIMEOUT_MS);

  it('refuses to list more samples than a report has before an edit writes anything', async () => {
    const client = (await open('# Pier\n\nLow tide...'))().client!;
    const book = async () => {
      const { state_version, undo_depth } = await client.inspectStructure(0, 0);
      return { state_version, undo_depth, text: (await client.readChapter(1)).blocks[0]!.text };
    };
    const edits = [
      (limit: number) => client.replaceText({
        find: 'tide', replace: 'sea', caseSensitive: false, includeTitles: true, dryRun: false, samples: { limit },
      }),
      (limit: number) => client.applySmartTypography({ dryRun: false, samples: { limit } }),
    ];
    const before = await book();
    for (const edit of edits) {
      await expect(edit(201)).rejects.toMatchObject({
        code: 'invalid_input',
        detail: { reason: 'invalid_settings', range: { field: 'samples.limit', min: 0, max: 200, got: 201 } },
      });
      expect(await book()).toEqual(before);
    }
    for (const edit of edits) await edit(200);
    expect((await book()).text).toBe('Low sea…');
  }, TIMEOUT_MS);
});
