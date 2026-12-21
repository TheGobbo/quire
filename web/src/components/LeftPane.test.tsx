// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, onTestFinished, vi } from 'vitest';
import type { SignaturePlan, StructureReport } from '@/client/types';
import { I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { BASE_SIGNATURE_PLAN, makeTestVolumeSettings } from '@/state/store/testFixtures';
import { createMockClient, makeEpubReport, makeFile } from '@/state/store/testHarness';
import { StudioStoreContext } from '@/state/studioStore';
import { LeftPane } from './LeftPane';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

/** Two signatures of two sheets each: pages 1-8 and 9-16. */
const TWO_SIG_PLAN: SignaturePlan = {
  ...BASE_SIGNATURE_PLAN,
  logical_pages: 16,
  padded_pages: 16,
  sheets_per_sig: [2, 2],
  minimum_sheets: 4,
  total_sheets: 4,
};

function oneBook(): StructureReport {
  const report = makeEpubReport();
  return { ...report, volumes: [{ ...report.volumes[0], estimated_signature_plan: TWO_SIG_PLAN }] };
}

function twoBooks(): StructureReport {
  const report = makeEpubReport();
  const [vol] = report.volumes;
  return {
    ...report,
    volumes: [
      { ...vol, chapter_count: 1, node_count: 1, last_node: 1, node_ids: [1], estimated_signature_plan: TWO_SIG_PLAN },
      { ...vol, volume_id: 2, title: 'Second', chapter_count: 1, node_count: 1, first_node: 2, node_ids: [2], estimated_signature_plan: TWO_SIG_PLAN },
    ],
  };
}

async function mount(book: StructureReport) {
  const client = createMockClient({
    importManuscript: vi.fn(async () => book),
    inspectStructure: vi.fn(async () => book),
  });
  const { store, dispose } = createStudioStore({
    createClient: async () => client,
    localStorage: null,
    sessionStorage: null,
  });
  await store.getState().connectClient();
  await store.getState().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));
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
          <LeftPane />
        </StudioStoreContext.Provider>
      </I18nProvider>,
    ),
  );
  const find = (id: string) => host.querySelector<HTMLElement>(`[data-testid="${id}"]`);
  const update = (patch: Partial<ReturnType<typeof store.getState>>) => act(async () => store.setState(patch));
  return { client, store, host, find, update };
}

it('Sheets keeps [ Chapters | Books ], shows collapsible Signatures (N) above Chapters, and labels chapters by signature', async () => {
  const { client, store, find, update } = await mount(oneBook());
  const jumpToSignature = vi.fn(async () => {});
  const { diagnostics } = await client.compileBook(1);
  const chapter = { title: 'Chapter 1', end_page: 8, page_span: 8, trailing_lines: 0, trailing_fill_ratio: 0 };
  const settings = makeTestVolumeSettings();
  await update({
    canvasView: 'imposed',
    ribbonTab: 'print',
    selectedNodeId: 1,
    diagnostics: {
      ...diagnostics,
      signature_plan: TWO_SIG_PLAN,
      chapters: [
        { ...chapter, node_id: 1, start_page: 1, end_page: 8 },
        { ...chapter, title: 'Chapter 2', node_id: 2, start_page: 9, end_page: 16 },
      ],
    },
    imposedOutput: {
      imposition: settings.imposition,
      imposition_summary: settings.imposition_summary,
      pdfBytes: new Uint8Array([0x25, 0x50, 0x44, 0x46]),
      warnings: [],
      outputPdfPages: 8,
      plan: TWO_SIG_PLAN,
    },
    jumpToSignature,
  });

  // Consistent [ Chapters | Books ] segmented control in Print too.
  expect(find('left-pane-switch')).not.toBeNull();
  expect(find('left-tab-literary')!.textContent).toBe('Chapters');
  expect(find('left-tab-physical')!.textContent).toBe('Books');
  expect(find('literary-tree')).not.toBeNull();

  // Chapter rows show their signature label in Print.
  expect(find('tree-node-1')!.textContent).toContain('Sig. 1');
  expect(find('tree-node-2')!.textContent).toContain('Sig. 2');
  expect(find('tree-node-2')!.textContent).not.toContain('p. 9');

  // Collapsible Signatures (2) section sits at the top of Chapters and jumps in 1 click.
  const toggle = find('left-pane-signatures-toggle')!;
  expect(toggle.textContent).toContain('Signatures (2)');
  expect(toggle.getAttribute('aria-expanded')).toBe('true');
  const list = find('left-pane-signatures')!;
  expect(list.hidden).toBe(false);
  expect(list.querySelectorAll('button')).toHaveLength(2);
  expect(find('sig-jump-1')!.textContent).toBe('Sig 1pp. 1–8 · 2 sh');
  expect(find('sig-jump-2')!.textContent).toBe('Sig 2pp. 9–16 · 2 sh');

  await act(async () => find('sig-jump-2')!.click());
  expect(jumpToSignature).toHaveBeenCalledWith(2);

  // Collapsing hides the signature jump rows cleanly via click or ArrowLeft, and ArrowRight reopens.
  await act(async () => toggle.click());
  expect(toggle.getAttribute('aria-expanded')).toBe('false');
  expect(find('left-pane-signatures')!.hidden).toBe(true);
  expect(find('sig-jump-1')).toBeNull();

  await act(async () => {
    toggle.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true }));
  });
  expect(toggle.getAttribute('aria-expanded')).toBe('true');
  expect(find('sig-jump-1')).not.toBeNull();

  await act(async () => {
    toggle.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowLeft', bubbles: true }));
  });
  expect(toggle.getAttribute('aria-expanded')).toBe('false');
  expect(store.getState().leftPaneTab).toBe('literary');
});

