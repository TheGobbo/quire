import { describe, expect, it, vi } from 'vitest';
import { QuireError } from '@/client/types';
import { createStudioStore } from './createStudioStore';
import { createMockClient, makeFile } from './testHarness';
import type { StudioStore } from './types';

describe('library writes and the open book', () => {
  it.each(['initials', 'ornaments', 'pages'] as const)(
    'never re-requests a deleted %s thumbnail while waiting for the library list',
    async (category) => {
      const client = createMockClient({ removeLocalAsset: async () => ({ changed: true }) });
      const handle = createStudioStore({ createClient: async () => client });
      const state = handle.store.getState;
      try {
        await state().connectClient();
        handle.store.setState({ localAssets: { ...state().localAssets!, [category]: ['old'] } });
        const invalidations: string[][] = [];
        const unsubscribe = handle.store.subscribe((next, prev) => {
          if (next.assetVersion !== prev.assetVersion) invalidations.push(next.localAssets![category]);
        });
        await state().removeLocalAssets(category, ['old'], 'old');
        unsubscribe();
        expect(invalidations).toEqual([[]]);
      } finally {
        handle.dispose();
      }
    },
  );

  const art = () => makeFile('rose.png', [2]);
  const font = () => makeFile('rose.ttf', [3]);
  const changes = [
    ['registerCraftAsset', (s) => s.registerCraftAsset('ornaments', 'rose', art())],
    ['registerCraftAsset', (s) => s.registerCraftAsset('pages', 'rose', art())],
    ['registerCraftAsset', (s) => s.registerCraftAssetsBatch('initials', [{ assetId: 'rose', file: art() }])],
    ['registerUserFont', (s) => s.registerUserFont(font())],
    ['reenableQuarantinedFont', (s) => s.reenableQuarantinedFont('rose', 'rose.ttf')],
    ['removeLocalAsset', (s) => s.removeQuarantinedFont('rose', 'rose.ttf')],
    ['removeFonts', (s) => s.removeLocalAssets('fonts', ['rose.ttf'], 'Rose')],
  ] as const satisfies ReadonlyArray<[string, (s: StudioStore) => Promise<unknown>]>;

  const failures = changes.flatMap(([method, change]) => {
    const codes = ['network_error'];
    if (method === 'registerUserFont' || method === 'removeLocalAsset' || method === 'removeFonts') {
      codes.push('recovery_required');
    }
    return codes.map((code) => ({ method, change, code }));
  });

  it.each(failures)('retires old pages after $method advances the book despite $code', async ({ method, change, code }) => {
    const raw = code === 'recovery_required' ? 'hidden .Face.ttf.backup-1-2' : 'lost reply';
    const write = vi.fn(async () => { throw new QuireError(raw, code); });
    const client = createMockClient({ [method]: write });
    const handle = createStudioStore({ createClient: async () => client, triggerDownload: vi.fn() });
    const state = handle.store.getState;
    try {
      await state().connectClient();
      await state().importManuscript(makeFile('book.epub', [0x50, 0x4b]));
      await state().compileActiveVolume();
      expect(state().compiledPdfBytes).not.toBeNull();
      const book = state().structure!;
      const assets = state().assetVersion;
      vi.mocked(client.inspectStructure).mockResolvedValue({ ...book, state_version: book.state_version + 1 });
      vi.mocked(client.listLocalAssets).mockResolvedValue({ ...state().localAssets!, ornaments: ['new'] });
      const result = await change(state());
      expect(Array.isArray(result) ? result.length : result).toBeFalsy();
      expect(write).toHaveBeenCalledTimes(1);
      expect(state().lastError).toBe(raw);
      if (code === 'recovery_required') expect(state().lastToast).toContain('Diagnostics');
      expect(state().hasUnsavedChanges).toBe(true);
      expect(state().assetVersion).toBeGreaterThan(assets);
      expect(state().localAssets?.ornaments).toEqual(['new']);
      expect(state().compiledPdfBytes).toBeNull();
      await state().downloadReadingPdf();
      expect(client.compileBook).toHaveBeenCalledTimes(2);
    } finally {
      handle.dispose();
    }
  });

  it.each([true, false])('marks font edits before a failed refresh only when saved files change (%s)', async (changed) => {
    const answer = { changed: true, project_changed: changed };
    const client = createMockClient({
      registerUserFont: async () => ({ ...answer, families: ['Rose'], filenames: ['rose.ttf'], skippedVariableCount: 0 }),
      removeLocalAsset: async () => answer,
      removeFonts: async () => ({ ...answer, state_version: 1 }),
      reenableQuarantinedFont: async () => answer,
    });
    const handle = createStudioStore({ createClient: async () => client });
    const state = handle.store.getState;
    try {
      await state().connectClient();
      await state().importManuscript(makeFile('book.epub', [0x50, 0x4b]));
      vi.mocked(client.listLocalAssets).mockRejectedValue(new QuireError('read failed', 'request_timeout'));
      for (const [method, change] of changes) {
        if (method === 'registerCraftAsset') continue;
        handle.store.setState({ hasUnsavedChanges: false });
        await change(state());
        expect(state().hasUnsavedChanges).toBe(changed);
      }
    } finally {
      handle.dispose();
    }
  });

  it.each(['welcome', 'pdf'] as const)('limits recovery to the library on %s', async (surface) => {
    const client = createMockClient();
    const handle = createStudioStore({ createClient: async () => client });
    const state = handle.store.getState;
    try {
      await state().connectClient();
      if (surface === 'pdf') await state().importPdf(makeFile('book.pdf', [0x25, 0x50]));
      const before = state();
      vi.mocked(client.registerCraftAsset).mockRejectedValueOnce(new SyntaxError('truncated reply'));
      vi.mocked(client.listLocalAssets).mockResolvedValue({ ...before.localAssets!, ornaments: ['rose'] });
      expect(await state().registerCraftAsset('ornaments', 'rose', art())).toBe(false);
      expect(state().localAssets?.ornaments).toEqual(['rose']);
      expect(state().hasUnsavedChanges).toBe(false);
      expect(state().imposedOutput).toBe(before.imposedOutput);
      expect(client.inspectStructure).not.toHaveBeenCalled();
    } finally {
      handle.dispose();
    }
  });

  it.each(['listLocalAssets', 'getVolumeSettings'] as const)(
    'refreshes thumbnails and the spread after an accepted replacement even if %s fails twice',
    async (read) => {
      const client = createMockClient();
      const handle = createStudioStore({ createClient: async () => client });
      const state = handle.store.getState;
      try {
        await state().connectClient();
        await state().importManuscript(makeFile('book.epub', [0x50, 0x4b]));
        state().setAssetsOpen(true);
        const assets = state().assetVersion;
        const preview = vi.mocked(client.previewChapterSvg);
        preview.mockClear();
        vi.mocked(client.registerCraftAsset).mockResolvedValue({ project_changed: true });
        vi.mocked(client[read]).mockRejectedValue(new QuireError('read failed', 'request_timeout'));
        await state().registerCraftAsset('ornaments', 'rose', art());
        expect(state().lastError).toBe('read failed');
        expect(state().assetVersion).toBeGreaterThan(assets);
        expect(state().hasUnsavedChanges).toBe(true);
        expect(preview).not.toHaveBeenCalled();
        state().setAssetsOpen(false);
        await vi.waitFor(() => expect(preview).toHaveBeenCalledTimes(1));
      } finally {
        handle.dispose();
      }
    },
  );
});
