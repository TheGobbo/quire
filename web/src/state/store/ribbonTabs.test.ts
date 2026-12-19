import { describe, expect, it, onTestFinished, vi } from 'vitest';
import { createStudioStore } from './createStudioStore';
import { readRibbonCollapsed } from './helpers';
import { TAB_VIEW, VIEW_TAB } from './ribbonTabs';
import { createMockClient, makeFile } from './testHarness';
import type { CanvasViewMode, RibbonTabId, StorageLike } from './types';

const WORKING_TABS = ['manuscript', 'design', 'print'] as const;
const VIEWS: readonly CanvasViewMode[] = ['edit', 'spread', 'imposed'];

async function studio(book: 'manuscript' | 'pdf' | null, localStorage: StorageLike | null = null) {
  const { store, dispose } = createStudioStore({
    createClient: async () => createMockClient(),
    localStorage,
    sessionStorage: null,
    triggerDownload: vi.fn(),
  });
  onTestFinished(dispose);
  await store.getState().connectClient();
  if (book === 'manuscript') await store.getState().importManuscript(makeFile('book.md', '# One\n\nText\n\n# Two\n\nMore'));
  if (book === 'pdf') await store.getState().importPdf(makeFile('book.pdf', [0x25, 0x50]));
  const shown = () => ({ tab: store.getState().ribbonTab, view: store.getState().canvasView });
  return { store, shown };
}

describe('ribbon tabs and canvas views', () => {
  it('pairs each working tab with one view both ways, and leaves the view alone on File', async () => {
    const { store, shown } = await studio('manuscript');
    expect(shown()).toEqual({ tab: 'design', view: 'spread' });
    for (const tab of WORKING_TABS) {
      store.getState().setRibbonTab(tab);
      expect(shown()).toEqual({ tab, view: TAB_VIEW[tab] });
      store.getState().setRibbonTab('file');
      expect(shown()).toEqual({ tab: 'file', view: TAB_VIEW[tab] });
    }
    for (const from of [...WORKING_TABS, 'file'] as const) {
      for (const view of VIEWS) {
        store.getState().setRibbonTab(from);
        store.getState().switchCanvasView(view);
        expect(shown(), `${from} -> ${view}`).toEqual({ tab: VIEW_TAB[view], view });
      }
    }
  });

  it('keeps File alone without a book, and File and Print for an imported PDF', async () => {
    const empty = await studio(null);
    for (const tab of WORKING_TABS) {
      empty.store.getState().setRibbonTab(tab);
      expect(empty.shown().tab).toBe('file');
    }

    const { store, shown } = await studio('pdf');
    expect(shown()).toEqual({ tab: 'print', view: 'imposed' });
    for (const tab of ['manuscript', 'design'] as RibbonTabId[]) {
      store.getState().setRibbonTab(tab);
      expect(shown()).toEqual({ tab: 'print', view: 'imposed' });
    }
    // A PDF reads its pages in Spread with no Design tab to pair, so Print stays selected.
    store.getState().switchCanvasView('spread');
    expect(shown()).toEqual({ tab: 'print', view: 'spread' });
    store.getState().switchCanvasView('edit');
    expect(shown()).toEqual({ tab: 'print', view: 'spread' });
  });

  it('a folded ribbon stays folded when the canvas view changes, and a tab click unfolds it', async () => {
    const saved = new Map<string, string>();
    const storage: StorageLike = {
      getItem: (key) => saved.get(key) ?? null,
      setItem: (key, value) => void saved.set(key, value),
      removeItem: (key) => void saved.delete(key),
    };
    const { store, shown } = await studio('manuscript', storage);
    const folded = () => [store.getState().ribbonCollapsed, readRibbonCollapsed(storage)];
    store.getState().setRibbonCollapsed(true);
    for (const view of [...VIEWS, ...VIEWS]) {
      store.getState().switchCanvasView(view);
      expect(shown(), view).toEqual({ tab: VIEW_TAB[view], view });
      expect(folded(), view).toEqual([true, true]);
    }
    for (const tab of [...WORKING_TABS, 'file'] as const) {
      store.getState().setRibbonCollapsed(true);
      store.getState().setRibbonTab(tab);
      expect(folded(), tab).toEqual([false, false]);
    }
  });

  it('keeps the selected section when Manuscript opens from the Spread, so Split Here acts on it', async () => {
    const { store, shown } = await studio('manuscript');
    await store.getState().selectNode(2);
    expect(store.getState().selectedNodeId).toBe(2);
    store.getState().setRibbonTab('manuscript');
    await vi.waitFor(() => expect(store.getState().activeChapter?.node_id).toBe(2));
    expect(shown()).toEqual({ tab: 'manuscript', view: 'edit' });
    expect(store.getState().selectedNodeId).toBe(2);
  });
});
