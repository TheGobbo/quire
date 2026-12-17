// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vitest';
import { InspectorBody } from '@/features/inspector/InspectorBody';
import { I18nProvider } from '@/i18n';
import { createStudioStore, StudioStoreContext } from '@/state/studioStore';
import { createMockClient, makeEpubReport } from '@/state/store/testHarness';
import { STEPS } from './steps';
import { TutorialProvider, useTutorial } from './TutorialRuntime';
import { GuideBody } from './tutorialView';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

function Guide() {
  const { state, actions } = useTutorial();
  return <GuideBody state={state} actions={actions} />;
}

/** The `endings` step on a two-chapter book, with the guide and the Inspector mounted together. */
async function openSpacingLesson() {
  const client = createMockClient();
  const handle = createStudioStore({ createClient: async () => client, localStorage: null, sessionStorage: null });
  const { store } = handle;
  const host = document.body.appendChild(document.createElement('div'));
  const root = createRoot(host);
  await store.getState().connectClient();
  const structure = makeEpubReport();
  const settings = await client.getVolumeSettings(1);
  const compiled = await client.compileBook(1);
  const layout = (ids: number[]) => ({
    ...compiled.diagnostics,
    chapters: [1, 2].map((node_id) => ({
      node_id, title: 'Chapter ' + node_id, start_page: 4 * node_id - 3, end_page: 4 * node_id,
      page_span: 4, trailing_lines: 2, trailing_fill_ratio: 0.1,
    })),
    short_trailing_pages: ids.map((node_id) => ({
      node_id, title: 'Chapter ' + node_id, page: 2 * node_id, trailing_lines: 2, trailing_fill_ratio: 0.1,
    })),
  });
  store.setState({
    structure, capabilities: structure.capabilities, activeVolumeId: 1, volumeSettings: settings, compileState: 'ready',
    selectedNodeId: 1, compiledPdfBytes: compiled.pdfBytes, canvasView: 'spread',
    tutorialStep: STEPS.findIndex((s) => s.id === 'endings'), tutorialBookOpen: true,
    inspectorOpen: true, inspectorOpenSections: ['trailing'], diagnostics: layout([1]),
  });
  await act(async () => root.render(
    <I18nProvider initialLocale="en">
      <StudioStoreContext.Provider value={store}>
        <TutorialProvider><Guide /><InspectorBody phoneMode={false} /></TutorialProvider>
      </StudioStoreContext.Provider>
    </I18nProvider>,
  ));
  /** Tightens the chapters `before` with chapter 1 selected, and `resolved` stop running short. */
  const tighten = async (before: number[], resolved: number[]) => {
    const remaining = before.filter((id) => !resolved.includes(id));
    act(() => store.setState({
      selectedNodeId: 1, volumeSettings: settings, diagnostics: layout(before), inspectorOpenSections: ['trailing'], inspectorReveal: null,
    }));
    const actions = before.map((node_id) => ({
      node_id, title: 'Chapter ' + node_id, before_trailing_lines: 2, resolved: resolved.includes(node_id),
      leading_delta_pt: -0.5, tracking_em: 0,
    }));
    vi.mocked(client.nudgeTrailingPages).mockResolvedValueOnce({
      dry_run: false, volume_id: 1, state_version: 1, before_pages: 8, after_pages: 8, before_sheets: 2, after_sheets: 2,
      before_short_trailing: before.length, after_short_trailing: remaining.length, actions,
    });
    vi.mocked(client.compileBook).mockResolvedValueOnce({ ...compiled, diagnostics: layout(remaining) });
    const chapter_overrides = Object.fromEntries(resolved.map((id) => [id, { leading_delta_pt: -0.5, tracking_em: 0 }]));
    vi.mocked(client.getVolumeSettings).mockResolvedValueOnce({ ...settings, layout: { ...settings.layout, chapter_overrides } });
    const button = host.querySelector<HTMLButtonElement>('[data-testid="inspector-nudge-apply"]');
    expect(button).toBeTruthy();
    await act(async () => button!.click());
    return remaining;
  };
  const result = () => host.querySelector('[data-testid="tutorial-result"]')!.textContent;
  const close = () => {
    act(() => root.unmount());
    handle.dispose();
    host.remove();
  };
  return { store, host, tighten, result, close };
}

