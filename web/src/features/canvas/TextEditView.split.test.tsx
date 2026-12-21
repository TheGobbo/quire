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

/** Mounts the Text view on `chapter`, with Split Chapters open unless `splitTool` is false. */
async function mount(chapter: ChapterView = splitChapter(), { splitTool = true } = {}) {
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
  if (splitTool) state().setRightToolPanel('chapters');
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
  expect(find('split-chapter-1-1')!.getAttribute('aria-haspopup')).toBe('menu');
  expect(find('split-chapter-title-1-1')).toBeNull();
  await click('split-chapter-1-1');
  expect(isDisabled(find('split-chapter-title-1-1')!)).toBe(false);
  // Escape closes the menu with nothing split and gives focus back to the Scissors.
  await act(async () => {
    (document.activeElement ?? document.body).dispatchEvent(
      new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }),
    );
  });
  expect(find('split-chapter-title-1-1')).toBeNull();
  expect(document.activeElement).toBe(find('split-chapter-1-1'));
  await click('split-chapter-1-1');
  await click('split-chapter-title-1-1');
  await click('split-chapter-1-1');
  await click('split-chapter-untitled-1-1');
  expect(splits()).toEqual([
    { points: [{ node_id: 1, block_index: 1, keep_block: false }], version: undefined },
    { points: [{ node_id: 1, block_index: 1, keep_block: true }], version: undefined },
  ]);
});

it('a paragraph that cannot be a title still starts an untitled chapter, and the menu says why with the core limit', async () => {
  const { find, click, splits, isDisabled } = await mount();
  await click('split-chapter-1-2');
  const title = find('split-chapter-title-1-2')!;
  expect(isDisabled(title)).toBe(true);
  expect(title.textContent).toContain('Too long for a chapter title: the limit is 1,200 characters');
  await click('split-chapter-title-1-2');
  await click('split-chapter-untitled-1-2');
  expect(splits()).toEqual([
    { points: [{ node_id: 1, block_index: 2, keep_block: true }], version: undefined },
  ]);

  // At the end of the chapter a title would leave the new chapter empty; the line can still open it.
  await click('split-chapter-1-6');
  expect(find('split-chapter-title-1-6')!.textContent).toContain('Would leave an empty chapter');
  expect(isDisabled(find('split-chapter-untitled-1-6')!)).toBe(false);
});

it('a paragraph offers the title or untitled choice only where the core says it can stay as untitled text', async () => {
  // A chapter with sections inside cannot be split at any block: the core reports no split facts,
  // so no block draws a Scissors, past the opening or not.
  const chapter = splitChapter();
  chapter.blocks = chapter.blocks.map(
    ({
      can_split_chapter: _split,
      split_chapter_unavailable_reason: _reason,
      split_retitles_chapter: _retitles,
      split_can_keep_block: _keeps,
      ...block
    }) => block,
  );
  const { find } = await mount(chapter);
  for (const block of chapter.blocks) {
    expect(find(`block-card-1-${block.index}`), `block ${block.index}`).not.toBeNull();
    expect(find(`split-chapter-1-${block.index}`), `block ${block.index}`).toBeNull();
  }
});

it('outside Split Chapters no block draws a Scissors, and opening the tool draws them', async () => {
  const { find, state } = await mount(splitChapter(), { splitTool: false });
  const indices = splitChapter().blocks.map((block) => block.index);
  const withScissors = () => indices.filter((index) => find(`split-chapter-1-${index}`) !== null);
  for (const index of indices) expect(find(`delete-block-1-${index}`), `block ${index}`).not.toBeNull();
  expect(withScissors()).toEqual([]);
  await act(async () => state().setRightToolPanel('chapters'));
  expect(withScissors()).toEqual(indices);
  for (const panel of ['find', 'smart'] as const) {
    await act(async () => state().setRightToolPanel(panel));
    expect(withScissors(), panel).toEqual([]);
  }
});

it('the opening block renames its chapter in place instead of adding one', async () => {
  const { find, click, splits } = await mount();
  const rename = find('split-chapter-1-0')!;
  expect(rename.getAttribute('aria-haspopup')).toBeNull();
  expect(rename.getAttribute('aria-label')).toBe('Rename the chapter from block 1');
  expect(rename.getAttribute('data-q-tip')).toBe('Rename this chapter to this line. No chapter is added.');
  await click('split-chapter-1-0');
  expect(splits()).toEqual([
    { points: [{ node_id: 1, block_index: 0, keep_block: false }], version: undefined },
  ]);
});

it('headings and scene breaks split at once; a heading the core refuses shows its reason and limit', async () => {
  const { find, click, splits, isDisabled } = await mount();
  expect(find('split-chapter-1-4')!.getAttribute('data-q-tip')).toBe(
    'Start an untitled chapter here and remove the scene break',
  );
  await click('split-chapter-1-3');
  await click('split-chapter-1-4');
  expect(splits().map(({ points }) => points)).toEqual([
    [{ node_id: 1, block_index: 3, keep_block: false }],
    [{ node_id: 1, block_index: 4, keep_block: false }],
  ]);
  const tooLong = find('split-chapter-1-5')!;
  expect(isDisabled(tooLong)).toBe(true);
  expect(tooLong.getAttribute('data-q-tip')).toBe('Too long for a chapter title: the limit is 1,200 characters');
});

it('every spot split waits while a text draft is open', async () => {
  const { find, state } = await mount();
  await act(async () => state().setTextDraft('1:6', 'The end, rewritten.'));
  for (const index of [0, 1, 3, 4]) {
    const scissors = find(`split-chapter-1-${index}`)!;
    expect(scissors.getAttribute('aria-disabled')).toBe('true');
    expect(scissors.getAttribute('data-q-tip')).toBe(
      'Apply or discard text drafts before changing chapter boundaries',
    );
  }
});

it('splits every selected title point in one call at the version the rows were read at, skipping the rest', async () => {
  const { find, click, splits, state } = await mount();
  expect(find('btn-split-selected-blocks')).toBeNull();
  await act(async () => state().setTextSelection({ nodeId: 1, indices: [2, 6] }));
  // Nothing selected can open a chapter with its line as title.
  expect(find('btn-split-selected-blocks')).toBeNull();
  await act(async () => state().setTextSelection({ nodeId: 1, indices: [4, 1, 2] }));
  const action = find('btn-split-selected-blocks')!;
  expect(action.textContent).toBe('Split Chapters Here (2)');
  expect(action.getAttribute('data-q-tip')).toBe('Skips 1 selected block that cannot start a chapter');
  await click('btn-split-selected-blocks');
  expect(splits()).toEqual([
    {
      points: [
        { node_id: 1, block_index: 1, keep_block: false },
        { node_id: 1, block_index: 4, keep_block: false },
      ],
      version: 7,
    },
  ]);
  // The split moved the blocks the selection pointed at.
  expect(state().textSelection).toBeNull();
  expect(find('btn-split-selected-blocks')).toBeNull();
});

it('Escape in the split menu closes only the menu, never the block being edited', async () => {
  const { find, click } = await mount();
  await click('edit-block-1-1');
  await click('split-chapter-1-1');
  expect(find('split-chapter-untitled-1-1')).not.toBeNull();
  await act(async () => {
    document.activeElement!.dispatchEvent(
      new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }),
    );
  });
  expect(find('split-chapter-untitled-1-1')).toBeNull();
  expect(find('block-editor-1-1')).not.toBeNull();
});
