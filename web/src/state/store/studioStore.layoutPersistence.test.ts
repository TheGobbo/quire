import { describe, expect, it, vi } from 'vitest';
import { createBrowserDraftStore } from '@/client/draftStore';
import { createVirtualBrowser } from '@/client/testBrowserStorage';
import { QuireError, type NudgeReport } from '@/client/types';
import { STEPS } from '@/features/tutorial/steps';
import { defaultTranslator } from '@/i18n';
import { applyOptimisticImposition, applyOptimisticTypography } from './helpers';
import { createStudioStore } from './createStudioStore';
import { createMockClient, makeEpubReport } from './testHarness';

const nudge = { maxLeadingDeltaPt: 0.5, maxTrackingEm: 0.01, dryRun: false };
const nudgeReport = (resolved: boolean, dryRun = false): NudgeReport => ({
  dry_run: dryRun, volume_id: 1, state_version: 1,
  before_pages: 8, after_pages: 8, before_sheets: 2, after_sheets: 2,
  before_short_trailing: 1, after_short_trailing: resolved ? 0 : 1,
  actions: [{
    node_id: 1, title: 'Chapter 1', before_trailing_lines: 2,
    leading_delta_pt: -0.5, tracking_em: 0, resolved,
  }],
});

async function openSavedBook() {
  const browser = createVirtualBrowser();
  browser.idb.seedEntry('book', 'Book', new Uint8Array([1]));
  const storage = createBrowserDraftStore(browser.tabEnv('tab'));
  const client = createMockClient();
  const triggerDownload = vi.fn();
  client.info.capabilities.draftRecovery = true;
  const handle = createStudioStore({
    createClient: async () => client,
    browserDraftStore: storage,
    triggerDownload,
    localStorage: null,
    sessionStorage: null,
  });
  const state = handle.store.getState;
  await state().connectClient();
  await state().openFromBookshelf('book');
  await state().compileActiveVolume();
  expect(state().compileState).toBe('ready');
  expect(state().browserSave).toBe('saved');
  return {
    client, state, setState: handle.store.setState, storage, triggerDownload, flush: handle.flushBrowserSave,
    dispose() {
      handle.dispose();
      storage.dispose();
    },
  };
}