it('compares each accepted spacing edit with the chapters just before it, even at equal counts', async () => {
  const { store, host, tighten, close } = await openSpacingLesson();
  try {
    // A different trim can change which chapters run short. Resets can also repeat the exact set.
    for (const [before, resolved] of [
      [[2], [2]], [[1, 2], [2]], [[1], [1]], [[1], [1]], [[1, 2], [1, 2]],
    ]) {
      const remaining = await tighten(before, resolved);
      expect(host.querySelector('[data-testid="tutorial-result"]')?.textContent).toContain(`${before.length} → ${remaining.length}`);
      expect([...host.querySelectorAll<HTMLElement>('[data-tutorial-change]')].map((el) => el.dataset.testid))
        .toEqual(resolved.map((id) => 'override-row-' + id));
      expect(store.getState().inspectorOpenSections).toContain('overrides');
      const target = resolved.includes(2) ? 2 : 1;
      const result = () => host.querySelector('[data-testid="tutorial-result"]')!.textContent;
      expect(result()).toContain('Chapter ' + target);
      const tune = host.querySelector<HTMLButtonElement>(`[data-tutorial-target="override-tune-${target}"]`)!;
      const saved = store.getState().volumeSettings;
      await act(async () => tune.click());
      expect(store.getState().selectedNodeId).toBe(target);
      expect(store.getState().volumeSettings).toBe(saved);
      expect(result()).toContain('only to this chapter');
    }
    // After Back the saved adjustments are still readable, without claiming a new edit.
    await act(async () => store.setState({ tutorialStep: null, inspectorOpen: false, inspectorOpenSections: [] }));
    await act(async () => store.setState({ tutorialStep: STEPS.findIndex((s) => s.id === 'endings') }));
    expect(store.getState().inspectorOpen).toBe(false);
    const replay = host.querySelector<HTMLButtonElement>('[data-testid="tutorial-show-overrides"]')!;
    await act(async () => replay.click());
    expect(store.getState().inspectorOpenSections).toContain('overrides');
    expect(host.querySelectorAll('[data-tutorial-change]')).toHaveLength(2);
    const result = () => host.querySelector('[data-testid="tutorial-result"]')!.textContent;
    expect(result()).toContain('Tune');
    expect(result()).not.toContain('→');

    // The outline is another route to the same editor. Explain only the selected
    // chapter's saved spacing, never an unapplied draft or a removed override.
    await act(async () => store.getState().selectNode(1));
    expect(result()).toContain('only to this chapter');
    expect(result()).not.toContain('Tune');
    act(() => store.getState().setInspectorOverrideDraft(1, { tracking_em: 0.025 }));
    expect(result()).not.toContain('only to this chapter');
    const drafts = store.getState().inspectorOverrideDrafts;
    expect(drafts[1].tracking_em).toEqual({ tracking_em: 0.025 });
    act(() => store.getState().clearInspectorOverrideDrafts(drafts, 1));
    expect(result()).toContain('only to this chapter');
    await act(async () => host.querySelector<HTMLButtonElement>('[data-tutorial-target="override-tune-1"]')!.click());
    const saved = store.getState().volumeSettings!;
    act(() => store.setState({
      volumeSettings: { ...saved, layout: { ...saved.layout, chapter_overrides: { 2: saved.layout.chapter_overrides![2] } } },
    }));
    expect(result()).not.toContain('only to this chapter');
  } finally {
    close();
  }
});

it('remembers an outline visit to another adjusted chapter as Tune does', async () => {
  const { store, host, tighten, result, close } = await openSpacingLesson();
  try {
    await tighten([1, 2], [1, 2]);
    expect(result()).toContain('Tune');
    const next = () => host.querySelector<HTMLButtonElement>('[data-testid="tutorial-next"]');
    // Each route through the outline after the edit: the other chapter, back, and back again.
    for (const node of [2, 1, 2, 1]) {
      await act(async () => store.getState().selectNode(node));
      expect(result(), `chapter ${node}`).not.toContain('Tune');
      expect(result(), `chapter ${node}`).toContain('only to this chapter');
      expect(next()?.disabled, `chapter ${node}`).toBe(false);
    }
    act(() => store.getState().setInspectorOverrideDraft(1, { tracking_em: 0.025 }));
    expect(result()).not.toContain('only to this chapter');
    expect(result()).not.toContain('Tune');
    expect(next()?.disabled).toBe(false);
  } finally {
    close();
  }
});
