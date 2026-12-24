import { afterEach, describe, expect, it, vi } from 'vitest';
import { createStudioStore, type StudioStoreHandle } from '@/state/store/createStudioStore';
import { applyOptimisticImposition } from '@/state/store/helpers';
import { answerPrintCheck, createMockClient, makeFile, makePreview } from '@/state/store/testHarness';
import { SAMPLE_MANIFEST as M } from './manifest';
import { latchRows, STEPS, type CheckContext, type StepId } from './steps';
import { arrivalGuard } from './TutorialRuntime';

// Step starters and the store fields the rows read, on a real store with a stand-in engine.

const handles: StudioStoreHandle[] = [];

afterEach(() => {
  for (const handle of handles.splice(0)) handle.dispose();
});

function step(id: StepId) {
  const found = STEPS.find((s) => s.id === id);
  if (!found) throw new Error(`no step ${id}`);
  return found;
}

async function openBook(triggerDownload = vi.fn()) {
  const client = createMockClient();
  const handle = createStudioStore({
    createClient: async () => client,
    localStorage: null,
    sessionStorage: null,
    triggerDownload,
  });
  handles.push(handle);
  await handle.store.getState().connectClient();
  expect(await handle.store.getState().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]))).toBe(true);
  return { handle, client, get: handle.store.getState };
}

const always = () => true;

