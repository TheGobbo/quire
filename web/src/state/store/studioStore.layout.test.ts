import { describe, expect, it, vi } from 'vitest';
import {
  BeforeCommandError,
  QuireError,
  type ImposedOutput,
  type QuireClient,
  type SettingResetFields,
  type StructuredWarning,
  type TypographyPatch,
  type VolumeSettingsView,
} from '@/client/types';
import { decodeOutputSide } from '@/features/canvas/spreadMath';
import { defaultTranslator } from '@/i18n';
import { createStudioStore } from './createStudioStore';
import { applyOptimisticImposition, applyOptimisticTypography, isImposedViewCurrent, selectCurrentSheets } from './helpers';
import { renderedSheets } from './renderedSheets';
import { BASE_SIGNATURE_PLAN, makeTestImageDiagnostic, makeTestVolumeSettings } from './testFixtures';
import { answerPrintCheck, createMockClient, makeEpubReport, makeFile } from './testHarness';
import type { StudioStore } from './types';

async function openImposeOptions() {
  let settings = makeTestVolumeSettings();
  const client = createMockClient({
    getVolumeSettings: vi.fn(async () => settings),
    setImposition: vi.fn(async (_id, patch) => {
      settings = applyOptimisticImposition(settings, patch);
      return settings;
    }),
  });
  const handle = createStudioStore({
    createClient: async () => client,
    localStorage: null,
    sessionStorage: null,
    triggerDownload: vi.fn(),
  });
  const state = handle.store.getState;
  await state().connectClient();
  await state().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));
  state().setImposeOptionsOpen(true);
  vi.mocked(client.inspectStructure).mockClear();
  return { handle, client, state };
}

async function openTypographyQueue(refuse: (patch: TypographyPatch) => boolean | Promise<boolean>) {
  const ctx = await openImposeOptions();
  const { client, state } = ctx;
  state().setImposeOptionsOpen(false);
  let saved = state().volumeSettings!;
  const applied: TypographyPatch[] = [];
  vi.mocked(client.getVolumeSettings).mockImplementation(async () => saved);
  const calls = vi.mocked(client.setTypography).mockImplementation(async (_, patch) => {
    if (await refuse(patch)) throw new QuireError('Rejected setting', 'invalid_input');
    applied.push(patch);
    saved = { ...applyOptimisticTypography(saved, patch), state_version: saved.state_version + 1 };
    return saved;
  });
  const edit = (patch: TypographyPatch) => state().updateTypography(patch, false);
  return { ...ctx, calls, applied, edit, saved: () => saved };
}

/** Two books with one-sided sheets on screen, in an engine that versions every write as the core does. */
async function openVersionedBook() {
  let saved: VolumeSettingsView = {
    ...applyOptimisticImposition(makeTestVolumeSettings(), { duplex_mode: 'fronts_only' }),
    non_default: { typography: ['font_size_pt'], imposition: ['duplex_mode'] },
  };
  const commit = (next: VolumeSettingsView) => {
    saved = { ...next, state_version: saved.state_version + 1 };
    return saved;
  };
  // A patch that changes nothing commits nothing, but its reply still carries the live settings.
  const write = (volume_id: number, next: VolumeSettingsView) =>
    ({ ...(JSON.stringify(next) === JSON.stringify(saved) ? saved : commit(next)), volume_id });
  const report = makeEpubReport();
  report.volumes = [1, 2].map((id) => ({
    ...report.volumes[0]!, volume_id: id, first_node: id, last_node: id, node_ids: [id],
  }));
  const client = createMockClient({
    importManuscript: async () => report,
    inspectStructure: vi.fn(async () => ({ ...report, state_version: saved.state_version })),
    checkLibrary: vi.fn(async () => undefined),
    getVolumeSettings: vi.fn(async (volume_id) => ({ ...saved, volume_id })),
    setTypography: vi.fn(async (volume_id, patch) => write(volume_id, applyOptimisticTypography(saved, patch))),
    setImposition: async (volume_id, patch) => write(volume_id, applyOptimisticImposition(saved, patch)),
    resetSettings: vi.fn(async (volume_id, { typography, imposition }) => {
      const page = typography?.length ? applyOptimisticTypography(saved, { font_size_pt: 10 }) : saved;
      return write(volume_id, imposition?.length ? applyOptimisticImposition(page, { duplex_mode: 'duplex' }) : page);
    }),
    configureImage: async () => {
      commit(saved);
      return { ...makeTestImageDiagnostic(), caption_override: null };
    },
    nudgeTrailingPages: async ({ volumeId }) => ({
      dry_run: false, volume_id: volumeId, state_version: commit(saved).state_version,
      before_pages: 8, after_pages: 8, before_sheets: 2, after_sheets: 2,
      before_short_trailing: 1, after_short_trailing: 0,
      actions: [{
        node_id: 1, title: 'Chapter 1', before_trailing_lines: 2,
        leading_delta_pt: -0.5, tracking_em: 0, resolved: true,
      }],
    }),
    // The ink names the pass it was rendered for.
    imposePdf: vi.fn(async () => ({
      pdfBytes: new TextEncoder().encode(saved.imposition.duplex_mode), warnings: [], plan: BASE_SIGNATURE_PLAN,
    })),
  });
  const triggerDownload = vi.fn();
  const handle = createStudioStore({
    createClient: async () => client, localStorage: null, sessionStorage: null, triggerDownload,
  });
  const state = handle.store.getState;
  await state().connectClient();
  await state().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));
  state().setRibbonTab('print');
  await state().imposeActiveVolume();
  return { handle, client, state, triggerDownload, saved: () => saved };
}

/** Keeps back a reply the engine already computed, the way Local Native can deliver it after later ones. */
function holdReply<A extends unknown[], R>(call: (...args: A) => Promise<R>, skip = 0) {
  const action = vi.mocked(call);
  const answer = action.getMockImplementation()!;
  let release!: () => void;
  const released = new Promise<void>((resolve) => { release = resolve; });
  let enter!: () => void;
  const entered = new Promise<void>((resolve) => { enter = resolve; });
  for (let i = 0; i < skip; i += 1) action.mockImplementationOnce(answer);
  action.mockImplementationOnce(async (...args) => {
    const reply = await answer(...args);
    enter();
    await released;
    return reply;
  });
  return { entered, release };
}

const inkedPass = (sheets?: ImposedOutput | null) => sheets && new TextDecoder().decode(sheets.pdfBytes);

