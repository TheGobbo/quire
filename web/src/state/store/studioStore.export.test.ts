import { describe, expect, it, vi } from 'vitest';
import type { BookDiagnostics, StructuredWarning } from '@/client/generated/core';
import { decodeOutputSide } from '@/features/canvas/spreadMath';
import { defaultTranslator } from '@/i18n';
import { createStudioStore } from './createStudioStore';
import { applyOptimisticImposition, isCompileCurrent, isImposedViewCurrent } from './helpers';
import { BASE_SIGNATURE_PLAN, makeTestImageDiagnostic, makeTestVolumeSettings } from './testFixtures';
import { answerPrintCheck, createMockClient, makeEpubReport, makeFile } from './testHarness';
import type { StudioStore } from './types';

type ExportKind = 'reading' | 'imposed';

/**
 * A mock engine whose every mutation bumps a content version. Each compile reports that version
 * as its page count and always carries a missing-glyph warning, so the preflight must open and
 * its diagnostics show which state they were compiled from.
 */
function versionedEngine() {
  const engine = { version: 0 };
  const diagnosticsFor = (version: number): BookDiagnostics => ({
    total_pages: 100 + version,
    blank_verso_pages: [],
    estimated_spine_mm: 1.2,
    signature_plan: BASE_SIGNATURE_PLAN,
    chapters: [],
    short_trailing_pages: [],
    widows_and_orphans: [],
    image_warnings: [],
    warnings: [],
    structured_warnings: [
      {
        code: 'missing_glyphs',
        message: 'Missing glyphs',
        informational: false,
        detail: { kind: 'missing_glyphs', distinct_count: 1, samples: '한' },
      },
    ],
  });
  const base = createMockClient();
  const bump =
    <A extends unknown[], R>(fn: (...args: A) => Promise<R>) =>
    async (...args: A) => {
      const out = await fn(...args);
      engine.version += 1;
      return out;
    };
  const client = createMockClient({
    compileBook: vi.fn(async () => ({
      diagnostics: diagnosticsFor(engine.version),
      pdfBytes: new Uint8Array([0x25, 0x50, 0x44, 0x46]),
    })),
    setTypography: vi.fn(bump(base.setTypography)),
    setImposition: vi.fn(bump(base.setImposition)),
    editBlock: vi.fn(bump(base.editBlock)),
    setPhysicalSplits: vi.fn(bump(base.setPhysicalSplits)),
  });
  return { engine, client };
}

type CompileState = 'none' | 'fresh' | 'stale';

/** Changes that invalidate a compile, each as the user's store action. */
const CHANGES: Record<string, (s: StudioStore) => Promise<unknown>> = {
  setting: (s) => s.updateTypography({ font_size_pt: 12.5 }),
  'unflushed setting': async (s) => {
    // Not awaited: the export must wait for the queued patch, not decide before it lands.
    void s.updateTypography({ font_size_pt: 13 });
  },
  'text edit': (s) => s.editBlock(1, 0, 'Edited paragraph.'),
  split: (s) => s.setPhysicalSplits([{ title: 'Vol 1', node_ids: [1, 2] }]),
};

const CASES: Array<{ kind: ExportKind; state: CompileState; change?: string; label: string }> = [];
for (const kind of ['reading', 'imposed'] as const) {
  CASES.push(
    { kind, state: 'none', label: 'never compiled' },
    { kind, state: 'fresh', label: 'freshly compiled' },
  );
  for (const change of Object.keys(CHANGES)) {
    CASES.push({ kind, state: 'stale', change, label: `compiled, then ${change}` });
  }
}

