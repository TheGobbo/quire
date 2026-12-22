// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { QuireError, type AssetBatchStageReport, type QuireClient } from '@/client/types';
import { I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { makeTestImageDiagnostic } from '@/state/store/testFixtures';
import { createMockClient, createReplyQueue, makeFile, setInputValue } from '@/state/store/testHarness';
import { StudioStoreContext } from '@/state/studioStore';
import { IllustrationsDialog } from './IllustrationsDialog';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

describe('IllustrationsDialog edit ownership and recovery', () => {
  afterEach(() => {
    document.body.innerHTML = '';
    vi.restoreAllMocks();
  });

  async function openIllustrations(
    first = makeTestImageDiagnostic({ asset_id: 'fig-1.png' }),
    focusOccurrenceKey?: string,
    overrides?: Partial<QuireClient>,
  ) {
    const second = makeTestImageDiagnostic({ asset_id: 'fig-2.png', dpi_cap_eligible: true });
    const inspectImages = vi.fn(async () => [first, second]);
    const client = createMockClient({ inspectImages, ...overrides });
    const configureImage = vi.mocked(client.configureImage);
    const handle = createStudioStore({
      createClient: async () => client,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));
    store.getState().setImagesModalOpen(true, first.asset_id, focusOccurrenceKey);

    const host = document.createElement('div');
    document.body.appendChild(host);
    const root = createRoot(host);

    await act(async () => {
      root.render(
        <I18nProvider initialLocale="en">
          <StudioStoreContext.Provider value={store}>
            <IllustrationsDialog />
          </StudioStoreContext.Provider>
        </I18nProvider>,
      );
    });

    const replies = createReplyQueue(client);
    const drain = async () => {
      await act(async () => { await replies.drain(); });
    };
    const input = (id: string) =>
      document.querySelector<HTMLInputElement>(`[data-testid="${id}"]`)!;
    const click = async (id: string) => {
      await act(async () => { document.querySelector<HTMLButtonElement>(`[data-testid="${id}"]`)!.click(); });
    };
    const dispose = () => {
      act(() => root.unmount());
      handle.dispose();
    };
    return { store, configureImage, inspectImages, replies, drain, input, click, dispose };
  }

  it.each(['image-replace-file-input', 'images-replace-all-input'])(
    'holds every exit during a replacement read and releases it after a failure (%s)',
    async (fileInput) => {
      const { input, drain, dispose } = await openIllustrations(makeTestImageDiagnostic({ node_id: 1 }));
      const file = makeFile('art.png', [137, 80, 78, 71]);
      let reject!: (reason: Error) => void;
      vi.spyOn(file, 'arrayBuffer').mockReturnValue(new Promise((_, fail) => { reject = fail; }));
      const checkExits = (disabled: boolean) => {
        const header = input('images-dialog').querySelector('[data-q-dialog-dismiss]')!;
        for (const el of [header, input('images-close'), input('image-show-in-text'), input('image-show-in-spread')]) {
          expect(el.matches(':disabled, [aria-disabled="true"]')).toBe(disabled);
        }
      };
      try {
        checkExits(false);
        const target = input(fileInput);
        Object.defineProperty(target, 'files', { configurable: true, value: [file] });
        await act(async () => { target.dispatchEvent(new Event('change', { bubbles: true })); });
        checkExits(true);
        await act(async () => reject(new Error('read failed')));
        await drain();
        checkExits(false);
      } finally { dispose(); }
    },
  );

  describe('matching image review', () => {
    const zip = () => makeFile('art.zip', [80, 75, 3, 4]);
    const loose = () => makeFile('art.png', [137, 80, 78, 71]);
    const stage = (version: number, ids = ['a', 'b', 'c', 'd']): AssetBatchStageReport => ({
      batch_id: `batch-${version}`, state_version: version, volume_id: 1,
      total_files: ids.length, matched_count: ids.length, unchanged_count: 0,
      unreadable_count: 0, unmatched_count: 0, unmatched_omitted: 0, ambiguous_count: 0, too_large_count: 0,
      project_headroom_bytes: 0, projected_delta_bytes: 0, over_limit_bytes: 0,
      rows: ids.map((id, index) => ({
        index, filename: `${id}.png`, matched_asset_id: id, status: 'matched', size_bytes: 30, size_delta_bytes: 1,
      })),
    });

    async function openReview(client: Partial<QuireClient> = {}) {
      const surface = await openIllustrations(undefined, undefined, {
        stageBookAssetBatchZip: async () => stage(1),
        stageBookAssetBatchFiles: async () => stage(1),
        ...client,
      });
      const { input, replies } = surface;
      const pick = async (...files: File[]) => {
        const target = input('images-replace-all-input');
        Object.defineProperty(target, 'files', { configurable: true, value: files });
        await act(async () => { target.dispatchEvent(new Event('change', { bubbles: true })); });
      };
      const toggle = async (name: string) => {
        const row = document.querySelector<HTMLElement>(`[role="checkbox"][aria-label="${name}.png"]`)!;
        await act(async () => row.click());
      };
      const calls = (name: keyof QuireClient) => replies.calls.filter((c) => c.name === name).map((c) => c.args);
      const disabled = () => input('replace-all-apply').getAttribute('aria-disabled') === 'true';
      const dpiLabels = () => {
        const columns = document.querySelector('[role="grid"] [role="row"]')!.children;
        const dpi = [...columns].findIndex((cell) => cell.textContent === 'DPI');
        const rows = document.querySelectorAll('[data-testid^="images-replace-all-row-"]');
        return [...rows].map((row) => row.children[dpi]?.textContent);
      };
      return { ...surface, pick, toggle, calls, disabled, dpiLabels };
    }

    it('pairs the printed readings for raster, vector, and undecodable sources and omits absent uses', async () => {
      const report = stage(1, ['raster', 'vector', 'damaged', 'absent', 'unchanged', 'ended', 'begun']);
      const [raster, vector, damaged, absent, unchanged, ended, begun] = report.rows;
      Object.assign(raster, { dpi_before: 98.8, severity_before: 'critical', severity_after: 'ok', mime: 'image/svg+xml' });
      Object.assign(vector, { severity_before: 'ok', dpi_after: 205.3, severity_after: 'ok', mime: 'image/png' });
      Object.assign(damaged, { severity_before: 'critical', dpi_after: 155, severity_after: 'low', mime: 'image/png' });
      Object.assign(absent, { mime: 'image/svg+xml' });
      Object.assign(unchanged, { status: 'unchanged', severity_before: 'ok', severity_after: 'ok', mime: 'image/svg+xml' });
      Object.assign(ended, { dpi_before: 40, severity_before: 'critical', mime: 'image/png' });
      Object.assign(begun, { dpi_after: 80, severity_after: 'low', mime: 'image/png' });
      report.matched_count--;
      report.unchanged_count++;
      const { pick, drain, calls, dpiLabels, dispose } = await openReview({ stageBookAssetBatchZip: async () => report });
      try {
        await pick(zip());
        await drain();
        const rows = document.querySelectorAll('[data-testid^="images-replace-all-row-"]');
        expect(dpiLabels()).toEqual([
          '98 DPI→Vector', 'Vector→205 DPI', 'Unreadable→155 DPI', '', 'Vector',
          '40 DPI→Not printed', 'Not printed→80 DPI',
        ]);
        const previews = calls('getAssetPreview').map(([id]) => id);
        expect(previews).not.toContain(damaged.matched_asset_id);
        expect(previews).toContain(absent.matched_asset_id);
        expect(rows[damaged.index].querySelector('svg')).not.toBeNull();
      } finally { dispose(); }
    });

    it('shows what each row prints at next to the files that are ticked', async () => {
      const bad = { severity_before: 'critical', dpi_after: 205.3, severity_after: 'ok' } as const;
      const ornament = { dpi_before: 40, severity_before: 'critical' } as const;
      const report = stage(1, ['bad', 'ornament']);
      Object.assign(report.rows[0], bad);
      Object.assign(report.rows[1], ornament);
      let refused = false;
      const { pick, drain, toggle, click, calls, disabled, dpiLabels, dispose } = await openReview({
        stageBookAssetBatchZip: async () => report,
        previewBookAssetBatch: async (batch_id, { expectedStateVersion, selectedAssetIds }) => {
          if (refused) throw new QuireError('', 'stale_preview');
          return {
            batch_id, state_version: expectedStateVersion, projected_delta_bytes: 0, over_limit_bytes: 0,
            // A repaired plate covers its divider, so only a plate that stays broken leaves the ornament on it.
            dpi: [{ asset_id: 'bad', ...bad }, {
              asset_id: 'ornament', ...ornament,
              ...!selectedAssetIds.includes('bad') && { dpi_after: 80, severity_after: 'low' as const },
            }],
          };
        },
      });
      const covered = ['Unreadable→205 DPI', '40 DPI→Not printed'];
      const uncovered = ['Unreadable→205 DPI', '40 DPI→80 DPI'];
      try {
        await pick(zip());
        await drain();
        expect(dpiLabels()).toEqual(covered);
        expect(calls('previewBookAssetBatch')).toHaveLength(0);

        await toggle('bad');
        expect(disabled()).toBe(true);
        expect(dpiLabels()).toEqual(covered);
        await drain();
        expect(disabled()).toBe(false);
        expect(dpiLabels()).toEqual(uncovered);

        // With nothing ticked there is nothing to apply, but the ornament still has its own answer.
        await toggle('ornament');
        await drain();
        expect(calls('previewBookAssetBatch').at(-1)).toEqual(['batch-1', {
          selectedAssetIds: [], expectedStateVersion: 1,
        }]);
        expect(dpiLabels()).toEqual(uncovered);
        expect(disabled()).toBe(true);

        await click('replace-all-select-matches');
        expect(dpiLabels()).toEqual(covered);
        expect(disabled()).toBe(false);

        await toggle('bad');
        expect(dpiLabels()).toEqual(covered);
        await drain();
        expect(dpiLabels()).toEqual(uncovered);
        refused = true;
        await toggle('ornament');
        await drain();
        expect(dpiLabels()).toEqual(uncovered);
      } finally { dispose(); }
    });

    for (const make of [zip, loose]) {
      const filename = make().name;
      it(`shows a failed read of ${filename} without leaking a rejection or staging partial files`, async () => {
        const { pick, drain, calls, input, store, dispose } = await openReview();
        try {
          const file = make();
          vi.spyOn(file, 'arrayBuffer').mockRejectedValueOnce(new Error('read failed'));
          await pick(file);
          await drain();
          expect(store.getState().toasts.at(-1)?.tone).toBe('danger');
          expect(input('images-replace-all-dialog')).toBeNull();
          expect(calls('stageBookAssetBatchFiles')).toHaveLength(0);
          expect(calls('stageBookAssetBatchZip')).toHaveLength(0);
          await pick(file);
          await drain();
          expect(input('images-replace-all-dialog')).not.toBeNull();
        } finally { dispose(); }
      });

      it.each(['reading', 'staging', 'reviewing'] as const)(
        `retires the ${filename} pick on project change while %s`, async (phase) => {
          const { pick, drain, calls, input, store, dispose } = await openReview();
          try {
            const file = make();
            let release!: (value: ArrayBuffer) => void;
            const bytes = new Promise<ArrayBuffer>((resolve) => { release = resolve; });
            if (phase === 'reading') vi.spyOn(file, 'arrayBuffer').mockReturnValue(bytes);
            await pick(file);
            if (phase === 'reviewing') await drain();
            act(() => store.setState((s) => ({ projectGen: s.projectGen + 1, dryRunSummary: null })));
            release(new ArrayBuffer(file.size));
            await drain();
            const sent = phase === 'reading' ? 0 : 1;
            expect(calls('stageBookAssetBatchZip').length + calls('stageBookAssetBatchFiles').length).toBe(sent);
            expect(calls('discardBookAssetBatch')).toEqual(sent ? [['batch-1']] : []);
            expect(input('images-replace-all-dialog')).toBeNull();
            expect(store.getState().dryRunSummary).toBeNull();
          } finally { dispose(); }
        },
      );
    }

    it('asks before checking a shared filename and never carries approval to a different file', async () => {
      const first = stage(1);
      first.rows[0].review_target = true;
      const second = stage(2);
      [second.rows[0].filename, second.rows[1].filename] = ['b.png', 'a.png'];
      second.rows[2].review_target = true;
      const { pick, drain, calls, click, dispose } = await openReview({
        stageBookAssetBatchFiles: vi.fn<QuireClient['stageBookAssetBatchFiles']>()
          .mockResolvedValueOnce(first).mockResolvedValueOnce(second),
        applyBookAssetBatch: async () => { throw new QuireError('', 'stale_preview'); },
      });
      try {
        await pick(loose());
        await drain();
        expect(calls('previewBookAssetBatch').at(-1)).toEqual(['batch-1', {
          selectedAssetIds: ['b', 'c', 'd'], expectedStateVersion: 1,
        }]);
        await click('replace-all-select-matches');
        await click('replace-all-apply');
        await drain();
        await drain();
        expect(calls('applyBookAssetBatch')).toEqual([['batch-1', {
          selectedAssetIds: ['a', 'b', 'c', 'd'], expectedStateVersion: 1,
        }]]);
        expect(calls('previewBookAssetBatch').at(-1)).toEqual(['batch-2', {
          selectedAssetIds: ['d'], expectedStateVersion: 2,
        }]);
      } finally { dispose(); }
    });

    it('coalesces subset checks and never applies a superseded archive projection', async () => {
      const { pick, drain, toggle, calls, input, click, disabled, dispose } = await openReview({
        previewBookAssetBatch: async (batch_id, { expectedStateVersion, selectedAssetIds }) => ({
          batch_id, state_version: expectedStateVersion, projected_delta_bytes: 0,
          over_limit_bytes: selectedAssetIds.length === 1 ? 7 : 0, dpi: [],
        }),
      });
      try {
        await pick(zip());
        await drain();
        expect(disabled()).toBe(false);
        await toggle('d');
        await toggle('a');
        await toggle('b');
        expect(disabled()).toBe(true);
        await click('replace-all-apply');
        expect(calls('applyBookAssetBatch')).toHaveLength(0);
        await drain();
        expect(calls('previewBookAssetBatch')).toEqual([['a', 'b', 'c'], ['c']].map((selectedAssetIds) => [
          'batch-1', { selectedAssetIds, expectedStateVersion: 1 },
        ]));
        expect(input('replace-all-over-limit').textContent).toContain('7 B');
        expect(disabled()).toBe(true);
        await toggle('a');
        await drain();
        expect(disabled()).toBe(false);
        await click('replace-all-apply');
        expect(calls('applyBookAssetBatch')).toEqual([['batch-1', {
          expectedStateVersion: 1, selectedAssetIds: ['c', 'a'],
        }]]);
      } finally { dispose(); }
    });

    it.each(['version', 'identity', 'superseded'] as const)(
      'never revives a stale stage by selecting all after a mismatch (%s)', async (change) => {
        const { pick, drain, toggle, click, disabled, calls, dispose } = await openReview({
          previewBookAssetBatch: async (id, selection) => {
            if (change === 'superseded') throw new QuireError('another batch', 'invalid_input');
            return {
              batch_id: change === 'identity' ? 'other' : id,
              state_version: selection.expectedStateVersion + (change === 'version' ? 1 : 0),
              projected_delta_bytes: 0, over_limit_bytes: 0, dpi: [],
            };
          },
        });
        try {
          await pick(zip());
          await drain();
          await toggle('b');
          await drain();
          expect(disabled()).toBe(true);
          await click('replace-all-select-matches');
          expect(disabled()).toBe(true);
          await click('replace-all-apply');
          expect(calls('applyBookAssetBatch')).toHaveLength(0);
        } finally { dispose(); }
      },
    );

    it('holds both dismiss controls through Apply and restores them on refusal', async () => {
      const { pick, drain, input, click, dispose } = await openReview({
        applyBookAssetBatch: async () => { throw new QuireError('busy', 'server_busy'); },
      });
      const checkExits = (disabled: boolean) => {
        const header = input('images-replace-all-dialog').querySelector('[data-q-dialog-dismiss]')!;
        for (const el of [header, input('replace-all-cancel')]) {
          expect(el.matches(':disabled, [aria-disabled="true"]')).toBe(disabled);
        }
      };
      try {
        await pick(zip());
        await drain();
        checkExits(false);
        await click('replace-all-apply');
        checkExits(true);
        await drain();
        checkExits(false);
      } finally { dispose(); }
    });

    it('retains the previous review after a failed refresh and never reapplies it', async () => {
      const { pick, drain, toggle, click, input, disabled, calls, dispose } = await openReview({
        stageBookAssetBatchZip: vi.fn<QuireClient['stageBookAssetBatchZip']>()
          .mockResolvedValueOnce(stage(1))
          .mockRejectedValueOnce(new QuireError('busy', 'server_busy'))
          .mockResolvedValueOnce(stage(3)),
        applyBookAssetBatch: async () => { throw new QuireError('', 'stale_preview'); },
      });
      try {
        await pick(zip());
        await drain();
        await toggle('a');
        await drain();
        await click('replace-all-apply');
        expect(disabled()).toBe(true);
        await drain();
        expect(disabled()).toBe(true);
        await act(async () => input('replace-all-summary').querySelector('button')!.click());
        await drain();
        await drain();
        expect(disabled()).toBe(false);
        expect(calls('previewBookAssetBatch').at(-1)).toEqual(['batch-3', {
          selectedAssetIds: ['b', 'c', 'd'], expectedStateVersion: 3,
        }]);
        await click('replace-all-cancel');
        expect(calls('discardBookAssetBatch')).toEqual([['batch-3']]);
      } finally { dispose(); }
    });

    it('expires every selection when a newer revision is already visible', async () => {
      const { pick, drain, store, click, disabled, calls, dispose } = await openReview();
      try {
        await pick(zip());
        await drain();
        act(() => store.setState((s) => ({ structure: { ...s.structure!, state_version: 2 } })));
        expect(disabled()).toBe(true);
        await click('replace-all-apply');
        expect(calls('applyBookAssetBatch')).toHaveLength(0);
      } finally { dispose(); }
    });

    it('rejects excessive picks before reading and leaves oversize rows for the engine', async () => {
      const { pick, drain, store, calls, dispose } = await openReview();
      const bounds = store.getState().volumeSettings!.bounds.image;
      const file = loose();
      const read = vi.spyOn(file, 'arrayBuffer');
      try {
        await pick(...Array<File>(bounds.max_batch_files + 1).fill(file));
        expect(store.getState().toasts.at(-1)?.tone).toBe('danger');
        Object.defineProperty(file, 'size', { configurable: true, value: bounds.max_batch_input_bytes + 1 });
        await pick(file);
        expect(store.getState().toasts.at(-1)?.message).not.toMatch(/\{detail\}|\.quire/);
        Object.defineProperty(file, 'size', { value: bounds.max_asset_bytes + 1 });
        await pick(file, loose());
        await drain();
        expect(read).not.toHaveBeenCalled();
        expect(calls('stageBookAssetBatchFiles')).toHaveLength(1);
        expect(calls('stageBookAssetBatchFiles')[0][0]).toMatchObject([
          { filename: file.name, declaredSizeBytes: file.size },
          { filename: file.name, bytes: expect.any(Uint8Array) },
        ]);
      } finally { dispose(); }
    });

    it.each(['applied', 'stale', 'rejected'] as const)(
      'ignores a write reply from another project (%s)', async (reply) => {
        const { store, pick, drain, click, input, calls, dispose } = await openReview({
          applyBookAssetBatch: async () => {
            if (reply === 'stale') throw new QuireError('', 'stale_preview');
            if (reply === 'rejected') throw new QuireError('', 'server_busy');
            return { state_version: 2, replaced_count: 4, replaced_asset_ids: ['a', 'b', 'c', 'd'], diagnostics: [] };
          },
        });
        try {
          await pick(zip());
          await drain();
          await click('replace-all-apply');
          expect(calls('applyBookAssetBatch')).toHaveLength(1);
          act(() => store.setState((s) => ({ projectGen: s.projectGen + 1, toasts: [] })));
          await drain();
          expect(calls('stageBookAssetBatchZip')).toHaveLength(1);
          expect(store.getState().toasts).toEqual([]);
          expect(input('images-replace-all-dialog')).toBeNull();
        } finally { dispose(); }
      },
    );

    it.each(['preview', 'apply', 'discard'] as const)('keeps only explicitly selected surviving rows after a stale %s', async (phase) => {
      let version = 0;
      const { pick, store, drain, toggle, calls, input, click, disabled, dispose } = await openReview({
        stageBookAssetBatchFiles: async () => ++version === 1 ? stage(1) : stage(2, ['d', 'a', 'new']),
        previewBookAssetBatch: async (batch_id, { expectedStateVersion }) => {
          if (phase === 'preview' && version === 1) throw new QuireError('', 'stale_preview');
          return { batch_id, state_version: expectedStateVersion, projected_delta_bytes: 0, over_limit_bytes: 0, dpi: [] };
        },
        applyBookAssetBatch: async () => {
          if (version === 1) throw new QuireError('superseded', phase === 'discard' ? 'invalid_input' : 'stale_preview');
          return { state_version: 3, replaced_count: 1, replaced_asset_ids: ['a'], diagnostics: [] };
        },
      });
      try {
        await pick(loose());
        await drain();
        await toggle('d');
        await drain();
        if (phase === 'preview') {
          expect(disabled()).toBe(true);
          await act(async () => input('replace-all-summary').querySelector('button')!.click());
        } else {
          await click('replace-all-apply');
        }
        await drain();
        await drain();
        expect(version).toBe(2);
        expect(store.getState().toasts.some((toast) => toast.tone === 'danger')).toBe(false);
        if (phase !== 'preview') expect(input('replace-all-summary').textContent).toContain('Preview refreshed');
        expect(calls('previewBookAssetBatch').at(-1)).toEqual(['batch-2', {
          selectedAssetIds: ['a'], expectedStateVersion: 2,
        }]);
        expect(disabled()).toBe(false);
        await click('replace-all-apply');
        await drain();
        expect(calls('applyBookAssetBatch').at(-1)).toEqual(['batch-2', {
          selectedAssetIds: ['a'], expectedStateVersion: 2,
        }]);
        expect(input('images-replace-all-dialog')).toBeNull();
      } finally { dispose(); }
    });
  });

  it('guards a pending batch from reload and orders later edits after it', async () => {
    const first = makeTestImageDiagnostic({
      dpi_cap_eligible: true,
      limits: {
        dpi_marks: [{ dpi: 150, width_pct: 100, zoom: 2, severity_below: 'critical', is_cap: true }],
        column_width_mm: 116, min_width_mm: 10, held_by: 'none', visible_px: 600,
      },
    });
    const { replies, click, drain, dispose } = await openIllustrations(first);
    const guarded = () => !window.dispatchEvent(new Event('beforeunload', { cancelable: true }));
    try {
      expect(guarded()).toBe(false);
      await click('image-dpi-all-off');
      expect(guarded()).toBe(true);
      expect(replies.nextDue()?.name).toBe('setImageDpiCaps');
      await click('image-cap-natural-switch');
      expect(replies.calls.some((call) => call.name === 'configureImage')).toBe(false);
      await drain();
      expect(replies.calls.some((call) => call.name === 'configureImage')).toBe(true);
      expect(guarded()).toBe(false);
    } finally {
      dispose();
    }
  });

  it.each([false, true])(
    'keeps text entered during a close until that caption is saved (repeated=%s)',
    async (repeated) => {
      const first = makeTestImageDiagnostic({
        occurrences: repeated ? [0, 1].map((block_index) => ({
          occurrence_key: `1:${block_index}`, node_id: 1, node_title: 'Title', block_index,
        })) : undefined,
      });
      const { store, configureImage, drain, input, click, dispose } = await openIllustrations(first);
      try {
        const caption = input(repeated ? 'image-caption-input-1' : 'image-caption-input');
        act(() => setInputValue(caption, 'First'));
        await click('images-close');
        expect(configureImage).toHaveBeenCalledTimes(1);
        act(() => setInputValue(caption, 'Revised'));
        await drain();
        expect(store.getState().activeModal?.kind).toBe('images');
        expect(caption.value).toBe('Revised');

        // Enter, blur and Close can all wait for the same reply.
        const enter = () => caption.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }));
        act(() => { enter(); });
        act(() => setInputValue(caption, 'Final'));
        act(() => { enter(); });
        await click('images-close');
        await drain();
        expect(configureImage).toHaveBeenCalledTimes(3);
        expect(configureImage).toHaveBeenLastCalledWith(first.asset_id, repeated
          ? { occurrence_caption_overrides: { '1:1': 'Final' } }
          : { caption_override: 'Final', occurrence_caption_overrides: null });
        expect(store.getState().activeModal).toBeNull();
      } finally {
        dispose();
      }
    },
  );

  it.each([false, true])('reasserts a restored caption after a lost save reply (repeated=%s)', async (repeated) => {
    const first = makeTestImageDiagnostic({
      source_caption: 'Original',
      occurrences: repeated ? [0, 1].map((block_index) => ({
        occurrence_key: `1:${block_index}`, node_id: 1, node_title: 'Chapter', block_index, source_caption: 'Original',
      })) : undefined,
    });
    const { configureImage, input, click, drain, dispose } = await openIllustrations(first);
    try {
      configureImage.mockRejectedValueOnce(new TypeError('Failed to fetch'));
      const caption = input(repeated ? 'image-caption-input-1' : 'image-caption-input');
      act(() => setInputValue(caption, 'Unwanted'));
      await click('images-close');
      await drain();
      expect(caption.value).toBe('Unwanted');
      act(() => setInputValue(caption, 'Original'));
      await click('images-close');
      await drain();
      expect(configureImage).toHaveBeenCalledTimes(2);
      expect(configureImage).toHaveBeenLastCalledWith(first.asset_id, repeated
        ? { occurrence_caption_overrides: { '1:1': null } }
        : { caption_override: null, occurrence_caption_overrides: null });
    } finally {
      dispose();
    }
  });

  it.each([0, 1])(
    'preserves the accepted edit to occurrence %i during a sibling reset when inventory reads fail',
    async (edited) => {
      const occurrences = ['1:0', '1:2.1'].map((occurrence_key, i) => ({
        occurrence_key, node_id: 1, block_index: 2 * i, node_title: 'Title',
        source_caption: `Original ${i}`, caption_override: 'Shared',
        severity: 'low' as const, effective_dpi: 165 + i,
      }));
      const first = makeTestImageDiagnostic({ caption_override: 'Shared', occurrences });
      const { configureImage, inspectImages, click, input, drain, dispose } = await openIllustrations(first);
      try {
        inspectImages.mockRejectedValue(new Error('Inventory unavailable'));
        const changed = occurrences[edited].occurrence_key;
        const reset = occurrences[1 - edited].occurrence_key;
        const spec = { ...makeTestImageDiagnostic({ rotation: 'deg90' }), caption_override: null };
        configureImage
          .mockResolvedValueOnce({ ...spec, caption_override: 'Shared' })
          .mockResolvedValueOnce({ ...spec, occurrence_caption_overrides: { [changed]: 'Edited', [reset]: 'Shared' } })
          .mockResolvedValueOnce({ ...spec, occurrence_caption_overrides: { [changed]: 'Edited' } });

        await click('image-tab-image');
        await click('image-rotate-cw');
        await drain();
        await click('image-tab-page');
        const field = input(edited ? 'image-caption-input-1' : 'image-caption-input');
        expect(field.value).toBe('Shared');
        expect(input('image-dpi-badge').textContent).toBe('DPI unavailable');
        expect(input('image-caption-occurrences').textContent).not.toMatch(/\d+ DPI/);
        act(() => setInputValue(field, 'Edited'));
        act(() => { field.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true })); });
        await click(edited ? 'image-caption-reset' : 'image-caption-reset-1');
        await drain();

        expect(configureImage).toHaveBeenLastCalledWith(first.asset_id, {
          occurrence_caption_overrides: { [reset]: null },
        });
        expect(input(edited ? 'image-caption-input-1' : 'image-caption-input').value).toBe('Edited');
        expect(input(edited ? 'image-caption-input' : 'image-caption-input-1').value)
          .toBe(occurrences[1 - edited].source_caption);
      } finally {
        dispose();
      }
    },
  );

  it.each(['Updated', 'Shared'])(
    'resolves a caption submitted during an image reset against the restored source (%s)',
    async (next) => {
      const occurrences = [0, 1].map((block_index) => ({
        occurrence_key: `1:${block_index}`, node_id: 1, block_index, node_title: 'Title',
        source_caption: `Original ${block_index}`,
      }));
      const first = makeTestImageDiagnostic({
        caption_override: 'Shared',
        occurrences: occurrences.map((occ) => ({ ...occ, caption_override: 'Shared' })),
      });
      const { configureImage, inspectImages, click, input, drain, dispose } = await openIllustrations(first);
      try {
        inspectImages.mockResolvedValue([makeTestImageDiagnostic({ occurrences })]);
        await click('image-reset-defaults');
        const field = input('image-caption-input');
        act(() => setInputValue(field, 'Changing'));
        act(() => setInputValue(field, next));
        act(() => { field.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true })); });
        await drain();
        expect(configureImage).toHaveBeenLastCalledWith(first.asset_id, {
          occurrence_caption_overrides: { '1:0': next },
        });
      } finally {
        dispose();
      }
    },
  );

  it('keeps a refused caption reset editable and waits for it before leaving', async () => {
    const first = makeTestImageDiagnostic({ caption_override: 'Saved' });
    const { store, configureImage, drain, input, click, dispose } = await openIllustrations(first);
    try {
      configureImage.mockRejectedValueOnce(new Error('session lost'));
      const caption = input('image-caption-input');
      act(() => setInputValue(caption, 'Unsubmitted'));
      await click('image-caption-reset');
      await click('images-close');
      await drain();
      expect(store.getState().activeModal?.kind).toBe('images');
      expect(caption.value).toBe('Unsubmitted');
      expect(input('image-caption-error')).not.toBeNull();
    } finally {
      dispose();
    }
  });

  const widthSlider = () =>
    document.querySelector<HTMLInputElement>('[data-testid="image-slider-width"] input')!;
  const pointer = (type: string) => {
    act(() => { widthSlider().dispatchEvent(new PointerEvent(type, { bubbles: true })); });
  };

  it('keeps a new pointer drag through an earlier width acknowledgement', async () => {
    const { configureImage, drain, dispose } = await openIllustrations();
    try {
      pointer('pointerdown');
      act(() => setInputValue(widthSlider(), '80'));
      pointer('pointerup');
      pointer('pointerdown');
      act(() => setInputValue(widthSlider(), '30'));
      await drain();
      expect(widthSlider().value).toBe('30');
      pointer('pointerup');
      await drain();
      expect(configureImage).toHaveBeenLastCalledWith('fig-1.png', { width_percent: 30 });
    } finally {
      dispose();
    }
  });

  it('retries a failed edit only on the original illustration when switching or closing', async () => {
    const { store, configureImage, click, drain, dispose } = await openIllustrations();
    try {
      configureImage.mockRejectedValueOnce(new Error('session lost'));
      pointer('pointerdown');
      act(() => setInputValue(widthSlider(), '80'));
      pointer('pointerup');
      await click('image-rail-card-fig-2.png');
      await drain();
      expect(store.getState().selectedImageAssetId).toBe('fig-1.png');
      await click('images-close');
      await drain();
      expect(configureImage.mock.calls).toEqual([
        ['fig-1.png', { width_percent: 80 }],
        ['fig-1.png', { width_percent: 80 }],
      ]);
    } finally {
      dispose();
    }
  });

  it('opens an excluded chapter’s image without redirecting edits to a printed sibling', async () => {
    const first = makeTestImageDiagnostic({
      asset_id: 'excluded.png',
      used_in_node_ids: [9],
      occurrences: [{ occurrence_key: '9:2', node_id: 9, node_title: 'Appendix', block_index: 2, source_caption: 'Excluded' }],
    });
    const { input, click, configureImage, drain, dispose } = await openIllustrations(first, '9:2');
    try {
      const caption = input('image-caption-input');
      expect(caption.value).toBe('Excluded');
      act(() => setInputValue(caption, 'Revised'));
      await click('images-close');
      await drain();
      expect(configureImage.mock.calls).toEqual([
        ['excluded.png', { caption_override: 'Revised', occurrence_caption_overrides: null }],
      ]);
    } finally {
      dispose();
    }
  });

  it.each(['inline', 'full_page_plate'] as const)(
    'links the %s preview back to the exact caption opened from Text or selected in the form',
    async (placement) => {
      const first = makeTestImageDiagnostic({
        placement,
        occurrence_key: '1:0',
        occurrences: [0, 1].map((block_index) => ({
          occurrence_key: `1:${block_index}`, node_id: 1, node_title: 'Chapter', block_index,
          source_caption: `Map ${block_index}`, effective_caption: `Map ${block_index}`,
        })),
      });
      const { input, click, dispose } = await openIllustrations(first, '1:1');
      try {
        for (const [step, index] of [1, 0, 1].entries()) {
          const caption = input(index ? 'image-caption-input-1' : 'image-caption-input');
          if (step > 0) act(() => caption.focus());
          expect(input('image-preview-caption').textContent).toBe(`Map ${index}`);
          act(() => caption.blur());
          await click('image-preview-caption');
          await vi.waitFor(() => expect(document.activeElement === caption).toBe(true));
        }
      } finally {
        dispose();
      }
    },
  );

  it('keeps any newer caption through a reset and pending selection change', async () => {
    const first = makeTestImageDiagnostic({ caption_override: 'Saved' });
    const { store, click, input, drain, dispose } = await openIllustrations(first);
    try {
      await click('image-reset-defaults');
      await click('image-rail-card-fig-2.png');
      const owner = store.getState().selectedImageAssetId;
      act(() => setInputValue(input('image-caption-input'), 'New edit'));
      await drain();
      expect(store.getState().selectedImageAssetId).toBe(owner);
      expect(input('image-caption-input').value).toBe('New edit');
    } finally {
      dispose();
    }
  });

  it('composes consecutive rotation steps before the first reply', async () => {
    const { configureImage, click, drain, dispose } = await openIllustrations();
    try {
      await click('image-tab-image');
      await click('image-rotate-cw');
      await click('image-rotate-cw');
      await drain();
      expect(configureImage).toHaveBeenLastCalledWith('fig-1.png', { rotation: 'deg180' });
    } finally {
      dispose();
    }
  });

  it('cancels a pending replacement picker when the reader selects another image', async () => {
    const { store, click, input, drain, dispose } = await openIllustrations();
    try {
      const picker = vi.spyOn(input('image-replace-file-input'), 'click');
      act(() => setInputValue(input('image-caption-input'), 'Revised'));
      await click('image-replace-one');
      await click('image-rail-card-fig-2.png');
      await drain();
      expect(store.getState().selectedImageAssetId).toBe('fig-2.png');
      expect(picker).not.toHaveBeenCalled();
    } finally {
      dispose();
    }
  });

  it('releases the width draft on pointer cancellation so Close still works', async () => {
    const { store, click, drain, dispose } = await openIllustrations();
    try {
      pointer('pointerdown');
      act(() => setInputValue(widthSlider(), '30'));
      pointer('pointercancel');
      await click('images-close');
      await drain();
      expect(store.getState().activeModal).toBeNull();
    } finally {
      dispose();
    }
  });

  it('keeps IllustrationsDialog open and preserves patch drafts when configureImage rejects at close', async () => {
    const { store, configureImage, drain, dispose } = await openIllustrations();
    configureImage.mockRejectedValue(new Error('session lost'));

    // Switch to Image tab and change the Contrast slider (debounced step commit).
    const imageTab = document.querySelector<HTMLButtonElement>('[data-testid="image-tab-image"]');
    expect(imageTab).not.toBeNull();
    await act(async () => {
      imageTab!.click();
    });

    const contrastSlider = document.querySelector<HTMLInputElement>(
      '[data-testid="image-slider-contrast"] input[type="range"], input[data-testid="image-slider-contrast"]',
    );
    expect(contrastSlider).not.toBeNull();
    act(() => {
      setInputValue(contrastSlider!, '1.3');
    });

    const closeBtn = document.querySelector<HTMLButtonElement>('[data-testid="images-close"]');
    expect(closeBtn).not.toBeNull();
    await act(async () => {
      closeBtn!.click();
    });
    await drain();

    expect(configureImage).toHaveBeenCalled();
    expect(store.getState().activeModal?.kind).toBe('images');

    configureImage.mockClear();
    act(() => {
      store.setState({ projectGen: store.getState().projectGen + 1 });
    });
    dispose();
    expect(configureImage).not.toHaveBeenCalled();
  });
});