it('Sheets on an uncompiled manuscript falls back to word counts while keeping estimated Signatures (N)', async () => {
  const { find, update } = await mount(oneBook());
  await update({ canvasView: 'imposed', ribbonTab: 'print', diagnostics: null, imposedOutput: null });

  expect(find('left-tab-literary')!.textContent).toBe('Chapters');
  expect(find('left-pane-signatures-toggle')!.textContent).toContain('Signatures (2)');
  expect(find('tree-node-1')!.textContent).toContain('600');
  expect(find('tree-node-1')!.textContent).not.toContain('Sig.');
  expect(find('tree-node-2')!.textContent).toContain('600');
});

it('Sheets on a multi-book manuscript keeps [ Chapters | Books ], shows folders with collapsible Signatures, and switches cleanly to Books', async () => {
  const { store, find, update } = await mount(twoBooks());
  await update({ canvasView: 'imposed', ribbonTab: 'print', diagnostics: null, imposedOutput: null });

  expect(find('left-tab-literary')!.textContent).toBe('Chapters');
  expect(find('left-tab-physical')!.textContent).toBe('Books');
  expect(find('left-pane-signatures-toggle')).not.toBeNull();
  expect(find('sig-jump-1')).not.toBeNull();
  expect(find('book-folder-1')).not.toBeNull();
  expect(find('book-folder-2')).not.toBeNull();

  await act(async () => find('left-tab-physical')!.click());
  expect(store.getState().leftPaneTab).toBe('physical');
  expect(find('left-pane-signatures')).toBeNull();
  expect(find('volume-card-1')).not.toBeNull();
  expect(find('volume-card-2')).not.toBeNull();

  await act(async () => find('left-tab-literary')!.click());
  expect(find('left-tab-literary')!.textContent).toBe('Chapters');
  expect(find('literary-tree')).not.toBeNull();
  expect(find('left-pane-signatures')).not.toBeNull();
});

