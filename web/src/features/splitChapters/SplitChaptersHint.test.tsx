// @vitest-environment happy-dom
import { act, type ReactNode } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, onTestFinished, vi } from 'vitest';
import type { StructureDecision, StructureReport } from '@/client/types';
import { LeftPane } from '@/components/LeftPane';
import { InspectorBody } from '@/features/inspector/InspectorBody';
import { ManuscriptTab } from '@/features/ribbon/ManuscriptTab';
import { SplitBooksDialog } from '@/features/splits/SplitBooksDialog';
import { I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { createMockClient, makeEpubReport, makeFile, setInputValue } from '@/state/store/testHarness';
import { StudioStoreContext } from '@/state/studioStore';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const DECISION: StructureDecision = {
  policy: 'auto',
  split_rule: 'epub_toc_chapters',
  heading_counts: [0, 0, 0, 0, 0, 0],
  part_count: 0,
  chapter_count: 1,
  untitled_chapters: 0,
  untitled_parts: 0,
  dropped_empty_subheadings: 0,
  dropped_empty_sections: 0,
  preamble: 'none',
};

/** How the contents list resolved when `joined` untitled spine files had no entry of their own. */
function tocJoining(joined: number): NonNullable<StructureDecision['toc']> {
  return {
    in_text_entries: 0,
    alias_entries: 0,
    dangling_entries: 0,
    nav_lists_skipped: 0,
    non_linear_items: 0,
    entries_over_limit: 0,
    lone_chapter_unwrapped: false,
    joined_spine_files: joined,
  };
}

/** An EPUB whose contents list names one chapter, read as one long chapter. */
function oneLongChapter(joinedSpineFiles = 0): StructureReport {
  const two = makeEpubReport();
  return {
    ...two,
    chapter_count: 1,
    total_nodes: 1,
    single_chapter_split_hint: true,
    structure_decision: { ...DECISION, toc: tocJoining(joinedSpineFiles) },
    volumes: [{ ...two.volumes[0], chapter_count: 1, node_count: 1, last_node: 1, node_ids: [1] }],
    tree: [two.tree[0]],
  };
}

/** Opens `book` and renders `ui`; `next` is what the core reports after the book changes. */
async function mount(book: StructureReport, ui: ReactNode) {
  let current = book;
  const client = createMockClient({
    importManuscript: vi.fn(async () => current),
    inspectStructure: vi.fn(async () => current),
  });
  const { store, dispose } = createStudioStore({
    createClient: async () => client,
    localStorage: null,
    sessionStorage: null,
  });
  const state = store.getState;
  await state().connectClient();
  await state().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));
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
        <StudioStoreContext.Provider value={store}>{ui}</StudioStoreContext.Provider>
      </I18nProvider>,
    ),
  );
  const find = (id: string) => document.querySelector<HTMLElement>(`[data-testid="${id}"]`);
  const click = (id: string) => act(async () => find(id)!.click());
  const becomes = (next: StructureReport) => {
    current = next;
  };
  return { client, state, find, click, becomes };
}

it('the Chapters tab offers Split Chapters under a lone long chapter while the tool is closed, until the book holds two', async () => {
  const { state, find, click, becomes } = await mount(oneLongChapter(), <LeftPane />);
  expect(find('pane-split-chapters-hint')!.textContent).toContain(
    'This book reads as one long chapter. Find where its chapters begin.',
  );
  await click('pane-split-chapters-hint-open');
  expect(state().rightToolPanel).toBe('chapters');
  expect(find('pane-split-chapters-hint')).toBeNull();
  await act(async () => state().closeEditReview('close'));
  expect(find('pane-split-chapters-hint')).not.toBeNull();

  becomes(makeEpubReport());
  await act(async () => {
    await state().splitChaptersAt([{ node_id: 1, block_index: 1, keep_block: false }]);
  });
  expect(state().structure?.chapter_count).toBe(2);
  expect(find('pane-split-chapters-hint')).toBeNull();
});

it('the ribbon dot points to Split Chapters only while the tool is closed', async () => {
  const { state, find, click } = await mount(
    oneLongChapter(),
    <ManuscriptTab dialogController={{ openGroup: vi.fn(), openRename: vi.fn() }} />,
  );
  const button = () => find('ribbon-split-chapters')!;
  expect(find('split-chapters-hint')).not.toBeNull();
  expect(button().getAttribute('data-q-tip') ?? button().title).toBe(
    'This book reads as one long chapter. Find where its chapters begin.',
  );
  await click('ribbon-split-chapters');
  expect(state().rightToolPanel).toBe('chapters');
  expect(button().getAttribute('aria-pressed')).toBe('true');
  expect(find('split-chapters-hint')).toBeNull();
  await click('ribbon-split-chapters');
  expect(state().rightToolPanel).toBeNull();
  expect(find('split-chapters-hint')).not.toBeNull();
});

it.each([
  [0, null],
  [1, '1 untitled source file was joined into the book’s only chapter'],
  [3, '3 untitled source files were joined into the book’s only chapter'],
])('the Inspector counts the untitled files an EPUB joined to its single chapter (%i) and offers Split Chapters', async (joined, line) => {
  const { state, find, click } = await mount(oneLongChapter(joined), <InspectorBody />);
  await act(async () => state().openInspector({ addSections: ['warnings'] }));
  expect(find('inspector-joined-spine-files')?.textContent ?? null).toBe(line);
  await click('inspector-split-chapters-hint-open');
  expect(state().rightToolPanel).toBe('chapters');
});

it.each([
  [1, '1 untitled source file was joined to the chapter before it'],
  [3, '3 untitled source files were joined to the chapters before them'],
])('the Inspector says the untitled files an EPUB joined (%i) went to the chapters before them when it has several', async (joined, line) => {
  const decision = { ...DECISION, chapter_count: 2, toc: tocJoining(joined) };
  const { state, find } = await mount(makeEpubReport({ structure_decision: decision }), <InspectorBody />);
  await act(async () => state().openInspector({ addSections: ['warnings'] }));
  expect(find('inspector-joined-spine-files')?.textContent).toBe(line);
});

it('the Inspector stays quiet about splitting a book that already has its chapters', async () => {
  const { state, find } = await mount(makeEpubReport({ structure_decision: DECISION }), <InspectorBody />);
  await act(async () => state().openInspector({ addSections: ['warnings'] }));
  expect(find('inspector-structure-decision')).not.toBeNull();
  expect(find('inspector-split-chapters-hint')).toBeNull();
  expect(find('inspector-joined-spine-files')).toBeNull();
});

it('Split into Books leads a one-chapter book to Split Chapters through its unsaved-changes guard', async () => {
  const { state, find, click } = await mount(oneLongChapter(), <SplitBooksDialog />);
  await act(async () => state().openSplitEditor());
  expect(find('split-books-split-chapters-hint')).not.toBeNull();
  await act(async () => setInputValue(find('split-subtitle-pattern') as HTMLInputElement, 'Part {n}'));
  await click('split-books-split-chapters-hint-open');
  expect(find('dialog-dirty-discard')).not.toBeNull();
  expect(state().rightToolPanel).toBeNull();
  await click('dialog-dirty-discard');
  expect(find('split-books-dialog')).toBeNull();
  expect(state().rightToolPanel).toBe('chapters');
});

it('Split into Books says nothing about Split Chapters on a book that has its chapters', async () => {
  const { state, find } = await mount(makeEpubReport(), <SplitBooksDialog />);
  await act(async () => state().openSplitEditor());
  expect(find('split-books-dialog')).not.toBeNull();
  expect(find('split-books-split-chapters-hint')).toBeNull();
});
