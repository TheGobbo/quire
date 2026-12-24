// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type {
  ReplaceManuscriptStageOptions,
  ReplaceManuscriptStageReport,
} from '@/client/types';
import { I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { createMockClient, makeFile } from '@/state/store/testHarness';
import { StudioStoreContext } from '@/state/studioStore';
import { DEFAULT_REPLACE_STAGE_OPTIONS } from './ReplaceSourceBody';
import { ReplaceSourceDialog } from './ReplaceSourceDialog';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

function makeStageReport(stageId: string): ReplaceManuscriptStageReport {
  return {
    stage_id: stageId,
    state_version: 1,
    source_digest: 'a'.repeat(64),
    options: { ...DEFAULT_REPLACE_STAGE_OPTIONS },
    before_chapters: 2,
    after_chapters: 2,
    matched_chapters: 2,
    matched_by_position_fallback: 0,
    added_chapters: [],
    added_chapters_omitted: 0,
    removed_chapters: [],
    removed_chapters_omitted: 0,
    splits_status: 'preserved',
    replaced_image_conflicts: [],
    replaced_image_conflicts_omitted: 0,
    lost_containers: [],
    lost_containers_omitted: 0,
    lost_user_renames_or_exclusions: [],
    lost_user_renames_or_exclusions_omitted: 0,
    chrome_assets: [],
    chrome_assets_omitted: 0,
    images_preserved_overrides: 0,
    images_dropped_overrides: 0,
    chapter_overrides_migrated: 0,
    chapter_overrides_dropped: 0,
    divider_overrides_migrated: 0,
    divider_overrides_dropped: 0,
    added_pages_preserved: 0,
    added_pages_dropped: [],
    added_pages_dropped_omitted: 0,
    keep_with_next_cleared: 0,
    excluded_chapters_kept: 0,
    review_rows: [],
    review_rows_omitted: 0,
    undo_available: true,
    undo_warning: null,
    import_warnings: [],
    structured_import_warnings: [],
  };
}

async function mountDialog(client: ReturnType<typeof createMockClient>) {
  const handle = createStudioStore({
    createClient: async () => client,
    localStorage: null,
    sessionStorage: null,
    triggerDownload: vi.fn(),
  });
  const { store } = handle;
  await store.getState().connectClient();
  await store.getState().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));

  const container = document.createElement('div');
  document.body.appendChild(container);
  const root = createRoot(container);

  const renderDialog = (mounted: boolean) => {
    act(() => {
      store.getState().setReplaceSourceOpen(mounted);
      root.render(
        <I18nProvider initialLocale="en">
          <StudioStoreContext.Provider value={store}>
            {mounted ? <ReplaceSourceDialog /> : null}
          </StudioStoreContext.Provider>
        </I18nProvider>,
      );
    });
  };

  const pickFile = async (file = makeFile('updated.md', '# Ch')) => {
    const input = document.querySelector<HTMLInputElement>('[data-testid="replace-source-input"]');
    expect(input).not.toBeNull();
    Object.defineProperty(input!, 'files', { value: [file], configurable: true });
    await act(async () => {
      input!.dispatchEvent(new Event('change', { bubbles: true }));
      await Promise.resolve();
    });
  };

  return {
    renderDialog,
    pickFile,
    dispose() {
      act(() => root.unmount());
      handle.dispose();
    },
  };
}

