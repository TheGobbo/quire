// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { describe, expect, it, onTestFinished, vi } from 'vitest';
import { setPhoneKeyBarHostEl, TextEditView } from '@/features/canvas/TextEditView';
import { I18nProvider } from '@/i18n';
import { createStudioStore, StudioStoreContext, useStudioSelector } from '@/state/studioStore';
import { makeChapter, makeEpubReport } from '@/state/store/testHarness';
import { PHONE_LAYOUT_MEDIA_QUERY } from '@/ui';
import { SAMPLE_MANIFEST as sample, sampleFor } from './manifest';
import { TutorialProvider, useTutorial } from './TutorialRuntime';
import { GuideBody } from './tutorialView';
import { useParagraphPractice } from './useParagraphPractice';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

/** A block's editor. Other fields share the view, such as the hidden form input of the title slip's select. */
const EDITOR = 'textarea[data-testid^="block-editor-"]';

function Lesson({ active }: { active: boolean }) {
  const manifest = useStudioSelector((s) => sampleFor(s.activeChapter));
  const practice = useParagraphPractice(active, manifest ?? sample);
  return <TextEditView practice={practice} />;
}

function mountLesson() {
  const handle = createStudioStore({ localStorage: null, sessionStorage: null });
  const { store } = handle;
  const chapter = makeChapter(1);
  chapter.blocks[0].text = sample.markerParagraph;
  chapter.blocks[1].text = sample.markerText;
  store.setState({
    structure: makeEpubReport(), activeChapter: chapter, selectedNodeId: 1,
    tutorialBookOpen: true, tutorialStep: 1, canvasView: 'edit',
  });
  const host = document.createElement('div');
  document.body.appendChild(host);
  const root = createRoot(host);
  const render = (active: boolean) => act(() => root.render(
    <I18nProvider initialLocale="en">
      <StudioStoreContext.Provider value={store}>
        <Lesson active={active} />
      </StudioStoreContext.Provider>
    </I18nProvider>,
  ));
  onTestFinished(() => {
    act(() => root.unmount());
    host.remove();
    handle.dispose();
  });
  const guide = async () => {
    await act(async () => root.render(
      <I18nProvider initialLocale="en">
        <StudioStoreContext.Provider value={store}>
          <TutorialProvider><GuidedEdit /></TutorialProvider>
        </StudioStoreContext.Provider>
      </I18nProvider>,
    ));
  };
  return { host, render, store, chapter, guide };
}

function GuidedEdit() {
  const { step, state, actions, practice } = useTutorial();
  const slice = useStudioSelector((s) => s);
  const target = step?.rows[state.latched]?.cues(slice, { phone: false, practice: state.practice })[0]?.target;
  return (
    <div data-target={target}>
      <section data-testid="guide"><GuideBody state={state} actions={actions} /></section>
      <TextEditView practice={practice} />
    </div>
  );
}