it('switches right-side chapter metadata live between Manuscript (words), Design (p. N), and Print (Sig. N)', async () => {
  const { client, store, find, update } = await mount(oneBook());
  const { diagnostics } = await client.compileBook(1);
  const chapter = { title: 'Chapter 1', end_page: 8, page_span: 8, trailing_lines: 0, trailing_fill_ratio: 0 };
  await update({
    canvasView: 'spread',
    ribbonTab: 'design',
    diagnostics: {
      ...diagnostics,
      signature_plan: TWO_SIG_PLAN,
      chapters: [
        { ...chapter, node_id: 1, start_page: 5, end_page: 8 },
        { ...chapter, title: 'Chapter 2', node_id: 2, start_page: 11, end_page: 16 },
      ],
    },
  });

  // Design (Spread): compiled start pages, no Signatures disclosure.
  expect(find('left-tab-literary')!.textContent).toBe('Chapters');
  expect(find('left-pane-signatures')).toBeNull();
  expect(find('tree-node-1')!.textContent).toContain('p. 5');
  expect(find('tree-node-2')!.textContent).toContain('p. 11');

  // Switch live to Manuscript (Text) via ribbon tab: immediately shows word counts.
  await act(async () => store.getState().setRibbonTab('manuscript'));
  expect(store.getState().canvasView).toBe('edit');
  expect(find('left-pane-signatures')).toBeNull();
  expect(find('tree-node-1')!.textContent).toContain('600');
  expect(find('tree-node-1')!.textContent).not.toContain('p. 5');
  expect(find('tree-node-2')!.textContent).toContain('600');
  expect(find('tree-node-2')!.textContent).not.toContain('p. 11');

  // Switch live to Print (Sheets) via view switch: immediately shows Sig. N + Signatures (2).
  await act(async () => store.getState().switchCanvasView('imposed'));
  expect(store.getState().canvasView).toBe('imposed');
  expect(find('left-tab-literary')!.textContent).toBe('Chapters');
  expect(find('left-pane-signatures-toggle')).not.toBeNull();
  expect(find('tree-node-1')!.textContent).toContain('Sig. 1');
  expect(find('tree-node-2')!.textContent).toContain('Sig. 2');
  expect(find('tree-node-2')!.textContent).not.toContain('p. 11');

  // Switch live back to Design (Spread): immediately returns to p. N without Signatures.
  await act(async () => store.getState().setRibbonTab('design'));
  expect(find('left-pane-signatures')).toBeNull();
  expect(find('tree-node-1')!.textContent).toContain('p. 5');
  expect(find('tree-node-2')!.textContent).toContain('p. 11');
  expect(find('tree-node-2')!.textContent).not.toContain('Sig. 2');

  // Switch live back to Manuscript (Text) via view switch: immediately returns to word counts.
  await act(async () => store.getState().switchCanvasView('edit'));
  expect(find('tree-node-1')!.textContent).toContain('600');
  expect(find('tree-node-1')!.textContent).not.toContain('p. 5');
});

it('Spread falls back to word count for chapters absent from the active compiled book', async () => {
  const { client, find, update } = await mount(oneBook());
  const { diagnostics } = await client.compileBook(1);
  const chapter = { title: 'Chapter 1', end_page: 8, page_span: 8, trailing_lines: 0, trailing_fill_ratio: 0 };
  await update({
    canvasView: 'spread',
    diagnostics: { ...diagnostics, chapters: [{ ...chapter, node_id: 1, start_page: 5 }] },
  });

  expect(find('tree-node-1')!.textContent).toContain('p. 5');
  expect(find('tree-node-2')!.textContent).toContain('600');
  expect(find('tree-node-2')!.textContent).not.toContain('p.');
  expect(find('toggle-exclude-1')).not.toBeNull();
});