describe('export preflight decides from a compile of the current state', () => {
  const exports: Record<string, (s: StudioStore) => Promise<void>> = {
    reading: (s) => s.requestExportPdf('reading'),
    imposed: (s) => s.requestExportPdf('imposed'),
    signature: (s) => s.downloadSignaturePdf(1),
    zip: (s) => s.downloadAllSignaturesZip(),
  };

  const downloads: Record<string, (s: StudioStore) => Promise<unknown>> = {
    ...exports,
    proof: (s) => s.downloadTestPrint({ page: 1, imposedSheet: true }),
    calibration: (s) => s.downloadCalibrationSheet(),
    'reading download': (s) => s.downloadReadingPdf(),
  };

  const holdReply = () => {
    let release!: () => void;
    const reply = new Promise<void>((resolve) => { release = resolve; });
    return { reply, release };
  };
  it.each(['finish', 'fail', 'close'])('counts overlapping preparations until the library checks %s', async (outcome) => {
    const client = createMockClient();
    const handle = createStudioStore({ createClient: async () => client });
    const state = handle.store.getState;
    const first = holdReply();
    const both = holdReply();
    const last = holdReply();
    try {
      await state().connectClient();
      await state().importManuscript(makeFile('book.epub', [0x50, 0x4b]));
      client.checkLibrary = vi.fn()
        .mockImplementationOnce(() => first.reply)
        .mockImplementationOnce(async () => {
          both.release();
          await last.reply;
          if (outcome === 'fail') throw new Error('library unavailable');
        });
      const compile = state().compileActiveVolume();
      expect(state().printPreparations).toBe(1);
      const impose = state().imposeActiveVolume();
      await both.reply;
      expect(state().printPreparations).toBe(2);
      expect(state().compileState).toBe('idle');
      first.release();
      await compile;
      expect(state().printPreparations).toBe(1);
      if (outcome === 'close') {
        await state().closeProject();
        expect(state().printPreparations).toBe(0);
      }
      last.release();
      await impose;
      expect(state().printPreparations).toBe(0);
    } finally {
      first.release();
      last.release();
      handle.dispose();
    }
  });

  const orders = ['accepted', 'refused', 'both before', 'second after'] as const;
  it.each(Object.keys(downloads).flatMap((kind) => orders.map((order) => ({ kind, order }))))(
    'binds $kind to the settings submitted at the click ($order)',
    async ({ kind, order }) => {
      const triggerDownload = vi.fn();
      const held = holdReply();
      let settings = makeTestVolumeSettings();
      const client = createMockClient({
        getVolumeSettings: async () => settings,
        setImposition: async (_id, patch) => {
          await held.reply;
          if (order === 'refused') throw new Error('Write refused');
          settings = applyOptimisticImposition(settings, patch);
          return settings;
        },
      });
      const handle = createStudioStore({ createClient: async () => client, triggerDownload });
      const state = handle.store.getState;
      try {
        await state().connectClient();
        await state().importManuscript(makeFile('book.epub', [0x50, 0x4b]));
        const writes = [state().updateImposition({ duplex_mode: 'fronts_only' })];
        const change = () => writes.push(state().updateImposition({ duplex_mode: 'backs_only' }));
        if (order === 'both before') change();
        const request = downloads[kind](state());
        expect(state().impositionPending).toBe(true);
        if (order === 'second after') change();
        held.release();
        await request;
        await answerPrintCheck(state);
        const accepted = order !== 'refused';
        expect(await Promise.all(writes)).toEqual(writes.map(() => accepted));
        const send = accepted && order !== 'second after';
        expect(triggerDownload).toHaveBeenCalledTimes(send ? 1 : 0);
        expect(state().exportPreflight).toBeNull();
        if (writes.length === 2) expect(state().volumeSettings?.imposition.duplex_mode).toBe('backs_only');
        if (send && ['signature', 'zip', 'imposed'].includes(kind)) {
          expect(triggerDownload.mock.calls[0]?.[1]).toContain(writes.length === 2 ? '-backs' : '-fronts');
        }
        if (!send) expect(state().lastToast).toBe(defaultTranslator.t('toast.exportInterrupted'));
      } finally {
        handle.dispose();
      }
    },
  );

  it.each(['preview first', 'print first', 'two prints', 'review', 'failure'])(
    'shares the current sheet render without losing the latest print (%s)',
    async (order) => {
      const triggerDownload = vi.fn();
      const client = order === 'review' ? versionedEngine().client : createMockClient();
      const handle = createStudioStore({ createClient: async () => client, triggerDownload });
      const state = handle.store.getState;
      const checking = holdReply();
      const rendering = holdReply();
      vi.useFakeTimers();
      try {
        await state().connectClient();
        await state().importManuscript(makeFile('book.epub', [0x50, 0x4b]));
        await state().compileActiveVolume();
        const check = vi.fn(async () => {});
        client.checkLibrary = check;
        const impose = vi.mocked(client.imposePdf);
        const render = impose.getMockImplementation()!;
        impose.mockImplementationOnce(async (...args) => {
          const sheets = await render(...args);
          await rendering.reply;
          if (order === 'failure') throw new Error('Cannot render sheets');
          return sheets;
        });
        const preview = () => state().imposeActiveVolume();
        const print = () => state().requestExportPdf('imposed');
        const latePreview = order === 'preview first' || order === 'review';
        if (latePreview) check.mockImplementationOnce(() => checking.reply);
        const first = latePreview ? preview() : print();
        await vi.advanceTimersByTimeAsync(0);
        expect(impose).toHaveBeenCalledTimes(latePreview ? 0 : 1);
        const second = order === 'print first' ? preview() : print();
        await vi.advanceTimersByTimeAsync(0);
        checking.release();
        await vi.advanceTimersByTimeAsync(0);
        rendering.release();
        await Promise.all([first, second]);

        if (order === 'failure') {
          expect(state().lastError).toBe('Cannot render sheets');
          expect(state().compileState).toBe('error');
          expect(triggerDownload).not.toHaveBeenCalled();
          await print();
        }
        expect(state().exportPreflight?.imposed?.output).toBe(state().imposedOutput);
        expect(triggerDownload).not.toHaveBeenCalled();
        await state().confirmExportPreflight();
        expect(triggerDownload).toHaveBeenCalledOnce();
        expect(triggerDownload.mock.calls[0][0]).toBe(state().imposedOutput?.pdfBytes);
        expect(state().compileState).toBe('ready');
        expect(impose).toHaveBeenCalledTimes(order === 'failure' ? 2 : 1);
        // Download on the check prepares the print once more.
        expect(check).toHaveBeenCalledTimes(order === 'failure' ? 4 : 3);
      } finally {
        checking.release();
        rendering.release();
        handle.dispose();
        vi.useRealTimers();
      }
    },
  );

  it.each(['row', 'turn', 'retry', 'superseded', 'library check', 'edit before print'] as const)(
    'shares automatic sheets with preview and print while honoring a later %s',
    async (later) => {
      vi.useFakeTimers();
      let settings = makeTestVolumeSettings();
      const client = createMockClient({
        getVolumeSettings: vi.fn(async () => settings),
        setImposition: vi.fn(async (_, patch) => {
          settings = applyOptimisticImposition(settings, patch);
          return settings;
        }),
      });
      const reply = holdReply();
      const checking = holdReply();
      const triggerDownload = vi.fn();
      const handle = createStudioStore({ createClient: async () => client, triggerDownload });
      const state = handle.store.getState;
      const impose = vi.mocked(client.imposePdf);
      const total = 9;
      const plan = { ...BASE_SIGNATURE_PLAN, total_sheets: total, sheets_per_sig: [3, 4, 2] };
      impose.mockImplementation(async () => {
        const call = impose.mock.calls.length;
        if (call === 2) {
          await reply.reply;
          if (later === 'retry' || later === 'superseded') throw new Error('Failed to impose');
        }
        return {
          plan, warnings: [], pdfBytes: new Uint8Array([call]), outputPdfPages: call === 1 ? 2 * total : total,
        };
      });
      try {
        await state().connectClient();
        await state().importManuscript(makeFile('book.epub', [0x50, 0x4b]));
        state().switchCanvasView('imposed');
        await state().imposeActiveVolume();
        await state().updateImposition({ duplex_mode: 'backs_only', reverse_manual_backs: true });
        await vi.advanceTimersByTimeAsync(200);
        expect(impose).toHaveBeenCalledTimes(2);
        if (later === 'library check') client.checkLibrary = () => checking.reply;
        if (later === 'edit before print') {
          await state().updateImposition({ duplex_mode: 'fronts_only' });
        }
        const jump = state().jumpToSignature(3);
        const print = state().requestExportPdf('imposed');
        await vi.advanceTimersByTimeAsync(0);
        if (later === 'edit before print') {
          expect(impose).toHaveBeenCalledTimes(3);
          expect(state().imposedOutput?.imposition.duplex_mode).toBe('fronts_only');
        } else {
          expect(impose).toHaveBeenCalledTimes(2);
          expect(triggerDownload).not.toHaveBeenCalled();
        }
        if (later === 'turn') state().setActiveSheetIndex(3);
        if (later === 'superseded') {
          await state().updateImposition({ duplex_mode: 'fronts_only' });
          await vi.advanceTimersByTimeAsync(200);
        }
        reply.release();
        await vi.advanceTimersByTimeAsync(0);
        checking.release();
        await Promise.all([jump, print]);
        if (later === 'library check') expect(impose).toHaveBeenCalledTimes(2);
        if (later === 'retry' || later === 'superseded') {
          expect(triggerDownload).not.toHaveBeenCalled();
          expect(state().compileState).toBe(later === 'retry' ? 'error' : 'ready');
          await state().requestExportPdf('imposed');
        }
        await answerPrintCheck(state);
        if (later === 'row' || later === 'turn') {
          expect(state().activeSheetIndex).toBe(later === 'row' ? 1 : total - 2);
        }
        expect(state().compileState).toBe('ready');
        expect(triggerDownload).toHaveBeenCalledOnce();
        expect(triggerDownload.mock.calls[0][0]).toBe(state().imposedOutput?.pdfBytes);
        expect(triggerDownload.mock.calls[0][1]).toContain(later === 'superseded' || later === 'edit before print' ? '-fronts-' : '-backs-');
      } finally {
        reply.release();
        checking.release();
        handle.dispose();
        vi.useRealTimers();
      }
    },
  );

  const twoBooks = () => {
    const volume = (id: number) => ({
      ...makeEpubReport().volumes[0],
      volume_id: id,
      title: `Book ${id}`,
      first_node: id,
      last_node: id,
      node_ids: [id],
    });
    return makeEpubReport({ volumes: [volume(1), volume(2)] });
  };

  it.each(['library', 'edit', 'volume round trip'])(
    'never shares an obsolete sheet render after a %s change',
    async (change) => {
      const client = createMockClient();
      const report = twoBooks();
      vi.mocked(client.importManuscript).mockResolvedValue(report);
      vi.mocked(client.inspectStructure).mockResolvedValue(report);
      let notify: ((bookChanged: boolean) => void) | undefined;
      client.onLibraryChange = (listener) => {
        notify = listener;
        return () => { notify = undefined; };
      };
      const started = holdReply();
      const held = holdReply();
      const impose = vi.mocked(client.imposePdf);
      const render = impose.getMockImplementation()!;
      impose.mockImplementationOnce(async (...args) => {
        const sheets = await render(...args);
        started.release();
        await held.reply;
        return sheets;
      });
      const triggerDownload = vi.fn();
      const handle = createStudioStore({ createClient: async () => client, triggerDownload });
      const state = handle.store.getState;
      try {
        await state().connectClient();
        await state().importManuscript(makeFile('book.epub', [0x50, 0x4b]));
        const old = state().imposeActiveVolume();
        await started.reply;
        if (change === 'library') notify!(false);
        else if (change === 'edit') await state().editBlock(1, 0, 'Updated text');
        else {
          await state().selectVolume(2);
          await state().selectVolume(1);
        }
        await state().requestExportPdf('imposed');
        held.release();
        expect(await old).toBeNull();
        await answerPrintCheck(state);
        expect(impose).toHaveBeenCalledTimes(2);
        expect(triggerDownload).toHaveBeenCalledOnce();
        expect(triggerDownload.mock.calls[0][0]).toBe(state().imposedOutput?.pdfBytes);
      } finally {
        held.release();
        handle.dispose();
      }
    },
  );

  it.each(['row', 'canvas', 'book round trip', 'reverse backs', 'forward backs'])(
    'resolves a delayed signature jump against the current selection and print pass (%s)',
    async (later) => {
      const client = createMockClient();
      const report = twoBooks();
      vi.mocked(client.importManuscript).mockResolvedValue(report);
      vi.mocked(client.inspectStructure).mockResolvedValue(report);
      const checking = holdReply();
      const started = holdReply();
      const triggerDownload = vi.fn();
      const handle = createStudioStore({ createClient: async () => client, triggerDownload });
      const state = handle.store.getState;
      const lengths = [3, 1, 2];
      const total = lengths.reduce((sum, n) => sum + n, 0);
      const plan = {
        ...BASE_SIGNATURE_PLAN, sheets_per_sig: lengths, total_sheets: total, minimum_sheets: total,
        logical_pages: total * 4, padded_pages: total * 4,
      };
      let settings = makeTestVolumeSettings();
      client.getVolumeSettings = async () => settings;
      client.setImposition = async (_, patch) => {
        settings = applyOptimisticImposition(settings, patch);
        return settings;
      };
      vi.mocked(client.imposePdf).mockImplementation(async () => ({
        plan, pdfBytes: new Uint8Array([1]), warnings: [],
        outputPdfPages: settings.imposition.duplex_mode === 'backs_only' ? total : total * 2,
      }));
      try {
        await state().connectClient();
        await state().importManuscript(makeFile('book.epub', [0x50, 0x4b]));
        await state().compileActiveVolume();
        state().switchCanvasView('imposed');
        client.checkLibrary = vi.fn(async () => {}).mockImplementationOnce(() => {
          started.release();
          return checking.reply;
        });
        const jump = state().jumpToSignature(lengths.length);
        await started.reply;
        if (later === 'row') {
          await state().jumpToSignature(2);
        } else if (later === 'canvas') {
          await state().requestExportPdf('imposed');
          await answerPrintCheck(state);
          expect(triggerDownload).toHaveBeenCalledOnce();
          state().setActiveSheetIndex(2);
        } else if (later === 'book round trip') {
          await state().selectVolume(2);
          expect(state().activeVolumeId).toBe(2);
          await state().selectVolume(1);
        } else {
          expect(await state().updateImposition({
            duplex_mode: 'backs_only', reverse_manual_backs: later === 'reverse backs',
          })).toBe(true);
        }
        checking.release();
        await jump;
        if (later === 'book round trip') {
          expect(state().activeSheetIndex).toBe(0);
          expect(client.imposePdf).not.toHaveBeenCalled();
          return;
        }
        const pass = settings.imposition;
        const actual = decodeOutputSide(state().activeSheetIndex, total, pass.duplex_mode, pass.reverse_manual_backs);
        const sheetNum = later === 'row' ? 1 + lengths[0] : later === 'canvas' ? 2 : total - lengths.at(-1)! + 1;
        expect(actual).toEqual({ sheetNum, side: pass.duplex_mode === 'backs_only' ? 'back' : 'front' });
        expect(client.imposePdf).toHaveBeenCalledOnce();
      } finally {
        checking.release();
        handle.dispose();
      }
    },
  );

  const duringCheck: Array<[string, boolean, (s: StudioStore) => Promise<unknown>]> = [
    ['split', true, (s) => s.setPhysicalSplits([{ node_ids: [1], title: 'Part' }])],
    ['text edit', true, (s) => s.editBlock(1, 0, 'New text')],
    ['font size', true, (s) => s.updateTypography({ font_size_pt: 14 }, false)],
    ['spacing preview', false, (s) => s.nudgeTrailingPages({
      dryRun: true, maxLeadingDeltaPt: 1, maxTrackingEm: 0.01,
    })],
    ['cleanup preview', false, (s) => s.applySmartTypography({ dryRun: true })],
    ['replacement preview', false, (s) => s.replaceText({
      find: 'First', replace: 'New', caseSensitive: false, dryRun: true, includeTitles: false,
    })],
  ];
  it.each(duringCheck)(
    'distinguishes edits from inspections during a library check (%s)',
    async (_label, changed, action) => {
      const triggerDownload = vi.fn();
      const client = createMockClient();
      const handle = createStudioStore({ createClient: async () => client, triggerDownload });
      const state = handle.store.getState;
      try {
        await state().connectClient();
        await state().importManuscript(makeFile('book.epub', [0x50, 0x4b]));
        const started = holdReply();
        const held = holdReply();
        client.checkLibrary = () => {
          started.release();
          return held.reply;
        };
        const request = state().requestExportPdf('reading');
        await started.reply;
        expect(await action(state())).toBeTruthy();
        held.release();
        await request;
        expect(state().activeVolumeId).toBe(1);
        expect(triggerDownload).toHaveBeenCalledTimes(changed ? 0 : 1);
        expect(state().exportPreflight).toBeNull();
        if (changed) expect(state().lastToast).toBe(defaultTranslator.t('toast.exportInterrupted'));
      } finally {
        handle.dispose();
      }
    },
  );

  it.each([0, 1, 2])('only delivers a request that waited for a complete artwork batch (%i accepted)', async (count) => {
    const triggerDownload = vi.fn();
    const held = holdReply();
    const client = createMockClient({
      registerCraftAsset: async (_, id) => {
        await held.reply;
        if (Number(id) >= count) throw new Error('Artwork unavailable');
        return { project_changed: true };
      },
    });
    const handle = createStudioStore({ createClient: async () => client, triggerDownload });
    const state = handle.store.getState;
    try {
      await state().connectClient();
      await state().importManuscript(makeFile('book.epub', [0x50, 0x4b]));
      const files = ['0', '1'].map((assetId) => ({ assetId, file: makeFile(assetId + '.png', [1]) }));
      const upload = state().registerCraftAssetsBatch('pages', files);
      const request = state().requestExportPdf('reading');
      held.release();
      expect(await upload).toHaveLength(count);
      await request;
      expect(triggerDownload).toHaveBeenCalledTimes(count === files.length ? 1 : 0);
      expect(state().exportPreflight).toBeNull();
    } finally {
      handle.dispose();
    }
  });

  it.each(Object.keys(exports))('a rejected setting while confirming %s cannot approve a fallback', async (kind) => {
    const { client } = versionedEngine();
    const triggerDownload = vi.fn();
    const handle = createStudioStore({ createClient: async () => client, triggerDownload });
    const state = handle.store.getState;
    try {
      await state().connectClient();
      await state().importManuscript(makeFile('book.epub', [0x50, 0x4b]));
      await exports[kind](state());
      expect(state().exportPreflight).not.toBeNull();
      const started = holdReply();
      const held = holdReply();
      client.checkLibrary = () => {
        started.release();
        return held.reply;
      };
      const confirming = state().confirmExportPreflight();
      await started.reply;
      vi.mocked(client.setImposition).mockRejectedValueOnce(new Error('Refused'));
      expect(await state().updateImposition({ duplex_mode: 'backs_only' })).toBe(false);
      held.release();
      await confirming;
      expect(triggerDownload).not.toHaveBeenCalled();
      expect(state().exportPreflight).toBeNull();
      expect(state().lastToast).toBe(defaultTranslator.t('toast.exportInterrupted'));
    } finally {
      handle.dispose();
    }
  });

  it.each(Object.keys(exports))('checks shared files before %s review and again before delivery', async (kind) => {
    const { client, engine } = versionedEngine();
    const triggerDownload = vi.fn();
    let notify: ((bookChanged: boolean) => void) | undefined;
    let peerChange: boolean | undefined;
    client.onLibraryChange = (listener) => {
      notify = listener;
      return () => { notify = undefined; };
    };
    client.checkLibrary = async () => {
      if (peerChange === undefined) return;
      engine.version++;
      notify!(peerChange);
      peerChange = undefined;
    };
    const handle = createStudioStore({ createClient: async () => client, triggerDownload });
    const state = handle.store.getState;
    try {
      await state().connectClient();
      await state().importManuscript(makeFile('book.epub', [0x50, 0x4b]));
      await state().compileActiveVolume();
      handle.store.setState({ hasUnsavedChanges: false });
      expect(state().diagnostics?.total_pages).toBe(100);
      peerChange = false;
      await exports[kind](state());
      expect(state().diagnostics?.total_pages).toBe(101);
      expect(state().exportPreflight).not.toBeNull();
      expect(state().hasUnsavedChanges).toBe(false);
      peerChange = true;
      await state().confirmExportPreflight();
      expect(triggerDownload).not.toHaveBeenCalled();
      expect(state().exportPreflight).toBeNull();
      expect(state().diagnostics).toBeNull();
      expect(state().compiledPdfBytes).toBeNull();
      expect(state().imposedOutput).toBeNull();
      expect(state().hasUnsavedChanges).toBe(true);

      await exports[kind](state());
      expect(state().diagnostics?.total_pages).toBe(102);
      const checkLibrary = client.checkLibrary;
      client.checkLibrary = async () => { throw new Error('Native unavailable'); };
      await state().confirmExportPreflight();
      expect(triggerDownload).not.toHaveBeenCalled();
      expect(state().exportPreflight).not.toBeNull();
      client.checkLibrary = checkLibrary;
      await state().confirmExportPreflight();
      expect(triggerDownload).toHaveBeenCalledTimes(1);
    } finally {
      handle.dispose();
    }
    expect(notify).toBeUndefined();
  });

  it.each(Object.keys(exports))('waits for a submitted edit before %s preflight', async (kind) => {
    const { client, engine } = versionedEngine();
    const triggerDownload = vi.fn();
    const handle = createStudioStore({
      createClient: async () => client,
      localStorage: null,
      sessionStorage: null,
      triggerDownload,
    });
    const state = handle.store.getState;
    let release!: () => void;
    const reply = new Promise<void>((resolve) => { release = resolve; });
    const edit = vi.mocked(client.editBlock).getMockImplementation()!;
    vi.mocked(client.editBlock).mockImplementationOnce(async (...args) => {
      const result = await edit(...args);
      await reply;
      return result;
    });
    vi.useFakeTimers();
    try {
      await state().connectClient();
      await state().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));
      await state().compileActiveVolume();
      // Alignment is submitted immediately, without an open draft to warn about.
      const editing = state().editBlock(1, 0, { align: 'right' });
      const exporting = exports[kind](state());
      await vi.advanceTimersByTimeAsync(0);
      expect(engine.version).toBe(1);
      expect(state().exportPreflight).toBeNull();
      expect(triggerDownload).not.toHaveBeenCalled();

      release();
      await Promise.all([editing, exporting]);
      expect(state().diagnostics?.total_pages).toBe(100 + engine.version);
      expect(state().exportPreflight).not.toBeNull();
      await state().confirmExportPreflight();
      expect(triggerDownload).toHaveBeenCalledTimes(1);
    } finally {
      release();
      handle.dispose();
      vi.useRealTimers();
    }
  });

  it.each(['reading', 'imposed', 'signature', 'zip'] as const)(
    'binds %s confirmation to the inspected revision and never approves omitted images',
    async (kind) => {
      const { client } = versionedEngine();
      const triggerDownload = vi.fn();
      const handle = createStudioStore({
        createClient: async () => client, localStorage: null, sessionStorage: null, triggerDownload,
      });
      const { getState, setState } = handle.store;
      const request = () => kind === 'signature'
        ? getState().downloadSignaturePdf(1)
        : kind === 'zip' ? getState().downloadAllSignaturesZip() : getState().requestExportPdf(kind);
      try {
        await getState().connectClient();
        await getState().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));
        await request();
        expect(getState().exportPreflight).not.toBeNull();
        // A pending write can finish while the user is reading the warnings.
        await getState().updateTypography({ font_size_pt: 12.5 });
        await getState().confirmExportPreflight();
        expect(triggerDownload).not.toHaveBeenCalled();
        expect(getState().exportPreflight).toBeNull();

        await request();
        const diagnostics = getState().diagnostics!;
        const blocked = makeTestImageDiagnostic({
          placement: 'inline', severity: 'critical', effective_dpi: null,
          raster_overflow: { width_px: 12000, height_px: 9000, max_pixels: 64_000_000 },
        });
        setState({ diagnostics: { ...diagnostics, image_warnings: [blocked] } });
        await getState().confirmExportPreflight();
        expect(triggerDownload).not.toHaveBeenCalled();
        expect(getState().exportPreflight).not.toBeNull();
      } finally {
        handle.dispose();
      }
    },
  );

  it.each(CASES)('$kind export, $label', async ({ kind, state, change }) => {
    const { engine, client } = versionedEngine();
    const triggerDownload = vi.fn();
    const handle = createStudioStore({
      createClient: async () => client,
      localStorage: null,
      sessionStorage: null,
      triggerDownload,
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));
    if (state !== 'none') await store.getState().compileActiveVolume();
    if (change) await CHANGES[change](store.getState());

    // Every time the preflight opens or a download starts, the diagnostics on screen must come
    // from the engine's current content version.
    const decisions: Array<{ what: string; pages: number | undefined; version: number }> = [];
    const unsubscribe = store.subscribe((next, prev) => {
      if (next.exportPreflight && !prev.exportPreflight) {
        decisions.push({
          what: 'preflight',
          pages: next.diagnostics?.total_pages,
          version: engine.version,
        });
      }
    });
    triggerDownload.mockImplementation(() => {
      decisions.push({
        what: 'download',
        pages: store.getState().diagnostics?.total_pages,
        version: engine.version,
      });
    });

    await store.getState().requestExportPdf(kind);
    expect(triggerDownload).not.toHaveBeenCalled();
    expect(store.getState().exportPreflight?.kind).toBe(kind);
    await store.getState().confirmExportPreflight();
    expect(triggerDownload).toHaveBeenCalledTimes(1);

    expect(decisions.map((d) => d.what)).toEqual(['preflight', 'download']);
    for (const d of decisions) expect(d.pages).toBe(100 + d.version);
    unsubscribe();
    handle.dispose();
  });

  it('reuses the imposed sheets the preflight decided from instead of imposing twice', async () => {
    const { client } = versionedEngine();
    const triggerDownload = vi.fn();
    const handle = createStudioStore({
      createClient: async () => client,
      localStorage: null,
      sessionStorage: null,
      triggerDownload,
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));
    await store.getState().requestExportPdf('imposed');
    expect(client.imposePdf).toHaveBeenCalledTimes(1);
    await store.getState().confirmExportPreflight();
    expect(client.imposePdf).toHaveBeenCalledTimes(1);
    expect(triggerDownload).toHaveBeenCalledTimes(1);
    handle.dispose();
  });

  it('does not export or open the preflight when the compile fails', async () => {
    const { client } = versionedEngine();
    vi.mocked(client.compileBook).mockRejectedValueOnce(new Error('Typst failed'));
    const triggerDownload = vi.fn();
    const handle = createStudioStore({
      createClient: async () => client,
      localStorage: null,
      sessionStorage: null,
      triggerDownload,
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));
    await store.getState().requestExportPdf('reading');
    expect(store.getState().exportPreflight).toBeNull();
    expect(triggerDownload).not.toHaveBeenCalled();
    expect(store.getState().compileState).toBe('error');
    expect(store.getState().lastError).toBe('Typst failed');
    handle.dispose();
  });

  const outputs: Record<string, (s: StudioStore) => Promise<unknown>> = {
    ...downloads,
    compile: (s) => s.compileActiveVolume(),
    sheets: (s) => s.imposeActiveVolume(),
  };
  it.each(Object.keys(outputs))('drops %s when the volume changes while patches flush', async (kind) => {
    const report = twoBooks();
    const { client } = versionedEngine();
    vi.mocked(client.importManuscript).mockResolvedValue(report);
    vi.mocked(client.inspectStructure).mockResolvedValue(report);
    let releasePatch = () => {};
    const patchHeld = new Promise<void>((resolve) => {
      releasePatch = resolve;
    });
    const setTypography = client.setTypography;
    vi.mocked(client.setTypography).mockImplementationOnce(async (...args) => {
      await patchHeld;
      return setTypography(...args);
    });
    const triggerDownload = vi.fn();
    const handle = createStudioStore({
      createClient: async () => client,
      localStorage: null,
      sessionStorage: null,
      triggerDownload,
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));
    expect(store.getState().activeVolumeId).toBe(1);

    void store.getState().updateTypography({ font_size_pt: 12.5 });
    const exporting = outputs[kind](store.getState());
    await store.getState().selectVolume(2);
    releasePatch();
    await exporting;

    expect(store.getState().exportPreflight).toBeNull();
    expect(client.compileBook).not.toHaveBeenCalled();
    expect(triggerDownload).not.toHaveBeenCalled();
    handle.dispose();
  });
});