describe('tutorial step starters on a real store', () => {
  it('the spreads step starts on the first spread with no page turn pending from Text view', async () => {
    const { get } = await openBook();
    get().switchCanvasView('edit');
    get().setActiveSpreadPage(5);
    get().setPreviewSpreadPage(7);

    await step('spreads').starter(get, M, always);
    const starter = get();
    expect(starter.canvasView).toBe('spread');
    expect(starter.activeSpreadPage).toBe(1);
    expect(starter.previewSpreadPage).toBe(1);
    const ctx: CheckContext = { starter, manifest: M };
    expect(latchRows(step('spreads'), 0, get(), ctx)).toBe(0);

    get().setActiveSpreadPage(3);
    expect(latchRows(step('spreads'), 0, get(), ctx)).toBe(1);
  });

  it('the spreads step leaves a fresh book on its opening, so the first Typeset shows the title page', async () => {
    const { get, client } = await openBook();
    const compile = vi.mocked(client.compileBook);
    const answer = compile.getMockImplementation()!;
    const chapters = [[1, 3], [2, 6]].map(([node_id, start_page]) => ({
      node_id, title: `Chapter ${node_id}`, start_page, end_page: start_page + 2, page_span: 3,
      trailing_lines: 20, trailing_fill_ratio: 0.8,
    }));
    compile.mockImplementation(async (...args) => {
      const out = await answer(...args);
      return { ...out, diagnostics: { ...out.diagnostics, chapters } };
    });
    await step('spreads').starter(get, M, always);
    await get().compileActiveVolume();
    expect(get().activeSpreadPage).toBe(1);

    // A reader who turned to the first page did navigate, and Typeset follows the open chapter.
    get().setActiveSpreadPage(1);
    await get().compileActiveVolume();
    expect(get().activeSpreadPage).toBe(3);
  });

  it('a return to the spreads step from Text drops the place read there, even with both counters at 1', async () => {
    const { get, client } = await openBook();
    vi.mocked(client.previewChapterSvg).mockImplementation(async (_, nodeId = 1) => ({
      ...makePreview(nodeId), rendered_pages: 4, total_chapter_pages: 4, svgs: Array(4).fill('<svg></svg>'),
    }));
    await get().selectNode(1, false);
    await vi.waitFor(() => expect(get().chapterPreview?.total_chapter_pages).toBe(4));
    get().switchCanvasView('edit');
    get().setTextReadingBlock(get().projectGen, 1, 1);
    expect([get().activeSpreadPage, get().previewSpreadPage]).toEqual([1, 1]);

    await step('spreads').starter(get, M, always);
    const ctx: CheckContext = { starter: get(), manifest: M };
    get().switchCanvasView('edit');
    get().switchCanvasView('spread');
    expect(latchRows(step('spreads'), 0, get(), ctx)).toBe(0);
  });

  it('the edit lesson opens the first chapter on the page even when entered from Text', async () => {
    const { get } = await openBook();
    get().switchCanvasView('edit');
    get().setPreviewSpreadPage(3);
    await step('edit').starter(get, M, always);
    expect(get().canvasView).toBe('spread');
    expect(get().previewSpreadPage).toBe(1);
    expect(get().activeChapter?.node_id).toBe(get().structure?.volumes[0]?.first_node);
  });

  it('the page break lesson starts on the first spread with the inspector closed', async () => {
    const { get } = await openBook();
    await get().compileActiveVolume();
    get().openInspector();
    get().switchCanvasView('edit');
    get().setActiveSpreadPage(10);

    await step('inspect').starter(get, M, always);
    expect(get().inspectorOpen).toBe(false);
    expect(get().inspectorOpenSections).toEqual([]);
    expect(get().canvasView).toBe('spread');
    expect(get().activeSpreadPage).toBe(1);
  });

  it.each([true, false])('the endings lesson preserves the inspected page and panel state (open: %s)', async (open) => {
    const { get } = await openBook();
    await get().compileActiveVolume();
    get().setInspectorOpen(open);
    get().setActiveSpreadPage(4);
    await step('endings').starter(get, M, always);
    expect(get().inspectorOpen).toBe(open);
    expect(get().activeSpreadPage).toBe(4);
    expect(get().canvasView).toBe('spread');
  });

  it.each(['impose', 'export'] as const)('the %s starter closes the Craft Inspector', async (id) => {
    const { get } = await openBook();
    await get().compileActiveVolume();
    get().openInspector();
    expect(get().inspectorOpen).toBe(true);

    await step(id).starter(get, M, always);
    expect(get().inspectorOpen).toBe(false);
  });

  it('the impose starter leaves the sheets only while they lack the step\'s marks', async () => {
    const { handle, get } = await openBook();
    await get().compileActiveVolume();
    await get().imposeActiveVolume();
    for (const marked of [false, true]) {
      if (marked) {
        const v = get().volumeSettings!;
        const sewing_marks = { ...v.imposition.sewing_marks, mode: M.expected.sewingMode };
        handle.store.setState({ volumeSettings: { ...v, imposition: { ...v.imposition, sewing_marks } } });
      }
      get().setCanvasView('imposed');
      await step('impose').starter(get, M, always);
      expect(get().canvasView, `marked ${marked}`).toBe(marked ? 'imposed' : 'spread');
    }
  });

  it('a revisit restores the output Undo and Redo dropped, once the book holds the step\'s work', async () => {
    const { handle, get, client } = await openBook();
    // What Redo leaves: the step's settings in the book, no compile and no sheets.
    const redone = (done: boolean) => {
      const v = get().volumeSettings!;
      handle.store.setState({
        compileState: 'idle', diagnostics: null, imposedOutput: null,
        volumeSettings: done ? {
          ...v,
          layout: { ...v.layout, page_number_position: M.expected.pageNumberPosition },
          imposition: { ...v.imposition, sewing_marks: { ...v.imposition.sewing_marks, mode: M.expected.sewingMode } },
        } : v,
      });
    };
    for (const done of [false, true]) {
      redone(done);
      await step('typeset').starter(get, M, always);
      expect(get().compileState, `typeset, done ${done}`).toBe(done ? 'ready' : 'idle');
      redone(done);
      get().setCanvasView('imposed');
      await step('impose').starter(get, M, always);
      expect(client.imposePdf, `impose, done ${done}`).toHaveBeenCalledTimes(done ? 1 : 0);
      expect(get().canvasView).toBe(done ? 'imposed' : 'spread');
    }
  });

  it('closing Options cannot latch the impose row before the staged edit reaches the sheets', async () => {
    const { handle, get, client } = await openBook();
    await get().imposeActiveVolume();
    get().setCanvasView('imposed');
    const starter = get();
    const prior = starter.imposedOutput;
    expect(prior).not.toBeNull();
    vi.mocked(client.setImposition).mockImplementationOnce(async (_, patch) =>
      applyOptimisticImposition(starter.volumeSettings!, patch));
    const current = () => latchRows(step('impose'), 2, get(), { starter, manifest: M }) === 3;
    expect(current()).toBe(true);
    starter.setImposeOptionsOpen(true);
    const premature = vi.fn();
    const stop = handle.store.subscribe((s) => {
      if (s.imposedOutput === prior && current()) premature();
    });
    get().stageImposition({ sewing_marks: { mode: M.expected.sewingMode } });
    get().setImposeOptionsOpen(false);
    await vi.waitFor(() => expect(get().imposedOutput).not.toBe(prior));
    stop();
    expect(premature).not.toHaveBeenCalled();
    expect(current()).toBe(true);
  });

  it('the download lesson imposes the book and shows the sheets', async () => {
    const { get, client } = await openBook();
    await get().compileActiveVolume();
    expect(get().imposedOutput).toBeNull();

    await step('export').starter(get, M, always);
    expect(client.imposePdf).toHaveBeenCalledTimes(1);
    expect(get().imposedOutput).not.toBeNull();
    expect(get().canvasView).toBe('imposed');
  });

  it('keeps the current sheet when there are no centre sewing marks to show', async () => {
    const { get, client } = await openBook();
    await get().compileActiveVolume();
    await get().imposeActiveVolume();
    get().switchCanvasView('imposed');
    get().setActiveSheetIndex(1);
    const side = get().activeSheetIndex;
    await step('export').starter(get, M, always);
    expect(get().activeSheetIndex).toBe(side);
    expect(client.imposePdf).toHaveBeenCalledTimes(1);
  });

  it('the download lesson imposes nothing and keeps the view once the learner left the step mid-compile', async () => {
    const { get, client } = await openBook();
    let current = true;
    const running = step('export').starter(get, M, () => current);
    current = false;
    await running;

    expect(client.compileBook).toHaveBeenCalledTimes(1);
    expect(client.imposePdf).not.toHaveBeenCalled();
    expect(get().imposedOutput).toBeNull();
    expect(get().canvasView).toBe('spread');
  });
});

