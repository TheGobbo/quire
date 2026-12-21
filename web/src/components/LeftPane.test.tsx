// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, onTestFinished, vi } from 'vitest';
import type { SignaturePlan, StructureReport } from '@/client/types';
import { I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { BASE_SIGNATURE_PLAN } from '@/state/store/testFixtures';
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
      { ...vol, volume_id: 2, title: 'Second', chapter_count: 1, node_count: 1, first_node: 2, node_ids: [2] },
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

it('Sheets on a one-book manuscript lists its signatures under a plain heading, and a row opens that signature', async () => {
  const { store, host, find, update } = await mount(oneBook());
  const jumpToSignature = vi.fn(async () => {});
  await update({ canvasView: 'imposed', diagnostics: null, imposedOutput: null, jumpToSignature });

  expect(find('left-pane-switch')).toBeNull();
  expect(host.querySelector('h2')?.textContent).toBe('Signatures');
  expect(find('literary-tree')).toBeNull();
  const list = find('left-pane-signatures')!;
  expect(list.querySelectorAll('button')).toHaveLength(2);
  expect(find('sig-jump-1')!.textContent).toBe('Sig 1pp. 1–8 · 2 sh');
  expect(find('sig-jump-2')!.textContent).toBe('Sig 2pp. 9–16 · 2 sh');

  await act(async () => find('sig-jump-2')!.click());
  expect(jumpToSignature).toHaveBeenCalledWith(2);
  expect(store.getState().leftPaneTab).toBe('literary');
});

it('Sheets on a multi-book manuscript switches between Signatures and Books on the shared pane tab', async () => {
  const { store, find, update } = await mount(twoBooks());
  await update({ canvasView: 'imposed', diagnostics: null, imposedOutput: null });

  expect(find('left-tab-literary')!.textContent).toBe('Signatures');
  expect(find('left-tab-physical')!.textContent).toBe('Books');
  expect(find('sig-jump-1')).not.toBeNull();

  await act(async () => find('left-tab-physical')!.click());
  expect(store.getState().leftPaneTab).toBe('physical');
  expect(find('left-pane-signatures')).toBeNull();
  expect(find('volume-card-1')).not.toBeNull();
  expect(find('volume-card-2')).not.toBeNull();

  // The same tab value shows Chapters again once the canvas leaves Sheets.
  await act(async () => find('left-tab-literary')!.click());
  await update({ canvasView: 'edit' });
  expect(find('left-tab-literary')!.textContent).toBe('Chapters');
  expect(find('literary-tree')).not.toBeNull();
});

it('Spread numbers a chapter by its compiled first page and falls back to words when the book does not print it', async () => {
  const { client, find, update } = await mount(oneBook());
  const { diagnostics } = await client.compileBook(1);
  const chapter = { title: 'Chapter 1', end_page: 8, page_span: 8, trailing_lines: 0, trailing_fill_ratio: 0 };
  await update({
    canvasView: 'spread',
    diagnostics: { ...diagnostics, chapters: [{ ...chapter, node_id: 1, start_page: 5 }] },
  });

  expect(find('left-tab-literary')!.textContent).toBe('Chapters');
  expect(find('tree-node-1')!.textContent).toContain('p. 5');
  expect(find('tree-node-2')!.textContent).toContain('600');
  expect(find('tree-node-2')!.textContent).not.toContain('p.');
  expect(find('toggle-exclude-1')).not.toBeNull();
});

it('Text keeps word counts on every chapter row even when compiled pages are known', async () => {
  const { client, find, update } = await mount(oneBook());
  const { diagnostics } = await client.compileBook(1);
  const chapter = { title: 'Chapter 1', end_page: 8, page_span: 8, trailing_lines: 0, trailing_fill_ratio: 0 };
  await update({
    canvasView: 'edit',
    diagnostics: { ...diagnostics, chapters: [{ ...chapter, node_id: 1, start_page: 5 }] },
  });

  expect(find('left-tab-literary')!.textContent).toBe('Chapters');
  expect(find('left-pane-signatures')).toBeNull();
  expect(find('tree-node-1')!.textContent).toContain('600');
  expect(find('tree-node-1')!.textContent).not.toContain('p. 5');
  expect(find('toggle-exclude-1')).not.toBeNull();
});