/** Every way an Imposed PDF preflight closes, as the user's store action. */
const PREFLIGHT_EXITS: Record<string, (s: StudioStore) => Promise<unknown>> = {
  cancel: async (s) => s.cancelExportPreflight(),
  confirm: (s) => s.confirmExportPreflight(),
  'close book': (s) => s.closeProject(),
  'open another book': (s) =>
    s.importManuscript(makeFile('other.epub', [0x50, 0x4b, 0x03, 0x04])),
};

describe('a late export never closes or replaces a dialog opened while it ran', () => {
  const held = () => {
    let release!: () => void;
    const reply = new Promise<void>((resolve) => { release = resolve; });
    return { reply, release };
  };

  async function openBook() {
    const client = createMockClient();
    const triggerDownload = vi.fn();
    const handle = createStudioStore({
      createClient: async () => client, localStorage: null, sessionStorage: null, triggerDownload,
    });
    const state = handle.store.getState;
    await state().connectClient();
    await state().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));
    return { client, handle, state, triggerDownload };
  }

  it.each([
    ['no dialog', false],
    ['Book Options', true],
  ] as const)('an Imposed PDF download shows the sheets only when no dialog opened meanwhile (%s)', async (_name, dialog) => {
    const { client, handle, state, triggerDownload } = await openBook();
    const check = held();
    try {
      expect(state().ribbonTab).toBe('design');
      await state().requestExportPdf('imposed');
      expect(state().exportPreflight).toMatchObject({ kind: 'imposed' });
      client.checkLibrary = () => check.reply;
      const confirm = state().confirmExportPreflight();
      if (dialog) state().setBookOptionsOpen(true);
      check.release();
      await confirm;
      expect(triggerDownload).toHaveBeenCalledOnce();
      if (dialog) {
        expect(state().activeModal).toEqual({ kind: 'bookOptions' });
        expect(state().ribbonTab).toBe('design');
        expect(state().canvasView).toBe('spread');
      } else {
        expect(state().activeModal).toBeNull();
        expect(state().ribbonTab).toBe('print');
        expect(state().canvasView).toBe('imposed');
      }
    } finally {
      check.release();
      handle.dispose();
    }
  });

  it.each([null, 'bookOptions', 'signatures'] as const)(
    'a missing signature opens the Signatures dialog only when no other dialog opened meanwhile (%s)',
    async (opened) => {
      const { client, handle, state, triggerDownload } = await openBook();
      const check = held();
      try {
        client.checkLibrary = () => check.reply;
        const request = state().downloadSignaturePdf(BASE_SIGNATURE_PLAN.sheets_per_sig.length + 1);
        if (opened === 'bookOptions') state().setBookOptionsOpen(true);
        if (opened === 'signatures') state().setSignaturesDialogOpen(true);
        check.release();
        await request;
        expect(triggerDownload).not.toHaveBeenCalled();
        expect(state().exportPreflight).toBeNull();
        expect(state().activeModal?.kind).toBe(opened ?? 'signatures');
        if (opened === 'bookOptions') {
          expect(state().lastToast).toBe(defaultTranslator.t('toast.exportInterrupted'));
        }
      } finally {
        check.release();
        handle.dispose();
      }
    },
  );
});

