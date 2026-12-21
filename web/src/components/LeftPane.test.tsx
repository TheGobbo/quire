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
