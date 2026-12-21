// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, onTestFinished, vi } from 'vitest';
import type { ChapterView, ReadableBlock } from '@/client/types';
import { I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { TEST_CONTRACT_BOUNDS } from '@/state/store/testFixtures';
import { createMockClient, makeEpubReport, makeFile } from '@/state/store/testHarness';
import { StudioStoreContext } from '@/state/studioStore';
import { TextEditView } from './TextEditView';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const PROSE = 'It was a long night, and the rain kept on. '.repeat(20);

/** One chapter whose blocks carry the core's split facts, read at state version 7. */
function splitChapter(): ChapterView {
  const blocks: ReadableBlock[] = [
    { index: 0, kind: 'paragraph', text: 'Chapter One', can_split_chapter: true, split_retitles_chapter: true },
    { index: 1, kind: 'paragraph', text: 'Chapter Two', can_split_chapter: true, split_can_keep_block: true },
    { index: 2, kind: 'paragraph', text: PROSE, can_split_chapter: false, split_can_keep_block: true },
    { index: 3, kind: 'heading', heading_level: 2, text: 'Three', can_split_chapter: true, split_can_keep_block: true },
    { index: 4, kind: 'scene_break', text: '', can_split_chapter: true, split_can_keep_block: true },
    {
      index: 5,
      kind: 'heading',
      heading_level: 2,
      text: PROSE,
      can_split_chapter: false,
      split_chapter_unavailable_reason: 'title_too_long',
      split_can_keep_block: true,
    },
    {
      index: 6,
      kind: 'paragraph',
      text: 'The end.',
      can_split_chapter: false,
      split_chapter_unavailable_reason: 'empty_chapter',
      split_can_keep_block: true,
    },
  ];
  return {
    node_id: 1,
    title: 'Book',
    kind: 'chapter',
    word_count: 300,
    total_blocks: blocks.length,
    blocks,
    state_version: 7,
  };
}

async function mount(chapter: ChapterView = splitChapter()) {
  const report = makeEpubReport({
    bounds: {
      ...TEST_CONTRACT_BOUNDS,
      chapter_split: { ...TEST_CONTRACT_BOUNDS.chapter_split, max_title_chars: 1200 },
    },
  });
  const client = createMockClient({
    importManuscript: vi.fn(async () => report),
    inspectStructure: vi.fn(async () => report),
    readChapter: vi.fn(async () => chapter),
  });
  const { store, dispose } = createStudioStore({
    createClient: async () => client,
    localStorage: null,
    sessionStorage: null,
  });
  const state = store.getState;
  await state().connectClient();
  await state().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));
  await state().selectNode(1, true);
  const host = document.body.appendChild(document.createElement('div'));
  const root = createRoot(host);
  onTestFinished(() => {
    act(() => root.unmount());
    dispose();
    host.remove();
  });
  await act(async () =>
    root.render(
      <I18nProvider initialLocale="en">
        <StudioStoreContext.Provider value={store}>
          <TextEditView />
        </StudioStoreContext.Provider>
      </I18nProvider>,
    ),
  );
  const find = (id: string) => document.querySelector<HTMLElement>(`[data-testid="${id}"]`);
  const click = (id: string) => act(async () => find(id)!.click());
  const isDisabled = (el: HTMLElement) =>
    el.hasAttribute('disabled') || el.getAttribute('aria-disabled') === 'true';
  const splits = () => vi.mocked(client.splitAt).mock.calls.map(([points, version]) => ({ points, version }));
  return { client, state, find, click, isDisabled, splits };
}

it('a paragraph past the opening asks how it opens the chapter, and each choice sends its keep_block', async () => {
  const { find, click, splits, isDisabled } = await mount();
  expect(find('block-actions-1-1')!.getAttribute('aria-haspopup')).toBe('menu');
  expect(find('split-chapter-title-1-1')).toBeNull();
  await click('block-actions-1-1');
  expect(isDisabled(find('split-chapter-title-1-1')!)).toBe(false);
  // Escape closes the menu with nothing split and gives focus back to the trigger.
  await act(async () => {
    (document.activeElement ?? document.body).dispatchEvent(
      new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }),
    );
  });
  expect(find('split-chapter-title-1-1')).toBeNull();
  expect(document.activeElement).toBe(find('block-actions-1-1'));
  await click('block-actions-1-1');
  await click('split-chapter-title-1-1');
  await click('block-actions-1-1');
  await click('split-chapter-untitled-1-1');
  expect(splits()).toEqual([
    { points: [{ node_id: 1, block_index: 1, keep_block: false }], version: undefined },
    { points: [{ node_id: 1, block_index: 1, keep_block: true }], version: undefined },
  ]);
});

