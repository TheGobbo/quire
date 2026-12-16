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
import { useParagraphPractice } from './useParagraphPractice';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

function Lesson({ active }: { active: boolean }) {
  const manifest = useStudioSelector((s) => sampleFor(s.activeChapter));
  const practice = useParagraphPractice(active, manifest);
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
  return { host, render, store, chapter };
}

describe('tutorial paragraph editor', () => {
  it('guides an earlier edition by the actual planted phrase without rewriting the saved paragraph', () => {
    const { host, render, store, chapter } = mountLesson();
    const original = sample.markerParagraph.replace(sample.markerText, 'REMOVE ME');
    chapter.blocks[0].text = original;
    const other = { ...chapter, blocks: [{ ...chapter.blocks[0], text: 'REMOVE ME in a different sentence' }] };
    expect(sampleFor(other)).toBe(sample);
    render(true);
    const field = host.querySelector('textarea')!;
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
    expect(host.querySelector('textarea')).toBeNull();
    render(true);
    expect(host.querySelectorAll('textarea')).toHaveLength(1);
    const field = host.querySelector('textarea')!;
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
    expect(host.querySelector('textarea')).toBeNull();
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
    const field = host.querySelector('textarea')!;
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