describe('Output tracks the accepted book revision', () => {
  it.each([1, undefined])('only retires submitted override fields when clearing %s', async (nodeId) => {
    const { handle, state } = await openImposeOptions();
    try {
      const edit = state().setInspectorOverrideDraft;
      edit(1, { leading_delta_pt: 1.5, drop_cap_asset: null });
      edit(2, { tracking_em: 0.03 });
      const submitted = state().inspectorOverrideDrafts;
      expect(submitted[1].drop_cap_asset).toEqual({ drop_cap_asset: null });
      // Tracking was edited while leading was saving. After Undo, only tracking may be reapplied.
      edit(1, { tracking_em: 0.02 });
      edit(2, { leading_delta_pt: 0 });
      edit(3, { leading_delta_pt: 0.5 });
      state().clearInspectorOverrideDrafts(submitted, nodeId);
      expect(state().inspectorOverrideDrafts).toEqual({
        1: { tracking_em: { tracking_em: 0.02 } },
        2: { ...(nodeId !== undefined && submitted[2]), leading_delta_pt: { leading_delta_pt: 0 } },
        3: { leading_delta_pt: { leading_delta_pt: 0.5 } },
      });
      // The same value can be a new edit, even when a new book reuses a node ID.
      const before = state().inspectorOverrideDrafts;
      edit(1, { tracking_em: 0.02 });
      state().clearInspectorOverrideDrafts(before, nodeId);
      expect(state().inspectorOverrideDrafts[1]).toEqual(before[1]);
      state().clearInspectorOverrideDrafts(state().inspectorOverrideDrafts, 1);
      expect(state().inspectorOverrideDrafts[1]).toBeUndefined();
    } finally {
      handle.dispose();
    }
  });

  it.each(['typography', 'imposition'] as const)(
    'keeps newer settings when the %s reply arrives after the other control changed',
    async (late) => {
      const { handle, state, client } = await openImposeOptions();
      let release!: () => void;
      const held = new Promise<void>((resolve) => { release = resolve; });
      try {
        state().setImposeOptionsOpen(false);
        let settings = state().volumeSettings!;
        let version = settings.state_version;
        vi.mocked(client.setTypography).mockImplementation(async (_id, patch) => {
          const result = { ...applyOptimisticTypography(settings, patch), state_version: ++version };
          settings = result;
          if (late === 'typography') await held;
          return result;
        });
        vi.mocked(client.setImposition).mockImplementation(async (_id, patch) => {
          const result = { ...applyOptimisticImposition(settings, patch), state_version: ++version };
          settings = result;
          if (late === 'imposition') await held;
          return result;
        });
        const type = () => state().updateTypography({ font_size_pt: 17 });
        const fold = () => state().updateImposition({ duplex_mode: 'backs_only' });
        const first = late === 'typography' ? type() : fold();
        await (late === 'typography' ? fold() : type());
        release();
        expect(await first).toBe(true);
        expect(state().volumeSettings).toEqual(settings);
      } finally {
        release();
        handle.dispose();
      }
    },
  );

  it.each([
    ['layout', 'spread'], ['layout', 'text'], ['page range', 'spread'], ['page range', 'text'],
  ] as const)('keeps a way back after changing %s during an Inspector %s visit', async (kind, view) => {
    const { handle, state } = await openImposeOptions();
    try {
      state().setImposeOptionsOpen(false);
      await state().compileActiveVolume();
      state().setInspectorPeek({
        section: 'widows', index: 1,
        items: [1, 2].map((page) => view === 'spread'
          ? { kind: 'spread', page }
          : { kind: 'text', nodeId: 1, blockIndex: page - 1 }),
      });
      const anotherBook = await state().updateTypography({ font_size_pt: 14 }, false, { volumeId: 2 });
      expect(anotherBook).toBe(true);
      expect(state().inspectorPeek?.items).toHaveLength(2);
      const saved = kind === 'layout'
        ? await state().updateTypography({ font_size_pt: 15 }, false)
        : await state().updateImposition({ page_range: '1' });
      expect(saved).toBe(true);
      expect(state().inspectorPeek?.items).toEqual([]);
      state().returnToInspectorFromPeek();
      expect(state().inspectorOpen).toBe(true);
      expect(state().inspectorReveal).toBeNull();
    } finally {
      handle.dispose();
    }
  });

  it.each([
    ['undo', 'inspectStructure'], ['undo', 'getVolumeSettings'],
    ['redo', 'inspectStructure'], ['redo', 'getVolumeSettings'],
    ['applyPreset', 'inspectStructure'], ['applyPreset', 'getVolumeSettings'],
  ] as const)('requires the actual PDF pass after %s loses %s', async (action, read) => {
    const client = createMockClient();
    const pdf = await client.importPdf('book.pdf', new Uint8Array());
    vi.mocked(client.inspectStructure).mockResolvedValue(pdf);
    const triggerDownload = vi.fn();
    const handle = createStudioStore({
      createClient: async () => client, localStorage: null, sessionStorage: null, triggerDownload,
    });
    const state = handle.store.getState;
    try {
      await state().connectClient();
      await state().importPdf(makeFile('book.pdf', '%PDF-1.7\n'));
      const next = applyOptimisticImposition(state().volumeSettings!, { duplex_mode: 'backs_only' });
      const lost = new QuireError('offline', 'network_error');
      vi.mocked(client[read]).mockRejectedValueOnce(lost);
      vi.mocked(client.getVolumeSettings).mockRejectedValue(lost);
      if (action === 'applyPreset') await state().applyPreset('{}');
      else await state()[action]();
      expect(state().imposedOutput).toBeNull();
      await state().requestExportPdf('imposed');
      expect(triggerDownload).not.toHaveBeenCalled();
      vi.mocked(client.getVolumeSettings).mockResolvedValue(next);
      await state().requestExportPdf('imposed');
      await answerPrintCheck(state);
      expect(state().volumeSettings).toEqual(next);
      expect(triggerDownload).toHaveBeenCalledTimes(1);
      expect(triggerDownload.mock.calls[0]?.[1]).toContain('-backs-');
      expect(client[action]).toHaveBeenCalledTimes(1);
    } finally {
      handle.dispose();
    }
  });

  it.each([
    ['undo', 'compileBook'],
    ['redo', 'compileBook'],
    ['applyPreset', 'compileBook'],
    ['undo', 'imposePdf'],
    ['redo', 'imposePdf'],
  ] as const)('lets a PDF retry after %s succeeds but %s fails', async (action, failed) => {
    const client = createMockClient();
    const pdf = await client.importPdf('book.pdf', new Uint8Array());
    vi.mocked(client.inspectStructure).mockResolvedValue(pdf);
    const handle = createStudioStore({
      createClient: async () => client, localStorage: null, sessionStorage: null, triggerDownload: vi.fn(),
    });
    const state = handle.store.getState;
    try {
      await state().connectClient();
      await state().importPdf(makeFile('book.pdf', '%PDF-1.7\n'));
      expect(isImposedViewCurrent(state())).toBe(true);
      const before = state().imposedOutput;
      const next = applyOptimisticImposition(state().volumeSettings!, { format: 'quarto' });
      vi.mocked(client.getVolumeSettings).mockResolvedValue(next);
      vi.mocked(client[failed]).mockRejectedValueOnce(new Error('refresh failed'));
      if (action === 'applyPreset') await state().applyPreset('{}');
      else await state()[action]();
      expect(state().volumeSettings?.imposition.format).toBe('quarto');
      expect(state().imposedOutput).toBeNull();
      expect(state().compileState).toBe('error');
      expect(isImposedViewCurrent(state())).toBe(false);
      const retried = await state().imposeActiveVolume();
      expect(retried).not.toBe(before);
      expect(state().imposedOutput).toBe(retried);
      expect(isImposedViewCurrent(state())).toBe(true);
    } finally {
      handle.dispose();
    }
  });

  it.each(['PDF open', 'book switch'] as const)(
    'replaces interrupted first sheets when a setting changes during %s',
    async (kind) => {
      let settings = makeTestVolumeSettings();
      const report = makeEpubReport();
      report.volumes = [1, 2].map((id) => ({
        ...report.volumes[0]!, volume_id: id, first_node: id, last_node: id, node_ids: [id],
      }));
      const client = createMockClient({
        importManuscript: async () => report,
        getVolumeSettings: async (id) => ({ ...settings, volume_id: id }),
        setImposition: async (id, patch) => {
          settings = { ...applyOptimisticImposition(settings, patch), volume_id: id };
          return settings;
        },
      });
      const handle = createStudioStore({
        createClient: async () => client, localStorage: null, sessionStorage: null, triggerDownload: vi.fn(),
      });
      const state = handle.store.getState;
      let release!: () => void;
      const held = new Promise<void>((resolve) => { release = resolve; });
      let releaseRetry!: () => void;
      const retry = new Promise<void>((resolve) => { releaseRetry = resolve; });
      try {
        await state().connectClient();
        if (kind === 'book switch') {
          await state().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));
          state().setCanvasView('imposed');
          await state().imposeActiveVolume();
        }
        const impose = vi.mocked(client.imposePdf);
        const render = impose.getMockImplementation()!;
        impose.mockClear().mockImplementationOnce(async (...args) => {
          const oldSheets = await render(...args);
          await held;
          return oldSheets;
        }).mockImplementationOnce(async (...args) => {
          const interim = await render(...args);
          await retry;
          return interim;
        });
        const opening = kind === 'PDF open'
          ? state().importDroppedFile(makeFile('book.pdf', '%PDF-1.7\n'))
          : state().selectVolume(2);
        await vi.waitFor(() => expect(impose).toHaveBeenCalledTimes(1));
        expect(state().compileState).toBe('imposing');
        expect(await state().updateImposition({ fold_marks: false })).toBe(true);
        release();
        await opening;
        await vi.waitFor(() => expect(impose).toHaveBeenCalledTimes(2));
        expect(await state().updateImposition({ back_offset_x_mm: 2 })).toBe(true);
        releaseRetry();
        await vi.waitFor(() => expect(impose).toHaveBeenCalledTimes(3));
        await vi.waitFor(() => expect(state().compileState).toBe('ready'));
        expect(state().volumeSettings?.imposition.fold_marks).toBe(false);
        expect(state().imposedOutput).not.toBeNull();
        expect(state().volumeSettings?.imposition.back_offset_x_mm).toBe(2);
        expect(state().lastError).toBeNull();
      } finally {
        release();
        releaseRetry();
        handle.dispose();
      }
    },
  );

  it.each(['refused', 'unchanged'])(
    'retires the old PDF when an override is followed by a %s ribbon change',
    async (tail) => {
      const { handle, client, state } = await openImposeOptions();
      try {
        state().setImposeOptionsOpen(false);
        await state().compileActiveVolume();
        const setter = vi.mocked(client.setTypography);
        const write = setter.getMockImplementation()!;
        const first = write(1, { chapter_overrides: { 1: { leading_delta_pt: 0.2, tracking_em: 0 } } });
        setter.mockReturnValueOnce(first);
        if (tail === 'refused') setter.mockRejectedValueOnce(new Error('rejected'));
        else setter.mockReturnValueOnce(first);
        const override = state().updateTypography(
          { chapter_overrides: { 1: { leading_delta_pt: 0.2, tracking_em: 0 } } },
          true, { recompileIfCompiled: true },
        );
        const ribbon = state().updateTypography({ font_size_pt: tail === 'refused' ? 80 : 11 });
        expect(await Promise.all([override, ribbon])).toEqual([true, tail === 'unchanged']);
        expect(state().compileState).not.toBe('compiling');
        expect(state().compiledPdfBytes).toBeNull();
        await state().requestExportPdf('reading');
        expect(client.compileBook).toHaveBeenCalledTimes(2);
      } finally {
        handle.dispose();
      }
    },
  );

  const outputs = [
    'compile', 'sheets', 'imposed PDF', 'cached PDF', 'signature', 'zip', 'test print', 'calibration',
  ] as const;
  const edits = ['committed', 'pending pass', 'pending refusal'] as const;
  it.each(outputs.flatMap((kind) => edits.map((edit) => ({ kind, edit }))))(
    'drops $kind responses when an edit overlaps rendering ($edit)',
    async ({ kind, edit }) => {
      const triggerDownload = vi.fn();
      const client = createMockClient({ getCompiledPdf: vi.fn(async () => new Uint8Array([1])) });
      const handle = createStudioStore({
        createClient: async () => client, localStorage: null, sessionStorage: null, triggerDownload,
      });
      const state = handle.store.getState;
      let release!: () => void;
      const pending = new Promise<void>((resolve) => { release = resolve; });
      let settle!: () => void;
      const writing = new Promise<void>((resolve) => { settle = resolve; });
      try {
        await state().connectClient();
        await state().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));
        if (kind !== 'compile') await state().compileActiveVolume();
        if (kind === 'cached PDF') handle.store.setState({ compiledPdfBytes: null });
        const delay = <A extends unknown[], R>(fn: (...args: A) => Promise<R>) => {
          const action = vi.mocked(fn);
          const original = action.getMockImplementation()!;
          action.mockClear().mockImplementationOnce(async (...args) => {
            const result = await original(...args);
            await pending;
            return result;
          });
          return action;
        };
        const request = () => {
          switch (kind) {
            case 'compile': return [delay(client.compileBook), state().compileActiveVolume()] as const;
            case 'sheets': return [delay(client.imposePdf), state().imposeActiveVolume()] as const;
            case 'imposed PDF': return [delay(client.imposePdf), state().requestExportPdf('imposed')] as const;
            case 'zip': return [delay(client.exportAllSignaturesZip), state().downloadAllSignaturesZip()] as const;
            case 'calibration': return [delay(client.calibrationSheetPdf), state().downloadCalibrationSheet()] as const;
            case 'cached PDF': return [delay(client.getCompiledPdf!), state().downloadReadingPdf()] as const;
            case 'signature': return [delay(client.imposePdf), state().downloadSignaturePdf(1)] as const;
            case 'test print': return [delay(client.exportTestPrintPdf), state().downloadTestPrint({ page: 1, imposedSheet: false })] as const;
          }
        };
        const [action, done] = request();
        await vi.waitFor(() => expect(action).toHaveBeenCalled());
        const before = state().volumeSettings!;
        vi.mocked(client.setImposition).mockImplementationOnce(async (_id, patch) => {
          await writing;
          return applyOptimisticImposition(before, patch);
        });
        if (edit === 'pending refusal') {
          vi.mocked(client.setTypography).mockImplementationOnce(async () => {
            await writing;
            throw new QuireError('refused', 'invalid_input');
          });
        }
        const changed = edit === 'pending pass'
          ? state().updateImposition({ duplex_mode: 'backs_only' })
          : state().updateTypography({ font_size_pt: 14 }, false);
        if (edit === 'committed') await changed;
        release();
        await done;
        expect(triggerDownload).not.toHaveBeenCalled();
        expect(state().exportPreflight).toBeNull();
        expect(state().imposedOutput).toBeNull();
        expect(state().lastError).toBeNull();
        if (kind === 'compile' || edit === 'committed') {
          expect(state().compiledPdfBytes).toBeNull();
          expect(state().diagnostics).toBeNull();
        }
        settle();
        await changed;
        expect(state().compileState).toBe(state().diagnostics ? 'ready' : 'idle');
      } finally {
        settle();
        release();
        handle.dispose();
      }
    },
  );

  it.each([
    ['backs_only', true, 'back'], ['backs_only', false, 'back'],
    ['manual_duplex', true, 'back'], ['manual_duplex', false, 'back'], ['fronts_only', false, 'front'],
  ] as const)('keeps the physical sheet across %s (reversed %s) and a failed refresh', async (mode, reverse, side) => {
    vi.useFakeTimers();
    const { handle, client, state } = await openImposeOptions();
    const render = vi.mocked(client.imposePdf);
    const total = 7;
    const plan = { ...BASE_SIGNATURE_PLAN, total_sheets: total, sheets_per_sig: [4, 3] };
    render.mockImplementation(async () => ({
      plan, warnings: [], pdfBytes: new Uint8Array([render.mock.calls.length]),
      outputPdfPages: state().volumeSettings?.imposition.duplex_mode.endsWith('_only') ? total : 2 * total,
    }));
    try {
      state().setImposeOptionsOpen(false);
      await state().imposeActiveVolume();
      state().setActiveSheetIndex(5);
      const prior = state().imposedOutput;
      render.mockRejectedValueOnce(new Error('Cannot refresh sheets'));
      const patch = { duplex_mode: mode, reverse_manual_backs: reverse };
      const updating = state().updateImposition(patch);
      expect(selectCurrentSheets(state())).toBeNull();
      await updating;
      await vi.advanceTimersByTimeAsync(200);
      expect(state().compileState).toBe('error');
      expect(state().imposedOutput).toBe(prior);
      expect(selectCurrentSheets(state())).toBeNull();
      expect(state().lastError).toBe('Cannot refresh sheets');
      await state().imposeActiveVolume();
      expect(state().compileState).toBe('ready');
      expect(decodeOutputSide(state().activeSheetIndex, total, mode, reverse)).toEqual({ sheetNum: 3, side });
      expect(state().imposedOutput?.pdfBytes).not.toBe(prior?.pdfBytes);
      expect(selectCurrentSheets(state())).toBe(state().imposedOutput);
    } finally {
      handle.dispose();
      vi.useRealTimers();
    }
  });

  it.each(['refused', 'different book'] as const)(
    'finishes owed sheets after a held typography write (%s)',
    async (write) => {
      vi.useFakeTimers();
      const { handle, client, state } = await openImposeOptions();
      let release!: () => void;
      const pending = new Promise<void>((resolve) => { release = resolve; });
      try {
        state().setImposeOptionsOpen(false);
        await state().imposeActiveVolume();
        const prior = state().imposedOutput;
        expect(await state().updateImposition({ duplex_mode: 'backs_only' })).toBe(true);
        vi.mocked(client.setTypography).mockImplementationOnce(async (volume_id, patch) => {
          await pending;
          if (write === 'refused') throw new QuireError('Invalid size', 'invalid_input');
          return applyOptimisticTypography({ ...makeTestVolumeSettings(), volume_id }, patch);
        });
        const editing = state().updateTypography({ font_size_pt: 16 }, false, {
          volumeId: write === 'refused' ? 1 : 2,
        });
        await vi.advanceTimersByTimeAsync(200);
        expect(state().imposedOutput).toBe(prior);
        expect(state().reimposeOwed).toBe(true);
        release();
        expect(await editing).toBe(write !== 'refused');
        await vi.advanceTimersByTimeAsync(200);
        expect(state().reimposeOwed).toBe(false);
        expect(state().imposedOutput?.imposition.duplex_mode).toBe('backs_only');
        expect(client.imposePdf).toHaveBeenCalledTimes(2);
      } finally {
        release();
        handle.dispose();
        vi.useRealTimers();
      }
    },
  );

  it('preserves the inspected sheet through PDF preflight and clamps it after reimposition', async () => {
    const { handle, client, state } = await openImposeOptions();
    try {
      state().setImposeOptionsOpen(false);
      await state().imposeActiveVolume();
      handle.store.setState({ activeSheetIndex: 3, canvasView: 'imposed' });
      await state().requestExportPdf('imposed');
      state().cancelExportPreflight();
      expect(state().activeSheetIndex).toBe(3);
      const imposed = state().imposedOutput!;
      vi.mocked(client.imposePdf).mockResolvedValueOnce({ ...imposed, outputPdfPages: 2 });
      await state().imposeActiveVolume();
      expect(state().activeSheetIndex).toBe(1);
    } finally {
      handle.dispose();
    }
  });

  it('imposes on the first request after an illustration edit leaves the shown settings behind', async () => {
    const { handle, state, saved } = await openVersionedBook();
    try {
      expect(await state().configureImage('figure.png', { grayscale: true })).toBe(true);
      expect(state().volumeSettings?.state_version).toBeLessThan(saved().state_version);
      const sheets = await state().imposeActiveVolume();
      expect(sheets?.state_version).toBe(saved().state_version);
      expect(selectCurrentSheets(state())).toBe(sheets);
    } finally {
      handle.dispose();
    }
  });

  it('renders an export again when a reset supersedes the sheets that finished while it waited', async () => {
    const { handle, client, state, triggerDownload } = await openVersionedBook();
    const library = holdReply(client.checkLibrary!);
    const report = holdReply(client.inspectStructure, 1);
    try {
      expect(await state().updateImposition({ fold_marks: false })).toBe(true);
      const exporting = state().requestExportPdf('imposed');
      await library.entered;
      await vi.waitFor(() => expect(inkedPass(selectCurrentSheets(state()))).toBe('fronts_only'));

      const resetting = state().resetSettings({ imposition: ['duplex_mode'] });
      await report.entered;
      expect(state().volumeSettings?.imposition.duplex_mode).toBe('duplex');
      library.release();
      await exporting;
      await answerPrintCheck(state);
      expect(triggerDownload.mock.calls.map(([bytes]) => new TextDecoder().decode(bytes))).toEqual(['duplex']);

      report.release();
      expect(await resetting).toBe(true);
    } finally {
      library.release();
      report.release();
      handle.dispose();
    }
  });

  it('refuses to download confirmed sheets that a reset superseded', async () => {
    const { handle, client, state, triggerDownload } = await openVersionedBook();
    const report = holdReply(client.inspectStructure);
    try {
      await state().requestExportPdf('imposed');
      expect(inkedPass(state().exportPreflight?.imposed?.output)).toBe('fronts_only');
      const resetting = state().resetSettings({ imposition: ['duplex_mode'] });
      await report.entered;
      await state().confirmExportPreflight();
      expect(triggerDownload).not.toHaveBeenCalled();
      expect(state().exportPreflight).toBeNull();
      expect(state().toasts.map((toast) => toast.message)).toContain(defaultTranslator.t('toast.exportInterrupted'));

      report.release();
      expect(await resetting).toBe(true);
    } finally {
      report.release();
      handle.dispose();
    }
  });

  it('keeps superseded sheets out of date through a paper thickness write', async () => {
    const { handle, client, state } = await openVersionedBook();
    const report = holdReply(client.inspectStructure);
    try {
      const resetting = state().resetSettings({ imposition: ['duplex_mode'] });
      await report.entered;
      expect(await state().updateImposition({ paper_caliper_mm: 0.2 })).toBe(true);
      expect(inkedPass(state().imposedOutput)).toBe('fronts_only');
      expect(selectCurrentSheets(state())).toBeNull();

      report.release();
      expect(await resetting).toBe(true);
      await vi.waitFor(() => expect(inkedPass(selectCurrentSheets(state()))).toBe('duplex'));
    } finally {
      report.release();
      handle.dispose();
    }
  });

  const retired = { diagnostics: null, compiledPdfBytes: null, imposedOutput: null, compileState: 'idle' };
  it.each<[string, (c: QuireClient) => ReturnType<typeof holdReply>, (s: StudioStore) => Promise<boolean>, object]>([
    // Pages measured for the old layout go with the first reply that shows the new one.
    ['a typography reset', (c) => holdReply(c.resetSettings),
      (s) => s.resetSettings({ typography: ['font_size_pt'] }), retired],
    // Studio already shows the typed title, so only the edit's own reply can retire its pages.
    ['a title edit', (c) => holdReply(c.setTypography),
      (s) => s.updateTypography({ title: 'Second printing' }, false), {}],
  ])('never brings back sheets that %s superseded before its reply', async (_, hold, start, onFirstReply) => {
    const { handle, client, state, saved } = await openVersionedBook();
    const late = hold(client);
    try {
      const old = selectCurrentSheets(state())!;
      const { fold_marks } = old.imposition;
      const writing = start(state());
      await late.entered;
      expect(saved().state_version).toBeGreaterThan(old.state_version);

      // Toggled twice in Impose Options, the setting ends where it was. The write changes nothing,
      // and its reply is the first to carry the superseding version.
      state().setImposeOptionsOpen(true);
      state().stageImposition({ fold_marks: !fold_marks });
      state().stageImposition({ fold_marks });
      state().setImposeOptionsOpen(false);
      await vi.waitFor(() => expect(state().impositionPending).toBe(false));
      expect(state().volumeSettings?.state_version).toBe(saved().state_version);
      expect(selectCurrentSheets(state())).toBeNull();
      expect(state()).toMatchObject(onFirstReply);

      expect(await state().updateImposition({ paper_caliper_mm: 0.2 })).toBe(true);
      expect(state().volumeSettings?.paper_caliper_mm).toBe(0.2);
      expect(selectCurrentSheets(state())).toBeNull();
      expect(state()).toMatchObject(onFirstReply);

      late.release();
      expect(await writing).toBe(true);
      expect(state()).toMatchObject(retired);
      const sheets = await state().imposeActiveVolume();
      expect(sheets?.state_version).toBe(saved().state_version);
      expect(selectCurrentSheets(state())).toBe(sheets);
    } finally {
      late.release();
      handle.dispose();
    }
  });

  it.each<[string, TypographyPatch]>([
    ['a body size', { font_size_pt: 12 }],
    ['a title', { title: 'Second printing' }],
  ])('leaves the sheets out of date when a thickness write answers before %s edit the engine took first', async (_, patch) => {
    const { handle, client, state, saved } = await openVersionedBook();
    const late = holdReply(client.setTypography);
    try {
      const old = selectCurrentSheets(state())!;
      const writing = state().updateTypography(patch, false);
      await late.entered;

      expect(await state().updateImposition({ paper_caliper_mm: 0.2 })).toBe(true);
      expect(saved().state_version).toBe(old.state_version + 2);
      expect(state().volumeSettings).toMatchObject({
        state_version: saved().state_version, paper_caliper_mm: 0.2,
      });
      expect(selectCurrentSheets(state())).toBeNull();

      late.release();
      expect(await writing).toBe(true);
      expect(state()).toMatchObject(retired);
      const sheets = await state().imposeActiveVolume();
      expect(sheets?.state_version).toBe(saved().state_version);
      expect(selectCurrentSheets(state())).toBe(sheets);
    } finally {
      late.release();
      handle.dispose();
    }
  });

  it.each<[string, boolean, (c: QuireClient) => Promise<unknown>]>([
    // The other client writes through the same engine, and this store never hears of it.
    ['another client changed the book first', true, (c) => c.configureImage('figure.png', { grayscale: true })],
    ['its reply went missing', false, async (c) => {
      const write = c.setImposition;
      vi.spyOn(c, 'setImposition').mockImplementationOnce(async (...args) => {
        await write(...args);
        throw new QuireError('offline', 'network_error');
      });
    }],
  ])('imposes again for a thickness write when %s', async (_, accepted, interfere) => {
    const { handle, client, state, saved } = await openVersionedBook();
    try {
      const old = selectCurrentSheets(state())!;
      await interfere(client);
      expect(await state().updateImposition({ paper_caliper_mm: 0.2 })).toBe(accepted);
      expect(state().volumeSettings).toMatchObject({
        state_version: saved().state_version, paper_caliper_mm: 0.2,
      });
      expect(state().imposedOutput?.state_version).toBe(old.state_version);
      expect(selectCurrentSheets(state())).toBeNull();

      await vi.waitFor(() => expect(selectCurrentSheets(state())?.state_version).toBe(saved().state_version));
      expect(client.imposePdf).toHaveBeenCalledTimes(2);
    } finally {
      handle.dispose();
    }
  });

  // The title page prints these lines, so they move the pages as much as the layout does.
  it.each(['title', 'subtitle', 'author_line'] as const)('retires the pages once a print write shows another %s', async (line) => {
    const { handle, client, state } = await openVersionedBook();
    try {
      await client.setTypography(1, { [line]: 'Second printing' });
      expect(await state().updateImposition({ paper_caliper_mm: 0.2 })).toBe(true);
      expect(state().volumeSettings?.[line]).toBe('Second printing');
      expect(state()).toMatchObject(retired);
    } finally {
      handle.dispose();
    }
  });

  it('keeps the sheets when an unchanged write answers before the engine refuses a queued edit', async () => {
    const { handle, client, state } = await openVersionedBook();
    let refuse!: () => void;
    const refused = new Promise<void>((resolve) => { refuse = resolve; });
    vi.mocked(client.setTypography).mockImplementationOnce(async () => {
      await refused;
      throw new QuireError('Rejected setting', 'invalid_input');
    });
    try {
      const sheets = selectCurrentSheets(state())!;
      const editing = state().updateTypography({ font_size_pt: 99 }, false);
      expect(state().volumeSettings?.layout.font_size_pt).toBe(99);
      expect(await state().updateImposition({ fold_marks: sheets.imposition.fold_marks })).toBe(true);
      expect(selectCurrentSheets(state())).toBe(sheets);
      refuse();
      expect(await editing).toBe(false);
      expect(selectCurrentSheets(state())).toBe(sheets);
    } finally {
      refuse();
      handle.dispose();
    }
  });

  const edit = (s: StudioStore) => s.updateImposition({ duplex_mode: 'duplex' });
  const reset = (s: StudioStore) => s.resetSettings({ imposition: ['duplex_mode'] });
  it.each<[string, number, (s: StudioStore) => Promise<unknown>, (s: StudioStore) => Promise<boolean>]>([
    ['a book switch', 1, (s) => s.selectVolume(2), edit],
    ['an imposition', 0, async (s) => {
      await s.configureImage('figure.png', { grayscale: true });
      return s.imposeActiveVolume();
    }, reset],
    ['a recompile', 0, (s) => s.updateTypography({ font_size_pt: 12 }, false, { recompileIfCompiled: true }), edit],
    ['a short page fix', 0, (s) => s.nudgeTrailingPages({
      maxLeadingDeltaPt: 0.5, maxTrackingEm: 0.01, dryRun: false,
    }), edit],
    ['an opened PDF', 0, (s) => s.importPdf(makeFile('book.pdf', '%PDF-1.7\n')), edit],
    ['an opened manuscript', 0, (s) => s.importManuscript(makeFile('next.epub', [0x50, 0x4b, 0x03, 0x04])), edit],
  ])('never rolls a saved setting back to an older read by %s', async (_, earlierReads, start, write) => {
    const { handle, client, state, saved } = await openVersionedBook();
    const read = holdReply(client.getVolumeSettings, earlierReads);
    let report: ReturnType<typeof holdReply> | undefined;
    try {
      const started = start(state());
      await read.entered;
      report = holdReply(client.inspectStructure);
      const writing = write(state());
      await report.entered;
      const current = { state_version: saved().state_version, imposition: { duplex_mode: 'duplex' } };
      expect(state().volumeSettings).toMatchObject(current);

      read.release();
      await started;
      expect(state().volumeSettings).toMatchObject(current);
      expect(state().imposedOutput?.imposition.duplex_mode ?? 'duplex').toBe('duplex');
      expect(inkedPass(state().imposedOutput) ?? 'duplex').toBe('duplex');

      report.release();
      expect(await writing).toBe(true);
      expect(state().volumeSettings).toMatchObject(current);
    } finally {
      read.release();
      report?.release();
      handle.dispose();
    }
  });
});