describe('ReplaceSourceDialog file selection and stage cleanup', () => {
  afterEach(() => {
    document.body.innerHTML = '';
  });

  it('offers both plain Markdown and exported Markdown image bundles in the picker', async () => {
    const { renderDialog, dispose } = await mountDialog(createMockClient());
    try {
      renderDialog(true);
      const input = document.querySelector<HTMLInputElement>('[data-testid="replace-source-input"]');
      expect(input?.accept.split(',')).toEqual(expect.arrayContaining(['.md', '.zip']));
    } finally {
      dispose();
    }
  });

  it.each(['empty', 'pending', 'ready'])(
    'keeps the %s selection and its stage intact when another read fails',
    async (initial) => {
      let finishStage!: (report: ReplaceManuscriptStageReport) => void;
      const stage = new Promise<ReplaceManuscriptStageReport>((resolve) => { finishStage = resolve; });
      const client = createMockClient({ stageReplaceManuscript: vi.fn(() => stage) });
      const discard = vi.spyOn(client, 'discardReplaceManuscript');
      const apply = vi.spyOn(client, 'applyReplaceManuscript');
      const { renderDialog, pickFile, dispose } = await mountDialog(client);
      const submit = () => document.querySelector<HTMLButtonElement>('[data-testid="replace-source-apply"]')!;
      const alert = () => document.querySelector('[role="alert"]');
      const current = makeFile('current.md', '# Current');
      const unreadable = makeFile('missing.md', '# Missing');
      vi.spyOn(unreadable, 'arrayBuffer').mockRejectedValue(new DOMException('Missing', 'NotReadableError'));
      const report = makeStageReport('active');
      try {
        renderDialog(true);
        if (initial === 'ready') finishStage(report);
        if (initial !== 'empty') await pickFile(current);
        await pickFile(unreadable);
        expect(alert()?.textContent ?? '').toContain(unreadable.name);
        expect(submit().matches(':disabled, [aria-disabled="true"]')).toBe(initial !== 'ready');
        if (initial === 'empty') await pickFile(current);
        await act(async () => { finishStage(report); });
        expect(submit().matches(':disabled, [aria-disabled="true"]')).toBe(false);
        expect(Boolean(alert())).toBe(initial !== 'empty');
        expect(client.stageReplaceManuscript).toHaveBeenCalledOnce();
        expect(discard).not.toHaveBeenCalled();
        await act(async () => { submit().click(); });
        expect(apply).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({ stage_id: report.stage_id }));
        expect(discard).not.toHaveBeenCalled();
      } finally {
        dispose();
      }
    },
  );

  it('never sends an unscoped discard while a stage is in flight, and scopes late stale discards to their stage_id', async () => {
    let resolveStage1!: (report: ReplaceManuscriptStageReport) => void;
    let resolveStage2!: (report: ReplaceManuscriptStageReport) => void;
    let stageCall = 0;

    const stageSpy = vi.fn(
      () =>
        new Promise<ReplaceManuscriptStageReport>((resolve) => {
          stageCall += 1;
          if (stageCall === 1) resolveStage1 = resolve;
          else resolveStage2 = resolve;
        }),
    );
    const discardSpy = vi.fn(async (_stageId?: string) => true);

    const client = createMockClient({
      stageReplaceManuscript: stageSpy,
      discardReplaceManuscript: discardSpy,
    });
    const { renderDialog, pickFile, dispose } = await mountDialog(client);

    // 1. Open dialog and start stage-1, then close/unmount BEFORE stage-1 resolves.
    renderDialog(true);
    await pickFile();
    await vi.waitFor(() => {
      expect(stageSpy).toHaveBeenCalledTimes(1);
    });
    renderDialog(false);

    // Must NOT have sent an unscoped discard while stage-1 is still in flight.
    expect(discardSpy).not.toHaveBeenCalled();

    // 2. Reopen dialog and start stage-2; stage-2 finishes first, then stale stage-1 resolves late.
    renderDialog(true);
    await pickFile();
    await vi.waitFor(() => {
      expect(stageSpy).toHaveBeenCalledTimes(2);
    });

    await act(async () => {
      resolveStage2(makeStageReport('replace-2'));
      await Promise.resolve();
    });
    await act(async () => {
      resolveStage1(makeStageReport('replace-1'));
      await Promise.resolve();
    });

    // Late stale stage-1 must discard ONLY 'replace-1', never unscoped and never 'replace-2'.
    expect(discardSpy).toHaveBeenCalledTimes(1);
    expect(discardSpy).toHaveBeenCalledWith('replace-1');

    // 3. Closing the reopened dialog discards strictly 'replace-2'.
    renderDialog(false);
    expect(discardSpy).toHaveBeenCalledTimes(2);
    expect(discardSpy).toHaveBeenLastCalledWith('replace-2');

    dispose();
  });
});