describe('an Imposed PDF preflight holds the sheets it decided from only while it is open', () => {
  it('never renders a new, unreviewed file on confirmation if the sheets have gone away', async () => {
    const { client } = versionedEngine();
    const impose = vi.spyOn(client, 'imposePdf');
    const triggerDownload = vi.fn();
    const handle = createStudioStore({
      createClient: async () => client,
      localStorage: null,
      sessionStorage: null,
      triggerDownload,
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));
    await store.getState().requestExportPdf('imposed');
    expect(store.getState().exportPreflight?.imposed).toBeDefined();
    store.setState({ imposedOutput: null });
    await store.getState().confirmExportPreflight();
    expect(impose).toHaveBeenCalledTimes(1);
    expect(triggerDownload).not.toHaveBeenCalled();
    expect(store.getState().exportPreflight).toBeNull();
    expect(store.getState().toasts.at(-1)?.message).toBe(defaultTranslator.t('toast.exportInterrupted'));
    handle.dispose();
  });

  it.each(Object.keys(PREFLIGHT_EXITS))('releases them on %s', async (exit) => {
    const { client } = versionedEngine();
    const handle = createStudioStore({
      createClient: async () => client,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));
    await store.getState().requestExportPdf('imposed');
    const held = store.getState().exportPreflight?.imposed?.output;
    expect(held).toBeDefined();
    expect(held).toBe(store.getState().imposedOutput);

    await PREFLIGHT_EXITS[exit](store.getState());
    expect(store.getState().exportPreflight).toBeNull();
    handle.dispose();
  });
});