describe('Dialogs that change the sheets', () => {
  type Actions = ReturnType<Awaited<ReturnType<typeof openImposeOptions>>['state']>;
  it.each<[string, (s: Actions, open: boolean) => void]>([
    ['Impose Options', (s, open) => s.setImposeOptionsOpen(open)],
    ['the Signatures Map', (s, open) => s.setSignaturesDialogOpen(open)],
    ['Page & Paper', (s, open) => s.setPagePaperOpen(open)],
  ])('re-impose the sheets behind %s only once it closes', async (_name, setOpen) => {
    vi.useFakeTimers();
    const { handle, client, state } = await openImposeOptions();
    try {
      state().setImposeOptionsOpen(false);
      await state().imposeActiveVolume();
      const impose = vi.mocked(client.imposePdf).mockClear();
      setOpen(state(), true);
      expect(state().activeModal).not.toBeNull();
      expect(await state().updateImposition({ duplex_mode: 'backs_only' })).toBe(true);
      await vi.advanceTimersByTimeAsync(1000);
      expect(impose).not.toHaveBeenCalled();
      expect(state().reimposeOwed).toBe(true);
      setOpen(state(), false);
      await vi.advanceTimersByTimeAsync(1000);
      expect(impose).toHaveBeenCalledTimes(1);
      expect(state().reimposeOwed).toBe(false);
      expect(state().imposedOutput?.imposition.duplex_mode).toBe('backs_only');
    } finally {
      handle.dispose();
      vi.useRealTimers();
    }
  });
});

