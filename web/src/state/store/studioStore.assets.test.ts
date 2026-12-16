import { describe, expect, it, vi } from 'vitest';
import { createBrowserDraftStore } from '@/client/draftStore';
import { createVirtualBrowser } from '@/client/testBrowserStorage';
import { type ChapterView, QuireError, type VolumeSettingsView } from '@/client/types';
import { createStudioStore } from './createStudioStore';
import { MAX_PROBLEMS } from './helpers';
import {
  BASE_SIGNATURE_PLAN,
  makeTestImageDiagnostic,
  makeTestVolumeSettings,
} from './testFixtures';
import { createMockClient, createReplyQueue, makeEpubReport, makeFile } from './testHarness';

describe('createStudioStore (assets, fonts & images)', () => {
  for (const mode of ['browser_wasm', 'local_native'] as const) {
    it.each([
      ['single', 'ornaments'], ['batch', 'ornaments'],
      ['single', 'initials'], ['batch', 'initials'],
      ['single', 'pages'], ['batch', 'pages'],
      ['single', 'fonts'],
    ] as const)(
      `Home waits for a %s replacement of embedded %s outside the active volume in ${mode}`,
      async (delivery, category) => {
        const browserDraftStore = createBrowserDraftStore(createVirtualBrowser().tabEnv('studio'));
        const original = new Uint8Array([1, 2]);
        let embedded: Uint8Array = original;
        let projectChanged = false;
        const base = makeEpubReport();
        const report = makeEpubReport({
          total_nodes: 3, chapter_count: 3,
          tree: [...base.tree, { ...base.tree[1], id: 3, title: 'Excluded chapter' }],
          volumes: [1, 2].map((volume_id) => ({
            ...base.volumes[0], volume_id, node_ids: [volume_id], chapter_count: 1, node_count: 1,
            first_node: volume_id, last_node: volume_id,
          })),
        });
        // An excluded chapter's initial, a hidden page and other volumes' ornaments
        // have no active print diagnostics. Only the engine knows what the archive embeds.
        const client = createMockClient({
          importManuscript: async () => report,
          listLocalAssets: async () => ({
            library_revision: 'reviewed',
            fonts: [], initials: [], ornaments: [], pages: [], loaded_font_families: [],
          }),
          registerUserFont: async (name, bytes) => {
            if (projectChanged) embedded = bytes;
            return { project_changed: projectChanged, families: ['Rose'], filenames: [name], skippedVariableCount: 0 };
          },
          registerCraftAsset: async (_, id, _name, bytes) => {
            if (id === 'bad') throw new Error('Unreadable image');
            if (projectChanged) embedded = bytes;
            return { project_changed: projectChanged };
          },
          exportProjectArchive: async () => embedded,
        });
        client.info.mode = mode;
        client.info.capabilities.bookshelf = mode === 'local_native';
        client.info.capabilities.draftRecovery = true;
        const handle = createStudioStore({ createClient: async () => client, browserDraftStore });
        const state = handle.store.getState;
        const upload = (assetId: string, bytes: number[]) => {
          if (category === 'fonts') return state().registerUserFont(makeFile(assetId + '.ttf', bytes));
          const file = makeFile('rose.png', bytes);
          return delivery === 'single'
            ? state().registerCraftAsset(category, assetId, file, true)
            : state().registerCraftAssetsBatch(category, [
                { assetId, file }, { assetId: 'bad', file },
              ], true);
        };
        try {
          await state().connectClient();
          await state().importManuscript(makeFile('book.epub', [0x50, 0x4b]));
          expect(await handle.flushBrowserSave()).toBe(true);
          const id = state().activeShelfDocId!;
          await upload('unused', [3, 4]);
          await upload('rose', [...original]);
          expect(state().hasUnsavedChanges).toBe(false);
          if (mode === 'browser_wasm') expect(state().browserSave).toBe('saved');

          projectChanged = true;
          const updating = upload('rose', [1, 3]);
          state().requestCloseProject();
          await updating;
          expect(client.getAssetBytes).not.toHaveBeenCalled();
          expect(client.getVolumeSettings).not.toHaveBeenCalledWith(2);
          if (mode === 'browser_wasm') {
            await vi.waitFor(() => expect(state().structure).toBeNull());
            expect(await browserDraftStore.read(id)).toMatchObject({
              kind: 'ok', bytes: new Uint8Array([1, 3]),
            });
          } else {
            await vi.waitFor(() => expect(state().pendingReplace?.kind).toBe('close'));
            expect(state().hasUnsavedChanges).toBe(true);
          }
        } finally {
          handle.dispose();
          browserDraftStore.dispose();
        }
      },
    );
  }

  it.each([
    { overwrite: true, pdf: false, dirty: true },
    { overwrite: false, pdf: false, dirty: false },
    { overwrite: true, pdf: true, dirty: false },
  ])(
    'protects changes on older hosts (overwrite=$overwrite, PDF=$pdf)',
    async ({ overwrite, pdf, dirty }) => {
      const client = createMockClient({ registerCraftAsset: async () => ({}) });
      const handle = createStudioStore({ createClient: async () => client });
      const state = handle.store.getState;
      try {
        await state().connectClient();
        if (pdf) await state().importPdf(makeFile('book.pdf', [0x25, 0x50]));
        else await state().importManuscript(makeFile('book.epub', [0x50, 0x4b]));
        expect(await state().registerCraftAsset('pages', 'art', makeFile('art.png', [2]), overwrite)).toBe(true);
        expect(state().hasUnsavedChanges).toBe(dirty);
      } finally {
        handle.dispose();
      }
    },
  );

  it.each(['single', 'batch', 'remove'])('retires only changed page measurements with their bytes (%s)', async (kind) => {
    const page = (asset_id: string) => makeTestImageDiagnostic({ asset_id, role: 'title_page' });
    const kept = page('kept');
    const before: VolumeSettingsView = {
      ...makeTestVolumeSettings(),
      artwork_diagnostics: [page('cover'), kept],
      unprinted_page_svg_viewports: { end: [146, 210], insert: [210, 148] },
    };
    const client = createMockClient({
      getVolumeSettings: vi.fn(async () => before),
      removeLocalAsset: async () => ({ changed: true }),
    });
    const handle = createStudioStore({ createClient: async () => client });
    const state = handle.store.getState;
    try {
      await state().connectClient();
      await state().importManuscript(makeFile('book.epub', [1]));
      let resume!: (value: VolumeSettingsView) => void;
      const change = (assetId: string) => {
        if (kind === 'remove') return state().removeLocalAssets('pages', [assetId], assetId);
        const file = makeFile(assetId + '.svg', [1]);
        return kind === 'single' ? state().registerCraftAsset('pages', assetId, file)
          : state().registerCraftAssetsBatch('pages', [{ assetId, file }]);
      };
      for (const id of ['cover', 'end']) {
        const version = state().assetVersion;
        vi.mocked(client.getVolumeSettings).mockImplementationOnce(() => new Promise(resolve => { resume = resolve; }));
        const pending = change(id);
        await vi.waitFor(() => expect(state().assetVersion).toBeGreaterThan(version));
        const current = state().volumeSettings!;
        expect(current.artwork_diagnostics).toEqual(id === 'cover' ? [kept] : before.artwork_diagnostics);
        expect(current.unprinted_page_svg_viewports).toEqual(id === 'end' ? { insert: [210, 148] } : before.unprinted_page_svg_viewports);
        resume(before);
        await pending;
        expect(state().volumeSettings).toEqual(before);
      }
    } finally {
      handle.dispose();
    }
  });

  it('keeps the latest shared artwork through out-of-order library and measurement replies', async () => {
    const view = (width: number): VolumeSettingsView => ({
      ...makeTestVolumeSettings(), unprinted_page_svg_viewports: { plate: [width, 210] },
    });
    const client = createMockClient({
      getVolumeSettings: vi.fn(async () => view(100)),
      listLocalAssets: async () => ({
        fonts: [], initials: [], ornaments: [], pages: ['plate'], loaded_font_families: [],
      }),
    });
    let notify!: (changed: boolean) => void;
    client.onLibraryChange = (listener) => { notify = listener; return () => {}; };
    const handle = createStudioStore({ createClient: async () => client });
    const state = handle.store.getState;
    try {
      await state().connectClient();
      await state().importManuscript(makeFile('book.epub', [1]));
      const version = state().assetVersion;
      vi.mocked(client.getVolumeSettings).mockResolvedValueOnce(view(120)).mockResolvedValue(view(148));
      const queue = createReplyQueue(client);
      notify(true);
      await queue.settle();
      expect(state().volumeSettings?.unprinted_page_svg_viewports?.plate).toBeUndefined();
      for (const delayed of ['listLocalAssets', 'getVolumeSettings']) {
        while (queue.nextDue()?.name !== delayed) {
          if (!(await queue.step())) throw new Error('Missing ' + delayed);
        }
        if (delayed === 'listLocalAssets') {
          queue.hold(queue.nextDue()!.index);
          void state().refreshAssets();
        }
      }
      expect(state().assetVersion).toBeGreaterThan(version);
      queue.hold(queue.nextDue()!.index);
      const next = state().registerCraftAsset('pages', 'plate', makeFile('plate.svg', [2]));
      await queue.drain();
      expect(await next).toBe(true);
      expect(state().volumeSettings?.unprinted_page_svg_viewports?.plate).toEqual([148, 210]);
    } finally {
      handle.dispose();
    }
  });

  it('refreshes artwork DPI after a craft asset changes and drops a compile the core invalidated', async () => {
    const lowTitle = makeTestImageDiagnostic({
      role: 'title_page',
      asset_id: 'page-lowres',
      placement: 'full_page_plate',
      severity: 'critical',
      effective_dpi: 16.5,
    });
    let settings: VolumeSettingsView = makeTestVolumeSettings();
    const mockClient = createMockClient({
      getVolumeSettings: vi.fn(async () => settings),
      removeLocalAsset: vi.fn(async () => ({ changed: true })),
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
    const compiledDiagnostics = {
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
    };

    // First upload of a new asset ID reports Registered (not Replaced), and invalidates the compile.
    store.setState({ diagnostics: compiledDiagnostics, compileState: 'ready' });
    settings = { ...makeTestVolumeSettings(), artwork_diagnostics: [lowTitle] };
    expect(
      await store.getState().registerCraftAsset('pages', 'page-lowres', makeFile('p.png', [1])),
    ).toBe(true);
    expect(store.getState().volumeSettings?.artwork_diagnostics).toEqual([lowTitle]);
    expect(store.getState().diagnostics).toBeNull();
    expect(store.getState().compileState).toBe('idle');
    expect(store.getState().toasts.at(-1)?.message).toContain('Registered');

    // Failed registerCraftAsset and configureImage return false instead of swallowing errors.
    vi.mocked(mockClient.registerCraftAsset).mockRejectedValueOnce(new Error('invalid PNG'));
    expect(
      await store.getState().registerCraftAsset('pages', 'page-bad', makeFile('bad.png', [0])),
    ).toBe(false);
    expect(await store.getState().configureImage('fig-1', { width_percent: 80 })).toBe(true);
    vi.mocked(mockClient.configureImage).mockRejectedValueOnce(new Error('image not found'));
    expect(await store.getState().configureImage('missing', { width_percent: 80 })).toBe(false);

    // Re-uploading an already-registered asset ID reports Replaced.
    store.setState({
      localAssets: {
        fonts: [],
        loaded_font_families: [],
        initials: [],
        ornaments: [],
        pages: ['page-lowres'],
      },
    });
    await store.getState().registerCraftAsset('pages', 'page-lowres', makeFile('p2.png', [2]));
    expect(store.getState().toasts.at(-1)?.message).toContain('Replaced');

    // Export compiles the uncompiled book first; the preflight lists the artwork warning it reports.
    const compileCalls = vi.mocked(mockClient.compileBook).mock.calls.length;
    vi.mocked(mockClient.compileBook).mockResolvedValueOnce({
      diagnostics: { ...compiledDiagnostics, image_warnings: [lowTitle] },
      pdfBytes: new Uint8Array([0x25, 0x50, 0x44, 0x46]),
    });
    await store.getState().requestExportPdf('reading');
    expect(mockClient.compileBook).toHaveBeenCalledTimes(compileCalls + 1);
    expect(store.getState().exportPreflight).toEqual({ kind: 'reading' });
    store.setState({ exportPreflight: null });

    // A compile the core kept stays in place.
    store.setState({ diagnostics: compiledDiagnostics, compileState: 'ready' });
    settings = { ...makeTestVolumeSettings(), compiled_signature_plan: BASE_SIGNATURE_PLAN };
    expect(await store.getState().removeLocalAssets('pages', ['page-lowres'], 'page-lowres')).toBe(
      true,
    );
    expect(store.getState().volumeSettings?.artwork_diagnostics).toBeUndefined();
    expect(store.getState().diagnostics).toBe(compiledDiagnostics);
    expect(store.getState().compileState).toBe('ready');
    expect(store.getState().toasts.at(-1)?.message).toBe('Removed "page-lowres"');

    // A host that removed nothing reports false and warns instead of confirming.
    vi.mocked(mockClient.removeLocalAsset!).mockResolvedValueOnce({ changed: false });
    expect(await store.getState().removeLocalAssets('pages', ['page-gone'], 'page-gone')).toBe(
      false,
    );
    expect(store.getState().toasts.at(-1)).toMatchObject({
      tone: 'warn',
      message: 'Could not remove "page-gone"',
    });

    // A removal that throws partway still refreshes the list and reports the underlying error.
    vi.mocked(mockClient.removeLocalAsset!)
      .mockResolvedValueOnce({ changed: true })
      .mockRejectedValueOnce(new Error('EBUSY'));
    const listCalls = vi.mocked(mockClient.listLocalAssets).mock.calls.length;
    expect(
      await store.getState().removeLocalAssets('pages', ['page-a', 'page-b'], 'page-family'),
    ).toBe(false);
    expect(vi.mocked(mockClient.listLocalAssets).mock.calls.length).toBe(listCalls + 1);
    expect(store.getState().problemLog[0]?.raw).toBe('EBUSY');
    expect(store.getState().toasts.at(-1)?.tone).toBe('danger');

    // Structured `asset_exists` conflict triggers onConflict without logging a problem or danger toast.
    const onConflict = vi.fn();
    const problemsBefore = store.getState().problemLog.length;
    vi.mocked(mockClient.registerCraftAsset).mockRejectedValueOnce(
      new QuireError("asset 'init-a' already exists in the open book", 'asset_exists'),
    );
    expect(
      await store
        .getState()
        .registerCraftAsset('initials', 'init-a', makeFile('A.svg', [1]), false, { onConflict }),
    ).toBe(false);
    expect(onConflict).toHaveBeenCalledTimes(1);
    expect(store.getState().problemLog.length).toBe(problemsBefore);

    handle.dispose();
  });

  for (const files of [['Mono.ttf'], ['Serif.ttf', 'Italic.ttf']]) {
    it.each(['refused', 'edited', 'missing', 'unconfirmed', 'removed', 'refresh failed'])(
      `submits ${files.length} reviewed font file(s) as one conditional change (%s)`,
      async (outcome) => {
        const removeFonts = vi.fn(async () => {
          if (outcome === 'refused') throw new QuireError('conflict', 'local_asset_library_changed');
          if (outcome === 'edited') throw new QuireError('book changed', 'stale_preview');
          if (outcome === 'unconfirmed') throw new QuireError('truncated', 'invalid_response');
          return { changed: outcome !== 'missing', state_version: 8, project_changed: false };
        });
        const client = createMockClient({
          removeFonts,
          removeLocalAsset: vi.fn(async () => ({ changed: true })),
        });
        client.info.mode = 'local_native';
        const handle = createStudioStore({ createClient: async () => client });
        const state = handle.store.getState;
        try {
          await state().connectClient();
          await state().importManuscript(makeFile('book.epub', [0x50, 0x4b]));
          handle.store.setState({ localAssets: { ...state().localAssets!, library_revision: 'later' } });
          if (outcome === 'refresh failed') vi.mocked(client.listLocalAssets).mockRejectedValue(new Error('read failed'));
          const onApplied = vi.fn();
          const removed = await state().removeLocalAssets('fonts', files, 'Serif', {
            libraryRevision: 'reviewed', guard: { expectedStateVersion: 0, onApplied },
          });
          expect(removeFonts).toHaveBeenCalledExactlyOnceWith(files, 'reviewed', 0);
          if (outcome === 'edited') expect(state().lastToast).toContain('book changed');
          expect(client.removeLocalAsset).not.toHaveBeenCalled();
          expect(removed).toBe(outcome === 'removed' || outcome === 'refresh failed');
          if (removed) expect(onApplied).toHaveBeenCalledExactlyOnceWith(8);
          else expect(onApplied).not.toHaveBeenCalled();
          expect(state().toasts.at(-1)?.tone).toBe(
            outcome === 'removed' ? 'neutral' : outcome === 'missing' ? 'warn' : 'danger',
          );
        } finally {
          handle.dispose();
        }
      },
    );
  }

  it.each(['family', 'quarantine', 'ornament'])(
    'keeps the raw storage error in Details and translates the %s removal failure',
    async (action) => {
      const refuse = async () => { throw new QuireError('storage unavailable', 'io_error'); };
      const client = createMockClient({ removeFonts: refuse, removeLocalAsset: refuse });
      const handle = createStudioStore({ createClient: async () => client });
      try {
        const state = handle.store.getState;
        await state().connectClient();
        const removed = action === 'quarantine'
          ? await state().removeQuarantinedFont('a'.repeat(64), 'Rose')
          : await state().removeLocalAssets(action === 'family' ? 'fonts' : 'ornaments', ['Rose'], 'Rose');
        expect(removed).toBe(false);
        expect(state().lastToast).toBe('Could not remove "Rose"');
        expect(state().problemLog[0]?.raw).toBe('storage unavailable');
        expect(state().pendingAssetWrites).toEqual({ fonts: 0, initials: 0, ornaments: 0, pages: 0 });
      } finally {
        handle.dispose();
      }
    },
  );

  it.each([true, false])('preserves the removal outcome through a failed refresh (removed=%s)', async (changed) => {
    const client = createMockClient({ removeLocalAsset: async () => ({ changed }) });
    const handle = createStudioStore({ createClient: async () => client });
    try {
      const state = handle.store.getState;
      await state().connectClient();
      vi.mocked(client.listLocalAssets).mockRejectedValue(new Error('Library unavailable'));
      expect(await state().removeLocalAssets('ornaments', ['rose'], 'rose')).toBe(changed);
      expect(state().lastError).toBe('Library unavailable');
      expect(state().toasts.at(-1)?.tone).toBe('danger');
    } finally {
      handle.dispose();
    }
  });

  it.each(['fonts', 'initials'] as const)('reports each %s batch once, retaining rejected files after dismissal', async (kind) => {
    const check = (name: string) => {
      if (name.startsWith('existing')) throw new QuireError('conflict', 'asset_exists');
      if (name.startsWith('unknown')) throw new QuireError('lost response', 'write_unconfirmed');
      if (name.startsWith('bad')) throw new QuireError('engine detail', 'invalid_input', kind === 'fonts'
        ? { font_admission_code: 'invalid_filename' } : { reason: 'image_pixel_limit', limit: 64_000_000 });
    };
    const client = createMockClient({
      registerUserFont: async (name) => {
        check(name);
        return { filenames: [name], families: ['Body'], skippedVariableCount: 0 };
      },
      registerCraftAsset: async (_, id) => {
        check(id);
        return { project_changed: false };
      },
    });
    const handle = createStudioStore({ createClient: async () => client });
    const state = handle.store.getState;
    try {
      await state().connectClient();
      const ext = kind === 'fonts' ? '.ttf' : '.svg';
      const batches = [
        ['ok1', 'moved', 'bad1', 'existing', 'ok2'],
        ['bad3', 'bad4', 'existing'],
        ['unknown', 'bad5', 'existing', 'ok3'],
        ['ok4', 'existing', 'bad6', 'unknown'],
      ];
      for (const names of batches) {
        const files = names.map((name) => makeFile(name + ext, [1]));
        if (names.includes('moved')) {
          vi.spyOn(files[names.indexOf('moved')], 'arrayBuffer').mockRejectedValue(new TypeError('file moved'));
        }
        const unknown = names.includes('unknown');
        const partial = !unknown && names.some((name) => name.startsWith('ok'));
        if (kind === 'fonts') {
          const items = files.map((file) => ({ file }));
          expect(await state().registerUserFontsBatch(items)).toEqual([items[names.indexOf('existing')]]);
        } else {
          const onConflicts = vi.fn();
          const items = names.map((assetId, i) => ({ assetId, file: files[i] }));
          expect(await state().registerCraftAssetsBatch(kind, items, false, { onConflicts }))
            .toEqual(names.filter((id) => id.startsWith('ok')));
          expect(onConflicts).toHaveBeenCalledWith(['existing']);
        }
        expect(state().toasts).toHaveLength(1);
        const [notice] = state().toasts;
        expect(notice.tone).toBe(partial ? 'warn' : 'danger');
        if (unknown) {
          expect(notice.message).toContain('unknown' + ext);
          expect(notice.message).not.toContain('failed');
        } else {
          expect(notice.message).toContain('2');
        }
        expect(notice.action).toBeDefined();
        state().dismissToast(notice.id);
        expect(state().toasts).toHaveLength(0);
        const [entry] = state().problemLog;
        expect(entry.message).toBe(notice.message);
        expect(entry.raw).not.toContain('existing');
        if (names.includes('moved')) {
          expect(entry.raw).toContain('moved' + ext);
          expect(entry.raw).toContain('Choose it again');
          expect(entry.raw).toContain('file moved');
        }
        if (unknown) expect(entry.raw).toContain('lost response');
        for (const name of names.filter((n) => n.startsWith('bad'))) expect(entry.raw).toContain(name + ext);
        expect(entry.raw).toContain(kind === 'fonts' ? 'Rename' : '64 MP');
        expect(entry.raw).toContain('engine detail');
      }
      expect(state().problemLog).toHaveLength(batches.length);
    } finally {
      handle.dispose();
    }
  });

  it('bounds stored batch details and states the number of omitted problems', async () => {
    const client = createMockClient({
      registerCraftAsset: async () => { throw new QuireError('x'.repeat(50_000), 'invalid_input'); },
    });
    const handle = createStudioStore({ createClient: async () => client });
    const state = handle.store.getState;
    try {
      await state().connectClient();
      const items = Array.from({ length: MAX_PROBLEMS + 2 }, (_, i) => ({
        assetId: String(i), file: makeFile('sample' + i + '.png', [1]),
      }));
      expect(await state().registerCraftAssetsBatch('pages', items)).toEqual([]);
      const [entry] = state().problemLog;
      expect(entry.raw).toContain('sample0.png');
      expect(entry.raw).toContain('…');
      expect(entry.raw).toContain('+2 more');
      expect(entry.raw).not.toContain('sample' + MAX_PROBLEMS + '.png');
      expect(entry.message).toContain(String(items.length));
    } finally {
      handle.dispose();
    }
  });

  it.each(['fonts', 'initials'] as const)('drops late %s read errors and later files across a project change', async (kind) => {
    const client = createMockClient();
    const handle = createStudioStore({ createClient: async () => client });
    const state = handle.store.getState;
    try {
      await state().connectClient();
      await state().importManuscript(makeFile('book.epub', [0x50, 0x4b]));
      const files = [makeFile('first', [1]), makeFile('later', [2])];
      const moved = new Error('file moved');
      vi.spyOn(files[0], 'arrayBuffer').mockImplementation(async () => {
        await state().closeProject();
        throw moved;
      });
      if (kind === 'fonts') await state().registerUserFontsBatch(files.map((file) => ({ file })));
      else await state().registerCraftAssetsBatch(kind, files.map((file) => ({ assetId: file.name, file })), false);
      expect(state().problemLog).toEqual([]);
      expect(client.registerUserFont).not.toHaveBeenCalled();
      expect(client.registerCraftAsset).not.toHaveBeenCalled();
    } finally {
      handle.dispose();
    }
  });

  it.each([true, false])('reports stale artwork in a batch and returns only committed names (partial=%s)', async (partial) => {
    const client = createMockClient({
      registerCraftAsset: async (_, id) => {
        if (!partial || id !== 'fresh') throw new QuireError('peer changed the file', 'asset_library_changed');
        return { project_changed: false };
      },
    });
    const handle = createStudioStore({ createClient: async () => client });
    const state = handle.store.getState;
    try {
      await state().connectClient();
      const inputs = ['stale', 'fresh'].map((assetId) => ({ assetId, file: makeFile(assetId + '.png', [1]) }));
      expect(await state().registerCraftAssetsBatch('initials', inputs, true)).toEqual(partial ? ['fresh'] : []);
      expect(state().toasts.at(-1)).toMatchObject({
        tone: 'danger', message: expect.stringMatching(/reload this tab/i),
      });
      expect(state().problemLog[0]?.raw).toBe('peer changed the file');
    } finally {
      handle.dispose();
    }
  });

  it.each([true, false])('reports every alias and reserves a name only after a successful save (invalid first %s)', async (invalidFirst) => {
    const registerUserFont = vi.fn(async (name: string) => {
      if (name === 'first.ttf' && invalidFirst) throw new QuireError('bad first font', 'invalid_input');
      return { families: ['Body'], filenames: [name], skippedVariableCount: 0 };
    });
    const client = createMockClient({ registerUserFont });
    const handle = createStudioStore({ createClient: async () => client });
    try {
      const state = handle.store.getState;
      await state().connectClient();
      const items = ['first', 'other', 'second', 'last'].map((name) => ({
        file: makeFile(name + '.ttf', [1]),
        key: name === 'other' ? 'fresh' : 'alias',
        existing: name === 'other' ? undefined : 'reviewed.ttf',
      }));
      expect(await state().registerUserFontsBatch(items)).toEqual([]);
      const expected = invalidFirst ? ['first.ttf', 'other.ttf', 'second.ttf'] : ['first.ttf', 'other.ttf'];
      expect(registerUserFont.mock.calls.map(([name]) => name)).toEqual(expected);
      const report = state().problemLog[0];
      expect(report.message).toContain('2 saved, 2 failed');
      expect(report.raw).toContain('last.ttf');
      expect(report.raw).toContain(invalidFirst ? 'first.ttf' : 'second.ttf');
      expect(report.raw).toContain('Rename');
      expect(report.raw).not.toContain('other.ttf');
    } finally {
      handle.dispose();
    }
  });

  it('registers ZIP font bundles, returns conflicts without error toasts, and summarizes replaced families', async () => {
    const installedFonts: string[] = [];
    const loadedFamilies = ['Liberation Serif'];
    const tSpy = vi.fn((key: string, params?: Record<string, string | number>) =>
      params ? `${key}:${JSON.stringify(params)}` : key,
    );
    const tpSpy = vi.fn(
      (baseKey: string, count: number, params?: Record<string, string | number>) =>
        `${baseKey}[${count}]:${JSON.stringify(params ?? {})}`,
    );

    const mockClient = createMockClient({
      listLocalAssets: vi.fn(async () => ({
        fonts: [...installedFonts],
        initials: [],
        ornaments: [],
        pages: [],
        loaded_font_families: [...loadedFamilies],
      })),
      registerUserFont: vi.fn(async (_filename: string, _bytes: Uint8Array, overwrite = true) => {
        const extracted = ['EBGaramond-Regular.ttf', 'EBGaramond-Italic.ttf'];
        if (!overwrite && installedFonts.some((f) => extracted.includes(f))) {
          throw new QuireError(
            'fonts (EBGaramond-Regular.ttf, EBGaramond-Italic.ttf) already exist in local library; pass overwrite: true or remove them first',
            'asset_exists',
          );
        }
        for (const name of extracted) {
          if (!installedFonts.includes(name)) installedFonts.push(name);
        }
        if (!loadedFamilies.includes('EB Garamond')) loadedFamilies.push('EB Garamond');
        return {
          families: [...loadedFamilies],
          filenames: extracted,
          skippedVariableCount: 1,
        };
      }),
    });

    const handle = createStudioStore({
      createClient: async () => mockClient,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
      i18n: { t: tSpy as never, tp: tpSpy },
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));

    // Initial ZIP upload registers all extracted fonts and summarizes the newly added family.
    const zipFile = makeFile('EB_Garamond.zip', [0x50, 0x4b, 0x03, 0x04]);
    const added = await store.getState().registerUserFont(zipFile, false);
    expect(added).toEqual({
      status: 'ok',
      result: {
        families: ['Liberation Serif', 'EB Garamond'],
        filenames: ['EBGaramond-Regular.ttf', 'EBGaramond-Italic.ttf'],
        skippedVariableCount: 1,
      },
    });
    expect(tpSpy).toHaveBeenLastCalledWith('toast.fontsAdded', 2, {
      count: 2,
      families: 'EB Garamond',
    });
    expect(store.getState().localAssets?.fonts).toEqual([
      'EBGaramond-Regular.ttf',
      'EBGaramond-Italic.ttf',
    ]);

    // Re-uploading without overwrite returns a conflict cleanly without logging a problem or danger toast.
    const toastsBefore = store.getState().toasts.length;
    const conflict = await store.getState().registerUserFont(zipFile, false);
    expect(conflict?.status).toBe('conflict');
    expect(store.getState().lastError).toBeNull();
    expect(store.getState().problemLog).toEqual([]);
    expect(store.getState().toasts.length).toBe(toastsBefore);

    // Re-uploading with overwrite succeeds and still names the matching family in the replace toast.
    const replaced = await store.getState().registerUserFont(zipFile, true);
    expect(replaced?.status).toBe('ok');
    expect(tpSpy).toHaveBeenLastCalledWith('toast.fontsReplaced', 2, {
      count: 2,
      families: 'EB Garamond',
    });

    // Identical failures for different files must remain distinguishable in a batch.
    for (const name of ['first.zip', 'second.zip']) {
      const rejection = new QuireError('Rejected by the engine', 'invalid_input', {
        font_admission_code: 'zip_rejected',
      });
      vi.mocked(mockClient.registerUserFont).mockRejectedValueOnce(rejection);
      const failed = await store.getState().registerUserFont(makeFile(name, [0x50, 0x4b]), false);
      expect(failed).toBeNull();
      expect(store.getState().lastError).toBe(rejection.message);
      expect(store.getState().lastToast).toContain(name);
      expect(store.getState().lastToast).not.toContain(rejection.message);
    }
    expect(store.getState().problemLog).toHaveLength(2);

    handle.dispose();
  });

  it.each([true, false])('reports unreadable image replacements only in the current project (closed=%s)', async (closed) => {
    const client = createMockClient();
    const handle = createStudioStore({ createClient: async () => client });
    const state = handle.store.getState;
    try {
      await state().connectClient();
      await state().importManuscript(makeFile('book.epub', [0x50, 0x4b]));
      const file = makeFile('missing.png', [1]);
      vi.spyOn(file, 'arrayBuffer').mockImplementation(async () => {
        if (closed) await state().closeProject();
        throw new TypeError('unavailable file');
      });
      expect(await state().replaceBookAsset('art', file)).toBeNull();
      expect(client.replaceBookAsset).not.toHaveBeenCalled();
      const log = state().problemLog;
      if (closed) expect(log).toEqual([]);
      else expect(log[0]).toMatchObject({ message: expect.stringContaining('Choose it again'), raw: 'unavailable file' });
    } finally {
      handle.dispose();
    }
  });

  it('ignores image edits pending at project close, including files still being read', async () => {
    const client = createMockClient();
    const handle = createStudioStore({ createClient: async () => client });
    const state = handle.store.getState;
    try {
      await state().connectClient();
      await state().importManuscript(makeFile('book.epub', [0x50, 0x4b]));
      const configure = state().configureImage('art', { placement: 'inline' });
      const limits = state().setImageDpiCaps(false);
      const replace = state().replaceBookAsset('art', makeFile('art.png', [137, 80, 78, 71]));
      const batch = state().applyBookAssetBatch('batch');
      await state().closeProject();
      expect(await configure).toBe(false);
      expect(await limits).toBe(false);
      expect(await replace).toBeNull();
      expect(await batch).toMatchObject({ ok: false });
      expect(client.replaceBookAsset).not.toHaveBeenCalled();
      expect(state().structure).toBeNull();
      expect(state().hasUnsavedChanges).toBe(false);
    } finally {
      handle.dispose();
    }
  });

  it.each(['configure', 'replace', 'batch'] as const)(
    'refreshes the shared image and export across a book switch during %s',
    async (edit) => {
      const report = makeEpubReport();
      report.volumes = [1, 2].map((id) => ({
        ...report.volumes[0], volume_id: id, first_node: id, last_node: id, node_ids: [id],
      }));
      const client = createMockClient({
        importManuscript: async () => report,
        inspectStructure: async () => report,
      });
      const triggerDownload = vi.fn();
      const handle = createStudioStore({ createClient: async () => client, triggerDownload });
      const state = handle.store.getState;
      let release!: () => void;
      const delayed = new Promise<void>((resolve) => { release = resolve; });
      try {
        await state().connectClient();
        await state().importManuscript(makeFile('book.epub', [0x50, 0x4b]));
        await state().selectVolume(2);
        const before = await state().compileActiveVolume();
        await state().selectVolume(1);

        const image = makeTestImageDiagnostic({ used_in_node_ids: [1, 2] });
        const next = edit === 'configure' ? makeTestImageDiagnostic({
          ...image, severity: 'critical',
          raster_overflow: { width_px: 9000, height_px: 9000, max_pixels: 64_000_000 },
        }) : image;
        const settings = { ...makeTestVolumeSettings(), volume_id: 2 };
        // The switch reads an old image list and a cache miss before the new export compiles.
        vi.mocked(client.getVolumeSettings)
          .mockImplementationOnce(async () => {
            await delayed;
            return { ...settings, compiled_signature_plan: null };
          })
          .mockResolvedValue({ ...settings, compiled_signature_plan: BASE_SIGNATURE_PLAN });
        vi.mocked(client.inspectImages)
          .mockResolvedValueOnce([{ ...image, placement: 'hidden' }])
          .mockResolvedValue([next]);
        vi.mocked(client.applyBookAssetBatch).mockResolvedValue({
          replaced_count: 1, replaced_asset_ids: [image.asset_id], diagnostics: [image], state_version: 1,
        });
        const writing = edit === 'configure'
          ? state().configureImage(image.asset_id, { placement: 'inline' })
          : edit === 'replace'
            ? state().replaceBookAsset(image.asset_id, makeFile('art.png', [137, 80, 78, 71]))
            : state().applyBookAssetBatch('batch');
        const switching = state().selectVolume(2);
        await writing;
        expect(state().compiledPdfBytes).toBeNull();

        const output = {
          pdfBytes: new Uint8Array([2]),
          diagnostics: { ...before!, image_warnings: next.raster_overflow ? [next] : [] },
        };
        vi.mocked(client.compileBook).mockResolvedValue(output);
        await state().requestExportPdf('reading');
        release();
        await switching;
        expect(state().images).toEqual([next]);
        expect(state().volumeSettings?.compiled_signature_plan).toEqual(BASE_SIGNATURE_PLAN);
        expect(state().diagnostics).toEqual(output.diagnostics);
        if (next.raster_overflow) {
          expect(state().exportPreflight).not.toBeNull();
          await state().confirmExportPreflight();
          expect(triggerDownload).not.toHaveBeenCalled();
        } else {
          expect(triggerDownload.mock.calls[0]?.[0]).toEqual(output.pdfBytes);
        }
      } finally {
        release();
        handle.dispose();
      }
    },
  );

  it.each([0, 1, 2])('a late gallery opening cannot undo a bulk DPI edit after %i failed reads', async (failures) => {
    const original = makeTestImageDiagnostic({ dpi_cap_eligible: true, cap_to_natural_size: true });
    const hidden = makeTestImageDiagnostic({ asset_id: 'hidden', dpi_cap_eligible: false, placement: 'hidden' });
    const client = createMockClient({ setImageDpiCaps: async () => ({ eligible: 1, changed: 1 }) });
    const handle = createStudioStore({ createClient: async () => client });
    const state = handle.store.getState;
    try {
      await state().connectClient();
      await state().importManuscript(makeFile('book.epub', [0x50, 0x4b]));
      handle.store.setState({ images: [original, hidden] });
      const inspect = vi.mocked(client.inspectImages).mockResolvedValueOnce([original, hidden]);
      for (let i = 0; i < failures; i++) {
        inspect.mockRejectedValueOnce(new QuireError('Inventory unavailable', 'network_error'));
      }
      inspect.mockResolvedValue([{ ...original, cap_to_natural_size: false, effective_dpi: 97 }, hidden]);
      const queue = createReplyQueue(client);
      state().setImagesModalOpen(true);
      const initial = queue.nextDue()!;
      expect(initial.name).toBe('inspectImages');
      queue.hold(initial.index);
      const applied = state().setImageDpiCaps(false);
      await queue.drain();
      expect(await applied).toBe(true);
      expect(queue.calls.filter((call) => call.name === 'setImageDpiCaps')).toHaveLength(1);
      expect(state().images).toMatchObject([{
        cap_to_natural_size: false,
        effective_dpi: failures === 2 ? null : 97,
      }, hidden]);
      expect(state().hasUnsavedChanges).toBe(true);
    } finally {
      handle.dispose();
    }
  });

  it.each([
    ['configure', 0], ['replace', 0], ['batch', 0], ['caps', 0], ['caps', 1], ['caps', 2],
  ] as const)(
    'reconciles an unconfirmed %s write after %i failed reads without retaining stale output',
    async (action, failures) => {
      const client = createMockClient();
      const handle = createStudioStore({ createClient: async () => client });
      const state = handle.store.getState;
      try {
        await state().connectClient();
        await state().importManuscript(makeFile('book.epub', [0x50, 0x4b]));
        await state().compileActiveVolume();
        const image = makeTestImageDiagnostic({ cap_to_natural_size: false, effective_dpi: 85 });
        const lost = new QuireError('Failed to fetch', 'network_error');
        vi.mocked(client.configureImage).mockRejectedValueOnce(lost);
        vi.mocked(client.setImageDpiCaps).mockRejectedValueOnce(lost);
        vi.mocked(client.replaceBookAsset).mockRejectedValueOnce(lost);
        vi.mocked(client.applyBookAssetBatch).mockRejectedValueOnce(lost);
        handle.store.setState({ images: [{ ...image, cap_to_natural_size: true, effective_dpi: 150 }] });
        const inspect = vi.mocked(client.inspectImages).mockResolvedValue([image]);
        for (let i = 0; i < failures; i++) inspect.mockRejectedValueOnce(lost);
        vi.mocked(client.inspectStructure).mockResolvedValue(makeEpubReport({ state_version: 1, undo_depth: 1 }));
        if (action === 'configure') {
          expect(await state().configureImage(image.asset_id, { cap_to_natural_size: false })).toBe(false);
        } else if (action === 'caps') {
          expect(await state().setImageDpiCaps(false)).toBe(false);
        } else if (action === 'replace') {
          expect(await state().replaceBookAsset(image.asset_id, makeFile('art.png', [137]))).toBeNull();
        } else {
          expect(await state().applyBookAssetBatch('batch')).toMatchObject({ ok: false });
        }
        expect(state().compiledPdfBytes).toBeNull();
        if (failures === 2) {
          expect(state().images).toMatchObject([{ effective_dpi: null, limits: null }]);
        } else {
          expect(state().images).toEqual([image]);
        }
        expect(state().structure?.undo_depth).toBe(1);
        expect(state().hasUnsavedChanges).toBe(true);
      } finally {
        handle.dispose();
      }
    },
  );

  it.each(['replace', 'batch'])('uses the %s diagnostics when inventory stays unavailable', async (action) => {
    const client = createMockClient();
    const handle = createStudioStore({ createClient: async () => client });
    const state = handle.store.getState;
    try {
      await state().connectClient();
      await state().importManuscript(makeFile('book.epub', [0x50, 0x4b]));
      const before = makeTestImageDiagnostic({ effective_dpi: 150 });
      const replacement = { ...before, effective_dpi: 300 };
      handle.store.setState({ images: [before] });
      vi.mocked(client.inspectImages).mockRejectedValue(new QuireError('Inventory unavailable', 'network_error'));
      if (action === 'replace') {
        vi.mocked(client.replaceBookAsset).mockResolvedValue(replacement);
        await state().replaceBookAsset(before.asset_id, makeFile('art.png', [137]));
      } else {
        vi.mocked(client.applyBookAssetBatch).mockResolvedValue({
          replaced_count: 1, replaced_asset_ids: [before.asset_id], diagnostics: [replacement], state_version: 1,
        });
        await state().applyBookAssetBatch('batch');
      }
      expect(state().images).toEqual([replacement]);
      expect(state().hasUnsavedChanges).toBe(true);
    } finally {
      handle.dispose();
    }
  });

  it('leaves a clean project and its inventory intact after redundant or refused bulk settings', async () => {
    const client = createMockClient();
    const handle = createStudioStore({ createClient: async () => client });
    const state = handle.store.getState;
    try {
      await state().connectClient();
      await state().importManuscript(makeFile('book.epub', [0x50, 0x4b]));
      const before = state();
      vi.mocked(client.setImageDpiCaps)
        .mockResolvedValueOnce({ eligible: 2, changed: 0 })
        .mockRejectedValueOnce(new Error('Session closed'));
      expect(await state().setImageDpiCaps(true)).toBe(true);
      expect(await state().setImageDpiCaps(false)).toBe(false);
      expect(state().images).toBe(before.images);
      expect(state().structure).toBe(before.structure);
      expect(state().hasUnsavedChanges).toBe(before.hasUnsavedChanges);
    } finally {
      handle.dispose();
    }
  });

  it.each(['inspectImages', 'inspectStructure'])(
    'retains the newest illustration and history after a late %s reply',
    async (delayed) => {
      const client = createMockClient();
      const handle = createStudioStore({ createClient: async () => client });
      const state = handle.store.getState;
      try {
        await state().connectClient();
        await state().importManuscript(makeFile('book.epub', [0x50, 0x4b]));
        const first = makeTestImageDiagnostic({ width_percent: 80 });
        const latest = { ...first, width_percent: 75 };
        vi.mocked(client.inspectImages).mockResolvedValueOnce([first]).mockResolvedValue([latest]);
        vi.mocked(client.inspectStructure)
          .mockResolvedValueOnce(makeEpubReport({ state_version: 1, undo_depth: 1 }))
          .mockResolvedValue(makeEpubReport({ state_version: 2, undo_depth: 2 }));
        const queue = createReplyQueue(client);
        const initial = state().configureImage(first.asset_id, { width_percent: first.width_percent });
        while (queue.nextDue()?.name !== delayed) {
          if (!(await queue.step())) throw new Error(`Missing ${delayed}`);
        }
        queue.hold(queue.nextDue()!.index);
        const revised = state().configureImage(latest.asset_id, { width_percent: latest.width_percent });
        await queue.drain();
        await Promise.all([initial, revised]);
        expect(state().images).toEqual([latest]);
        expect(state().structure).toMatchObject({ state_version: 2, undo_depth: 2 });
      } finally {
        handle.dispose();
      }
    },
  );

  it('never downloads unnamed, remapped or superseded illustration replies', async () => {
    const item = makeTestImageDiagnostic({ asset_id: 'art/plate.png', export_name: 'plate_2.png' });
    const triggerDownload = vi.fn();
    const client = createMockClient({
      inspectImages: async () => [item],
      getAssetBytes: vi.fn(),
    });
    const handle = createStudioStore({ createClient: async () => client, triggerDownload });
    const state = handle.store.getState;
    try {
      await state().connectClient();
      await state().importManuscript(makeFile('book.epub', [0x50, 0x4b]));
      const original = { mime: item.mime, bytes: new Uint8Array([1, 2]) };
      for (const export_name of [undefined, 'plate.png']) {
        vi.mocked(client.getAssetBytes).mockResolvedValueOnce({ ...original, export_name });
        await state().downloadBookAsset(item.asset_id);
        expect(state().lastError).toBeTruthy();
      }
      vi.mocked(client.getAssetBytes).mockResolvedValue({ ...original, export_name: item.export_name! });
      const download = () => state().downloadBookAsset(item.asset_id);
      const oldPick = download();
      state().setSelectedImageAssetId('other.png');
      await oldPick;
      const oldBook = download();
      handle.store.setState({ projectGen: state().projectGen + 1 });
      await oldBook;
      expect(triggerDownload).not.toHaveBeenCalled();
    } finally {
      handle.dispose();
    }
  });

  it('replaceBookAsset updates images, bumps assetVersion across replace/undo/redo, and downloads single or ZIP', async () => {
    const lowImg = makeTestImageDiagnostic({
      asset_id: 'OEBPS/images/fig-1.jpeg',
      mime: 'image/jpeg',
      width_px: 80,
      height_px: 60,
      effective_dpi: 60,
      severity: 'critical',
      used_in_node_ids: [2],
    });
    const highImg = makeTestImageDiagnostic({
      asset_id: 'OEBPS/images/fig-1.jpeg',
      mime: 'image/png',
      export_name: 'fig-1_3.png',
      width_px: 1200,
      height_px: 900,
      effective_dpi: 300,
      severity: 'ok',
      used_in_node_ids: [2],
    });
    let currentImg = lowImg;
    const triggerDownload = vi.fn();
    const mockClient = createMockClient({
      inspectImages: vi.fn(async () => [currentImg]),
      replaceBookAsset: vi.fn(async () => {
        currentImg = highImg;
        return highImg;
      }),
      getAssetBytes: vi.fn(async () => ({
        mime: currentImg.mime,
        export_name: currentImg.export_name ?? undefined,
        bytes: new Uint8Array([137, 80, 78, 71]),
      })),
      exportBookAssetsZip: vi.fn(async () => new Uint8Array([0x50, 0x4b, 0x03, 0x04, 1])),
      undo: vi.fn(async () => ({
        reverted_action: 'replace_book_asset',
        scope: { affects_text: false },
        remaining_undo_depth: 0,
        redo_depth: 1,
      })),
      redo: vi.fn(async () => ({
        reapplied_action: 'replace_book_asset',
        scope: { affects_text: false },
        undo_depth: 1,
        remaining_redo_depth: 0,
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
    await store.getState().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));
    await store.getState().compileActiveVolume();
    expect(store.getState().compileState).toBe('ready');

    store.getState().setImagesModalOpen(true, 'OEBPS/images/fig-1.jpeg');
    const verBefore = store.getState().assetVersion;
    const previewCallsBefore = vi.mocked(mockClient.previewChapterSvg).mock.calls.length;

    const replacementFile = new File([new Uint8Array([137, 80, 78, 71])], 'upscaled.png', {
      type: 'image/png',
    });
    await store.getState().replaceBookAsset('OEBPS/images/fig-1.jpeg', replacementFile);

    expect(mockClient.replaceBookAsset).toHaveBeenCalledWith(
      'OEBPS/images/fig-1.jpeg',
      'upscaled.png',
      new Uint8Array([137, 80, 78, 71]),
      'image/png',
      1,
    );
    expect(store.getState().assetVersion).toBe(verBefore + 1);
    expect(store.getState().images[0].severity).toBe('ok');
    expect(store.getState().images[0].mime).toBe('image/png');
    expect(store.getState().hasUnsavedChanges).toBe(true);
    expect(store.getState().compileState).toBe('idle');
    // Preview refresh is deferred while the modal stays open.
    expect(vi.mocked(mockClient.previewChapterSvg).mock.calls.length).toBe(previewCallsBefore);

    // Download single illustration uses canonical MIME extension (.png after replacement).
    await store.getState().downloadBookAsset('OEBPS/images/fig-1.jpeg');
    expect(triggerDownload).toHaveBeenLastCalledWith(
      new Uint8Array([137, 80, 78, 71]),
      highImg.export_name,
      'image/png',
    );

    // Download all illustrations bundles into <slug>-illustrations.zip.
    await store.getState().downloadAllBookAssetsZip();
    expect(triggerDownload).toHaveBeenLastCalledWith(
      new Uint8Array([0x50, 0x4b, 0x03, 0x04, 1]),
      'bindery-test-book-illustrations.zip',
      'application/zip',
    );

    // Closing the modal flushes the deferred quick preview on a microtask.
    store.getState().setImagesModalOpen(false);
    await Promise.resolve();
    await Promise.resolve();
    expect(vi.mocked(mockClient.previewChapterSvg).mock.calls.length).toBe(previewCallsBefore + 1);

    // Undo and Redo each bump assetVersion so mounted blob URLs refresh immediately.
    const verBeforeUndo = store.getState().assetVersion;
    currentImg = lowImg;
    await store.getState().undo();
    expect(store.getState().assetVersion).toBe(verBeforeUndo + 1);
    expect(store.getState().images[0].severity).toBe('critical');
    expect(store.getState().lastToast).toBe('Undid illustration replacement');

    currentImg = highImg;
    await store.getState().redo();
    expect(store.getState().assetVersion).toBe(verBeforeUndo + 2);
    expect(store.getState().images[0].severity).toBe('ok');
    expect(store.getState().lastToast).toBe('Redid illustration replacement');

    // Non-image undo does not unnecessarily bump assetVersion and refetch every thumbnail.
    vi.mocked(mockClient.undo).mockResolvedValueOnce({
      reverted_action: 'edit_block',
      scope: { affects_text: true, node_ids: [1], blocks: [0] },
      remaining_undo_depth: 0,
      redo_depth: 1,
    });
    const verBeforeTextUndo = store.getState().assetVersion;
    await store.getState().undo();
    expect(store.getState().assetVersion).toBe(verBeforeTextUndo);
    expect(store.getState().lastToast).toBe('Undid text edit');

    handle.dispose();
  });

  it('showImageInView navigates to image blocks past offset 80 in Text view and switches volume in Spread view', async () => {
    const multiVolReport = makeEpubReport({
      volumes: [
        {
          volume_id: 1,
          title: 'Book 1',
          chapter_count: 1,
          node_count: 1,
          word_count: 1000,
          estimated_pages: 4,
          estimated_spine_mm: 0.6,
          literary_containers: [],
          estimated_signature_plan: BASE_SIGNATURE_PLAN,
          first_node: 1,
          last_node: 1,
          node_ids: [1],
        },
        {
          volume_id: 2,
          title: 'Book 2',
          chapter_count: 1,
          node_count: 1,
          word_count: 1000,
          estimated_pages: 4,
          estimated_spine_mm: 0.6,
          literary_containers: [],
          estimated_signature_plan: BASE_SIGNATURE_PLAN,
          first_node: 2,
          last_node: 2,
          node_ids: [2],
        },
      ],
    });
    const imgInVol2 = makeTestImageDiagnostic({
      asset_id: 'OEBPS/images/late-fig.png',
      used_in_node_ids: [2],
    });
    const readChapter = vi.fn(async (nodeId: number, offset = 0, limit = 80): Promise<ChapterView> => {
      if (nodeId === 2) {
        const total = 95;
        const end = Math.min(total, offset + limit);
        const blocks = [];
        for (let i = offset; i < end; i += 1) {
          if (i === 85) {
            blocks.push({
              index: i,
              kind: 'image',
              text: '[image]',
              asset_id: 'OEBPS/images/late-fig.png',
            });
          } else {
            blocks.push({ index: i, kind: 'paragraph', text: `Paragraph ${i}` });
          }
        }
        return {
          node_id: 2,
          kind: 'chapter',
          title: 'Chapter 2',
          word_count: 1000,
          total_blocks: total,
          blocks,
        };
      }
      return {
        node_id: nodeId,
        kind: 'chapter',
        title: `Chapter ${nodeId}`,
        word_count: 500,
        total_blocks: 1,
        blocks: [{ index: 0, kind: 'paragraph', text: 'Opening.' }],
      };
    });

    const mockClient = createMockClient({
      importManuscript: vi.fn(async () => multiVolReport),
      inspectStructure: vi.fn(async () => multiVolReport),
      inspectImages: vi.fn(async () => [imgInVol2]),
      readChapter,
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

    // Show in Text switches to Volume 2, scans past the first 80-block page, and focuses block 85.
    store.getState().setImagesModalOpen(true, 'OEBPS/images/late-fig.png');
    await store.getState().showImageInView('OEBPS/images/late-fig.png', 'edit');
    expect(store.getState().activeModal?.kind === 'images').toBe(false);
    expect(store.getState().activeVolumeId).toBe(2);
    expect(store.getState().canvasView).toBe('edit');
    expect(store.getState().selectedNodeId).toBe(2);
    expect(store.getState().activeChapter?.blocks.length).toBe(95);
    expect(store.getState().focusedBlock).toMatchObject({
      nodeId: 2,
      blockIndex: 85,
      scrolled: false,
    });

    // Show in Spread also switches back from Volume 1 to Volume 2 where node 2 lives.
    await store.getState().selectVolume(1);
    expect(store.getState().activeVolumeId).toBe(1);
    store.getState().setImagesModalOpen(true, 'OEBPS/images/late-fig.png');
    await store.getState().showImageInView('OEBPS/images/late-fig.png', 'spread');
    expect(store.getState().activeModal?.kind === 'images').toBe(false);
    expect(store.getState().activeVolumeId).toBe(2);
    expect(store.getState().canvasView).toBe('spread');
    expect(store.getState().selectedNodeId).toBe(2);

    handle.dispose();
  });

  it.each(['listLocalAssets', 'inspectStructure', 'getVolumeSettings'] as const)(
    'drops printed output after a font install even when %s fails',
    async (read) => {
      const client = createMockClient();
      const handle = createStudioStore({ createClient: async () => client });
      const state = handle.store.getState;
      try {
        await state().connectClient();
        await state().importManuscript(makeFile('book.epub', [0x50, 0x4b]));
        await state().compileActiveVolume();
        expect(state().compiledPdfBytes).not.toBeNull();
        vi.mocked(client[read]).mockRejectedValueOnce(new Error('Read failed'));
        await state().registerUserFont(makeFile('Serif.ttf', [1]));
        expect(state().lastError).toBe('Read failed');
        expect(state().compiledPdfBytes).toBeNull();
        expect(state().diagnostics).toBeNull();
      } finally {
        handle.dispose();
      }
    },
  );

  it('refreshes pre-compile chapterPreview warnings after font upload and removal', async () => {
    let hasCjkFont = false;
    const missingCjkWarning = {
      code: 'missing_glyphs' as const,
      message: "2 distinct character(s) have no glyph in loaded fonts (e.g. '漢' (U+6F22))",
      informational: false,
      detail: { kind: 'missing_glyphs' as const, distinct_count: 2, samples: '漢字' },
    };
    const mockClient = createMockClient({
      previewChapterSvg: vi.fn(async (_volId, nodeId = 1) => ({
        node_id: nodeId,
        title: '第一章',
        format: 'svg' as const,
        total_pages_estimated: false,
        total_chapter_pages: 1,
        page_offset: 0,
        rendered_pages: 1,
        truncated: false,
        svgs: ['<svg></svg>'],
        warnings: hasCjkFont ? [] : [missingCjkWarning.message],
        structured_warnings: hasCjkFont ? [] : [missingCjkWarning],
      })),
      registerUserFont: vi.fn(async (filename: string) => {
        hasCjkFont = true;
        return { families: ['Noto Serif JP'], filenames: [filename], skippedVariableCount: 0 };
      }),
      removeFonts: vi.fn(async () => {
        hasCjkFont = false;
        return { changed: true, state_version: 1 };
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
    await store.getState().importManuscript(makeFile('cjk.epub', [0x50, 0x4b, 0x03, 0x04]));

    // Pre-compile import populates chapterPreview with the missing_glyphs warning (diagnostics is null).
    expect(store.getState().diagnostics).toBeNull();
    expect(store.getState().chapterPreview?.structured_warnings).toEqual([missingCjkWarning]);
    expect(mockClient.previewChapterSvg).toHaveBeenCalledTimes(1);

    // Uploading a font while Assets is open defers the refresh until Assets closes, then clears warnings.
    store.getState().setAssetsOpen(true);
    await store.getState().registerUserFont(makeFile('NotoSerifJP.otf', [0x4f, 0x54, 0x54, 0x4f]), true);
    expect(mockClient.previewChapterSvg).toHaveBeenCalledTimes(1);
    store.getState().setAssetsOpen(false);
    await vi.waitFor(() => {
      expect(store.getState().chapterPreview?.structured_warnings).toEqual([]);
    });
    expect(mockClient.previewChapterSvg).toHaveBeenCalledTimes(2);

    // Removing the font when Assets is closed refreshes chapterPreview immediately.
    await store.getState().removeLocalAssets('fonts', ['NotoSerifJP.otf'], 'Noto Serif JP');
    await vi.waitFor(() => {
      expect(store.getState().chapterPreview?.structured_warnings).toEqual([missingCjkWarning]);
    });
    expect(mockClient.previewChapterSvg).toHaveBeenCalledTimes(3);

    handle.dispose();
  });

  it('returns typed { ok, code } results from applyBookAssetBatch for stale_preview handling', async () => {
    const mockClient = createMockClient();
    const handle = createStudioStore({
      createClient: async () => mockClient,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importManuscript(makeFile('batch.epub', [0x50, 0x4b, 0x03, 0x04]));

    vi.mocked(mockClient.applyBookAssetBatch).mockResolvedValueOnce({
      replaced_count: 2,
      replaced_asset_ids: ['img-1', 'img-2'],
      diagnostics: [],
      state_version: 2,
    });
    const okRes = await store.getState().applyBookAssetBatch('batch-1', {
      selectedAssetIds: ['img-1', 'img-2'],
      expectedStateVersion: 1,
    });
    expect(okRes.ok).toBe(true);
    if (okRes.ok) {
      expect(okRes.report.replaced_count).toBe(2);
    }

    vi.mocked(mockClient.applyBookAssetBatch).mockRejectedValueOnce(
      new QuireError('Project state changed', 'stale_preview'),
    );
    const staleRes = await store.getState().applyBookAssetBatch('batch-1', {
      selectedAssetIds: ['img-1'],
      expectedStateVersion: 1,
    });
    expect(staleRes).toEqual({ ok: false, code: 'stale_preview' });

    handle.dispose();
  });

  it('never writes to a native library before a successful listing or borrows a later revision', async () => {
    const client = createMockClient({
      listLocalAssets: async () => { throw new Error('Unavailable'); },
      removeLocalAsset: vi.fn(async () => ({ changed: true })),
    });
    client.info.mode = 'local_native';
    const handle = createStudioStore({ createClient: async () => client });
    const { store } = handle;
    try {
      await store.getState().connectClient();
      const state = store.getState();
      const file = makeFile('cover.png', [1]);
      expect(state.localAssets).toBeNull();
      expect(await state.registerCraftAsset('pages', 'cover', file)).toBe(false);
      expect(await state.registerUserFont(makeFile('face.ttf', [1]))).toBeNull();
      expect(await state.removeLocalAssets('ornaments', ['rose'], 'rose')).toBe(false);
      expect(await state.reenableQuarantinedFont('face.ttf', 'Face')).toBe(false);
      expect(await state.removeQuarantinedFont('face.ttf', 'Face')).toBe(false);
      store.setState({ localAssets: {
        library_revision: 'newer', fonts: [], initials: [], ornaments: [], pages: [], loaded_font_families: [],
      } });
      const pending = { libraryRevision: undefined };
      expect(await state.registerCraftAssetsBatch('initials', [{ assetId: 'a', file }], true, pending)).toEqual([]);
      expect(client.registerCraftAsset).not.toHaveBeenCalled();
      expect(client.registerUserFont).not.toHaveBeenCalled();
      expect(client.removeLocalAsset).not.toHaveBeenCalled();
      expect(client.reenableQuarantinedFont).not.toHaveBeenCalled();
      expect(store.getState().toasts.at(-1)?.tone).toBe('danger');
    } finally {
      handle.dispose();
    }
  });

  it('checks the host result of quarantine Re-enable and Remove before toasting, then refreshes fonts and preview', async () => {
    const digest = 'e'.repeat(64);
    let quarantined = [{ digest, name: 'Crashy.ttf', is_system_font: false }];
    const mockClient = createMockClient({
      listLocalAssets: vi.fn(async () => ({
        library_revision: 'reviewed',
        fonts: ['Crashy.ttf'],
        initials: [],
        ornaments: [],
        pages: [],
        loaded_font_families: ['EB Garamond'],
        quarantined_fonts: quarantined,
      })),
      removeLocalAsset: vi.fn(async () => ({ changed: true })),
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
    expect(store.getState().localAssets?.quarantined_fonts).toEqual(quarantined);

    const counts = () => ({
      list: vi.mocked(mockClient.listLocalAssets).mock.calls.length,
      structure: vi.mocked(mockClient.inspectStructure).mock.calls.length,
      settings: vi.mocked(mockClient.getVolumeSettings).mock.calls.length,
    });

    // A host that re-enabled the font: success toast, and fonts, structure, settings re-read.
    let before = counts();
    quarantined = [];
    expect(await store.getState().reenableQuarantinedFont(digest, 'Crashy.ttf')).toBe(true);
    expect(mockClient.reenableQuarantinedFont).toHaveBeenLastCalledWith(digest, 'reviewed');
    expect(counts()).toEqual({
      list: before.list + 1,
      structure: before.structure + 1,
      settings: before.settings + 1,
    });
    expect(store.getState().localAssets?.quarantined_fonts).toEqual([]);
    expect(store.getState().toasts.at(-1)).toMatchObject({
      tone: 'ok',
      message: 'Re-enabled font "Crashy.ttf"',
    });

    // A host that matched nothing: false and a warning, never a success toast.
    vi.mocked(mockClient.reenableQuarantinedFont).mockResolvedValueOnce({ changed: false });
    expect(await store.getState().reenableQuarantinedFont('gone.ttf', 'gone.ttf')).toBe(false);
    expect(store.getState().toasts.at(-1)).toMatchObject({
      tone: 'warn',
      message: 'Could not re-enable font "gone.ttf"',
    });

    // Remove goes through the fonts category by digest, with the same refresh and checks.
    before = counts();
    expect(await store.getState().removeQuarantinedFont(digest, 'Crashy.ttf')).toBe(true);
    expect(mockClient.removeLocalAsset).toHaveBeenLastCalledWith('fonts', digest, 'reviewed');
    expect(counts()).toEqual({
      list: before.list + 1,
      structure: before.structure + 1,
      settings: before.settings + 1,
    });
    expect(store.getState().toasts.at(-1)).toMatchObject({
      tone: 'neutral',
      message: 'Removed "Crashy.ttf"',
    });
    vi.mocked(mockClient.removeLocalAsset!).mockResolvedValueOnce({ changed: false });
    expect(await store.getState().removeQuarantinedFont(digest, 'Crashy.ttf')).toBe(false);
    expect(store.getState().toasts.at(-1)?.tone).toBe('warn');

    handle.dispose();
  });

  it.each(['wasm_panic', 'wasm_oom'])(
    're-reads the asset listing once after a %s reset so a new quarantine shows at once',
    async (code) => {
      let fireFatal: ((rawError: string, code?: string) => void) | null = null;
      const digest = 'd'.repeat(64);
      const entry = { digest, name: 'Crashy.ttf', is_system_font: false };
      const mockClient = createMockClient({
        onFatalReset: vi.fn((cb) => {
          fireFatal = cb;
          return () => {
            fireFatal = null;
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
      const listCalls = () => vi.mocked(mockClient.listLocalAssets).mock.calls.length;

      vi.mocked(mockClient.listLocalAssets).mockResolvedValueOnce({
        fonts: [],
        initials: [],
        ornaments: [],
        pages: [],
        loaded_font_families: [],
        quarantined_fonts: [entry],
      });
      const before = listCalls();
      fireFatal!('opaque abort', code);
      // A second reset while the refresh runs does not start another one.
      fireFatal!('opaque abort again', code);
      expect(listCalls()).toBe(before + 1);
      await vi.waitFor(() =>
        expect(store.getState().localAssets?.quarantined_fonts).toEqual([entry]),
      );

      handle.dispose();
    },
  );
});