describe('saving accepted edits independently of their readback', () => {
  it.each([
    ['typography', false], ['typography', true], ['imposition', false], ['imposition', true],
  ] as const)('reconciles %s after a lost reply, even if settings readback fails (%s)', async (kind, loseRead) => {
    const { client, state, triggerDownload, flush, dispose } = await openSavedBook();
    const lost = new QuireError('lost reply', 'network_error');
    try {
      await state().imposeActiveVolume();
      const before = state().volumeSettings!;
      const priorSheets = state().imposedOutput;
      const next = kind === 'typography'
        ? applyOptimisticTypography(before, { font_size_pt: 17 })
        : applyOptimisticImposition(before, { duplex_mode: 'backs_only' });
      next.state_version = before.state_version + 1;
      vi.mocked(client.inspectStructure).mockResolvedValue(makeEpubReport({
        undo_depth: 1, state_version: next.state_version,
      }));
      const read = vi.mocked(client.getVolumeSettings).mockResolvedValue(next);
      if (loseRead) read.mockRejectedValue(lost);
      const setter = kind === 'typography' ? client.setTypography : client.setImposition;
      vi.mocked(setter).mockRejectedValueOnce(lost);
      const ok = kind === 'typography'
        ? await state().updateTypography({ font_size_pt: 17 })
        : await state().updateImposition({ duplex_mode: 'backs_only' });
      expect(ok).toBe(false);
      expect(state().hasUnsavedChanges).toBe(true);
      expect(state().browserSave).toBe('pending');
      expect(state().structure?.undo_depth).toBe(1);
      expect(state().reimposeOwed || state().imposedOutput !== priorSheets).toBe(true);
      if (kind === 'typography') expect(state().compiledPdfBytes).toBeNull();

      const request = () => state().requestExportPdf(kind === 'typography' ? 'reading' : 'imposed');
      if (loseRead) {
        await request();
        expect(triggerDownload).not.toHaveBeenCalled();
        read.mockResolvedValue(next);
      }
      await request();
      expect(state().volumeSettings).toEqual(next);
      expect(triggerDownload).toHaveBeenCalledTimes(1);
      if (kind === 'typography') expect(client.compileBook).toHaveBeenCalledTimes(2);
      else expect(triggerDownload.mock.calls[0]?.[1]).toContain('-backs-');
      expect(setter).toHaveBeenCalledTimes(1);
      expect(await flush()).toBe(true);
    } finally {
      dispose();
    }
  });

  it.each([
    ['preset', false], ['preset', true], ['nudge', false], ['nudge', true],
  ] as const)('reconciles a lost %s report only when the book may have changed (%s)', async (kind, changed) => {
    const { client, state, triggerDownload, dispose } = await openSavedBook();
    try {
      const old = state().compiledPdfBytes;
      const settings = state().volumeSettings!;
      if (changed) {
        const version = settings.state_version + 1;
        vi.mocked(client.inspectStructure).mockResolvedValue(makeEpubReport({
          undo_depth: 1, state_version: version,
        }));
        vi.mocked(client.getVolumeSettings).mockResolvedValue({ ...settings, state_version: version });
      }
      const write = kind === 'preset' ? client.applyPreset : client.nudgeTrailingPages;
      vi.mocked(write).mockRejectedValueOnce(new QuireError('lost reply', 'network_error'));
      const report = kind === 'preset'
        ? await state().applyPreset('{}')
        : await state().nudgeTrailingPages(nudge);
      expect(report).toBeNull();
      expect(state().lastError).toBe('lost reply');
      expect(state().hasUnsavedChanges).toBe(changed);
      expect(state().browserSave).toBe(changed ? 'pending' : 'saved');
      expect(state().structure?.undo_depth).toBe(changed ? 1 : 0);
      expect(state().compiledPdfBytes).toBe(changed ? null : old);
      await state().requestExportPdf('reading');
      expect(triggerDownload).toHaveBeenCalledTimes(1);
      expect(client.compileBook).toHaveBeenCalledTimes(changed ? 2 : 1);
      expect(write).toHaveBeenCalledTimes(1);
    } finally {
      dispose();
    }
  });

  it('keeps an unchanged saved revision clean after a lost layout reply', async () => {
    const { client, state, dispose } = await openSavedBook();
    try {
      const before = state().compiledPdfBytes;
      vi.mocked(client.setTypography).mockRejectedValueOnce(new QuireError('offline', 'network_error'));
      expect(await state().updateTypography({ font_size_pt: 17 })).toBe(false);
      expect(state().hasUnsavedChanges).toBe(false);
      expect(state().structure?.undo_depth).toBe(0);
      expect(state().compiledPdfBytes).toBe(before);
    } finally {
      dispose();
    }
  });

  it.each(['compileBook', 'getVolumeSettings'] as const)(
    'never exports the earlier PDF when a volume is reselected during %s after a nudge',
    async (read) => {
      const { client, state, triggerDownload, dispose } = await openSavedBook();
      let release!: () => void;
      const pending = new Promise<void>((resolve) => { release = resolve; });
      try {
        const updated = new Uint8Array([2]);
        const compile = vi.mocked(client.compileBook).getMockImplementation()!;
        vi.mocked(client.compileBook).mockImplementation(async (id) => {
          if (read === 'compileBook') await pending;
          return { ...await compile(id), pdfBytes: updated };
        });
        if (read === 'getVolumeSettings') {
          const settings = vi.mocked(client.getVolumeSettings).getMockImplementation()!;
          vi.mocked(client.getVolumeSettings).mockImplementationOnce(async (id) => {
            await pending;
            return settings(id);
          });
        }
        vi.mocked(client.nudgeTrailingPages).mockResolvedValueOnce(nudgeReport(true));
        vi.mocked(client[read]).mockClear();
        const applying = state().nudgeTrailingPages(nudge);
        await vi.waitFor(() => expect(client[read]).toHaveBeenCalled());
        await state().selectVolume(1);
        release();
        await applying;
        await state().requestExportPdf('reading');
        if (state().exportPreflight) await state().confirmExportPreflight();
        expect(triggerDownload.mock.calls[0]?.[0]).toEqual(updated);
      } finally {
        release();
        dispose();
      }
    },
  );

  it.each([
    ['exclude', 'inspectStructure'],
    ['exclude', 'inspectImages'],
    ['exclude', 'getVolumeSettings'],
    ['nudge', 'inspectStructure'],
    ['nudge', 'compileBook'],
    ['nudge', 'getVolumeSettings'],
  ] as const)('keeps the edited book after %s succeeds but %s fails', async (edit, read) => {
    const { client, state, storage, flush, dispose } = await openSavedBook();
    try {
      const editedBytes = new Uint8Array([2]);
      vi.mocked(client.exportProjectArchive).mockResolvedValue(editedBytes);
      vi.mocked(client.inspectStructure).mockResolvedValue(makeEpubReport({ undo_depth: 1 }));
      vi.mocked(client[read]).mockRejectedValueOnce(new Error('readback failed'));
      if (edit === 'exclude') {
        await state().setNodeExcluded(1, true);
      } else {
        vi.mocked(client.nudgeTrailingPages).mockResolvedValueOnce(nudgeReport(true));
        await state().nudgeTrailingPages(nudge);
      }
      expect(state().lastError).toBe('readback failed');
      expect(state().hasUnsavedChanges).toBe(true);
      expect(state().browserSave).toBe('pending');
      if (edit === 'nudge' && read === 'inspectStructure') {
        expect(state().structure?.undo_depth).toBe(1);
        expect(state().compileState).toBe('ready');
      } else {
        expect(state().diagnostics).toBeNull();
        expect(state().compiledPdfBytes).toBeNull();
      }
      expect(await flush()).toBe(true);
      expect(await storage.read('book')).toMatchObject({ kind: 'ok', bytes: editedBytes });
      expect(state().hasUnsavedChanges).toBe(false);
    } finally {
      dispose();
    }
  });

  it('does not advance shelf recency for a preview or a nudge with no resolved chapters', async () => {
    const { client, state, flush, dispose } = await openSavedBook();
    try {
      for (const report of [nudgeReport(true, true), nudgeReport(false)]) {
        vi.mocked(client.nudgeTrailingPages).mockResolvedValueOnce(report);
        await state().nudgeTrailingPages({ ...nudge, dryRun: report.dry_run });
        expect(state().browserSave).toBe('saved');
        expect(await flush()).toBe(true);
        expect(client.exportProjectArchive).not.toHaveBeenCalled();
      }
    } finally {
      dispose();
    }
  });
});