describe('warnings determine export severity and an open manuscript report counts all its notes', () => {
  const warning = (informational: boolean): StructuredWarning => ({
    code: 'general',
    message: informational ? 'note' : 'warning',
    informational,
    detail: informational
      ? { kind: 'export_webp_transcoded_to_png', count: 1 }
      : { kind: 'export_hidden_images_omitted', count: 1 },
  });
  const MIXES: Array<[number, number]> = [];
  for (const notes of [0, 1, 2]) for (const warnings of [0, 1, 2]) MIXES.push([notes, warnings]);

  it.each(MIXES)('%i notes and %i warnings', async (notes, warnings) => {
    const structured = [
      ...Array.from({ length: notes }, () => warning(true)),
      ...Array.from({ length: warnings }, () => warning(false)),
    ];
    const base = createMockClient();
    const download = vi.fn();
    let details = true;
    const client = createMockClient({
      exportManuscript: vi.fn(async (args) => ({
        ...(await base.exportManuscript(args)),
        warnings: structured.map((w) => w.message),
        structured_warnings: details ? structured : [],
      })),
      exportProjectArchiveWithReport: vi.fn(async () => ({
        bytes: new Uint8Array([1, 2, 3]),
        warnings: structured.map((w) => w.message),
        structured_warnings: structured,
      })),
      exportTestPrintPdf: async () => ({
        bytes: new Uint8Array([1, 2, 3]),
        structured_warnings: structured,
      }),
    });
    const handle = createStudioStore({
      createClient: async () => client,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: download,
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));

    await store.getState().exportManuscript({ format: 'markdown', scope: 'work' });
    const manuscript = store.getState().toasts.at(-1);
    expect(manuscript?.tone).toBe(warnings > 0 ? 'warn' : 'ok');
    if (warnings > 0) expect(manuscript?.message).toContain(`(${structured.length} note`);

    store.getState().setExportManuscriptOpen(true);
    const before = store.getState().toasts;
    const receipt = await store.getState().exportManuscript({ format: 'markdown', scope: 'work' });
    expect(download).toHaveBeenCalledTimes(2);
    expect(receipt?.filename).toBeTruthy();
    expect(receipt?.filename).toBe(download.mock.calls.at(-1)?.[1]);
    if (warnings > 0) {
      expect(store.getState().toasts).toEqual(before);
      // A legacy reply without renderable rows still needs a warning.
      details = false;
      await store.getState().exportManuscript({ format: 'markdown', scope: 'work' });
      expect(store.getState().toasts).not.toEqual(before);
      expect(store.getState().toasts.at(-1)?.tone).toBe('warn');
    } else {
      expect(store.getState().toasts).not.toEqual(before);
      expect(store.getState().toasts.at(-1)?.tone).toBe('ok');
    }
    store.getState().setExportManuscriptOpen(false);

    await store.getState().exportArchive();
    expect(store.getState().toasts.at(-1)?.tone).toBe(warnings > 0 ? 'warn' : 'ok');
    const proof = await store.getState().downloadTestPrint({ page: 1, imposedSheet: true });
    expect(proof?.warnings).toHaveLength(warnings);
    expect(store.getState().toasts.at(-1)?.tone).toBe(warnings > 0 ? 'warn' : 'ok');
    handle.dispose();
  });
});

