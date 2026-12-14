import { describe, expect, it, vi } from 'vitest';
import { createBrowserDraftStore } from '@/client/draftStore';
import { createVirtualBrowser } from '@/client/testBrowserStorage';
import type { NudgeReport } from '@/client/types';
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
    client, state, storage, triggerDownload, flush: handle.flushBrowserSave,
    dispose() {
      handle.dispose();
      storage.dispose();
    },
  };
}

describe('saving accepted edits independently of their readback', () => {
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