describe('tutorial paragraph editor', () => {
  it.each(['PIZZA', 'REMOVE ME'])('offers a clean draft and only names %s once the full phrase is back', async (marker) => {
    const { host, store, chapter, guide } = mountLesson();
    const damaged = sample.markerParagraph.replace('PIZZA', 'REMOVE');
    chapter.blocks[0].text = damaged;
    await guide();
    const row = () => host.querySelector('[data-testid="guide"]')!.textContent!;
    expect(row()).not.toMatch(/PIZZA|REMOVE ME/);
    await act(async () => store.setState({ canvasView: 'edit' }));
    expect(row()).toContain('Restore paragraph');
    expect(host.querySelector('#tutorial-edit-hint')?.textContent).not.toMatch(/PIZZA|REMOVE ME/);
    act(() => host.querySelector<HTMLButtonElement>('[data-tutorial-target="tutorial-restore-paragraph"]')!.click());
    expect(store.getState().textDrafts['1:0']?.value).toBe(sample.markerParagraph.replace('PIZZA ', ''));
    expect(store.getState().activeChapter?.blocks[0].text).toBe(damaged);
    expect(row()).toContain('Apply');
    expect(host.querySelector('[data-target]')?.getAttribute('data-target')).toBe('save-block-1-0');

    act(() => store.getState().setTextDraft('1:0', sample.markerParagraph.replace('PIZZA', marker)));
    expect(row()).toContain(marker);
    expect(row()).not.toContain('{marker}');
    expect(host.querySelector('#tutorial-edit-hint')?.textContent).toContain(marker);
    expect(store.getState().activeChapter?.blocks[0].text).toBe(damaged);
  });

  it.each(['PIZZA', 'REMOVE ME'])('remembers %s across Apply, Back and Undo, but never across books', async (marker) => {
    const { host, store, chapter, guide } = mountLesson();
    const original = sample.markerParagraph.replace(sample.markerText, marker);
    const corrected = original.replace(marker + ' ', '');
    const withText = (text: string) => ({ ...chapter, blocks: [{ ...chapter.blocks[0], text }, chapter.blocks[1]] });
    const lesson = () => host.querySelector('[data-testid="guide"]')!.textContent!;
    const target = () => host.querySelector('[data-target]')?.getAttribute('data-target');
    const selected = () => {
      const field = host.querySelector<HTMLTextAreaElement>(EDITOR)!;
      return field.value.slice(field.selectionStart, field.selectionEnd);
    };
    store.setState({ activeChapter: withText(original) });
    await guide();
    expect(lesson()).toContain(marker);
    await act(async () => store.setState({ canvasView: 'edit', activeChapter: withText(corrected) }));
    expect(host.querySelector('del')?.textContent).toBe(marker);
    await act(async () => store.setState({ tutorialStep: 2 }));
    await act(async () => store.setState({ tutorialStep: 1 }));
    expect(lesson()).toContain(marker);
    await act(async () => store.setState({ activeChapter: withText(original), canvasView: 'edit' }));
    expect(selected()).toBe(marker + ' ');
    expect(target()).toBe('block-editor-1-0');
    act(() => store.setState({ activeChapter: withText(original.slice(24)) }));
    expect(target()).toBe('tutorial-restore-paragraph');
    act(() => host.querySelector<HTMLButtonElement>('[data-tutorial-target="tutorial-restore-paragraph"]')!.click());
    expect(target()).toBe('block-editor-1-0');
    expect(selected()).toBe(marker + ' ');

    // A saved correction cannot identify its edition on a fresh run. Undo can.
    await act(async () => store.setState({
      tutorialRunId: 2, activeChapter: withText(corrected), textDrafts: {}, projectGen: 2,
    }));
    expect(lesson()).not.toMatch(/PIZZA|REMOVE ME/);
    await act(async () => store.setState({ canvasView: 'edit', activeChapter: withText(original) }));
    expect(selected()).toBe(marker + ' ');
    expect(lesson()).toContain(marker);
    expect(target()).toBe('block-editor-1-0');
  });


  it('guides an earlier edition by the actual planted phrase without rewriting the saved paragraph', () => {
    const { host, render, store, chapter } = mountLesson();
    const original = sample.markerParagraph.replace(sample.markerText, 'REMOVE ME');
    chapter.blocks[0].text = original;
    const other = { ...chapter, blocks: [{ ...chapter.blocks[0], text: 'REMOVE ME in a different sentence' }] };
    expect(sampleFor(other)).toBeNull();
    render(true);
    const field = host.querySelector<HTMLTextAreaElement>(EDITOR)!;
    expect(field.value.slice(field.selectionStart, field.selectionEnd)).toBe('REMOVE ME ');
    expect(host.querySelector('#tutorial-edit-hint')?.textContent).toContain('REMOVE ME');
    expect(store.getState().textDrafts).toEqual({});
    act(() => store.getState().setTextDraft('1:0', original.replace('REMOVE ME ', '')));
    expect(host.querySelector('[data-tutorial-target="tutorial-restore-paragraph"]')).toBeNull();
    expect(store.getState().activeChapter?.blocks[0].text).toBe(original);
  });

  it.each(['draft', 'saved'])('selects only on entry and explicit restoration of a wrong %s', (mode) => {
    const { host, render, store, chapter } = mountLesson();
    const restore = () => host.querySelector<HTMLButtonElement>('[data-tutorial-target="tutorial-restore-paragraph"]');
    render(false);
    expect(host.querySelector<HTMLTextAreaElement>(EDITOR)).toBeNull();
    render(true);
    expect(host.querySelectorAll(EDITOR)).toHaveLength(1);
    const field = host.querySelector<HTMLTextAreaElement>(EDITOR)!;
    const selected = () => field.value.slice(field.selectionStart, field.selectionEnd);
    expect(document.activeElement).toBe(field);
    expect(selected()).toBe(`${sample.markerText} `);
    field.setSelectionRange(1, 1);
    render(true);
    expect(field.selectionStart).toBe(1);
    expect(selected()).toBe('');

    const wrong = sample.markerParagraph.slice(sample.markerParagraph.indexOf(sample.markerText) + sample.markerText.length);
    if (mode === 'draft') {
      act(() => store.getState().setTextDraft('1:0', wrong));
    } else {
      const changed = { ...chapter.blocks[0], text: wrong };
      act(() => store.setState({ activeChapter: { ...chapter, blocks: [changed, chapter.blocks[1]] } }));
    }
    expect(restore()).toBeTruthy();
    act(() => restore()!.click());
    expect(restore()).toBeNull();
    expect(field.value).toBe(sample.markerParagraph);
    expect(document.activeElement).toBe(field);
    expect(selected()).toBe(`${sample.markerText} `);
    expect(store.getState().textDrafts['1:0']?.value).toBe(mode === 'draft' ? undefined : sample.markerParagraph);
    expect(store.getState().activeChapter?.blocks[0].text).toBe(mode === 'draft' ? sample.markerParagraph : wrong);
    // A changed chapter can have a different paragraph at index zero.
    act(() => store.setState({
      textDrafts: {},
      activeChapter: { ...chapter, total_blocks: chapter.total_blocks - 1, blocks: [{ ...chapter.blocks[1], index: 0 }] },
    }));
    expect(restore()).toBeNull();
    expect(host.querySelector<HTMLTextAreaElement>(EDITOR)).toBeNull();
  });

  it.each([-1, 0, 1])('restores by dropping only its own draft when the chapter changed by %i paragraphs', (change) => {
    const corrected = sample.markerParagraph.replace(`${sample.markerText} `, '');
    const bad = corrected.slice(corrected.indexOf('Indeed'));
    const misplaced = { value: bad, format: 'plain' as const, target: { count: 5, kind: 'paragraph' } };
    const sibling = { value: 'Unrelated work', format: 'plain' as const };
    for (const saved of [sample.markerParagraph, corrected, bad]) {
      const { host, render, store, chapter } = mountLesson();
      act(() => store.setState({
        activeChapter: {
          ...chapter, total_blocks: 5 + change, blocks: [{ ...chapter.blocks[0], text: saved }, chapter.blocks[1]],
        },
        textDrafts: { '1:0': misplaced, '1:1': sibling },
      }));
      render(true);
      act(() => host.querySelector<HTMLButtonElement>('[data-tutorial-target="tutorial-restore-paragraph"]')!.click());
      const { '1:0': draft, '1:1': kept } = store.getState().textDrafts;
      expect(kept).toBe(sibling);
      if (saved !== bad) {
        expect(draft).toBeUndefined();
      } else {
        expect(draft.value).toBe(sample.markerParagraph);
        expect(draft.target?.count ?? 5 + change).toBe(5 + change);
      }
      expect(host.querySelector('[data-tutorial-target="tutorial-restore-paragraph"]')).toBeNull();
      expect(store.getState().activeChapter?.blocks[0].text).toBe(saved);
    }
  });

  it.each(['desktop', 'phone'])('selects the restored marker after explicit Discard on %s', async (layout) => {
    const keyBar = document.createElement('div');
    if (layout === 'phone') {
      const media = window.matchMedia.bind(window);
      const phone = vi.spyOn(window, 'matchMedia').mockImplementation((query) =>
        media(query === PHONE_LAYOUT_MEDIA_QUERY ? '(min-width: 1px)' : query),
      );
      document.body.appendChild(keyBar);
      setPhoneKeyBarHostEl(keyBar);
      onTestFinished(() => {
        phone.mockRestore();
        setPhoneKeyBarHostEl(null);
        keyBar.remove();
      });
    }
    const { host, render, store } = mountLesson();
    render(true);
    const field = host.querySelector<HTMLTextAreaElement>(EDITOR)!;
    const corrected = sample.markerParagraph.replace(`${sample.markerText} `, '');
    act(() => store.getState().setTextDraft('1:0', corrected));
    const actions = layout === 'phone' ? keyBar : host;
    const discard = actions.querySelector<HTMLButtonElement>('[data-testid="cancel-block-1-0"]')!;
    act(() => {
      discard.focus();
      discard.click();
    });
    await act(async () => {
      await new Promise((resolve) => window.requestAnimationFrame(resolve));
    });
    expect(field.value).toBe(sample.markerParagraph);
    expect(document.activeElement).toBe(field);
    expect(field.value.slice(field.selectionStart, field.selectionEnd)).toBe(`${sample.markerText} `);
    expect(field.value.slice(0, field.selectionStart) + field.value.slice(field.selectionEnd)).toBe(corrected);
  });
});
