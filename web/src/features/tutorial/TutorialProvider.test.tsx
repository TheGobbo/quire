// @vitest-environment happy-dom
import { act, useContext } from 'react';
import { createRoot } from 'react-dom/client';
import { describe, expect, it } from 'vitest';
import { I18nProvider } from '@/i18n';
import { createStudioStore, type StudioStore, StudioStoreContext } from '@/state/studioStore';
import { makeEpubReport } from '@/state/store/testHarness';
import { ChangeCuesContext } from './ChangeMarks';
import { SAMPLE_MANIFEST } from './manifest';
import { type ChangeCue, STEPS } from './steps';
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


describe('change cues', () => {
  const typeset = STEPS.findIndex((step) => step.id === 'typeset');
  const BOX = { left: 0.8, top: 0.9, width: 0.05, height: 0.02 };

  async function mount() {
    const handle = createStudioStore({ localStorage: null, sessionStorage: null });
    const { store } = handle;
    const host = document.body.appendChild(document.createElement('div'));
    const root = createRoot(host);
    const seen = { cues: [] as readonly ChangeCue[], renders: 0 };
    function Consumer() {
      useTutorial();
      seen.cues = useContext(ChangeCuesContext).cues;
      seen.renders += 1;
      return null;
    }
    store.setState({ structure: makeEpubReport(), tutorialBookOpen: true, tutorialStep: null });
    await act(async () => root.render(
      <I18nProvider initialLocale="en">
        <StudioStoreContext.Provider value={store}>
          <TutorialProvider><Consumer /></TutorialProvider>
        </StudioStoreContext.Provider>
      </I18nProvider>,
    ));
    const dispose = () => {
      act(() => root.unmount());
      handle.dispose();
      host.remove();
    };
    return { store, seen, dispose };
  }

  /** The Typeset step, done: page numbers set and a compile of that layout printing its first folio. */
  async function typesetDone(store: Awaited<ReturnType<typeof mount>>['store']) {
    await act(async () => store.setState({ tutorialStep: typeset }));
    const layout = (position: string) =>
      ({ layout: { page_number_position: position, widow_orphan_control: false, chapter_overrides: {} } }) as unknown as StudioStore['volumeSettings'];
    act(() => store.setState({ activeModal: { kind: 'bookOptions' } as StudioStore['activeModal'] }));
    act(() => store.setState({ volumeSettings: layout(SAMPLE_MANIFEST.expected.pageNumberPosition) }));
    act(() => store.setState({
      activeModal: null,
      compileState: 'ready',
      typographyPending: false,
      diagnostics: {
        total_pages: 32, blank_verso_pages: [], chapters: [], short_trailing_pages: [], widows_and_orphans: [],
        image_warnings: [], first_folio: { page: 3, bounds: BOX },
      } as unknown as StudioStore['diagnostics'],
    }));
  }

  it('marks the change only for the book the visit began with', async () => {
    const { store, seen, dispose } = await mount();
    try {
      await typesetDone(store);
      expect(seen.cues.map((cue) => cue.key)).toEqual(['folio']);
      // Another book opens while the step is still on screen: its layout is not this visit's change.
      act(() => store.setState({ projectGen: store.getState().projectGen + 1 }));
      expect(seen.cues).toEqual([]);
    } finally {
      dispose();
    }
  });

  it('renders nothing under the guide for canvas changes outside a tutorial', async () => {
    const { store, seen, dispose } = await mount();
    try {
      const before = seen.renders;
      const diagnostics = { total_pages: 32 } as unknown as StudioStore['diagnostics'];
      for (const change of [
        { diagnostics }, { canvasView: 'edit' }, { canvasView: 'spread' }, { diagnostics: null }, { diagnostics },
      ] as Partial<StudioStore>[]) act(() => store.setState(change));
      expect(seen.renders - before).toBe(0);
    } finally {
      dispose();
    }
  });
});
