// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { ReplaceManuscriptStageReport } from '@/client/types';
import { I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { createMockClient, makeFile } from '@/state/store/testHarness';
import { StudioStoreContext } from '@/state/studioStore';
import { DEFAULT_REPLACE_STAGE_OPTIONS } from './ReplaceSourceBody';
import { ReplaceSourceDialog } from './ReplaceSourceDialog';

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
    undo_available: true,
    undo_warning: null,
    import_warnings: [],
    structured_import_warnings: [],
  };
}

describe('ReplaceSourceDialog stage-scoped discard (P5-01)', () => {
  afterEach(() => {
    document.body.innerHTML = '';
  });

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

    const pickFile = async () => {
      const input = document.querySelector<HTMLInputElement>('[data-testid="replace-source-input"]');
      expect(input).not.toBeNull();
      const file = makeFile('updated.md', [0x23, 0x20, 0x43, 0x68]);
      Object.defineProperty(input!, 'files', { value: [file], configurable: true });
      await act(async () => {
        input!.dispatchEvent(new Event('change', { bubbles: true }));
        await Promise.resolve();
      });
    };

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

    act(() => {
      root.unmount();
    });
    handle.dispose();
  });
});