describe('A Fit page follows a fold change', () => {
  /** A core stand-in for a Fit book: Quarto on A4 turns the sheet and halves the page and margins. */
  async function openFitBook() {
    let settings: VolumeSettingsView = {
      ...makeTestVolumeSettings(),
      layout: {
        ...makeTestVolumeSettings().layout,
        page_size: 'fit_sheet',
        trim_width_mm: 148.5,
        trim_height_mm: 210,
        margin_inner_mm: 37,
        margin_outer_mm: 37,
        margin_top_mm: 37,
        margin_bottom_mm: 37,
      },
    };
    const client = createMockClient({
      getVolumeSettings: vi.fn(async () => settings),
      setImposition: vi.fn(async (_id, patch) => {
        const next = applyOptimisticImposition(settings, patch);
        const quarto = patch.format === 'quarto';
        settings = {
          ...next,
          imposition: quarto ? { ...next.imposition, sheet_width_mm: 210, sheet_height_mm: 297 } : next.imposition,
          layout: quarto
            ? {
                ...next.layout, trim_width_mm: 105, trim_height_mm: 148.5,
                margin_inner_mm: 26.2, margin_outer_mm: 26.2, margin_top_mm: 26.2, margin_bottom_mm: 26.2,
              }
            : next.layout,
          state_version: settings.state_version + 1,
        };
        return settings;
      }),
    });
    const handle = createStudioStore({
      createClient: async () => client,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const state = handle.store.getState;
    await state().connectClient();
    await state().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));
    return { handle, client, state };
  }
  const fitToast = (state: () => { toasts: { message: string }[] }) =>
    state().toasts.find((t) => t.message.startsWith('Page now'))?.message;

  it('says the new page and that the margins kept their share after a ribbon fold change', async () => {
    const { handle, state } = await openFitBook();
    try {
      expect(await state().updateImposition({ format: 'quarto' })).toBe(true);
      expect(fitToast(state)).toBe(
        'Page now 105\u00a0×\u00a0148.5\u00a0mm to fit Quarto (4-up) on A4. Margins keep their share.',
      );
      // A change that leaves the page alone says nothing.
      state().dismissToast(state().toasts.find((t) => t.message.startsWith('Page now'))!.id);
      expect(await state().updateImposition({ duplex_mode: 'backs_only' })).toBe(true);
      expect(fitToast(state)).toBeUndefined();
    } finally {
      handle.dispose();
    }
  });

  it('stays quiet while Page & Paper shows the new page itself', async () => {
    const { handle, state } = await openFitBook();
    try {
      state().setPagePaperOpen(true);
      expect(await state().updateImposition({ format: 'quarto' })).toBe(true);
      expect(fitToast(state)).toBeUndefined();
    } finally {
      handle.dispose();
    }
  });

  it('retires the typeset pages when the core refits the page', async () => {
    const { handle, client, state } = await openFitBook();
    try {
      await state().compileActiveVolume();
      expect(state().diagnostics).not.toBeNull();
      const preview = vi.mocked(client.previewChapterSvg).mockClear();
      expect(await state().updateImposition({ format: 'quarto' })).toBe(true);
      expect(state().diagnostics).toBeNull();
      expect(state().compileState).toBe('idle');
      if (state().capabilities.can_preview_chapter) expect(preview).toHaveBeenCalled();
    } finally {
      handle.dispose();
    }
  });
});

describe('A refused margin offers the margins that fit', () => {
  it('sends the requested page with the fitting margins as one change', async () => {
    const { handle, client, state, calls } = await openTypographyQueue((patch) => patch.trim_width_mm === 90);
    try {
      calls.mockImplementationOnce(async () => {
        throw new QuireError('margins leave no room', 'invalid_input', {
          reason: 'invalid_settings',
          room: {
            kind: 'margins', fields: ['margin_inner_mm', 'margin_outer_mm', 'trim_width_mm'], axis: 'horizontal',
            margins_mm: [37, 37], trim_mm: 90, min_trim_mm: 94, fit_margins_mm: [35, 35],
          },
        });
      });
      expect(await state().updateTypography({ trim_width_mm: 90 }, false)).toBe(false);
      const toast = state().toasts.find((t) => t.message.startsWith('Margins (37 + 37 mm)'));
      expect(toast?.message).toBe('Margins (37 + 37 mm) leave no room for text on a 90 mm page.');
      expect(toast?.action?.label).toBe('Shrink margins to fit');
      calls.mockClear();
      vi.mocked(client.setTypography).mockImplementationOnce(async (_id, patch) => ({
        ...applyOptimisticTypography(state().volumeSettings!, patch),
        state_version: state().volumeSettings!.state_version + 1,
      }));
      toast!.action!.onClick();
      await vi.waitFor(() => expect(state().typographyPending).toBe(false));
      expect(calls).toHaveBeenCalledTimes(1);
      expect(calls.mock.calls[0][1]).toEqual({ trim_width_mm: 90, margin_inner_mm: 35, margin_outer_mm: 35 });
    } finally {
      handle.dispose();
    }
  });

  it.each(['volume', 'project', 'second click'] as const)(
    'does nothing after a %s change once the toast is up',
    async (change) => {
      const { handle, client, state, calls } = await openTypographyQueue((patch) => patch.trim_width_mm === 90);
      try {
        calls.mockImplementationOnce(async () => {
          throw new QuireError('margins leave no room', 'invalid_input', {
            reason: 'invalid_settings',
            room: {
              kind: 'margins', fields: ['margin_inner_mm', 'margin_outer_mm', 'trim_width_mm'], axis: 'horizontal',
              margins_mm: [37, 37], trim_mm: 90, min_trim_mm: 94, fit_margins_mm: [35, 35],
            },
          });
        });
        expect(await state().updateTypography({ trim_width_mm: 90 }, false)).toBe(false);
        const toast = state().toasts.find((t) => t.action?.label === 'Shrink margins to fit');
        expect(toast).toBeDefined();
        calls.mockClear();
        vi.mocked(client.setTypography).mockImplementation(async (_id, patch) => ({
          ...applyOptimisticTypography(state().volumeSettings!, patch),
          state_version: state().volumeSettings!.state_version + 1,
        }));
        if (change === 'volume') handle.store.setState({ activeVolumeId: state().activeVolumeId + 1 });
        else if (change === 'project') handle.store.setState({ projectGen: state().projectGen + 1 });
        else {
          toast!.action!.onClick();
          await vi.waitFor(() => expect(state().typographyPending).toBe(false));
        }
        toast!.action!.onClick();
        await vi.waitFor(() => expect(state().typographyPending).toBe(false));
        expect(calls).toHaveBeenCalledTimes(change === 'second click' ? 1 : 0);
      } finally {
        handle.dispose();
      }
    },
  );
});