describe('spacing feedback', () => {
  it.each([
    'same result', 'no guide', 'other lesson', 'no listener', 'guide closed during apply', 'other chapter', 'different counts',
  ])(
    'keeps the success notice unless the guide shows the same change (%s)',
    async (scenario) => {
      const { client, state, setState, dispose } = await openSavedBook();
      try {
        const lesson = scenario === 'other lesson' ? 'inspect' : 'endings';
        const page = { node_id: 1, title: 'Chapter 1', page: 2, trailing_lines: 2, trailing_fill_ratio: 0.1 };
        setState({
          tutorialStep: scenario === 'no guide' ? null : STEPS.findIndex((step) => step.id === lesson),
          diagnostics: { ...state().diagnostics!, short_trailing_pages: [page] },
        });
        const settings = state().volumeSettings!;
        const node = scenario === 'other chapter' ? 2 : page.node_id;
        vi.mocked(client.getVolumeSettings).mockResolvedValueOnce({
          ...settings,
          layout: {
            ...settings.layout,
            chapter_overrides: { [node]: { leading_delta_pt: -0.5, tracking_em: 0 } },
          },
        });
        const report = nudgeReport(true);
        if (scenario === 'different counts') report.before_short_trailing = 2;
        vi.mocked(client.nudgeTrailingPages).mockImplementationOnce(async () => {
          if (scenario === 'guide closed during apply') state().setTutorialStep(null);
          return report;
        });

        const before = state();
        const onApplied = before.tutorialStep !== null && lesson === 'endings' && scenario !== 'no listener'
          ? vi.fn() : undefined;
        expect(await state().nudgeTrailingPages(nudge, onApplied)).toEqual(report);
        if (onApplied) expect(onApplied.mock.calls[0][0].diagnostics).toBe(before.diagnostics);
        const notice = defaultTranslator.t('toast.nudgeResult', {
          before: report.before_short_trailing, after: report.after_short_trailing,
        });
        expect(state().toasts.some((toast) => toast.message === notice)).toBe(scenario !== 'same result');
      } finally {
        dispose();
      }
    },
  );
});
