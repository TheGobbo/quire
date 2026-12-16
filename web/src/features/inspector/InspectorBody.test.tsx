// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vitest';
import { I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { makeTestVolumeSettings } from '@/state/store/testFixtures';
import { createMockClient, makeEpubReport } from '@/state/store/testHarness';
import { StudioStoreContext } from '@/state/studioStore';
import * as scroll from '@/ui/scroll';
import { InspectorBody } from './InspectorBody';
import { INSPECTOR_PAGE_STEP } from './InspectorRow';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let changes: readonly number[] | undefined;
vi.mock('@/features/tutorial/TutorialRuntime', () => ({ useTutorialSpacing: () => ({ changedChapters: changes }) }));

it.each([false, true])('reveals saved tutorial changes once without disturbing a draft (phone %s)', async (phoneMode) => {
  const host = document.body.appendChild(document.createElement('div'));
  const root = createRoot(host);
  const handle = createStudioStore({ createClient: async () => createMockClient() });
  const { store } = handle;
  const reveal = vi.spyOn(scroll, 'scrollElementIntoContainer');
  try {
    const structure = makeEpubReport();
    const volumeSettings = makeTestVolumeSettings();
    const ids = Array.from({ length: INSPECTOR_PAGE_STEP + 3 }, (_, i) => i + 1);
    structure.volumes[0].node_ids = ids;
    volumeSettings.layout.chapter_overrides = Object.fromEntries(ids.map((id) =>
      [id, { leading_delta_pt: -0.1, tracking_em: 0 }]));
    store.setState({
      structure, volumeSettings, activeVolumeId: 1, selectedNodeId: 1, capabilities: structure.capabilities,
      inspectorOpen: true, inspectorOpenSections: ['overrides'],
    });
    store.getState().setInspectorOverrideDraft(1, { leading_delta_pt: 0.5 });
    const draft = store.getState().inspectorOverrideDrafts;
    const mount = () => root.render(
      <I18nProvider initialLocale="en">
        <StudioStoreContext.Provider value={store}>
          <InspectorBody phoneMode={phoneMode} />
        </StudioStoreContext.Provider>
      </I18nProvider>,
    );
    const marked = () => Array.from(host.querySelectorAll<HTMLElement>('[data-tutorial-change]'));
    const showOverrides = async (changedOverrides?: true) => {
      act(() => { store.getState().openInspector({ addSections: ['overrides'], changedOverrides }); });
      await act(async () => { await new Promise((resolve) => window.requestAnimationFrame(resolve)); });
    };
    act(mount);
    const editor = host.querySelector<HTMLInputElement>('[data-testid="override-leading-input"]')!;
    act(() => editor.focus());
    expect(marked()).toEqual([]);
    reveal.mockClear();

    // A missing change and a reversed report still point to the first real row in Inspector order.
    const first = INSPECTOR_PAGE_STEP + 1;
    changes = [ids.length + 1, first + 2, first];
    await showOverrides(true);
    const rows = marked();
    expect(rows.map((el) => el.dataset.testid)).toEqual([`override-row-${first}`, `override-row-${first + 2}`]);
    expect(reveal).toHaveBeenCalledExactlyOnceWith(rows[0], {
      block: 'center', centerThrough: rows.at(-1), container: host.querySelector('[data-testid="craft-inspector-body"]'),
    });
    expect(document.activeElement).toBe(editor);
    expect(store.getState().selectedNodeId).toBe(1);
    expect(store.getState().inspectorOverrideDrafts).toBe(draft);
    expect(store.getState().inspectorReveal).toBeNull();

    // A recompile withdraws and then restores the highlights. Tune still targets the editor.
    changes = undefined;
    act(mount);
    changes = [first];
    await showOverrides();
    const head = host.querySelector('[data-testid="inspector-tab-overrides"]')!;
    expect(document.activeElement).toBe(head);
    expect(reveal).toHaveBeenLastCalledWith(head.parentElement, {
      block: 'start', container: host.querySelector('[data-testid="craft-inspector-body"]'),
    });
    changes = undefined;
    act(mount);
    expect(marked()).toEqual([]);
    expect(reveal).toHaveBeenCalledTimes(2);
  } finally {
    act(() => root.unmount());
    handle.dispose();
    host.remove();
    reveal.mockRestore();
    changes = undefined;
  }
});

it.each([false, true])('follows a saved override to its chapter but keeps the page when tuning a finding (phone %s)', async (phoneMode) => {
  const host = document.body.appendChild(document.createElement('div'));
  const root = createRoot(host);
  const client = createMockClient();
  const handle = createStudioStore({ createClient: async () => client, localStorage: null, sessionStorage: null });
  const { store } = handle;
  try {
    await store.getState().connectClient();
    const structure = makeEpubReport();
    const volumeSettings = makeTestVolumeSettings();
    volumeSettings.layout.chapter_overrides = { 2: { leading_delta_pt: -0.3, tracking_em: -0.004 } };
    const { diagnostics, pdfBytes } = await client.compileBook(1);
    diagnostics.chapters = [1, 2].map((node_id, i) => ({
      node_id, title: 'Chapter ' + node_id, start_page: 4 * i + 1, end_page: 4 * i + 4, page_span: 4,
      trailing_lines: 2, trailing_fill_ratio: 0.1,
    }));
    diagnostics.short_trailing_pages = [{ node_id: 1, title: 'Chapter 1', page: 4, trailing_lines: 2, trailing_fill_ratio: 0.1 }];
    store.setState({
      structure, volumeSettings, capabilities: structure.capabilities, activeVolumeId: 1, selectedNodeId: 1,
      diagnostics, compiledPdfBytes: pdfBytes, compileState: 'ready', activeSpreadPage: 4, canvasView: 'spread',
      inspectorOpen: true, inspectorOpenSections: ['trailing', 'overrides'],
    });
    store.getState().setInspectorOverrideDraft(1, { leading_delta_pt: 0.25 });
    const draft = store.getState().inspectorOverrideDrafts;
    await act(async () => root.render(
      <I18nProvider initialLocale="en">
        <StudioStoreContext.Provider value={store}>
          <InspectorBody phoneMode={phoneMode} />
        </StudioStoreContext.Provider>
      </I18nProvider>,
    ));
    const click = (selector: string) => act(async () => host.querySelector<HTMLButtonElement>(selector)!.click());
    await click('[data-testid="override-row-2"] button[aria-label^="Tune"]');
    expect(store.getState()).toMatchObject({ selectedNodeId: 2, activeSpreadPage: 5, inspectorOpen: true });
    expect(host.querySelector('[data-testid="override-editor-2"]')).toBeTruthy();
    await click('[data-testid="trailing-tune-1"]');
    expect(store.getState()).toMatchObject({ selectedNodeId: 1, activeSpreadPage: 5, inspectorOpen: true });
    expect(store.getState().inspectorOverrideDrafts).toBe(draft);
    expect(store.getState().volumeSettings).toBe(volumeSettings);
  } finally {
    act(() => root.unmount());
    handle.dispose();
    host.remove();
  }
});