describe('Section reset', () => {
  /** Marks settings away from their default, as the core reports them. */
  const markChanged = (
    handle: Awaited<ReturnType<typeof openImposeOptions>>['handle'],
    nonDefault: SettingResetFields,
  ) => {
    const settings = handle.store.getState().volumeSettings!;
    handle.store.setState({
      volumeSettings: {
        ...settings,
        non_default: { typography: [...nonDefault.typography ?? []], imposition: [...nonDefault.imposition ?? []] },
      },
    });
  };

  it('sends only the settings away from their default, and nothing when none are', async () => {
    const { handle, client, state } = await openImposeOptions();
    try {
      expect(await state().resetSettings({ imposition: ['format', 'creep_mm'] })).toBe(true);
      expect(client.resetSettings).not.toHaveBeenCalled();
      markChanged(handle, { imposition: ['format', 'fold_marks'] });
      const before = state().volumeSettings!;
      const reply = { ...before, non_default: { typography: [], imposition: ['fold_marks' as const] }, state_version: before.state_version + 1 };
      vi.mocked(client.resetSettings).mockResolvedValueOnce(reply);
      expect(await state().resetSettings({ imposition: ['format', 'creep_mm'] })).toBe(true);
      expect(client.resetSettings).toHaveBeenCalledWith(state().activeVolumeId, { typography: [], imposition: ['format'] });
      expect(state().volumeSettings?.non_default).toEqual(reply.non_default);
    } finally {
      handle.dispose();
    }
  });

  it('does nothing when the volume changes while earlier edits land', async () => {
    const { handle, client, state, calls } = await openTypographyQueue(() => false);
    try {
      markChanged(handle, { typography: ['margin_inner_mm', 'margin_outer_mm', 'margin_top_mm', 'margin_bottom_mm'] });
      let release!: () => void;
      const held = new Promise<void>((resolve) => { release = resolve; });
      calls.mockImplementationOnce(async (_id, patch) => {
        await held;
        return { ...applyOptimisticTypography(state().volumeSettings!, patch), state_version: state().volumeSettings!.state_version + 1 };
      });
      const edit = state().updateTypography({ margin_inner_mm: 21 }, false);
      const reset = state().resetSettings({ typography: ['margin_inner_mm', 'margin_outer_mm', 'margin_top_mm', 'margin_bottom_mm'] });
      handle.store.setState({ activeVolumeId: state().activeVolumeId + 1 });
      release();
      await edit;
      expect(await reset).toBe(false);
      expect(client.resetSettings).not.toHaveBeenCalled();
    } finally {
      handle.dispose();
    }
  });

  it('drops a reply that arrives after another book opened', async () => {
    const { handle, client, state } = await openImposeOptions();
    try {
      markChanged(handle, { imposition: ['format'] });
      const before = state().volumeSettings!;
      let answer!: () => void;
      vi.mocked(client.resetSettings).mockImplementationOnce(async () => {
        await new Promise<void>((resolve) => { answer = resolve; });
        return { ...before, imposition: { ...before.imposition, format: 'folio' }, state_version: before.state_version + 1 };
      });
      const reset = state().resetSettings({ imposition: ['format'] });
      await vi.waitFor(() => expect(client.resetSettings).toHaveBeenCalledTimes(1));
      handle.store.setState({ projectGen: state().projectGen + 1 });
      const shown = state().volumeSettings;
      answer();
      expect(await reset).toBe(false);
      expect(state().volumeSettings).toBe(shown);
    } finally {
      handle.dispose();
    }
  });

  it('reads the book back once when the reply is lost, and never sends the reset again', async () => {
    const { handle, client, state } = await openImposeOptions();
    try {
      markChanged(handle, { imposition: ['format'] });
      const before = state().volumeSettings!;
      // The core applied the reset; only its reply went missing.
      const applied = {
        ...before,
        imposition: { ...before.imposition, format: 'folio' as const },
        non_default: { typography: [], imposition: [] },
        state_version: before.state_version + 1,
      };
      vi.mocked(client.getVolumeSettings).mockResolvedValue(applied);
      vi.mocked(client.inspectStructure).mockResolvedValue({ ...state().structure!, state_version: applied.state_version });
      vi.mocked(client.resetSettings).mockRejectedValueOnce(new QuireError('offline', 'network_error'));
      expect(await state().resetSettings({ imposition: ['format'] })).toBe(false);
      await vi.waitFor(() => expect(state().volumeSettings?.state_version).toBe(applied.state_version));
      expect(state().volumeSettings?.non_default).toEqual({ typography: [], imposition: [] });
      expect(client.resetSettings).toHaveBeenCalledTimes(1);
    } finally {
      handle.dispose();
    }
  });
});

describe('Impose Options preview edits', () => {
  it('groups continuous adjustments into one undo step and leaves a saved book clean after Undo', async () => {
    const { handle, client, state } = await openImposeOptions();
    await state().exportArchive();
    for (let i = 1; i <= 40; i++) {
      state().stageImposition({ creep_mm: i / 100 });
    }
    state().stageImposition({ sewing_marks: { stations: 6 } });
    state().stageImposition({ sewing_marks: { margin_mm: 16 } });
    expect(state().volumeSettings?.imposition.creep_mm).toBe(0.4);
    expect(handle.hasPendingPatches()).toBe(true);
    expect(client.setImposition).not.toHaveBeenCalled();
    expect(client.inspectStructure).not.toHaveBeenCalled();
    vi.mocked(client.inspectStructure).mockResolvedValueOnce(makeEpubReport({ undo_depth: 1 }));
    state().setImposeOptionsOpen(false);
    await vi.waitFor(() => expect(handle.hasPendingPatches()).toBe(false));
    expect(client.setImposition).toHaveBeenCalledExactlyOnceWith(1, {
      creep_mm: 0.4, sewing_marks: { stations: 6, margin_mm: 16 },
    });
    expect(client.inspectStructure).toHaveBeenCalledTimes(1);
    expect(state().hasUnsavedChanges).toBe(true);
    await state().undo();
    expect(state().hasUnsavedChanges).toBe(false);
    handle.dispose();
  });

  it('keeps a reopened draft separate and flushes the final offsets before calibration', async () => {
    const { handle, client, state } = await openImposeOptions();
    let release!: () => void;
    const first = applyOptimisticImposition(state().volumeSettings!, { back_offset_x_mm: 1 });
    vi.mocked(client.setImposition).mockImplementationOnce(() =>
      new Promise((resolve) => { release = () => resolve(first); }),
    );
    state().stageImposition({ back_offset_x_mm: 1 });
    state().setImposeOptionsOpen(false);
    state().setImposeOptionsOpen(true);
    state().stageImposition({ back_offset_x_mm: 2 });
    release();
    await vi.waitFor(() => expect(state().hasUnsavedChanges).toBe(true));
    expect(state().impositionPending).toBe(true);
    expect(state().volumeSettings?.imposition.back_offset_x_mm).toBe(2);
    expect(client.setImposition).toHaveBeenCalledTimes(1);

    state().stageImposition({ back_offset_x_mm: 3 });
    const calibration = state().downloadCalibrationSheet();
    expect(client.calibrationSheetPdf).not.toHaveBeenCalled();
    await calibration;
    expect(client.setImposition).toHaveBeenLastCalledWith(1, { back_offset_x_mm: 3 });
    expect(client.calibrationSheetPdf).toHaveBeenCalledExactlyOnceWith(1);
    expect(handle.hasPendingPatches()).toBe(false);
    expect(state().impositionPending).toBe(false);
    handle.dispose();
  });

  it('isolates a refused range draft from both adjacent writes and reports it only at the field', async () => {
    const { handle, client, state } = await openImposeOptions();
    const setter = vi.mocked(client.setImposition);
    const write = setter.getMockImplementation()!;
    const initial = state().volumeSettings!.imposition;
    const onInvalid = vi.fn();
    let release!: () => void;
    const held = new Promise<void>((resolve) => { release = resolve; });
    try {
      setter.mockImplementationOnce(async (...args) => {
        await held;
        return write(...args);
      }).mockRejectedValueOnce(new QuireError('bad range', 'invalid_input', { reason: 'invalid_page_range' }));
      const before = state().updateImposition({ creep_mm: 0.7 });
      const range = state().updateImposition({ page_range: '3-1' }, onInvalid);
      const after = state().updateImposition({ fold_marks: !initial.fold_marks });
      expect(state().volumeSettings?.imposition.page_range).toBe(initial.page_range);
      release();
      expect(await Promise.all([before, range, after])).toEqual([true, false, true]);
      expect(setter).toHaveBeenNthCalledWith(2, 1, { page_range: '3-1' });
      expect(onInvalid).toHaveBeenCalledExactlyOnceWith(defaultTranslator.t('impose.pageRangeError.syntax'));
      expect(state().volumeSettings?.imposition).toEqual({
        ...initial, creep_mm: 0.7, fold_marks: !initial.fold_marks,
      });
      expect(state().problemLog).toHaveLength(0);
      expect(state().lastError).toBeNull();
    } finally {
      release();
      handle.dispose();
    }
  });

  it('retains the confirmed geometry and refreshes existing sheets after a separate setting fails', async () => {
    const { handle, client, state } = await openImposeOptions();
    await state().imposeActiveVolume();
    vi.mocked(client.imposePdf).mockClear();
    const first = applyOptimisticImposition(state().volumeSettings!, { creep_mm: 0.7 });
    vi.mocked(client.setImposition)
      .mockResolvedValueOnce(first)
      .mockRejectedValueOnce(new Error('sheet too small'));
    vi.mocked(client.getVolumeSettings).mockResolvedValueOnce(first);
    state().stageImposition({ creep_mm: 0.7 });
    const result = state().updateImposition({ sheet_margin_mm: 20 });
    state().setImposeOptionsOpen(false);
    expect(await result).toBe(false);
    expect(client.setImposition).toHaveBeenNthCalledWith(1, 1, { creep_mm: 0.7 });
    expect(client.setImposition).toHaveBeenNthCalledWith(2, 1, { sheet_margin_mm: 20 });
    expect(state().volumeSettings?.imposition).toEqual(first.imposition);
    await vi.waitFor(() => expect(client.imposePdf).toHaveBeenCalledTimes(1));
    expect(state().reimposeOwed).toBe(false);
    handle.dispose();
  });

  it.each(['scheduled', 'resolved', 'rejected'])(
    'discards an automatic sheet refresh (%s) when a later edit invalidates the book',
    async (phase) => {
      vi.useFakeTimers();
      const { handle, client, state } = await openImposeOptions();
      let release!: () => void;
      const reply = new Promise<void>((resolve) => { release = resolve; });
      try {
        await state().imposeActiveVolume();
        const impose = vi.mocked(client.imposePdf).mockClear();
        const render = impose.getMockImplementation()!;
        impose.mockImplementationOnce(async (...args) => {
          const sheets = await render(...args);
          await reply;
          if (phase === 'rejected') throw new Error('obsolete sheet error');
          return sheets;
        });
        await state().updateImposition({ creep_mm: 0.7 });
        state().setImposeOptionsOpen(false);
        expect(state().reimposeOwed).toBe(true);
        if (phase !== 'scheduled') {
          await vi.advanceTimersByTimeAsync(0);
          expect(state().compileState).toBe('imposing');
        }

        await state().updateTypography({ font_size_pt: 14 });
        release();
        await vi.runAllTimersAsync();
        expect(impose).toHaveBeenCalledTimes(phase === 'scheduled' ? 0 : 1);
        expect(state().compileState).toBe('idle');
        expect(state().imposedOutput).toBeNull();
        expect(state().lastError).toBeNull();

        await state().imposeActiveVolume();
        expect(state().imposedOutput).not.toBeNull();
        expect(state().compileState).toBe('ready');
      } finally {
        release();
        handle.dispose();
        vi.useRealTimers();
      }
    },
  );

  it('drops an unsubmitted draft with its book, leaving the next book ready', async () => {
    const { handle, state } = await openImposeOptions();
    try {
      state().stageImposition({ creep_mm: 0.2 });
      expect(state().impositionPending).toBe(true);
      await state().closeProject();
      expect(state().impositionPending).toBe(false);
      expect(handle.hasPendingPatches()).toBe(false);
      await state().importManuscript(makeFile('new.epub', [0x50, 0x4b, 0x03, 0x04]));
      state().setAssetsOpen(true);
      expect(state().activeModal?.kind).toBe('assets');
      expect(state().impositionPending).toBe(false);
    } finally {
      handle.dispose();
    }
  });

  it('keeps a staged edit that opening Signatures saves dirty if the structure refresh fails', async () => {
    const { handle, client, state } = await openImposeOptions();
    vi.mocked(client.inspectStructure).mockRejectedValueOnce(new Error('report unavailable'));
    state().stageImposition({ creep_mm: 0.2 });
    state().setSignaturesDialogOpen(true);
    expect(state().impositionPending).toBe(true);
    await vi.waitFor(() => expect(handle.hasPendingPatches()).toBe(false));
    expect(state().impositionPending).toBe(false);
    expect(state().volumeSettings?.imposition.creep_mm).toBe(0.2);
    expect(state().hasUnsavedChanges).toBe(true);
    expect(state().structure).toMatchObject({
      undo_depth: 1, undo_scope: { affects_text: false }, redo_depth: 0, redo_scope: null,
    });
    expect(state().lastError).toBe('report unavailable');
    handle.dispose();
  });
});

