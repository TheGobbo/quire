// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, onTestFinished, vi } from 'vitest';
import type { ChapterNeighbor, ChapterView, NodeSummary } from '@/client/types';
import { I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { createMockClient, makeEpubReport, makeFile } from '@/state/store/testHarness';
import { StudioStoreContext } from '@/state/studioStore';
import { TextEditView } from './TextEditView';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const leaf = (id: number, title: string, canMerge: boolean): NodeSummary => ({
  id,
  kind: 'chapter',
  title,
  word_count: 600,
  block_count: 2,
  can_merge_with_previous: canMerge,
  children: [],
});

/** Opening, then Part Two holding Middle and Close: the seam into Middle crosses a part. */
const TREE: NodeSummary[] = [
  leaf(1, 'Opening', false),
  {
    id: 10,
    kind: 'part',
    title: 'Part Two',
    word_count: 1200,
    block_count: 0,
    can_merge_with_previous: false,
    children: [leaf(2, 'Middle', false), leaf(3, 'Close', true)],
  },
];

const neighbor = (node: NodeSummary, extra: Partial<ChapterNeighbor>): ChapterNeighbor => ({
  node_id: node.id,
  title: node.title,
  seam_kind: 'chapter',
  ...extra,
});

/** The chapter views the core reads, each with the neighbors manuscript order gives it. */
function chapter(nodeId: number): ChapterView {
  const [opening, part] = TREE;
  const [middle, close] = part.children;
  const neighbors: Record<number, Pick<ChapterView, 'prev_neighbor' | 'next_neighbor'>> = {
    1: { prev_neighbor: null, next_neighbor: neighbor(middle, { seam_kind: 'part', excerpt: 'It was morning…' }) },
    2: {
      prev_neighbor: neighbor(opening, { seam_kind: 'part', excerpt: '…and the rain kept on.', can_merge_up: false }),
      next_neighbor: neighbor(close, { excerpt: 'At last the door…' }),
    },
    3: { prev_neighbor: neighbor(middle, { excerpt: '…she said.', can_merge_up: true }), next_neighbor: null },
  };
  const title = nodeId === 1 ? opening.title : nodeId === 2 ? middle.title : close.title;
  return {
    node_id: nodeId,
    title,
    kind: 'chapter',
    word_count: 600,
    total_blocks: 2,
    blocks: [
      { index: 0, kind: 'paragraph', text: 'First paragraph.' },
      { index: 1, kind: 'paragraph', text: 'Second paragraph.' },
    ],
    ...neighbors[nodeId],
  };
}

async function mount(nodeId: number) {
  const report = makeEpubReport({
    tree: TREE,
    volumes: [{ ...makeEpubReport().volumes[0], node_ids: [1, 2, 3], last_node: 3 }],
  });
  const client = createMockClient({
    importManuscript: vi.fn(async () => report),
    inspectStructure: vi.fn(async () => report),
    readChapter: vi.fn(async (id: number) => chapter(id)),
    updateNode: vi.fn(async () => undefined),
    mergeLiteraryWithPrevious: vi.fn(async (id: number) => ({ merged_node_id: id, target_node_id: id - 1 })),
  });
  const { store, dispose } = createStudioStore({
    createClient: async () => client,
    localStorage: null,
    sessionStorage: null,
  });
  const state = store.getState;
  await state().connectClient();
  await state().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));
  await state().selectNode(nodeId, true);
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
  const find = <T extends HTMLElement = HTMLElement>(id: string) =>
    document.querySelector<T>(`[data-testid="${id}"]`);
  const click = (id: string) => act(async () => find(id)!.click());
  const isDisabled = (el: HTMLElement) =>
    el.hasAttribute('disabled') || el.getAttribute('aria-disabled') === 'true';
  const select = (id: number) => act(async () => state().selectNode(id, true));
  return { client, state, find, click, isDisabled, select };
}

function type(input: HTMLInputElement, value: string) {
  Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(input, value);
  input.dispatchEvent(new Event('input', { bubbles: true }));
}

const press = (el: HTMLElement, key: string) =>
  act(async () => {
    el.dispatchEvent(new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true }));
  });

it('offers to retry the selected chapter when neither Spread nor Text could read it', async () => {
  const { client, state, find, click } = await mount(1);
  const error = new Error('Chapter unavailable');
  vi.mocked(client.readChapter).mockRejectedValueOnce(error).mockRejectedValueOnce(error);
  await act(async () => {
    state().switchCanvasView('spread');
    await state().selectNode(2);
    state().switchCanvasView('edit');
  });
  expect(state().activeChapter).toBeNull();
  expect(state().lastError).toBe(error.message);
  expect(find('retry-open-chapter')).not.toBeNull();
  await click('retry-open-chapter');
  expect(state().activeChapter?.node_id).toBe(2);
  expect(find('title-slip')!.textContent).toContain('Middle');
  expect(find('retry-open-chapter')).toBeNull();
});