it('auto-reveals an externally selected chapter inside multi-book folders, preserves manual scroll, and does not hijack exclude moves', async () => {
  // 7 books x 15 chapters (105 chapters total): > BOOK_FOLDERS_OPEN_LIMIT (6), so Book 5 starts
  // collapsed until selected, and Chapter 69 (Book 5, chapter 9) sits far below a 240px viewport.
  const base = makeEpubReport();
  const template = base.tree[0]!;
  const BOOKS = 7;
  const PER_BOOK = 15;
  const ROW_H = 28;
  const FOLDER_HEAD_H = 30;
  const tree = Array.from({ length: BOOKS * PER_BOOK }, (_, idx) => ({
    ...template,
    id: idx + 1,
    title: `Chapter ${idx + 1}`,
  }));
  const volumes = Array.from({ length: BOOKS }, (_, b) => {
    const start = b * PER_BOOK + 1;
    const node_ids = Array.from({ length: PER_BOOK }, (_, k) => start + k);
    return {
      ...base.volumes[0]!,
      volume_id: b + 1,
      title: `Book ${b + 1}`,
      chapter_count: PER_BOOK,
      node_count: PER_BOOK,
      first_node: node_ids[0],
      last_node: node_ids[node_ids.length - 1],
      node_ids,
      estimated_signature_plan: TWO_SIG_PLAN,
    };
  });
  const multiBook: StructureReport = {
    ...base,
    total_nodes: tree.length,
    chapter_count: tree.length,
    tree,
    volumes,
  };

  const { store, find, update } = await mount(multiBook);
  const scroller = find('left-pane-scroll')!;
  const VIEW_H = 240;
  scroller.style.overflowY = 'auto';
  Object.defineProperty(scroller, 'clientHeight', { configurable: true, value: VIEW_H });
  Object.defineProperty(scroller, 'scrollHeight', { configurable: true, value: 4000 });
  scroller.scrollTop = 0;

  // Compute deterministic vertical layout for each mounted book/excluded tree inside left-pane-scroll.
  const rectSpy = vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (
    this: HTMLElement,
  ) {
    const makeRect = (top: number, height: number) =>
      ({
        x: 0,
        y: top,
        left: 0,
        top,
        width: 260,
        height,
        right: 260,
        bottom: top + height,
        toJSON: () => ({}),
      }) as DOMRect;
    if (this === scroller) return makeRect(0, VIEW_H);
    if (this.dataset.qTreeRow !== undefined && this.parentElement) {
      const bodyRect = this.parentElement.getBoundingClientRect();
      const match = /translateY\(([-\d.]+)px\)/.exec(this.style.transform);
      const offsetY = match ? Number(match[1]) : 0;
      return makeRect(bodyRect.top + offsetY, ROW_H);
    }
    const treeRoot = this.getAttribute('role') === 'tree' ? this : this.parentElement;
    if (treeRoot?.getAttribute('role') === 'tree') {
      const tid = treeRoot.getAttribute('data-testid') ?? '';
      let y = 0;
      for (let b = 1; b <= BOOKS; b += 1) {
        y += FOLDER_HEAD_H;
        const panel = find(`book-tree-${b}`);
        if (tid === `book-tree-${b}`) {
          return makeRect(y - scroller.scrollTop, PER_BOOK * ROW_H);
        }
        if (panel) y += PER_BOOK * ROW_H;
      }
      if (tid === 'excluded-tree') {
        y += FOLDER_HEAD_H;
        return makeRect(y - scroller.scrollTop, ROW_H * 2);
      }
    }
    return makeRect(0, ROW_H);
  });
  try {
    // Open Books 1..4 so Book 5 sits well below the 240px viewport (4 * (30 + 15*28) = 1800px).
    for (let b = 2; b <= 4; b += 1) {
      await act(async () => find(`book-folder-toggle-${b}`)!.click());
    }
    expect(find('book-tree-5')).toBeNull();
    expect(scroller.scrollTop).toBe(0);

    // External navigation to Book 5, Chapter 69 (index 8 inside Book 5): opens Book 5 (while
    // Book 1 auto-collapses since volumes.length > 6 and Books 2..4 were explicitly opened) and
    // scrolls Chapter 69 cleanly into .leftPaneScroll.
    const targetNode = 4 * PER_BOOK + 9; // 69 (9th chapter of Book 5)
    await update({ activeVolumeId: 5, selectedNodeId: targetNode });
    expect(find('book-tree-5')).not.toBeNull();
    const expectedStaticTop = 5 * FOLDER_HEAD_H + 3 * PER_BOOK * ROW_H + 8 * ROW_H;
    const revealedTop = expectedStaticTop - scroller.scrollTop;
    const revealedBottom = revealedTop + ROW_H;
    expect(scroller.scrollTop).toBeGreaterThan(1000);
    expect(revealedTop).toBeGreaterThanOrEqual(0);
    expect(revealedBottom).toBeLessThanOrEqual(VIEW_H);

    // Manual scroll back to top is preserved on unrelated re-renders while selection stays on 69.
    scroller.scrollTop = 0;
    await update({ canvasView: 'edit' });
    expect(scroller.scrollTop).toBe(0);

    // Moving the already-selected chapter 69 into Excluded (without changing selectedNodeId) must
    // NOT snap scrollTop down to the Excluded section (leaving useMovedChapterFocus in charge).
    await update({
      structure: {
        ...multiBook,
        volumes: multiBook.volumes.map((v) =>
          v.volume_id === 5
            ? { ...v, node_ids: v.node_ids!.filter((id) => id !== targetNode) }
            : v,
        ),
      },
    });
    expect(find('excluded-tree')).not.toBeNull();
    expect(scroller.scrollTop).toBe(0);

    // Reopening the Chapters tab after visiting Books reveals the selected chapter again.
    await update({
      structure: multiBook,
      activeVolumeId: 5,
      selectedNodeId: targetNode,
      leftPaneTab: 'physical',
    });
    scroller.scrollTop = 0;
    await update({ leftPaneTab: 'literary' });
    const reopenedTop = expectedStaticTop - scroller.scrollTop;
    expect(scroller.scrollTop).toBeGreaterThan(1000);
    expect(reopenedTop).toBeGreaterThanOrEqual(0);
    expect(reopenedTop + ROW_H).toBeLessThanOrEqual(VIEW_H);
    expect(store.getState().selectedNodeId).toBe(targetNode);
  } finally {
    rectSpy.mockRestore();
  }
});