describe('Typeset Full Book and Impose Sheets read as up to date only while running them changes nothing', () => {
  const setup = async () => {
    const { client } = versionedEngine();
    const handle = createStudioStore({
      createClient: async () => client,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    await handle.store.getState().connectClient();
    await handle.store
      .getState()
      .importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));
    return { client, handle, store: handle.store };
  };

  it('tracks the compile through compile, setting change, failure, and retry', async () => {
    const { client, handle, store } = await setup();
    expect(isCompileCurrent(store.getState())).toBe(false);

    await store.getState().compileActiveVolume();
    expect(isCompileCurrent(store.getState())).toBe(true);

    // A queued typography patch makes the compile stale before it lands.
    const pending = store.getState().updateTypography({ font_size_pt: 12.5 });
    expect(isCompileCurrent(store.getState())).toBe(false);
    await pending;
    expect(isCompileCurrent(store.getState())).toBe(false);

    // A failed compile leaves Typeset Full Book available to retry.
    vi.mocked(client.compileBook).mockRejectedValueOnce(new Error('Typst failed'));
    await store.getState().compileActiveVolume();
    expect(store.getState().compileState).toBe('error');
    expect(isCompileCurrent(store.getState())).toBe(false);

    await store.getState().compileActiveVolume();
    expect(isCompileCurrent(store.getState())).toBe(true);
    handle.dispose();
  });

  it('keeps Impose Sheets useful from another view and after a failed impose', async () => {
    const { client, handle, store } = await setup();
    await store.getState().compileActiveVolume();
    expect(isImposedViewCurrent(store.getState())).toBe(false);

    await store.getState().imposeActiveVolume();
    store.getState().setCanvasView('imposed');
    expect(isImposedViewCurrent(store.getState())).toBe(true);

    // From Spread or Text, imposing navigates to Sheets.
    store.getState().setCanvasView('spread');
    expect(isImposedViewCurrent(store.getState())).toBe(false);
    store.getState().setCanvasView('imposed');

    vi.mocked(client.imposePdf).mockRejectedValueOnce(new Error('impose failed'));
    await store.getState().imposeActiveVolume();
    expect(store.getState().compileState).toBe('error');
    expect(isImposedViewCurrent(store.getState())).toBe(false);

    // Export preflight over valid diagnostics under a failed impose settles without flashing compile.
    const states: string[] = [];
    const unsub = store.subscribe((s) => states.push(s.compileState));
    await store.getState().requestExportPdf('reading');
    unsub();
    expect(states).not.toContain('compiling');
    expect(store.getState().compileState).toBe('ready');
    handle.dispose();
  });

  it('keeps sheets stale and flushes auto-impose when a queued imposition patch collapses back to the in-flight value', async () => {
    vi.useFakeTimers();
    try {
      const base = createMockClient();
      let currentSettings = await base.getVolumeSettings(1);
      let resolveFirstPatch!: () => void;
      let patchCall = 0;
      const client = createMockClient({
        getVolumeSettings: vi.fn(async () => currentSettings),
        setImposition: vi.fn(async (_volId, patch) => {
          patchCall += 1;
          if (patchCall === 1) {
            await new Promise<void>((r) => {
              resolveFirstPatch = r;
            });
          }
          currentSettings = {
            ...currentSettings,
            imposition: {
              ...currentSettings.imposition,
              ...(patch.fold_marks !== undefined ? { fold_marks: patch.fold_marks } : {}),
            },
          };
          return currentSettings;
        }),
      });
      const handle = createStudioStore({
        createClient: async () => client,
        localStorage: null,
        sessionStorage: null,
        triggerDownload: vi.fn(),
      });
      const { store } = handle;
      await store.getState().connectClient();
      await store.getState().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));
      await store.getState().compileActiveVolume();
      await store.getState().imposeActiveVolume();
      store.getState().setCanvasView('imposed');
      expect(isImposedViewCurrent(store.getState())).toBe(true);
      vi.mocked(client.imposePdf).mockClear();

      // Toggle fold marks off (in flight), then back on and off again so the queued patch merges
      // to the same final state as the in-flight patch.
      const p1 = store.getState().updateImposition({ fold_marks: false });
      expect(isImposedViewCurrent(store.getState())).toBe(false);
      const p2 = store.getState().updateImposition({ fold_marks: true });
      const p3 = store.getState().updateImposition({ fold_marks: false });
      resolveFirstPatch();
      await Promise.all([p1, p2, p3]);

      // Until the scheduled auto-impose finishes, sheets are owed a re-impose and the button stays enabled.
      expect(store.getState().reimposeOwed).toBe(true);
      expect(isImposedViewCurrent(store.getState())).toBe(false);

      await vi.advanceTimersByTimeAsync(200);
      expect(client.imposePdf).toHaveBeenCalledTimes(1);
      expect(store.getState().reimposeOwed).toBe(false);
      expect(isImposedViewCurrent(store.getState())).toBe(true);
      handle.dispose();
    } finally {
      vi.useRealTimers();
    }
  });
});