it('offers untitled text without inventing a reason when the core omits the title action', async () => {
  const { find, click, splits, isDisabled } = await mount();
  await click('block-actions-1-2');
  expect(find('split-chapter-title-1-2')).toBeNull();
  await click('split-chapter-untitled-1-2');
  expect(splits()).toEqual([
    { points: [{ node_id: 1, block_index: 2, keep_block: true }], version: undefined },
  ]);

  // At the end of the chapter a title would leave the new chapter empty; the line can still open it.
  await click('block-actions-1-6');
  expect(find('split-chapter-title-1-6')!.textContent).toContain('Would leave an empty chapter');
  expect(isDisabled(find('split-chapter-untitled-1-6')!)).toBe(false);
});

it('a paragraph offers the title or untitled choice only where the core says it can stay as untitled text', async () => {
  const chapter = splitChapter();
  chapter.blocks = [{ index: 0, kind: 'paragraph', text: 'No split facts' }];
  const { find, click } = await mount(chapter);
  await click('block-actions-1-0');
  expect(find('split-chapter-title-1-0')).toBeNull();
  expect(find('split-chapter-untitled-1-0')).toBeNull();
  expect(find('delete-block-1-0')).not.toBeNull();
});

it('offers only the matching action for a rename, heading or scene break', async () => {
  const { find, click, splits, isDisabled } = await mount();
  for (const [index, label] of [
    [0, 'Rename chapter from this line'],
    [3, 'Start a new chapter at this heading'],
    [4, 'Start an untitled chapter here and remove the scene break'],
  ] as const) {
    await click(`block-actions-1-${index}`);
    expect(find(`split-chapter-title-1-${index}`)!.textContent).toBe(label);
    expect(find(`split-chapter-untitled-1-${index}`)).toBeNull();
    await click(`split-chapter-title-1-${index}`);
  }
  expect(splits().map(({ points }) => points)).toEqual([0, 3, 4].map((block_index) =>
    [{ node_id: 1, block_index, keep_block: false }]));
  await click('block-actions-1-5');
  const tooLong = find('split-chapter-title-1-5')!;
  expect(isDisabled(tooLong)).toBe(true);
  expect(tooLong.textContent).toContain('Too long for a chapter title: the limit is 1,200 characters');
});

it.each([0, 1, 3, 4])('holds every split on block %i while a text draft is open', async (index) => {
  const { find, state, click, isDisabled } = await mount();
  await act(async () => state().setTextDraft('1:6', 'The end, rewritten.'));
  await click(`block-actions-1-${index}`);
  for (const choice of index === 1 ? ['title', 'untitled'] : ['title']) {
    const action = find(`split-chapter-${choice}-1-${index}`)!;
    expect(isDisabled(action)).toBe(true);
    expect(action.textContent).toContain('Apply or discard text drafts before changing chapter boundaries');
  }
});

it('starts selection on the requested block and reserves the pill for deletion', async () => {
  const { find, click, state } = await mount();
  await click('block-actions-1-1');
  await click('select-blocks-1-1');
  expect(state().textSelection).toEqual({ nodeId: 1, indices: [1] });
  expect(find('btn-delete-selected-blocks')!.textContent).toBe('Delete (1)');
  expect(find('btn-split-selected-blocks')).toBeNull();
  await click('btn-clear-selected-blocks');
  expect(state().textSelection).toBeNull();
});

it('Escape in the split menu closes only the menu, never the block being edited', async () => {
  const { find, click } = await mount();
  await click('edit-block-1-1');
  await click('block-actions-1-1');
  expect(find('split-chapter-untitled-1-1')).not.toBeNull();
  await act(async () => {
    document.activeElement!.dispatchEvent(
      new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }),
    );
  });
  expect(find('split-chapter-untitled-1-1')).toBeNull();
  expect(find('block-editor-1-1')).not.toBeNull();
});
