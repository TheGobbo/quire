// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it } from 'vitest';
import { I18nProvider } from '@/i18n';
import { createStudioStore, type StudioStore, StudioStoreContext } from '@/state/studioStore';
import { makeEpubReport } from '@/state/store/testHarness';
import { STEPS } from './steps';
import { TutorialProvider, type TutorialRuntime, useTutorial } from './TutorialRuntime';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

/** What typing, a page turn, a compile and Undo write to the store while the guide's task stays the same. */
function edits(s: StudioStore, n: number): Partial<StudioStore>[] {
  const structure = s.structure!;
  return [
    { activeSpreadPage: s.activeSpreadPage + 1 },
    { previewSpreadPage: s.previewSpreadPage + 1 },
    { textDrafts: { [`1:${n}`]: { value: `draft ${n}`, format: 'plain' } } },
    { savingText: { [`1:${n}`]: { value: `draft ${n}`, format: 'plain' } } },
    { compileState: 'compiling' },
    { compileState: 'ready' },
    { structure: { ...structure, undo_depth: structure.undo_depth + 1 } },
  ];
}

it('renders the guide and everything under it only when an edit changes what the guide shows', async () => {
  const handle = createStudioStore({ localStorage: null, sessionStorage: null });
  const { store } = handle;
  const host = document.body.appendChild(document.createElement('div'));
  const root = createRoot(host);
  let renders = 0;
  let guide: TutorialRuntime | null = null;
  function Consumer() {
    guide = useTutorial();
    renders += 1;
    return null;
  }
  const typeset = STEPS.findIndex((step) => step.id === 'typeset');
  try {
    store.setState({ structure: makeEpubReport(), tutorialBookOpen: true, tutorialStep: null });
    await act(async () => root.render(
      <I18nProvider initialLocale="en">
        <StudioStoreContext.Provider value={store}>
          <TutorialProvider><Consumer /></TutorialProvider>
        </StudioStoreContext.Provider>
      </I18nProvider>,
    ));
    for (const tutorialStep of [null, typeset]) {
      await act(async () => store.setState({ tutorialStep }));
      expect(guide!.active).toBe(tutorialStep !== null);
      expect(guide!.starting).toBe(false);
      const before = renders;
      for (let n = 0; n < 3; n += 1) {
        for (const change of edits(store.getState(), n)) act(() => store.setState(change));
      }
      expect(renders - before, `tutorial step ${tutorialStep}`).toBe(0);
    }
  } finally {
    act(() => root.unmount());
    handle.dispose();
    host.remove();
  }
});