describe('export preflight lists imposition warnings only for the Imposed PDF', () => {
  const CREEP: StructuredWarning = {
    code: 'creep_excessive',
    message: 'creep exceeds the inner margin',
    informational: false,
    detail: { kind: 'creep_excessive', creep_mm: 6.5, margin_inner_mm: 8 },
  };

  it.each(['reading', 'imposed'] as const)('%s export', async (kind) => {
    const base = createMockClient();
    const client = createMockClient({
      compileBook: vi.fn(async () => {
        const out = await base.compileBook(1);
        return { ...out, diagnostics: { ...out.diagnostics, structured_warnings: [CREEP] } };
      }),
    });
    const triggerDownload = vi.fn();
    const handle = createStudioStore({
      createClient: async () => client,
      localStorage: null,
      sessionStorage: null,
      triggerDownload,
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));

    await store.getState().requestExportPdf(kind);
    if (kind === 'reading') {
      // A Reading PDF is never imposed: a creep warning is no reason to stop its download.
      expect(store.getState().exportPreflight).toBeNull();
      expect(triggerDownload).toHaveBeenCalledTimes(1);
    } else {
      expect(store.getState().exportPreflight?.kind).toBe('imposed');
      expect(triggerDownload).not.toHaveBeenCalled();
    }
    handle.dispose();
  });
});

