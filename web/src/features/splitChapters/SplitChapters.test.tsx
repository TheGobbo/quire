// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, onTestFinished, vi } from 'vitest';
import { type ChapterBreakCandidate, type FindChapterBreaksArgs, QuireError, type SplitPoint } from '@/client/types';
import { TextEditView } from '@/features/canvas/TextEditView';
import { I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import {
  createMockClient,
  makeChapterBreak,
  makeChapterBreakReport,
  makeFile,
  makeSplitPlan,
  setInputValue,
} from '@/state/store/testHarness';
import { StudioStoreContext } from '@/state/studioStore';
import { ProofingDialog } from '@/features/editReview/ProofingDialog';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const BREAKS = [makeChapterBreak(1, 0), makeChapterBreak(1, 1), makeChapterBreak(1, 9)];

async function mount(candidates: ChapterBreakCandidate[] = BREAKS) {
  const client = createMockClient({
    findChapterBreaks: vi.fn(async (args: FindChapterBreaksArgs) =>
      makeChapterBreakReport(args.rule === 'numeral' ? [makeChapterBreak(1, 5)] : candidates),
    ),
    splitAt: vi.fn(async (points: SplitPoint[]) => makeSplitPlan(points)),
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
    vi.useRealTimers();
  });
  await act(async () => state().openSplitChapters());
  const render = () =>
    root.render(
      <I18nProvider initialLocale="en">
        <StudioStoreContext.Provider value={store}>
          <ProofingDialog onClose={vi.fn()} />
          <TextEditView />
        </StudioStoreContext.Provider>
      </I18nProvider>,
    );
  await act(async () => render());
  const showRules = (on: boolean) => act(async () => {
    const button = find('btn-edit-open-rules')!;
    if (button.getAttribute('aria-expanded') !== String(on)) button.click();
  });
  const find = <T extends HTMLElement = HTMLElement>(id: string) =>
    document.querySelector<T>(`[data-testid="${id}"]`);
  const click = (id: string, shiftKey = false) => act(async () => {
    if (shiftKey) find(id)!.dispatchEvent(new MouseEvent('click', { bubbles: true, shiftKey }));
    else find(id)!.click();
  });
  const footer = () => find<HTMLButtonElement>('btn-split-chapters-apply')!;
  const isDisabled = (el: HTMLElement) => el.hasAttribute('disabled') || el.getAttribute('aria-disabled') === 'true';
  return { client, store, state, host: document.body, find, click, footer, isDisabled, showRules };
}

it('switching the rule rescans the book and lists what the new rule finds', async () => {
  const { client, find, showRules } = await mount();
  await showRules(true);
  expect(find('split-candidate-1-9')).not.toBeNull();
  const select = find('split-rule-kind')!;
  await act(async () => {
    const wheel = new WheelEvent('wheel', { deltaY: 120, bubbles: true, cancelable: true });
    Object.defineProperty(wheel, 'ctrlKey', { value: true });
    select.dispatchEvent(wheel);
  });
  expect(vi.mocked(client.findChapterBreaks).mock.calls.at(-1)?.[0].rule).toBe('numeral');
  expect(find('split-candidate-1-9')).toBeNull();
  expect(find('split-candidate-1-5')).not.toBeNull();
});

it('keeps the pattern reason in the visible pane when compact Rules starts folded', async () => {
  const media = window.matchMedia.bind(window);
  const compact = vi.spyOn(window, 'matchMedia').mockImplementation((query) =>
    media(query === '(max-width: 760px)' ? '(min-width: 1px)' : query),
  );
  onTestFinished(() => compact.mockRestore());
  const { client, state, find, click, showRules } = await mount();
  vi.mocked(client.findChapterBreaks).mockRejectedValueOnce(new QuireError('Invalid pattern', 'invalid_input', {
    reason: 'invalid_pattern', causes: ['unclosed group'],
  }));
  await act(async () => state().setSplitRule({ regex: { pattern: '(Chapter' } }));
  const reason = 'This pattern is not a valid regular expression (unclosed group).';
  expect(find('btn-edit-open-rules')!.getAttribute('aria-expanded')).toBe('false');
  expect(find('split-scan-error')!.textContent).toBe(reason);
  await click('proofing-preview');
  expect(find('split-chapters-panel')!.querySelector('[data-agent-watch]')!.textContent).toContain(reason);
  await click('proofing-hits');
  await showRules(true);
  expect(find('split-pattern-note')!.textContent).toBe(reason);
  expect(find('split-scan-error')!.textContent).toBe('Pattern error');
  await showRules(false);
  expect(find('split-scan-error')!.textContent).toBe(reason);
});

it('a failed scan leaves a valid expression unmarked and explains the failure in the list', async () => {
  const { client, state, find, showRules } = await mount();
  await showRules(true);
  vi.mocked(client.findChapterBreaks).mockRejectedValueOnce(new Error('Scan failed'));
  await act(async () => state().setSplitRule({ regex: { pattern: '^Chapter' } }));
  expect(find('split-scan-error')!.textContent).toContain('Scan failed');
  expect(find('split-rule-pattern')!.hasAttribute('aria-invalid')).toBe(false);
  expect(find('split-pattern-note')!.hasAttribute('data-fault')).toBe(false);
});

it('unchecking a break replans the split, and the footer names the chapters the dry run leaves', async () => {
  const { click, footer, client, isDisabled } = await mount();
  expect(footer().textContent).toBe('Split into 3 chapters');
  await click('split-check-1-9');
  expect(vi.mocked(client.splitAt).mock.calls.at(-1)?.[0].map((p) => p.block_index)).toEqual([0, 1]);
  expect(footer().textContent).toBe('Split into 2 chapters');
  await click('split-check-1-1');
  expect(footer().textContent).toBe('Rename opening chapter');
  expect(isDisabled(footer())).toBe(false);
  await click('split-check-1-0');
  expect(footer().textContent).toBe('Split');
  expect(isDisabled(footer())).toBe(true);
});

it('presents a lone break once and keeps both planned chapter lengths visible', async () => {
  const { find, click } = await mount([makeChapterBreak(1, 4)]);
  const items = () => find('split-review-tree')!.querySelectorAll('[role="treeitem"]');
  expect(items()).toHaveLength(1);
  expect(items()[0].getAttribute('aria-level')).toBe('1');
  expect(items()[0].textContent).toContain('40 words');
  expect(find('split-totals')!.textContent).toContain('Before the first break: 50 words');
  expect(find('proof-position')).toBeNull();
  await click('split-check-1-4');
  expect(items()).toHaveLength(1);
  expect(find('split-totals')!.textContent).not.toContain('50 words');
});

it('shows each chapter the plan leaves: what stays before the first break and the words of each cut', async () => {
  const { find } = await mount([makeChapterBreak(1, 4), makeChapterBreak(1, 9)]);
  expect(find('split-opening-1')!.textContent).toBe('Before the first break:Chapter 050 words');
  expect(find('split-candidate-1-4')!.textContent).toContain('40 words');
  expect(find('split-candidate-1-9')!.textContent).toContain('90 words');
});

it('a checked break on the opening block stands for the renamed chapter, so no opening row repeats it', async () => {
  const { find, click } = await mount();
  expect(find('split-opening-1')).toBeNull();
  // Its own row names the title the chapter takes and the words it keeps.
  expect(find('split-candidate-1-0')!.textContent).toMatch(/Chapter 0Renames chapter\d+ words/);
  await click('split-check-1-0');
  expect(find('split-opening-1')!.textContent).toMatch(/^Before the first break:Chapter 0\d+ words$/);
  await click('split-check-1-1');
  await click('split-check-1-9');
  expect(find('split-opening-1')!.textContent).toBe('No break checked: the chapter stays whole.');
});

it('disables a break the core refuses and says why', async () => {
  const { find } = await mount([...BREAKS, makeChapterBreak(1, 12, { unavailable: 'empty_chapter' })]);
  const check = find('split-check-1-12')!;
  expect(check.hasAttribute('disabled') || check.getAttribute('aria-disabled') === 'true').toBe(true);
  expect(check.closest('label')!.getAttribute('data-q-tip')).toBe('Would leave an empty chapter');
  expect(find('split-candidate-1-12')!.textContent).toContain('Would leave an empty chapter');
});

it('draws a non-destructive break above each candidate block of the open chapter, accented while checked', async () => {
  const { find, click, state } = await mount([makeChapterBreak(1, 1)]);
  const divider = () => find('chapter-break-1-1');
  expect(divider()!.getAttribute('data-checked')).toBe('true');
  expect(divider()!.textContent).toBe('New chapter·Chapter 1');
  await click('split-check-1-1');
  expect(divider()!.getAttribute('data-checked')).toBe('false');
  expect(find('block-card-1-1')).not.toBeNull();
  await act(async () => state().setProofingTool(null));
  expect(divider()).toBeNull();
});

it('holds the split while a text draft is open', async () => {
  const { find, footer, state, isDisabled } = await mount();
  expect(isDisabled(footer())).toBe(false);
  await act(async () => state().setTextDraft('1:0', 'Unsaved edit'));
  expect(isDisabled(footer())).toBe(true);
  expect(find('edit-panel-drafts-note')).not.toBeNull();
});

it('rescans a typed prefix after a pause and keeps its trailing space', async () => {
  const { client, find, state, showRules } = await mount();
  await showRules(true);
  await act(async () => state().setSplitRule({ starts_with: { prefix: '', case_sensitive: false } }));
  vi.mocked(client.findChapterBreaks).mockClear();
  vi.useFakeTimers();
  const input = find<HTMLInputElement>('split-rule-prefix')!;
  await act(async () => setInputValue(input, 'Episode '));
  expect(client.findChapterBreaks).not.toHaveBeenCalled();
  await act(async () => {
    await vi.advanceTimersByTimeAsync(300);
  });
  expect(vi.mocked(client.findChapterBreaks).mock.calls.at(-1)?.[0].rule).toEqual({
    starts_with: { prefix: 'Episode ', case_sensitive: false },
  });
});

it('keeps a prefix typed inside the pause when the rules pane closes', async () => {
  const { find, state, showRules } = await mount();
  await showRules(true);
  await act(async () => state().setSplitRule({ starts_with: { prefix: '', case_sensitive: false } }));
  vi.useFakeTimers();
  await act(async () => setInputValue(find<HTMLInputElement>('split-rule-prefix')!, 'Episode '));
  await showRules(false);
  expect(state().splitTool.rule).toEqual({ starts_with: { prefix: 'Episode ', case_sensitive: false } });
});

it('never writes a draft typed in one book into the next book opened', async () => {
  const { find, state, showRules } = await mount();
  await showRules(true);
  await act(async () => state().setSplitRule({ regex: { pattern: '', case_sensitive: false } }));
  vi.useFakeTimers();
  await act(async () => setInputValue(find<HTMLInputElement>('split-rule-pattern')!, '^Part '));
  // The next book resets the rule, which removes the pattern field with its draft.
  await act(async () => state().importManuscript(makeFile('next.epub', [0x50, 0x4b, 0x03, 0x04])));
  expect(find('split-rule-pattern')).toBeNull();
  await act(async () => {
    await vi.advanceTimersByTimeAsync(300);
  });
  expect(state().splitTool.rule).toBe('chapter_label');
});

it('the case switch sends the text typed inside the pause with the new case, in one rule', async () => {
  const { client, find, click, state, showRules } = await mount();
  await showRules(true);
  await act(async () => state().setSplitRule({ starts_with: { prefix: '', case_sensitive: false } }));
  vi.mocked(client.findChapterBreaks).mockClear();
  vi.useFakeTimers();
  await act(async () => setInputValue(find<HTMLInputElement>('split-rule-prefix')!, 'Episode '));
  await click('split-case-sensitive');
  const sent = { starts_with: { prefix: 'Episode ', case_sensitive: true } };
  expect(state().splitTool.rule).toEqual(sent);
  expect(vi.mocked(client.findChapterBreaks).mock.calls.map(([args]) => args.rule)).toEqual([sent]);
  await act(async () => {
    await vi.advanceTimersByTimeAsync(300);
  });
  expect(state().splitTool.rule).toEqual(sent);
  expect(client.findChapterBreaks).toHaveBeenCalledTimes(1);
});

it('offers the length limit only to the rules the core says read block text', async () => {
  const { find, state, store, showRules } = await mount();
  await showRules(true);
  expect(find('split-max-chars')).not.toBeNull();
  await act(async () => state().setSplitRule({ headings: {} }));
  expect(find('split-max-chars')).toBeNull();
  await act(async () => state().setSplitRule({ format: { signal: 'scene_breaks' } }));
  expect(find('split-max-chars')).toBeNull();
  await act(async () => state().setSplitRule({ format: { signal: 'bold' } }));
  expect(find('split-max-chars')).not.toBeNull();
  // The list comes from the contract, not from a copy of the core's rule in the Studio.
  const structure = state().structure!;
  const bounds = { ...structure.bounds, chapter_split: { ...structure.bounds.chapter_split, text_matches: ['headings' as const] } };
  await act(async () => store.setState({ structure: { ...structure, bounds } }));
  expect(find('split-max-chars')).toBeNull();
  await act(async () => state().setSplitRule({ headings: {} }));
  expect(find('split-max-chars')).not.toBeNull();
});

it('mounts only a window of rows for a book with thousands of breaks, and says when the list is cut', async () => {
  const many = Array.from({ length: 3200 }, (_, i) => makeChapterBreak(1, i + 1));
  const { host, find, client } = await mount(many);
  vi.mocked(client.findChapterBreaks).mockResolvedValue({
    ...makeChapterBreakReport(many),
    total_candidates: 7000,
    truncated: true,
  });
  await act(async () => find('btn-split-chapters-rescan')!.click());
  expect(host.querySelectorAll('[data-testid^="split-candidate-"]').length).toBeLessThan(100);
  expect(find('split-truncated-note')!.textContent).toBe('Showing the first 3,200 of 7,000.');
});

it('steps across split hits and leaves unavailable candidates out of checkbox ranges', async () => {
  const { find, state, click } = await mount([
    ...BREAKS.slice(0, 2), makeChapterBreak(1, 5, { unavailable: 'empty_chapter' }), BREAKS[2],
  ]);
  const step = (key: string) => act(() => {
    const button = find('proof-next')!;
    button.focus();
    button.dispatchEvent(new KeyboardEvent('keydown', { key, bubbles: true }));
  });
  step('ArrowRight');
  expect(state().splitTool.activeCandidateKey).toBe('1:1');
  step('ArrowLeft');
  expect(state().splitTool.activeCandidateKey).toBe('1:0');
  await click('split-check-1-0');
  await click('split-check-1-9', true);
  expect(state().splitTool.excludedKeys).toEqual(['1:0', '1:1', '1:9']);
});

it('starts a new range when a collapsed chapter hides candidates between the endpoints', async () => {
  const { click, state } = await mount([...BREAKS, makeChapterBreak(2, 1), makeChapterBreak(3, 1)]);
  await click('split-group-3');
  await click('split-check-3-1');
  await click('split-check-1-0', true);
  expect(state().splitTool.excludedKeys).toEqual(['3:1', '1:0']);
  await click('split-check-1-9', true);
  expect(state().splitTool.excludedKeys).toEqual(['3:1', '1:0', '1:1', '1:9']);
});

it('anchors the next list range at the last candidate toggled on the paper', async () => {
  const { click, state } = await mount();
  await click('split-check-1-9');
  await click('proof-skip');
  await click('split-check-1-9', true);
  expect(state().splitTool.excludedKeys).toEqual([]);
});