describe('ReplaceSourceDialog review decisions', () => {
  afterEach(() => {
    document.body.innerHTML = '';
  });

  it('re-stages with keep overrides only while a row is kept and clears them for a new file', async () => {
    const rowId = 'chapter:2->1';
    const stageSpy = vi.fn(
      async (_filename: string, _bytes: Uint8Array, options?: Partial<ReplaceManuscriptStageOptions>) => {
        const report = makeStageReport(`replace-${stageSpy.mock.calls.length}`);
        const keep = options?.match_overrides?.[rowId] === 'keep';
        return {
          ...report,
          matched_chapters: keep ? 2 : 1,
          matched_by_position_fallback: keep ? 1 : 0,
          review_rows: [
            {
              row_id: rowId,
              kind: 'chapter_override' as const,
              old_label: 'Chapter Two',
              candidate_new_label: 'The Second Act',
              old_context: null,
              candidate_new_context: null,
              evidence: 'positional_only' as const,
              decision: keep ? ('keep' as const) : ('drop' as const),
            },
          ],
        };
      },
    );
    const client = createMockClient({ stageReplaceManuscript: stageSpy });
    const { renderDialog, pickFile, dispose } = await mountDialog(client);
    renderDialog(true);
    const lastOverrides = () => stageSpy.mock.calls.at(-1)?.[2]?.match_overrides;
    const clickDecision = async (decision: 'drop' | 'keep') => {
      const item = document.querySelector<HTMLElement>(
        `[data-testid="replace-review-${decision}-0"]`,
      );
      expect(item).not.toBeNull();
      await act(async () => {
        item!.click();
        await Promise.resolve();
      });
    };
    const rowDecision = () =>
      document
        .querySelector('[data-testid="replace-review-keep-0"]')
        ?.getAttribute('aria-checked');

    await pickFile(makeFile('v2.md', '# Ch'));
    await vi.waitFor(() => expect(rowDecision()).toBe('false'));
    expect(stageSpy).toHaveBeenCalledTimes(1);
    expect(lastOverrides()).toBeUndefined();

    await clickDecision('keep');
    await vi.waitFor(() => expect(rowDecision()).toBe('true'));
    expect(stageSpy).toHaveBeenCalledTimes(2);
    expect(lastOverrides()).toEqual({ [rowId]: 'keep' });

    await clickDecision('drop');
    await vi.waitFor(() => expect(rowDecision()).toBe('false'));
    expect(stageSpy).toHaveBeenCalledTimes(3);
    expect(lastOverrides()).toBeUndefined();

    await clickDecision('keep');
    await vi.waitFor(() => expect(stageSpy).toHaveBeenCalledTimes(4));
    expect(lastOverrides()).toEqual({ [rowId]: 'keep' });

    await pickFile(makeFile('v3.md', '# Ch'));
    await vi.waitFor(() => expect(stageSpy).toHaveBeenCalledTimes(5));
    expect(stageSpy.mock.calls[4]?.[0]).toBe('v3.md');
    expect(lastOverrides()).toBeUndefined();

    dispose();
  });

  it('coalesces rapid review toggles through single-flight staging with latest overrides', async () => {
    const rowIds = ['chapter:2->1:aaaaaaaa', 'chapter:3->2:bbbbbbbb', 'chapter:4->3:cccccccc'];
    const resolvers: Array<(report: ReplaceManuscriptStageReport) => void> = [];
    const buildReport = (
      id: string,
      overrides?: Record<string, 'drop' | 'keep'>,
    ): ReplaceManuscriptStageReport => ({
      ...makeStageReport(id),
      review_rows: rowIds.map((row_id, idx) => ({
        row_id,
        kind: 'chapter_override' as const,
        old_label: `Chapter ${idx + 2}`,
        candidate_new_label: `Revised ${idx + 2}`,
        old_context: null,
        candidate_new_context: null,
        evidence: 'positional_only' as const,
        decision: overrides?.[row_id] === 'keep' ? ('keep' as const) : ('drop' as const),
      })),
    });

    const stageSpy = vi.fn(
      (
        _filename: string,
        _bytes: Uint8Array,
        options?: Partial<ReplaceManuscriptStageOptions>,
      ) =>
        new Promise<ReplaceManuscriptStageReport>((resolve) => {
          const callNo = stageSpy.mock.calls.length;
          if (callNo === 1) {
            resolve(buildReport('replace-1', options?.match_overrides));
            return;
          }
          resolvers.push(resolve);
        }),
    );
    const discardSpy = vi.fn(async () => true);
    const client = createMockClient({
      stageReplaceManuscript: stageSpy,
      discardReplaceManuscript: discardSpy,
    });
    const { renderDialog, pickFile, dispose } = await mountDialog(client);
    renderDialog(true);
    await pickFile(makeFile('v2.md', '# Ch'));
    await vi.waitFor(() =>
      expect(document.querySelector('[data-testid="replace-review-keep-2"]')).not.toBeNull(),
    );
    expect(stageSpy).toHaveBeenCalledTimes(1);

    // Click Keep on all 3 rows before the second stage resolves: only one call starts in flight
    // and the remaining two coalesce into one trailing call carrying all three overrides.
    for (const idx of [0, 1, 2]) {
      const btn = document.querySelector<HTMLElement>(`[data-testid="replace-review-keep-${idx}"]`);
      await act(async () => {
        btn!.click();
        await Promise.resolve();
      });
    }
    expect(stageSpy).toHaveBeenCalledTimes(2);
    expect(stageSpy.mock.calls[1]?.[2]?.match_overrides).toEqual({ [rowIds[0]!]: 'keep' });

    await act(async () => {
      resolvers.shift()?.(buildReport('replace-2', { [rowIds[0]!]: 'keep' }));
      await Promise.resolve();
    });
    await vi.waitFor(() => expect(stageSpy).toHaveBeenCalledTimes(3));
    expect(stageSpy.mock.calls[2]?.[2]?.match_overrides).toEqual({
      [rowIds[0]!]: 'keep',
      [rowIds[1]!]: 'keep',
      [rowIds[2]!]: 'keep',
    });
    expect(discardSpy).toHaveBeenCalledWith('replace-2');

    await act(async () => {
      resolvers.shift()?.(
        buildReport('replace-3', {
          [rowIds[0]!]: 'keep',
          [rowIds[1]!]: 'keep',
          [rowIds[2]!]: 'keep',
        }),
      );
      await Promise.resolve();
    });

    dispose();
  });

  it('rejects oversized replacement files upfront in browser_wasm without reading them into RAM', async () => {
    const stageSpy = vi.fn(async () => makeStageReport('never'));
    const client = createMockClient({ stageReplaceManuscript: stageSpy });
    const { renderDialog, pickFile, dispose } = await mountDialog(client);
    const oversized = makeFile('huge.epub', '# stub');
    Object.defineProperty(oversized, 'size', { value: 300 * 1024 * 1024 });
    const readSpy = vi.spyOn(oversized, 'arrayBuffer');
    try {
      renderDialog(true);
      await pickFile(oversized);
      expect(readSpy).not.toHaveBeenCalled();
      expect(stageSpy).not.toHaveBeenCalled();
    } finally {
      dispose();
    }
  });
});