describe('export retries, signature preflight, and no-op preset application', () => {
  it.each([
    ['duplex', ''],
    ['manual_duplex', '-manual'],
    ['fronts_only', '-fronts'],
    ['backs_only', '-backs'],
  ] as const)('keeps %s downloads identifiable across all imposed exports', async (mode, pass) => {
    const settings = makeTestVolumeSettings();
    settings.imposition.duplex_mode = mode;
    const client = createMockClient({ getVolumeSettings: async () => settings });
    const triggerDownload = vi.fn();
    const handle = createStudioStore({
      createClient: async () => client, localStorage: null, sessionStorage: null, triggerDownload,
    });
    const state = handle.store.getState;
    try {
      await state().connectClient();
      await state().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));
      await state().requestExportPdf('imposed');
      await answerPrintCheck(state);
      await state().downloadSignaturePdf(1);
      await state().downloadAllSignaturesZip();
      expect(triggerDownload.mock.calls.map(([, name]) => name)).toEqual([
        `sample-book-vol1-imposed${pass}-a4.pdf`,
        `sample-book-vol1-sig1${pass}.pdf`,
        `sample-book-vol1-signatures${pass}.zip`,
      ]);
    } finally {
      handle.dispose();
    }
  });

  it('retries lost sheets but requires a fresh download request after a user edit', async () => {
    const base = createMockClient();
    const triggerDownload = vi.fn();
    let handleRef: ReturnType<typeof createStudioStore> | null = null;
    const client = createMockClient({
      compileBook: vi.fn(async (volId) => {
        const out = await base.compileBook(volId);
        // Simulate a change invalidating the compile right before compileBook resolves on every round.
        handleRef?.store.setState({ diagnostics: null, compileState: 'idle' });
        return out;
      }),
      imposePdf: vi.fn(async (volId) => {
        const out = await base.imposePdf(volId);
        // Simulate a change clearing diagnostics during impose on every round.
        handleRef?.store.setState({ diagnostics: null, imposedOutput: null });
        return out;
      }),
    });
    const handle = createStudioStore({
      createClient: async () => client,
      localStorage: null,
      sessionStorage: null,
      triggerDownload,
    });
    handleRef = handle;
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));

    // Case 1: compile keeps becoming stale during impose on all 3 rounds.
    vi.mocked(client.compileBook).mockImplementation(async (volId) => base.compileBook(volId));
    await store.getState().requestExportPdf('imposed');
    expect(client.imposePdf).toHaveBeenCalledTimes(3);
    expect(triggerDownload).not.toHaveBeenCalled();
    expect(store.getState().exportPreflight).toBeNull();
    expect(store.getState().toasts.at(-1)).toMatchObject({
      tone: 'warn',
      message: defaultTranslator.t('toast.exportInterrupted'),
    });

    // A new edit is a new decision even if compiling some later revision would succeed.
    let compileRound = 0;
    vi.mocked(client.compileBook).mockImplementation(async (volId) => {
      compileRound += 1;
      const out = await base.compileBook(volId);
      void store.getState().updateTypography({ chapter_after_space_mm: 10 + compileRound }, false);
      return out;
    });
    store.setState({ diagnostics: null, toasts: [] });
    await store.getState().requestExportPdf('reading');
    expect(compileRound).toBe(1);
    expect(store.getState().compileState).not.toBe('compiling');
    expect(triggerDownload).not.toHaveBeenCalled();
    expect(store.getState().exportPreflight).toBeNull();
    expect(store.getState().toasts.at(-1)).toMatchObject({
      tone: 'warn',
      message: defaultTranslator.t('toast.exportInterrupted'),
    });
    vi.mocked(client.compileBook).mockImplementation((volId) => base.compileBook(volId));
    await store.getState().requestExportPdf('reading');
    expect(triggerDownload).toHaveBeenCalledOnce();
    expect(store.getState().compileState).toBe('ready');
    handle.dispose();
  });

  it('gates signature PDF and all-signatures ZIP downloads through export preflight', async () => {
    const { client } = versionedEngine();
    const triggerDownload = vi.fn();
    const handle = createStudioStore({
      createClient: async () => client,
      localStorage: null,
      sessionStorage: null,
      triggerDownload,
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));

    // Craft warning present: single signature download pauses on preflight, then downloads on confirm.
    store.getState().setSignaturesDialogOpen(true);
    await store.getState().downloadSignaturePdf(1);
    expect(triggerDownload).not.toHaveBeenCalled();
    expect(store.getState().exportPreflight).toMatchObject({
      kind: 'imposed',
      delivery: { type: 'signature', signatureIndex: 1 },
    });
    await store.getState().confirmExportPreflight();
    expect(store.getState().exportPreflight).toBeNull();
    expect(triggerDownload).toHaveBeenCalledTimes(1);
    expect(client.imposePdf).toHaveBeenCalledWith(1, 1);

    // Craft warning present: all-signatures ZIP pauses on preflight; cancel aborts, confirm downloads.
    await store.getState().downloadAllSignaturesZip();
    expect(triggerDownload).toHaveBeenCalledTimes(1);
    expect(store.getState().exportPreflight).toMatchObject({
      kind: 'imposed',
      delivery: { type: 'all_signatures_zip' },
    });
    store.getState().cancelExportPreflight();
    expect(store.getState().exportPreflight).toBeNull();
    expect(triggerDownload).toHaveBeenCalledTimes(1);

    await store.getState().downloadAllSignaturesZip();
    await store.getState().confirmExportPreflight();
    expect(triggerDownload).toHaveBeenCalledTimes(2);
    expect(client.exportAllSignaturesZip).toHaveBeenCalledWith(1);
    handle.dispose();
  });

  it.each(['signature', 'zip'] as const)(
    'keeps %s conversion warnings with the inspected bytes and releases them on exit',
    async (kind) => {
      const warning: StructuredWarning = {
        code: 'dropped_content', message: 'Missing printable annotation', page: 6, informational: false,
      };
      const render = vi.fn(() => ({ bytes: new Uint8Array([6]), structured_warnings: [warning] }));
      const client = createMockClient({
        imposePdf: async () => {
          const { bytes, structured_warnings } = render();
          return { pdfBytes: bytes, warnings: [], structured_warnings };
        },
        exportAllSignaturesZip: async () => render(),
      });
      const triggerDownload = vi.fn();
      const handle = createStudioStore({
        createClient: async () => client, localStorage: null, sessionStorage: null, triggerDownload,
      });
      const { getState, setState } = handle.store;
      const request = () => kind === 'signature'
        ? getState().downloadSignaturePdf(1) : getState().downloadAllSignaturesZip();
      try {
        await getState().connectClient();
        await getState().importManuscript(makeFile('stamps.epub', [0x50, 0x4b, 0x03, 0x04]));
        getState().setSignaturesDialogOpen(true);
        setState({ reimposeOwed: true });
        await request();
        const first = getState().exportPreflight?.delivery?.file;
        expect(first?.structured_warnings).toEqual([warning]);
        getState().cancelExportPreflight();
        expect(getState().exportPreflight).toBeNull();
        await request();
        const second = getState().exportPreflight?.delivery?.file;
        expect(second?.bytes).not.toBe(first?.bytes);
        expect(triggerDownload).not.toHaveBeenCalled();
        await getState().confirmExportPreflight();
        expect(render).toHaveBeenCalledTimes(2);
        expect(triggerDownload).toHaveBeenCalledTimes(1);
        expect(triggerDownload.mock.calls[0][0]).toBe(second?.bytes);
        expect(getState().exportPreflight).toBeNull();
      } finally {
        handle.dispose();
      }
    },
  );

  it.each(['back_page_clipped', 'creep_clips_page', 'text_outside_trim'] as const)(
    '%s stops only the affected files, even on direct confirmation',
    async (code) => {
      const warning: StructuredWarning = {
        code, message: 'Hidden page', page: 20, informational: false,
        detail: code === 'back_page_clipped'
          ? { kind: code, side: 'back', horizontal: true, vertical: false, hidden_signatures: [2], fields: ['back_offset_x_mm'], ink_unknown: false }
          : code === 'creep_clips_page'
            ? { kind: code, loss_mm: 10, hidden_signatures: [2] }
            : { kind: code, sample: 'Title', signatures: [2] },
      };
      const base = createMockClient();
      // Two signatures: the warning hides a page of the second only.
      const signature_plan = { ...BASE_SIGNATURE_PLAN, sheets_per_sig: [2, 2] };
      const client = createMockClient({
        compileBook: async () => {
          const out = await base.compileBook(1);
          return { ...out, diagnostics: { ...out.diagnostics, signature_plan, structured_warnings: [warning] } };
        },
        imposePdf: async (volId, signature) => ({ ...await base.imposePdf(volId, signature), plan: signature_plan }),
      });
      const triggerDownload = vi.fn();
      const handle = createStudioStore({
        createClient: async () => client,
        localStorage: null,
        sessionStorage: null,
        triggerDownload,
      });
      const { getState } = handle.store;
      await getState().connectClient();
      await getState().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));
      for (const request of [
        () => getState().requestExportPdf('imposed'),
        () => getState().downloadSignaturePdf(2),
        () => getState().downloadAllSignaturesZip(),
      ]) {
        await request();
        await getState().confirmExportPreflight();
        expect(getState().exportPreflight?.kind).toBe('imposed');
        expect(triggerDownload).not.toHaveBeenCalled();
        getState().cancelExportPreflight();
      }
      await getState().downloadSignaturePdf(1);
      await getState().confirmExportPreflight();
      expect(triggerDownload).toHaveBeenCalledTimes(1);
      await getState().requestExportPdf('reading');
      if (code === 'text_outside_trim') {
        await getState().confirmExportPreflight();
        expect(getState().exportPreflight?.kind).toBe('reading');
        expect(triggerDownload).toHaveBeenCalledTimes(1);
      } else {
        expect(triggerDownload).toHaveBeenCalledTimes(2);
      }
      handle.dispose();
    },
  );

  it('gates direct signature exports on open text drafts when Signatures Map is not open', async () => {
    const client = createMockClient();
    const triggerDownload = vi.fn();
    const handle = createStudioStore({
      createClient: async () => client,
      localStorage: null,
      sessionStorage: null,
      triggerDownload,
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));
    store.getState().setTextDraft('1:0', 'Unsaved draft');

    await store.getState().downloadSignaturePdf(1);
    expect(triggerDownload).not.toHaveBeenCalled();
    expect(store.getState().exportPreflight).toMatchObject({
      kind: 'imposed',
      delivery: { type: 'signature', signatureIndex: 1 },
    });
    await store.getState().confirmExportPreflight();
    expect(triggerDownload).toHaveBeenCalledTimes(1);
    handle.dispose();
  });

  it('skips structure refresh, snapshot, and recompile when applyPreset updates zero volumes', async () => {
    const base = createMockClient();
    const client = createMockClient({
      applyPreset: vi.fn(async () => ({
        preset_name: 'Already Applied',
        volumes_updated: [],
        kept: [],
        direction_applied: false,
        pdf_imposition_only: false,
        state_version: 1,
        warnings: [],
        structured_warnings: [],
      })),
      compileBook: vi.fn(async (volId) => base.compileBook(volId)),
    });
    const handle = createStudioStore({
      createClient: async () => client,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));
    await store.getState().compileActiveVolume();
    const diagBefore = store.getState().diagnostics;

    vi.mocked(client.inspectStructure).mockClear();
    vi.mocked(client.getVolumeSettings).mockClear();
    vi.mocked(client.previewChapterSvg).mockClear();
    vi.mocked(client.compileBook).mockClear();

    const applied = await store.getState().applyPreset('{"schema_version":1}');
    expect(applied?.volumes_updated).toEqual([]);
    expect(client.inspectStructure).not.toHaveBeenCalled();
    expect(client.getVolumeSettings).not.toHaveBeenCalled();
    expect(client.previewChapterSvg).not.toHaveBeenCalled();
    expect(client.compileBook).not.toHaveBeenCalled();
    expect(store.getState().diagnostics).toBe(diagBefore);
    expect(store.getState().hasUnsavedChanges).toBe(false);
    handle.dispose();
  });

  it.each(['success', 'failure'])('ignores late PDF preset compile %s after the book changed', async (result) => {
    let releaseCompile!: () => void;
    const base = createMockClient();
    const pdfReport = await base.importPdf('scan.pdf', new Uint8Array([0x25, 0x50, 0x44, 0x46]));
    const staleDiag = (await base.compileBook(1)).diagnostics;
    const freshDiag = { ...staleDiag, total_pages: 42 };
    let compileCalls = 0;
    const client = createMockClient({
      importPdf: vi.fn(async () => pdfReport),
      inspectStructure: vi.fn(async () => pdfReport),
      compileBook: vi.fn(async () => {
        compileCalls += 1;
        if (compileCalls === 1) {
          return { diagnostics: staleDiag, pdfBytes: new Uint8Array([1]) };
        }
        await new Promise<void>((resolve) => {
          releaseCompile = resolve;
        });
        if (result === 'failure') throw new Error('superseded compile');
        return { diagnostics: freshDiag, pdfBytes: new Uint8Array([2]) };
      }),
    });
    const handle = createStudioStore({
      createClient: async () => client,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importPdf(makeFile('scan.pdf', [0x25, 0x50, 0x44, 0x46]));
    expect(store.getState().diagnostics?.total_pages).toBe(staleDiag.total_pages);

    const applying = store.getState().applyPreset('{"schema_version":1}');
    await vi.waitFor(() => expect(compileCalls).toBe(2));
    // Active volume changes while PDF preset compile is in flight.
    store.setState({ activeVolumeId: 2 });
    releaseCompile();
    await applying;
    expect(store.getState().diagnostics?.total_pages).toBe(staleDiag.total_pages);
    expect(store.getState().lastError).toBeNull();
    expect(store.getState().compileState).toBe('ready');
    handle.dispose();
  });
});