describe('arrivalGuard', () => {
  it('holds only while the same book is open on the same step and nothing cancelled it', async () => {
    const { handle, get } = await openBook();
    handle.store.setState({ tutorialStep: 4 });

    const onStep = arrivalGuard(handle.store, 4);
    expect(onStep.isCurrent()).toBe(true);
    get().setTutorialStep(3);
    expect(onStep.isCurrent()).toBe(false);
    get().setTutorialStep(4);
    expect(onStep.isCurrent()).toBe(true);
    onStep.cancel();
    expect(onStep.isCurrent()).toBe(false);

    const beforeRestart = arrivalGuard(handle.store, 4);
    handle.store.setState({ tutorialRunId: get().tutorialRunId + 1 });
    expect(beforeRestart.isCurrent()).toBe(false);

    const beforeLoad = arrivalGuard(handle.store, 4);
    await get().importManuscript(makeFile('other.epub', [0x50, 0x4b, 0x03, 0x04]));
    handle.store.setState({ tutorialStep: 4 });
    expect(beforeLoad.isCurrent()).toBe(false);
  });
});

describe('the print PDF download count for the final lesson', () => {
  it('counts each delivered Imposed PDF and starts over when a book loads or closes', async () => {
    const triggerDownload = vi.fn();
    const { get } = await openBook(triggerDownload);
    expect(get().exportedImposedPdfCount).toBe(0);
    await get().compileActiveVolume();

    await get().requestExportPdf('imposed');
    expect(get().exportedImposedPdfCount).toBe(0);
    await answerPrintCheck(get);
    expect(triggerDownload).toHaveBeenCalledTimes(1);
    expect(get().exportedImposedPdfCount).toBe(1);
    await get().imposeActiveVolume();
    expect(get().exportedImposedPdfCount).toBe(1);
    await get().requestExportPdf('imposed');
    await answerPrintCheck(get);
    expect(get().exportedImposedPdfCount).toBe(2);

    expect(await get().importManuscript(makeFile('next.epub', [0x50, 0x4b, 0x03, 0x04]))).toBe(true);
    expect(get().exportedImposedPdfCount).toBe(0);
    await get().compileActiveVolume();
    await get().requestExportPdf('imposed');
    await answerPrintCheck(get);
    expect(get().exportedImposedPdfCount).toBe(1);

    await get().closeProject();
    expect(get().exportedImposedPdfCount).toBe(0);
  });
});