describe('createStudioStore (layout, compile & dialog handoffs)', () => {
  it('rolls a refused custom ink back and logs core\'s localized reason for the field', async () => {
    const base = makeTestVolumeSettings();
    const inked = { ...base, layout: { ...base.layout, accent_color: '#8B2626' } };
    const mockClient = createMockClient({
      getVolumeSettings: vi.fn(() => Promise.resolve(inked)),
      setTypography: vi.fn(() =>
        Promise.reject(
          new QuireError('accent_color must be a 6-digit hex color', 'invalid_input', {
            reason: 'invalid_color',
          }),
        ),
      ),
    });
    const handle = createStudioStore({
      createClient: async () => mockClient,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));
    expect(store.getState().volumeSettings?.layout.accent_color).toBe('#8B2626');

    const ok = await store.getState().updateTypography({ accent_color: '#zzz' });
    expect(ok).toBe(false);
    expect(store.getState().volumeSettings?.layout.accent_color).toBe('#8B2626');
    expect(store.getState().lastError).toBe('accent_color must be a 6-digit hex color');
    expect(store.getState().problemLog[0]?.message).toBe(defaultTranslator.t('errors.invalidColor'));
    handle.dispose();
  });

  it.each([true, false, undefined])('records each refusal but only a visible field can accept delivery (%s)', async (accepted) => {
    const { state, handle } = await openTypographyQueue(() => {
      throw new QuireError('Rejected spelling', 'invalid_input', {
        range: { field: 'scene_break_glyph', unit: 'characters', min: 0, max: 7, got: 14 },
      });
    });
    try {
      const onInvalid = vi.fn(() => accepted);
      const ok = await state().updateTypography({ scene_break_glyph: 'Rejected entry' }, false, { onInvalid });
      expect(ok).toBe(false);
      expect(onInvalid).toHaveBeenCalledWith(expect.stringContaining('14'), 'scene_break_glyph');
      expect(state().problemLog[0]?.raw).toBe('Rejected spelling');
      expect(state().lastError).toBe('Rejected spelling');
      const notices = state().toasts.filter((toast) => toast.tone === 'danger');
      expect(notices).toHaveLength(accepted ? 0 : 1);
      if (!accepted) expect(notices[0].action?.label).toBe(defaultTranslator.t('diagnostics.toastDetails'));
    } finally {
      handle.dispose();
    }
  });

  it.each(['project', 'client', 'dispose'] as const)(
    'settles a refusal without publishing it after a %s change during rollback',
    async (change) => {
      const { state, handle, client, saved } = await openTypographyQueue(() => true);
      try {
        const onInvalid = vi.fn(() => true);
        const rollback = vi.mocked(client.getVolumeSettings).mockClear().mockImplementationOnce(async () => {
          if (change === 'dispose') handle.dispose();
          else if (change === 'client') handle.store.setState({ client: createMockClient() });
          else handle.store.setState({ projectGen: state().projectGen + 1 });
          return saved();
        });
        const ok = await state().updateTypography({ title: 'Rejected' }, false, { onInvalid });
        expect(ok).toBe(false);
        expect(rollback).toHaveBeenCalledOnce();
        expect(onInvalid).not.toHaveBeenCalled();
        expect(state().lastError).toBeNull();
        expect(state().problemLog).toEqual([]);
      } finally {
        if (change !== 'dispose') handle.dispose();
      }
    },
  );

  it('returns the reason for each refused field even when a later edit clears the global error', async () => {
    const { state, handle } = await openTypographyQueue((patch) => {
      const field = patch.scene_break_glyph ? 'scene_break_glyph' : patch.toc?.title ? 'toc.title' : null;
      if (field) throw new QuireError('Reworded refusal', 'invalid_input', {
        range: { field, unit: 'characters', min: 0, max: 7, got: 8 },
      });
      return false;
    });
    try {
      const patches: TypographyPatch[] = [
        { indent_em: 1 }, { scene_break_glyph: 'too long' }, { running_headers: false },
        { toc: { title: 'too long' } }, { indent_em: 2 },
      ];
      const reasons = patches.map((_, i) => vi.fn(() => i === 3));
      const results = await Promise.all(patches.map((patch, i) =>
        state().updateTypography(patch, false, { onInvalid: reasons[i] })));
      expect(results).toEqual([true, false, true, false, true]);
      expect(reasons.map((reason) => reason.mock.calls.length)).toEqual([0, 1, 0, 1, 0]);
      expect(reasons[1]).toHaveBeenCalledWith(expect.stringContaining('Scene break'), 'scene_break_glyph');
      expect(reasons[3]).toHaveBeenCalledWith(expect.stringContaining('TOC Heading'), 'toc.title');
      expect(state().toasts.filter((toast) => toast.tone === 'danger').map((toast) => toast.message))
        .toEqual([expect.stringContaining('Scene break')]);
      expect(state().lastError).toBeNull();
    } finally {
      handle.dispose();
    }
  });

  it.each(['first', 'last', 'between'] as const)(
    'keeps independent typography edits when the refused input comes %s',
    async (order) => {
      const { handle, state, saved, edit, calls } = await openTypographyQueue(
        (patch) => patch.toc?.title === 'refuse' || patch.scene_break_glyph === 'refuse',
      );
      try {
        const base = saved();
        const valid: TypographyPatch[] = [
          { page_number_position: 'top_outer' },
          { toc: { enabled: true } },
          { indent_em: 2 },
        ];
        const refused: TypographyPatch[] = [
          { toc: { title: 'refuse' } },
          { scene_break_glyph: 'refuse', chapter_top_space_mm: 27 },
        ];
        const pending = [...valid];
        pending.splice(order === 'first' ? 0 : order === 'last' ? valid.length : 1, 0, ...refused);
        const edits = [{ running_headers: false }, ...pending];
        const results = await Promise.all(edits.map(edit));
        expect(results).toEqual(edits.map((p) => !refused.includes(p)));
        expect(saved().layout).toMatchObject({
          running_headers: false, page_number_position: 'top_outer', indent_em: 2,
          scene_break_glyph: base.layout.scene_break_glyph,
          chapter_top_space_mm: base.layout.chapter_top_space_mm,
        });
        expect(saved().toc).toMatchObject({ enabled: true, title: base.toc.title });
        expect(state().volumeSettings).toEqual(saved());
        expect(calls.mock.calls.length).toBeLessThanOrEqual(2 * pending.length);
      } finally {
        handle.dispose();
      }
    },
  );

  it.each([false, true])(
    'does not reapply earlier overrides before a queued clear (replace afterwards %s)',
    async (replace) => {
      const { handle, edit, applied } = await openTypographyQueue((patch) => Boolean(patch.subtitle));
      try {
        const replacement = { chapter_overrides: { 2: { tracking_em: 0.01 } } };
        const changes = [
          { justify: false },
          { chapter_overrides: { 1: { tracking_em: 0.08 } } },
          { subtitle: 'refuse' },
          { clear_chapter_overrides: true },
          ...(replace ? [replacement] : []),
        ];
        const results = await Promise.all(changes.map(edit));
        expect(results).toEqual(changes.map((patch) => !('subtitle' in patch)));
        expect(applied).toEqual([
          { justify: false },
          { clear_chapter_overrides: true, ...(replace ? replacement : {}) },
        ]);
      } finally {
        handle.dispose();
      }
    },
  );

  it.each(['new edit', 'new book', 'export'] as const)(
    'keeps a refused batch scoped to its original work during %s',
    async (whilePending) => {
      let release!: () => void;
      const gate = new Promise<void>((resolve) => { release = resolve; });
      const { handle, client, state, calls, saved, edit } = await openTypographyQueue(async (patch) => {
        if (patch.subtitle !== 'refuse') return false;
        await gate;
        return true;
      });
      try {
        const old = [edit({ justify: false }), edit({ subtitle: 'refuse' }), edit({ indent_em: 2 })];
        await vi.waitFor(() => expect(calls).toHaveBeenCalledTimes(2));
        if (whilePending === 'new book') {
          await state().importManuscript(makeFile('second.epub', [0x50, 0x4b]));
          await state().confirmPendingReplace('discard');
        }
        const next = whilePending === 'export'
          ? state().requestExportPdf('reading')
          : edit({ indent_em: 3 });
        const values: number[] = [];
        const unsubscribe = handle.store.subscribe((s) => {
          if (s.volumeSettings) values.push(s.volumeSettings.layout.indent_em);
        });
        release();
        const results = await Promise.all(old);
        await next;
        unsubscribe();
        expect(results.slice(1)).toEqual([false, whilePending !== 'new book']);
        if (whilePending === 'export') {
          expect(client.compileBook).not.toHaveBeenCalled();
          expect(saved().layout.indent_em).toBe(2);
        } else {
          expect(saved().layout.indent_em).toBe(3);
          expect(values).not.toContain(2);
          if (whilePending === 'new book') expect(calls).toHaveBeenCalledTimes(3);
        }
      } finally {
        release();
        handle.dispose();
      }
    },
  );

  it('never puts a superseded step into history when another setting fails', async () => {
    const { handle, state, edit, calls, saved, applied } = await openTypographyQueue(
      (patch) => patch.subtitle === 'refuse',
    );
    try {
      const steps = Array.from({ length: 64 }, (_, index) => ({ indent_em: 1 + index / 100 }));
      const pending = [
        edit({ justify: false }), ...steps.map(edit),
        edit({ subtitle: 'refuse' }), edit({ indent_em: 2 }),
      ];
      const results = await Promise.all(pending);
      expect(results.filter((ok) => !ok)).toHaveLength(1);
      expect(results.slice(-2)).toEqual([false, true]);
      expect(applied).toEqual([{ justify: false }, { indent_em: 2 }]);
      expect(calls).toHaveBeenCalledTimes(4);
      expect(state().volumeSettings).toEqual(saved());
    } finally {
      handle.dispose();
    }
  });

  it.each([
    new QuireError('Missing reply', 'network_error'),
    new QuireError('Truncated reply', 'invalid_response'),
    new BeforeCommandError(new QuireError('Local input', 'invalid_input')),
    new Error('Rejected setting'),
  ])('never replays a batch after $message', async (error) => {
    const { handle, state, client } = await openImposeOptions();
    try {
      const apply = vi.mocked(client.setTypography);
      apply.mockResolvedValueOnce(state().volumeSettings!).mockRejectedValueOnce(error);
      const onInvalid = vi.fn(() => true);
      const results = await Promise.all([
        state().updateTypography({ justify: false }, false),
        state().updateTypography({ toc: { title: 'Index' } }, false, { onInvalid }),
        state().updateTypography({ indent_em: 2 }, false),
      ]);
      expect(results).toEqual([true, false, false]);
      expect(apply).toHaveBeenCalledTimes(2);
      expect(onInvalid).not.toHaveBeenCalled();
      expect(state().toasts.some((toast) => toast.tone === 'danger')).toBe(true);
    } finally {
      handle.dispose();
    }
  });

  it('isolates an invalid custom ink patch from queued sibling typography patches in both orders', async () => {
    const base = makeTestVolumeSettings();
    let truth: VolumeSettingsView = {
      ...base,
      layout: { ...base.layout, accent_color: '#8B2626' },
    };
    let releaseFirst!: (val: VolumeSettingsView) => void;
    const sentPatches: Array<Record<string, unknown>> = [];

    const mockClient = createMockClient({
      getVolumeSettings: vi.fn(async () => truth),
      setTypography: vi.fn((_volId, patch) => {
        sentPatches.push({ ...patch });
        if (sentPatches.length === 1) {
          return new Promise<VolumeSettingsView>((resolve) => {
            releaseFirst = (val) => {
              truth = val;
              resolve(val);
            };
          });
        }
        if (
          typeof patch.accent_color === 'string' &&
          patch.accent_color.trim() !== '' &&
          !/^#[0-9a-fA-F]{6}$/.test(patch.accent_color.trim())
        ) {
          return Promise.reject(
            new QuireError('accent_color must be a 6-digit hex color', 'invalid_input', {
              reason: 'invalid_color',
            }),
          );
        }
        truth = applyOptimisticTypography(truth, patch);
        return Promise.resolve(truth);
      }),
    });

    const handle = createStudioStore({
      createClient: async () => mockClient,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));

    // While RPC 1 is in flight, queue: valid sibling -> invalid ink -> valid sibling.
    const p1 = store.getState().updateTypography({ font_size_pt: 12 }, false);
    const p2 = store.getState().updateTypography({ leading_pt: 16 }, false);
    const p3 = store.getState().updateTypography({ accent_color: '#zzz' }, false);
    const p4 = store.getState().updateTypography({ indent_em: 2.0 }, false);

    releaseFirst(applyOptimisticTypography(truth, { font_size_pt: 12 }));
    const results = await Promise.all([p1, p2, p3, p4]);
    expect(results).toEqual([true, true, false, true]);
    expect(sentPatches).toEqual([
      { font_size_pt: 12 },
      { leading_pt: 16 },
      { accent_color: '#zzz' },
      { indent_em: 2.0 },
    ]);
    expect(store.getState().volumeSettings?.layout.font_size_pt).toBe(12);
    expect(store.getState().volumeSettings?.layout.leading_pt).toBe(16);
    expect(store.getState().volumeSettings?.layout.indent_em).toBe(2.0);
    expect(store.getState().volumeSettings?.layout.accent_color).toBe('#8B2626');

    // Valid 6-digit hex ink still coalesces with a queued sibling patch.
    sentPatches.length = 0;
    let releaseHold!: (val: VolumeSettingsView) => void;
    vi.mocked(mockClient.setTypography).mockImplementationOnce(
      (_volId, patch) =>
        new Promise<VolumeSettingsView>((resolve) => {
          sentPatches.push({ ...patch });
          releaseHold = (val) => {
            truth = val;
            resolve(val);
          };
        }),
    );
    const q1 = store.getState().updateTypography({ font_size_pt: 13 }, false);
    const q2 = store.getState().updateTypography({ accent_color: '#1A3B5C' }, false);
    const q3 = store.getState().updateTypography({ leading_pt: 17 }, false);
    releaseHold(applyOptimisticTypography(truth, { font_size_pt: 13 }));
    expect(await Promise.all([q1, q2, q3])).toEqual([true, true, true]);
    expect(sentPatches).toEqual([
      { font_size_pt: 13 },
      { accent_color: '#1A3B5C', leading_pt: 17 },
    ]);
    handle.dispose();
  });

  it.each(['accepted', 'refused', 'incomplete'])(
    'keeps a versioned edit separate from the ordinary changes on both sides (%s)',
    async (outcome) => {
      const { handle, state, client } = await openImposeOptions();
      let settings = state().volumeSettings!;
      const onApplied = vi.fn();
      const onInterrupted = vi.fn(() => 'Review the book');
      try {
        const set = vi.mocked(client.setTypography).mockImplementation(async (_id, patch, opts) => {
          if (opts && outcome === 'refused') throw new QuireError('Refused', 'invalid_input');
          settings = { ...applyOptimisticTypography(settings, patch), state_version: settings.state_version + 1 };
          return opts && outcome === 'incomplete' ? { ...settings, volume_id: 2 } : settings;
        });
        vi.mocked(client.getVolumeSettings).mockImplementation(async () => settings);
        const guard = { expectedStateVersion: 2, onApplied, onInterrupted };
        const updates = [
          state().updateTypography({ font_size_pt: 12 }, false),
          state().updateTypography({ leading_pt: 16 }, false),
          state().updateTypography({ chapter_heading_font: null }, false, { guard }),
          state().updateTypography({ indent_em: 2 }, false),
        ];
        expect(await Promise.all(updates)).toEqual([true, true, outcome === 'accepted', true]);
        expect(set.mock.calls).toEqual([
          [1, { font_size_pt: 12 }],
          [1, { leading_pt: 16 }],
          [1, { chapter_heading_font: null }, { expectedStateVersion: 2 }],
          [1, { indent_em: 2 }],
        ]);
        if (outcome === 'accepted') expect(onApplied).toHaveBeenCalledExactlyOnceWith(3);
        else expect(onApplied).not.toHaveBeenCalled();
        expect(onInterrupted).toHaveBeenCalledTimes(outcome === 'incomplete' ? 1 : 0);
      } finally {
        handle.dispose();
      }
    },
  );

  it('applies optimistic typography immediately, coalesces queued patches, and rolls back on error', async () => {
    let resolveFirst!: (val: VolumeSettingsView) => void;
    let callCount = 0;
    const base = makeTestVolumeSettings();

    const mockClient = createMockClient({
      setTypography: vi.fn((_volId, patch) => {
        callCount += 1;
        if (callCount === 1) {
          return new Promise<VolumeSettingsView>((resolve) => {
            resolveFirst = resolve;
          });
        }
        return Promise.resolve(applyOptimisticTypography(base, { font_size_pt: 12, ...patch }));
      }),
    });

    const handle = createStudioStore({
      createClient: async () => mockClient,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));

    // Fire 3 rapid updates while the first RPC is still in flight.
    const p1 = store.getState().updateTypography({ font_size_pt: 12 }, false);
    const p2 = store.getState().updateTypography({ leading_pt: 16 }, false);
    const p3 = store.getState().updateTypography({ indent_em: 2.0 }, false);

    // UI reflects all 3 optimistic patches immediately.
    expect(store.getState().volumeSettings?.layout.font_size_pt).toBe(12);
    expect(store.getState().volumeSettings?.layout.leading_pt).toBe(16);
    expect(store.getState().volumeSettings?.layout.indent_em).toBe(2.0);

    resolveFirst(applyOptimisticTypography(base, { font_size_pt: 12 }));
    const results = await Promise.all([p1, p2, p3]);
    expect(results).toEqual([true, true, true]);
    // Patches 2 and 3 coalesced into a single second RPC call!
    expect(callCount).toBe(2);

    // Roll back to engine truth when setTypography rejects and resolve false.
    const truth = applyOptimisticTypography(base, { font_size_pt: 12, leading_pt: 16, indent_em: 2.0 });
    vi.mocked(mockClient.setTypography).mockRejectedValueOnce(new Error('invalid font size'));
    vi.mocked(mockClient.getVolumeSettings).mockResolvedValueOnce(truth);

    const failedOk = await store.getState().updateTypography({ font_size_pt: 99 }, false);
    expect(failedOk).toBe(false);
    expect(store.getState().volumeSettings?.layout.font_size_pt).toBe(12);
    expect(store.getState().lastError).toBe('invalid font size');

    // updateImposition also returns true on success and false on error.
    expect(await store.getState().updateImposition({ creep_mm: 0.4 })).toBe(true);
    vi.mocked(mockClient.setImposition).mockRejectedValueOnce(new Error('invalid creep'));
    expect(await store.getState().updateImposition({ creep_mm: 99 })).toBe(false);

    handle.dispose();
  });

  it('preserves pending typography and imposition patches queued for a new projectGen mid-flush', async () => {
    let releaseFirstTypo!: (val: VolumeSettingsView) => void;
    const base = makeTestVolumeSettings();
    let typoCalls = 0;

    const mockClient = createMockClient({
      setTypography: vi.fn((_volId, patch) => {
        typoCalls += 1;
        if (typoCalls === 1) {
          return new Promise<VolumeSettingsView>((resolve) => {
            releaseFirstTypo = resolve;
          });
        }
        return Promise.resolve(applyOptimisticTypography(base, patch));
      }),
    });

    const handle = createStudioStore({
      createClient: async () => mockClient,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importManuscript(makeFile('book-a.epub', [0x50, 0x4b, 0x03, 0x04]));

    // Start a typography flush in projectGen A.
    const stalePromise = store.getState().updateTypography({ font_size_pt: 13 }, false);
    expect(typoCalls).toBe(1);

    // Load a new book while Book A's setTypography RPC is still in flight: the unsaved guard
    // pauses for confirmation, and confirming proceeds to load Book B (bumping projectGen to B).
    await store.getState().importManuscript(makeFile('book-b.epub', [0x50, 0x4b, 0x03, 0x04]));
    expect(store.getState().pendingReplace?.kind).toBe('replace');
    await store.getState().confirmPendingReplace('discard');

    // Queue a patch belonging to Book B before Book A's in-flight RPC settles.
    const freshPromise = store.getState().updateTypography({ font_size_pt: 14 }, false);

    // Release Book A's stale RPC: Book A resolves false, and Book B's queued patch still flushes and resolves true.
    releaseFirstTypo(applyOptimisticTypography(base, { font_size_pt: 13 }));
    const [staleOk, freshOk] = await Promise.all([stalePromise, freshPromise]);
    expect(staleOk).toBe(false);
    expect(freshOk).toBe(true);
    expect(typoCalls).toBe(2);
    expect(store.getState().volumeSettings?.layout.font_size_pt).toBe(14);

    handle.dispose();
  });

  it('closes Impose Options when leaving the Print ribbon tab', async () => {
    const mockClient = createMockClient();
    const handle = createStudioStore({
      createClient: async () => mockClient,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));

    store.getState().setRibbonTab('print');
    store.getState().setImposeOptionsOpen(true);
    expect(store.getState().activeModal?.kind === 'imposeOptions').toBe(true);

    store.getState().setRibbonTab('design');
    expect(store.getState().activeModal?.kind === 'imposeOptions').toBe(false);

    handle.dispose();
  });

  it('uses getCompiledPdf in low_memory downloadReadingPdf without wiping imposedOutput and prefers core spine thickness', async () => {
    const readingPdf = new Uint8Array([0x25, 0x50, 0x44, 0x46, 0x2d, 0x31]);
    const getCompiledPdf = vi.fn(async () => readingPdf);
    const triggerDownload = vi.fn();
    const mockClient = createMockClient({
      getCompiledPdf,
      getVolumeSettings: vi.fn(async () => ({
        ...makeTestVolumeSettings(),
        compiled_signature_plan: BASE_SIGNATURE_PLAN,
        compiled_spine_mm: 7.4,
      })),
    });

    const handle = createStudioStore({
      createClient: async () => mockClient,
      localStorage: null,
      sessionStorage: null,
      triggerDownload,
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importManuscript(makeFile('lowmem.epub', [0x50, 0x4b, 0x03, 0x04]));
    store.getState().setMemoryProfile('low_memory');

    await store.getState().imposeActiveVolume();
    // low_memory releases reading bytes while keeping diagnostics and imposedOutput,
    // and diagnostics.estimated_spine_mm uses core's compiled_spine_mm (7.4 mm).
    expect(store.getState().compiledPdfBytes).toBeNull();
    expect(store.getState().imposedOutput).not.toBeNull();
    expect(store.getState().diagnostics?.estimated_spine_mm).toBe(7.4);

    vi.mocked(mockClient.compileBook).mockClear();
    await store.getState().downloadReadingPdf();
    expect(getCompiledPdf).toHaveBeenCalledWith(1);
    expect(mockClient.compileBook).not.toHaveBeenCalled();
    expect(store.getState().imposedOutput).not.toBeNull();
    expect(triggerDownload).toHaveBeenCalledWith(
      readingPdf,
      'sample-book-vol1-reading.pdf',
      'application/pdf',
    );

    // If the engine cache was evicted (getCompiledPdf throws), downloadReadingPdf falls back to compileBook.
    getCompiledPdf.mockRejectedValueOnce(new Error('not compiled'));
    await store.getState().downloadReadingPdf();
    expect(mockClient.compileBook).toHaveBeenCalledTimes(1);

    handle.dispose();
  });

  it('returns Page Design to Book Options and defers the preview refresh until Book Options closes', async () => {
    const mockClient = createMockClient();
    const handle = createStudioStore({
      createClient: async () => mockClient,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));
    await new Promise((resolve) => setTimeout(resolve, 200));
    const preview = vi.mocked(mockClient.previewChapterSvg);

    // Custom Pages from Book Options: the edit defers, closing Page Design reopens Book Options.
    store.getState().setBookOptionsOpen(true);
    store.getState().setBookOptionsOpen(false);
    store.getState().setPageDesignTarget({ kind: 'title_page', returnToBookOptions: true });
    preview.mockClear();
    await store.getState().updateTypography({ font_size_pt: 12 });
    store.getState().setPageDesignTarget(null);
    expect(store.getState().activeModal?.kind === 'bookOptions').toBe(true);
    expect(preview).not.toHaveBeenCalled();
    store.getState().setBookOptionsOpen(false);
    await vi.waitFor(() => expect(preview).toHaveBeenCalledTimes(1));

    // Page Design opened from the canvas closes straight back to it and flushes the refresh.
    store.getState().setPageDesignTarget({ kind: 'end_page' });
    preview.mockClear();
    await store.getState().updateTypography({ font_size_pt: 13 });
    expect(preview).not.toHaveBeenCalled();
    store.getState().setPageDesignTarget(null);
    expect(store.getState().activeModal?.kind === 'bookOptions').toBe(false);
    await vi.waitFor(() => expect(preview).toHaveBeenCalledTimes(1));

    handle.dispose();
  });

  it('returns Assets to Book Options when opened from it and defers preview refresh until closed', async () => {
    const mockClient = createMockClient();
    const handle = createStudioStore({
      createClient: async () => mockClient,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));
    await new Promise((resolve) => setTimeout(resolve, 200));
    const preview = vi.mocked(mockClient.previewChapterSvg);

    // Opened from Book Options: typography edits defer, closing Assets reopens Book Options.
    store.getState().setBookOptionsOpen(true);
    store.getState().setBookOptionsOpen(false);
    store.getState().setAssetsOpen(true, { returnToBookOptions: true });
    expect(store.getState().activeModal?.kind === 'assets').toBe(true);
    expect(store.getState().activeModal).toEqual({ kind: 'assets', returnToBookOptions: true });
    preview.mockClear();
    await store.getState().updateTypography({ scene_break_asset: 'fleuron' });
    expect(preview).not.toHaveBeenCalled();

    store.getState().setAssetsOpen(false);
    expect(store.getState().activeModal).toEqual({ kind: 'bookOptions' });
    expect(preview).not.toHaveBeenCalled();

    store.getState().setBookOptionsOpen(false);
    await vi.waitFor(() => expect(preview).toHaveBeenCalledTimes(1));

    // Opened directly: closing Assets returns straight to the canvas and flushes the refresh.
    store.getState().setAssetsOpen(true);
    expect(store.getState().activeModal).toEqual({ kind: 'assets', returnToBookOptions: false });
    preview.mockClear();
    await store.getState().updateTypography({ scene_break_asset: null });
    expect(preview).not.toHaveBeenCalled();

    store.getState().setAssetsOpen(false);
    expect(store.getState().activeModal?.kind === 'bookOptions').toBe(false);
    await vi.waitFor(() => expect(preview).toHaveBeenCalledTimes(1));

    // Closing the project clears Assets together with its return-to-Book-Options payload.
    store.getState().setAssetsOpen(true, { returnToBookOptions: true });
    await store.getState().closeProject();
    expect(store.getState().activeModal).toBeNull();

    handle.dispose();
  });

  it('refreshes volumeSettings after compileBook so toc_preview switches from estimated to exact', async () => {
    const estEntry = {
      node_id: 1,
      title: 'Chapter 1',
      level: 1,
      page: 5,
      is_divider: false,
      exact: false,
    };
    const exactEntry = { ...estEntry, exact: true };
    let settings: VolumeSettingsView = {
      ...makeTestVolumeSettings(),
      toc_preview: [estEntry],
    };
    const mockClient = createMockClient({
      getVolumeSettings: vi.fn(async () => settings),
      compileBook: vi.fn(async () => {
        settings = {
          ...makeTestVolumeSettings(),
          compiled_signature_plan: BASE_SIGNATURE_PLAN,
          toc_preview: [exactEntry],
        };
        return {
          diagnostics: {
            total_pages: 8,
            blank_verso_pages: [],
            estimated_spine_mm: 1.2,
            signature_plan: BASE_SIGNATURE_PLAN,
            chapters: [],
            short_trailing_pages: [],
            widows_and_orphans: [],
            image_warnings: [],
            warnings: [],
            structured_warnings: [],
          },
          pdfBytes: new Uint8Array([37, 80, 68, 70]),
        };
      }),
    });
    const handle = createStudioStore({
      createClient: async () => mockClient,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));
    expect(store.getState().volumeSettings?.toc_preview).toEqual([estEntry]);

    await store.getState().compileActiveVolume();
    expect(store.getState().volumeSettings?.toc_preview).toEqual([exactEntry]);
    expect(store.getState().volumeSettings?.compiled_signature_plan).toEqual(BASE_SIGNATURE_PLAN);

    handle.dispose();
  });

  it('refreshes manual binding measurements while retaining rendered ink and conversion findings', async () => {
    const spine = (mm: number): StructuredWarning => ({
      code: 'spine_thick', message: String(mm), informational: false,
      detail: { kind: 'printed_spine_thick', spine_mm: mm, limit_mm: 40, is_pdf: true },
    });
    const stamp: StructuredWarning = {
      code: 'dropped_content', message: 'Missing printable annotation', page: 6, informational: false,
    };
    const { handle, client, state } = await openImposeOptions();
    const pdfBytes = new Uint8Array([37, 80, 68, 70]);
    try {
      handle.store.setState({
        imposedOutput: renderedSheets(state().volumeSettings!, {
          pdfBytes, warnings: [stamp.message, '42.4'], structured_warnings: [stamp, spine(42.4)],
        }),
      });
      for (const [caliper, warnings] of [[0.39, [spine(41.3)]], [0.1, []]] as const) {
        const { volumeSettings } = state();
        vi.mocked(client.setImposition).mockResolvedValueOnce({
          ...volumeSettings!, state_version: volumeSettings!.state_version + 1,
          paper_caliper_mm: caliper, compiled_structured_warnings: [...warnings],
        });
        expect(await state().updateImposition({ paper_caliper_mm: caliper })).toBe(true);
        expect(selectCurrentSheets(state())?.pdfBytes).toBe(pdfBytes);
        expect(state().imposedOutput?.structured_warnings).toEqual([stamp, ...warnings]);
        expect(state().imposedOutput?.warnings).toEqual([stamp, ...warnings].map((w) => w.message));
        expect(state().reimposeOwed).toBe(false);
      }
    } finally {
      handle.dispose();
    }
  });

  it('re-imposes on a caliper-only patch in auto creep mode, skips in manual mode, and supports targeting another volume in updateTypography', async () => {
    vi.useFakeTimers();
    try {
      let settings = makeTestVolumeSettings();
      const mockClient = createMockClient({
        getVolumeSettings: vi.fn(async (volId: number) => ({ ...settings, volume_id: volId })),
        setImposition: vi.fn(async (_volId, patch) => {
          settings = {
            ...settings,
            state_version: settings.state_version + 1,
            paper_caliper_mm: patch.paper_caliper_mm ?? settings.paper_caliper_mm,
            imposition: {
              ...settings.imposition,
              creep_mode: patch.creep_mode ?? settings.imposition.creep_mode,
            },
          };
          return settings;
        }),
        setTypography: vi.fn(async (volId, patch) => ({
          ...settings,
          volume_id: volId,
          layout: { ...settings.layout, ...patch },
        })),
      });
      const handle = createStudioStore({
        createClient: async () => mockClient,
        localStorage: null,
        sessionStorage: null,
        triggerDownload: vi.fn(),
      });
      const { store } = handle;
      await store.getState().connectClient();
      await store.getState().importManuscript(makeFile('creep.epub', [0x50, 0x4b, 0x03, 0x04]));

      // Simulate an already-imposed Sheets view.
      store.setState({
        imposedOutput: renderedSheets(settings, {
          pdfBytes: new Uint8Array([37, 80, 68, 70]),
          outputPdfPages: 4,
          warnings: [],
        }),
      });

      // Manual mode: caliper-only patch must NOT schedule a re-impose.
      await store.getState().updateImposition({ paper_caliper_mm: 0.14 });
      await vi.advanceTimersByTimeAsync(250);
      expect(mockClient.imposePdf).not.toHaveBeenCalled();

      // Auto mode: caliper-only patch MUST re-impose so Sheets view updates creep.
      await store.getState().updateImposition({ creep_mode: 'auto' });
      await vi.advanceTimersByTimeAsync(250);
      const callsAfterAuto = vi.mocked(mockClient.imposePdf).mock.calls.length;
      expect(callsAfterAuto).toBe(1);

      await store.getState().updateImposition({ paper_caliper_mm: 0.22 });
      await vi.advanceTimersByTimeAsync(250);
      expect(vi.mocked(mockClient.imposePdf).mock.calls.length).toBe(callsAfterAuto + 1);

      // Multi-book unlink path: updateTypography can patch volume 2 without disturbing active volume 1.
      const ok = await store.getState().updateTypography({ font_family: 'Liberation Serif' }, false, {
        volumeId: 2,
      });
      expect(ok).toBe(true);
      expect(mockClient.setTypography).toHaveBeenCalledWith(2, { font_family: 'Liberation Serif' });
      expect(store.getState().activeVolumeId).toBe(1);

      handle.dispose();
    } finally {
      vi.useRealTimers();
    }
  });
});