it('the top seam names the chapter before, its fringe opens that chapter, and Merge Up follows the core rule', async () => {
  const { find, click, isDisabled, select, state, client } = await mount(2);
  expect(find('seam-top')!.getAttribute('data-seam-kind')).toBe('part');
  expect(find('seam-top')!.textContent).toContain('After “Opening”');
  expect(find('seam-top')!.textContent).toContain('Section boundary');
  // The core says Middle cannot merge onto Opening across the part, so no Merge Up is offered.
  expect(find('seam-merge-up')).toBeNull();

  await click('seam-top-fringe');
  expect(state().selectedNodeId).toBe(1);
  expect(state().activeChapter?.node_id).toBe(1);
  // The first chapter has nothing before it.
  expect(find('seam-top')).toBeNull();

  await select(3);
  expect(find('seam-top')!.getAttribute('data-seam-kind')).toBe('chapter');
  const merge = find('seam-merge-up')!;
  expect(isDisabled(merge)).toBe(false);
  expect(merge.getAttribute('data-q-tip')).toBe('Append the selected chapter to the chapter before it');

  // A waiting text draft holds every chapter-boundary change until it is applied or discarded.
  await act(async () => state().setTextDraft('3:0', 'Changed paragraph.'));
  expect(isDisabled(find('seam-merge-up')!)).toBe(true);
  expect(find('seam-merge-up')!.getAttribute('data-q-tip')).toBe(
    'Apply or discard text drafts before changing chapter boundaries',
  );
  await click('seam-merge-up');
  expect(client.mergeLiteraryWithPrevious).not.toHaveBeenCalled();

  await act(async () => state().setTextDraft('3:0', null));
  await click('seam-merge-up');
  expect(client.mergeLiteraryWithPrevious).toHaveBeenCalledTimes(1);
  expect(client.mergeLiteraryWithPrevious).toHaveBeenCalledWith(3);
});

it('the bottom seam opens the next chapter, from its Open button or from the next chapter’s first words', async () => {
  const { find, click, select, state } = await mount(2);
  expect(find('seam-bottom')!.getAttribute('data-seam-kind')).toBe('chapter');
  expect(find('seam-bottom')!.textContent).toContain('Next: “Close”');
  expect(find('seam-bottom-fringe')!.textContent).toBe('At last the door…');
  await click('seam-open-next');
  expect(state().selectedNodeId).toBe(3);
  // The last chapter has nothing after it.
  expect(find('seam-bottom')).toBeNull();

  await select(1);
  expect(find('seam-bottom')!.getAttribute('data-seam-kind')).toBe('part');
  await click('seam-bottom-fringe');
  expect(state().selectedNodeId).toBe(2);
});

it('the title slip renames on Enter only when the title changed, and Escape cancels without reaching the page', async () => {
  const { find, click, client } = await mount(2);
  const input = () => find<HTMLInputElement>('slip-title-input');
  expect(find('title-slip')!.textContent).toContain('Middle');
  expect(input()).toBeNull();

  // Escape closes the field unsent and stops there.
  const pageEscape = vi.fn();
  window.addEventListener('keydown', pageEscape);
  onTestFinished(() => window.removeEventListener('keydown', pageEscape));
  await click('slip-title');
  expect(input()!.value).toBe('Middle');
  await act(async () => type(input()!, 'Discarded'));
  await press(input()!, 'Escape');
  expect(input()).toBeNull();
  expect(pageEscape).not.toHaveBeenCalled();

  // An unchanged or blank title closes the field without a write.
  await click('slip-title');
  await press(input()!, 'Enter');
  expect(input()).toBeNull();
  await click('slip-title');
  await act(async () => type(input()!, '   '));
  await press(input()!, 'Enter');
  expect(input()).toBeNull();
  expect(client.updateNode).not.toHaveBeenCalled();

  // A refused write keeps the field open with the typed title.
  vi.mocked(client.updateNode).mockRejectedValueOnce(new Error('refused'));
  await click('slip-title');
  await act(async () => type(input()!, 'Middle Ground'));
  await press(input()!, 'Enter');
  expect(input()!.value).toBe('Middle Ground');

  await press(input()!, 'Enter');
  expect(client.updateNode).toHaveBeenLastCalledWith(2, 'Middle Ground', undefined, undefined);
  expect(client.updateNode).toHaveBeenCalledTimes(2);
  expect(input()).toBeNull();
  expect(find('slip-title')).not.toBeNull();
});

it('a selected part shows its divider slip above its first chapter, with the actions for the part', async () => {
  const { find, click, select, state } = await mount(2);
  expect(find('divider-slip')).toBeNull();

  await select(10);
  const slip = find('divider-slip')!;
  expect(slip.textContent).toContain('Part Two');
  expect(slip.textContent).toContain('Prints as a divider page.');
  expect(state().activeChapter?.node_id).toBe(2);

  await click('divider-slip-design');
  expect(state().activeModal).toEqual({
    kind: 'pageDesign',
    target: { kind: 'divider_page', nodeId: 10, title: 'Part Two' },
  });
  await act(async () => state().setPageDesignTarget(null));
  await click('divider-slip-edit');
  expect(state().activeModal).toEqual({ kind: 'renameNode', nodeId: 10 });
});
