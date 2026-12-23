import { readdirSync, readFileSync } from 'node:fs';
import ts from 'typescript';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { ChapterView, StructureReport } from '@/client/types';
import { createStudioStore } from './createStudioStore';
import { renderedSheets } from './renderedSheets';
import { BASE_SIGNATURE_PLAN, makeTestImageDiagnostic } from './testFixtures';
import {
  answerPrintCheck,
  createMockClient,
  createReplyQueue,
  makeEpubReport,
  makeFile,
  makePreview,
  type ReplyQueue,
} from './testHarness';
import type { StudioStore, SliceSet } from './types';

/*
 * Once the user has picked a chapter or a book, work started before that pick never changes which
 * chapter or book the tree, the Text view or the Spread preview show. It may only replace an open
 * chapter with a newer read of the same chapter, or render the preview for what is selected now.
 *
 * Every work below runs once alone to count its steps (a reply landing, or a timer firing). Then,
 * for every step, it runs again from a fresh book with a pick made just before that step, in two
 * reply orders: replies in call order, and the reply due at the pick kept back until all else has
 * landed. A new await inside a covered writer is a new step, so it is swept without a test change.
 *
 * The engine numbers the books by their place in the list, so work that splits, empties or restores
 * a book renumbers the others. A book picked while such work runs is opened once the work is done,
 * as the book that then holds the picked book's chapters.
 */

const EPUB_BYTES = [0x50, 0x4b, 0x03, 0x04];

/** Chapters of each book. Chapter 1 holds more blocks than one read returns. */
const BOOKS: Record<number, number[]> = { 1: [1, 2, 3], 2: [4, 5] };
const LONG_CHAPTER = 1;
const LONG_CHAPTER_BLOCKS = 300;
/** Blocks of chapter 1 open in Text before each work: more than one read of 200. */
const LOADED_BLOCKS = 270;
/** The id the mock engine gives both a chapter split off at a heading and a new group. */
const CREATED_NODE = 99;

const BASE_FIXTURE_REPORT = makeEpubReport();
const ALL_FIXTURE_IDS = Object.values(BOOKS).flat();
const FIXTURE_TREE = ALL_FIXTURE_IDS.map((id) => ({
  ...BASE_FIXTURE_REPORT.tree[1],
  id,
  title: `Chapter ${id}`,
  can_merge_with_previous: id > 1,
}));
const FIXTURE_BOILERPLATE = [
  { node_id: 3, title: 'Chapter 3', kind: 'chapter' as const, word_count: 20, reason: 'copyright', skip_in_bulk_exclusion: false },
];
const EMPTY_SET = new Set<number>();
const DEFAULT_FIXTURE_REPORT = buildFixtureReport(BOOKS);
const FIXTURE_EPUB_FILE = makeFile('book.epub', EPUB_BYTES);
const NOOP_DOWNLOAD = () => {};

function buildFixtureReport(
  books: Record<number, number[]>,
  deletedNodes: ReadonlySet<number> = EMPTY_SET,
): StructureReport {
  const tree =
    deletedNodes.size === 0
      ? FIXTURE_TREE
      : FIXTURE_TREE.filter((n) => !deletedNodes.has(n.id));
  return makeEpubReport({
    total_nodes: tree.length,
    chapter_count: tree.length,
    undo_depth: 3,
    redo_depth: 1,
    tree,
    volumes: Object.entries(books).map(([vol, nodeIds]) => ({
      ...BASE_FIXTURE_REPORT.volumes[0],
      volume_id: Number(vol),
      title: `Book ${vol}`,
      first_node: nodeIds[0],
      last_node: nodeIds[nodeIds.length - 1],
      node_ids: nodeIds,
    })),
    boilerplate_candidates: FIXTURE_BOILERPLATE,
  });
}

function fixtureReport(
  books: Record<number, number[]> = BOOKS,
  deletedNodes: ReadonlySet<number> = EMPTY_SET,
): StructureReport {
  return books === BOOKS && deletedNodes.size === 0
    ? DEFAULT_FIXTURE_REPORT
    : buildFixtureReport(books, deletedNodes);
}

const CHAPTER_BLOCKS_CACHE = new Map<number, ChapterView['blocks']>();
function fixtureChapterBlocks(nodeId: number): ChapterView['blocks'] {
  let blocks = CHAPTER_BLOCKS_CACHE.get(nodeId);
  if (!blocks) {
    const total = nodeId === LONG_CHAPTER ? LONG_CHAPTER_BLOCKS : 3;
    blocks = Array.from({ length: total }, (_, i) => ({
      index: i,
      kind: 'paragraph' as const,
      text: `Paragraph ${i} of chapter ${nodeId}.`,
    }));
    CHAPTER_BLOCKS_CACHE.set(nodeId, blocks);
  }
  return blocks;
}

function readFixtureChapter(nodeId: number, offset = 0, limit = 80): ChapterView {
  const all = fixtureChapterBlocks(nodeId);
  const end = Math.min(all.length, offset + limit);
  return {
    node_id: nodeId,
    title: `Chapter ${nodeId}`,
    kind: 'chapter',
    word_count: 600,
    total_blocks: all.length,
    state_version: DEFAULT_FIXTURE_REPORT.state_version,
    blocks: all.slice(offset, end),
  };
}

/**
 * The books as the engine holds them, numbered by their place in the list as the core numbers them:
 * new splits, a book emptied by an exclusion or merge, undo, and redo each renumber them.
 */
interface EngineSnapshot {
  books: Record<number, number[]>;
  deleted: Set<number>;
  group: { title: string; members: number[] } | null;
}
let engineBooks: Record<number, number[]> = BOOKS;
let engineDeleted: Set<number> = new Set();
let engineUndo: EngineSnapshot[] = [];
let engineRedo: EngineSnapshot[] = [];
const renumbered = (lists: number[][]) =>
  Object.fromEntries(lists.filter((ids) => ids.length > 0).map((ids, i) => [i + 1, ids]));

const imageForBook = (id: number) => id === 1 ? 'figure.png' : `book-${id}.png`;

function fixtureClient() {
  let group: EngineSnapshot['group'] = null;
  engineBooks = BOOKS;
  engineDeleted = new Set();
  engineUndo = [];
  engineRedo = [];
  const snapshotEngine = (): EngineSnapshot => ({
    books: engineBooks,
    deleted: new Set(engineDeleted),
    group,
  });
  const defaults = createMockClient(undefined, { spy: false });
  return createMockClient(
    {
      undo: async () => {
        const prev = engineUndo.pop();
        if (prev) {
          engineRedo.push(snapshotEngine());
          engineBooks = prev.books;
          engineDeleted = prev.deleted;
          group = prev.group;
        }
        return defaults.undo();
      },
      redo: async () => {
        const next = engineRedo.pop();
        if (next) {
          engineUndo.push(snapshotEngine());
          engineBooks = next.books;
          engineDeleted = next.deleted;
          group = next.group;
        }
        return defaults.redo();
      },
      importManuscript: async () => fixtureReport(),
      appendManuscript: async () => fixtureReport(),
      applyReplaceManuscript: async () => fixtureReport(engineBooks, engineDeleted),
      inspectStructure: async () => {
        const report = fixtureReport(engineBooks, engineDeleted);
        if (!group) return report;
        const { title, members } = group;
        const children = report.tree.filter((n) => members.includes(n.id));
        const tree = report.tree.filter((n) => !members.includes(n.id));
        tree.splice(report.tree.indexOf(children[0]), 0, {
          ...children[0], kind: 'part', id: CREATED_NODE, block_count: 0, title, children,
        });
        return { ...report, tree, total_nodes: report.total_nodes + 1 };
      },
      organizeLiteraryGroup: async (_kind, title, members) => {
        engineUndo.push(snapshotEngine());
        engineRedo = [];
        group = { title, members };
        return CREATED_NODE;
      },
      ungroupLiterary: async () => {
        engineUndo.push(snapshotEngine());
        engineRedo = [];
        const count = group?.members.length ?? 0;
        group = null;
        return count;
      },
      updateNode: async (id, title) => {
        if (id === CREATED_NODE && group && title) group = { ...group, title };
      },
      setPhysicalSplits: async (specs: Array<{ node_ids: number[] }>) => {
        engineUndo.push(snapshotEngine());
        engineRedo = [];
        engineBooks = renumbered(specs.map((spec) => spec.node_ids));
        return fixtureReport(engineBooks, engineDeleted).volumes;
      },
      mergeLiteraryWithPrevious: async (nodeId: number) => {
        engineUndo.push(snapshotEngine());
        engineRedo = [];
        const visibleIds = ALL_FIXTURE_IDS.filter((id) => !engineDeleted.has(id));
        const pos = visibleIds.indexOf(nodeId);
        const targetId = pos > 0 ? visibleIds[pos - 1]! : nodeId - 1;
        const prevEntries = Object.entries(engineBooks);
        const beforeCount = prevEntries.length;
        let removedVol: number | undefined;
        const nextLists: number[][] = [];
        for (const [vol, ids] of prevEntries) {
          const filtered = ids.filter((id) => id !== nodeId);
          if (filtered.length === 0) removedVol = Number(vol);
          else nextLists.push(filtered);
        }
        engineDeleted = new Set(engineDeleted);
        engineDeleted.add(nodeId);
        engineBooks = renumbered(nextLists);
        return {
          merged_node_id: nodeId,
          target_node_id: targetId,
          ...(removedVol !== undefined && Object.keys(engineBooks).length < beforeCount
            ? { removed_volume_id: removedVol }
            : {}),
        };
      },
      readChapter: async (nodeId: number, offset?: number, limit?: number) =>
        readFixtureChapter(nodeId, offset, limit),
      replaceText: async (opts) => ({
        dry_run: opts.dryRun,
        matches: 2,
        replacements: 2,
        affected_nodes: [LONG_CHAPTER],
        by_node: [],
        samples: [],
        samples_total: 0,
        state_version: 1,
      }),
      applySmartTypography: async (opts) => ({
        dry_run: opts.dryRun,
        substitutions: 2,
        blocks_modified: 2,
        titles_modified: 0,
        affected_nodes: [LONG_CHAPTER],
        by_rule: {},
        by_node: [],
        samples: [],
        samples_total: 0,
        state_version: 1,
      }),
      setNodeExcluded: async (nodeId: number, exclude: boolean) => {
        if (exclude) {
          engineUndo.push(snapshotEngine());
          engineRedo = [];
          engineBooks = renumbered(
            Object.values(engineBooks).map((ids) => ids.filter((id) => id !== nodeId)),
          );
        }
        return exclude;
      },
      getVolumeSettings: async (volume_id) => ({ ...await defaults.getVolumeSettings(volume_id), volume_id }),
      inspectImages: async (volumeId) => [makeTestImageDiagnostic({ asset_id: imageForBook(volumeId) })],
      compileBook: async (volId: number) => {
        const nodeIds = BOOKS[volId] ?? [];
        return {
          diagnostics: {
            total_pages: nodeIds.length * 4,
            blank_verso_pages: [],
            estimated_spine_mm: 1.2,
            signature_plan: BASE_SIGNATURE_PLAN,
            chapters: nodeIds.map((node_id, i) => ({
              node_id,
              title: `Chapter ${node_id}`,
              start_page: i * 4 + 1,
              end_page: i * 4 + 4,
              page_span: 4,
              trailing_lines: 10,
              trailing_fill_ratio: 0.5,
            })),
            short_trailing_pages: [],
            widows_and_orphans: [],
            image_warnings: [],
            warnings: [],
            structured_warnings: [],
          },
          pdfBytes: new Uint8Array([0x25, 0x50, 0x44, 0x46]),
        };
      },
    },
    { spy: false },
  );
}

type Store = ReturnType<typeof createStudioStore>['store'];

interface Work {
  name: string;
  /** Store functions that write the selection on this work's path (see the writer list test). */
  covers: string[];
  /** Brings the open book to the state the work starts from, after the common opening. */
  before?: (store: Store, queue: ReplyQueue) => Promise<void>;
  run: (s: StudioStore) => Promise<unknown> | void;
  /** The work loads a new book and opens its first chapter, so a pick on the old book is moot. */
  replacesBook?: boolean;
}

/** Opens Text on chapter 1 with more blocks loaded than one read, then returns to Spread. */
async function openFixtureBook(work?: Work) {
  const client = fixtureClient();
  const handle = createStudioStore({
    createClient: async () => client,
    localStorage: null,
    sessionStorage: null,
    triggerDownload: NOOP_DOWNLOAD,
  });
  const { store } = handle;
  const s = () => store.getState();
  await s().connectClient();
  await s().importManuscript(FIXTURE_EPUB_FILE);
  await s().jumpToBlock(LONG_CHAPTER, LOADED_BLOCKS - 20);
  s().switchCanvasView('spread');
  while (vi.getTimerCount() > 0) {
    vi.advanceTimersToNextTimer();
    await Promise.resolve();
  }
  const queue = createReplyQueue(client);
  await queue.drain();
  if (work?.before) await work.before(store, queue);
  return { handle, store, queue };
}

/** Holds a preview render that has been asked for, so later work finds a render in flight. */
async function holdNextRender(queue: ReplyQueue) {
  while (queue.nextDue()?.name !== 'previewChapterSvg') {
    if (!(await queue.step())) throw new Error('no preview render was asked for');
  }
  queue.hold(queue.nextDue()!.index);
}

const typographyCovers = ['renderSlice.ts:renderPreview'];
const refreshCovers = [
  'projectLifecycleSlice.ts:refreshStructureAndSettings',
  'renderSlice.ts:renderPreview',
];

const WORKS: Work[] = [
  {
    name: 'Undo',
    covers: refreshCovers,
    run: (s) => s.undo(),
  },
  {
    name: 'Redo',
    covers: refreshCovers,
    run: (s) => s.redo(),
  },
  {
    name: 'Replace All',
    covers: ['editorSlice.ts:refreshLoadedChapter', ...refreshCovers],
    run: (s) =>
      s.replaceText({
        find: 'Paragraph',
        replace: 'Para',
        caseSensitive: false,
        dryRun: false,
        includeTitles: false,
      }),
  },
  {
    name: 'Smart Typography',
    covers: ['editorSlice.ts:refreshLoadedChapter', ...refreshCovers],
    run: (s) => s.applySmartTypography({ dryRun: false }),
  },
  {
    name: 'an image caption',
    covers: ['editorSlice.ts:refreshLoadedChapter', 'renderSlice.ts:renderPreview'],
    run: (s) => s.configureImage('figure.png', { caption_override: 'A caption' }),
  },
  {
    name: 'a block edit',
    covers: ['editorSlice.ts:editBlock', ...refreshCovers],
    run: (s) => s.editBlock(LONG_CHAPTER, 0, 'Edited paragraph.'),
  },
  {
    name: 'a block delete',
    covers: ['runtimeHelpers.ts:remapChapterTextDrafts', ...refreshCovers],
    run: (s) => s.deleteBlock(LONG_CHAPTER, 0),
  },
  {
    name: 'a multi-block delete',
    covers: ['runtimeHelpers.ts:remapChapterTextDrafts', ...refreshCovers],
    run: (s) => s.deleteBlocks(LONG_CHAPTER, [0, 1]),
  },
  {
    name: 'loading more blocks',
    covers: ['editorSlice.ts:loadMoreBlocks'],
    run: (s) => s.loadMoreBlocks(),
  },
  {
    name: 'a typography change',
    covers: typographyCovers,
    run: (s) => s.updateTypography({ chapter_after_space_mm: 14 }),
  },
  {
    name: 'a typography change while a render is in flight',
    covers: typographyCovers,
    before: async (store, queue) => {
      void store.getState().updateTypography({ chapter_after_space_mm: 12 });
      await holdNextRender(queue);
    },
    run: (s) => s.updateTypography({ chapter_after_space_mm: 14 }),
  },
  {
    name: 'excluding a chapter',
    covers: refreshCovers,
    run: (s) => s.setNodeExcluded(2, true),
  },
  {
    name: 'including the open chapter',
    covers: refreshCovers,
    run: (s) => s.setNodeExcluded(LONG_CHAPTER, false),
  },
  {
    name: 'renaming the open chapter',
    covers: refreshCovers,
    run: (s) => s.updateNode(LONG_CHAPTER, 'Renamed'),
  },
  {
    name: 'setting the book splits',
    covers: refreshCovers,
    run: (s) =>
      s.setPhysicalSplits(
        Object.entries(BOOKS).map(([vol, nodeIds]) => ({
          title: `Book ${vol}`,
          node_ids: nodeIds,
        })),
      ),
  },
  {
    name: 'splitting a book at a chapter',
    covers: refreshCovers,
    run: (s) => s.splitVolumeAtNode(2),
  },
  {
    name: 'excluding boilerplate',
    covers: refreshCovers,
    run: (s) => s.excludeBoilerplate(),
  },
  {
    name: 'removing a book through explicit splits',
    covers: refreshCovers,
    before: async (store, queue) => {
      void store.getState().setPhysicalSplits([
        { title: 'Book 1', node_ids: [1, 2, 3] },
        { title: 'Book 2', node_ids: [4] },
        { title: 'Book 3', node_ids: [5] },
      ]);
      await queue.drain();
    },
    run: (s) => s.setPhysicalSplits([
      { title: 'Book 1', node_ids: [1, 2, 3] },
      { title: 'Book 3', node_ids: [5] },
    ]),
  },
  {
    name: 'undoing a book split',
    covers: refreshCovers,
    before: async (store, queue) => {
      void store.getState().splitVolumeAtNode(2);
      await queue.drain();
    },
    run: (s) => s.undo(),
  },
  {
    name: 'redoing a book split',
    covers: refreshCovers,
    before: async (store, queue) => {
      void store.getState().splitVolumeAtNode(2);
      await queue.drain();
      void store.getState().undo();
      await queue.drain();
    },
    run: (s) => s.redo(),
  },
  {
    name: 'merging a chapter with the previous one',
    covers: refreshCovers,
    run: (s) => s.mergeNodeWithPrevious(2),
  },
  {
    name: 'merging the only chapter of a book with the previous one',
    covers: refreshCovers,
    before: async (store, queue) => {
      void store.getState().setPhysicalSplits([
        { title: 'Book 1', node_ids: [1, 2, 3] },
        { title: 'Book 2', node_ids: [4] },
        { title: 'Book 3', node_ids: [5] },
      ]);
      await queue.drain();
    },
    run: (s) => s.mergeNodeWithPrevious(4),
  },
  {
    name: 'splitting a chapter at a heading',
    covers: refreshCovers,
    run: (s) => s.splitChaptersAt([{ node_id: 2, block_index: 1, keep_block: false }]),
  },
  {
    name: 'grouping chapters',
    covers: refreshCovers,
    run: (s) => s.organizeGroup('part', 'Part One', [4, 5]),
  },
  {
    name: 'ungrouping',
    covers: refreshCovers,
    before: async (store, queue) => {
      void store.getState().organizeGroup('part', 'Part One', [3, 4]);
      await queue.drain();
    },
    run: (s) => s.ungroupLiterary(CREATED_NODE),
  },
  {
    name: 'appending a manuscript',
    covers: refreshCovers,
    run: (s) => s.appendManuscript(makeFile('more.epub', EPUB_BYTES)),
  },
  {
    name: 'applying a preset',
    covers: refreshCovers,
    run: (s) => s.applyPreset('{"schema_version":1}'),
  },
  {
    name: 'replacing the manuscript source',
    covers: [
      'projectLifecycleSlice.ts:applyReplaceManuscript',
      'editorSlice.ts:refreshLoadedChapter',
      ...refreshCovers,
    ],
    run: (s) =>
      s.applyReplaceManuscript({
        stage_id: 'replace-1',
        expected_state_version: 0,
        source_digest: 'a'.repeat(64),
      }),
  },
  {
    name: 'paging the preview',
    covers: ['renderSlice.ts:loadPreviewWindow'],
    run: (s) => s.loadPreviewWindow(1),
  },
  {
    name: 'a switch from Text to Spread on another chapter',
    covers: ['editorSlice.ts:syncReadingPosition'],
    before: async (store, queue) => {
      void store.getState().selectNode(2, true);
      await queue.drain();
    },
    run: (s) => s.switchCanvasView('spread'),
  },
  {
    name: 'a switch from Spread to Text on another chapter',
    covers: ['editorSlice.ts:openChapterForPage'],
    before: async (store, queue) => {
      void store.getState().compileActiveVolume();
      await queue.drain();
      store.getState().setActiveSpreadPage(5);
    },
    run: (s) => s.switchCanvasView('edit'),
  },
  {
    name: 'a click on a typeset page',
    covers: ['editorSlice.ts:openChapterForPage'],
    before: async (store, queue) => {
      void store.getState().compileActiveVolume();
      await queue.drain();
    },
    run: (s) => s.jumpToPageChapter(5),
  },
  {
    name: 'an import',
    covers: ['projectLifecycleSlice.ts:syncAfterProjectLoad'],
    replacesBook: true,
    run: (s) => s.importManuscript(makeFile('other.epub', EPUB_BYTES)),
  },
  {
    name: 'a book switch',
    covers: ['bookNavigation.ts:selectVolume'],
    run: (s) => s.selectVolume(2),
  },
  {
    name: 'a tree click',
    covers: ['editorSlice.ts:selectNode'],
    run: (s) => s.selectNode(2),
  },
  {
    name: 'a Find result',
    covers: ['editorSlice.ts:jumpToBlock'],
    run: (s) => s.jumpToBlock(2, 0),
  },
  {
    name: 'reviewing a paragraph draft',
    covers: ['editorSlice.ts:revealTextBlock'],
    run: (s) => {
      s.setTextDraft('2:0', 'Unapplied text');
      return s.jumpToTextDraft();
    },
  },
  {
    name: 'showing an illustration in Text',
    covers: ['editorSlice.ts:showImageInView', 'renderSlice.ts:renderPreview'],
    before: async (store, queue) => {
      // A change made in the Illustrations dialog leaves a preview refresh owed until it closes.
      store.getState().setImagesModalOpen(true);
      await queue.drain();
      void store.getState().configureImage('figure.png', { grayscale: true });
      await queue.drain();
    },
    run: (s) => s.showImageInView('figure.png', 'edit', 2),
  },
];

interface Pick {
  name: string;
  target: 'current' | 'otherChapter' | 'otherBook';
  run: (s: StudioStore, target: { node: number; volume: number }) => Promise<unknown>;
}

const PICKS: Pick[] = [
  { name: 'a tree click', target: 'current', run: (s, t) => s.selectNode(t.node) },
  {
    name: 'a tree click that opens Text',
    target: 'current',
    run: (s, t) => s.selectNode(t.node, true),
  },
  { name: 'a Find result', target: 'current', run: (s, t) => s.jumpToBlock(t.node, 0) },
  { name: 'a book switch', target: 'otherBook', run: (s, t) => s.selectVolume(t.volume) },
  { name: 'a chapter in another book', target: 'otherChapter', run: (s, t) => s.selectNode(t.node) },
  { name: 'a Find result in another book', target: 'otherChapter', run: (s, t) => s.jumpToBlock(t.node, 0) },
];

/**
 * Target the last chapter of a book so a chapter pick and a book switch exercise
 * different destinations. Picking the book itself always opens its first chapter.
 */
function pickTarget(s: StudioStore, pick: Pick) {
  const volumes = s.structure?.volumes ?? [];
  if (pick.target !== 'current') {
    const last = volumes[volumes.length - 1];
    const other = last.volume_id === s.activeVolumeId ? volumes[0] : last;
    return { node: pick.target === 'otherBook' ? other.first_node! : other.last_node!, volume: other.volume_id };
  }
  const nodeIds = volumes.find((v) => v.volume_id === s.activeVolumeId)?.node_ids ?? [];
  return { node: nodeIds[nodeIds.length - 1], volume: s.activeVolumeId };
}

type ReplyOrder = 'in call order' | 'with the pending reply landing last';
const REPLY_ORDERS: ReplyOrder[] = ['in call order', 'with the pending reply landing last'];

/** Runs `work` alone and returns how many steps it takes to settle. */
async function countSteps(work: Work): Promise<number> {
  const { handle, store, queue } = await openFixtureBook(work);
  try {
    const done = work.run(store.getState());
    const steps = await queue.drain();
    await done;
    return steps;
  } finally {
    handle.dispose();
  }
}

/**
 * Runs `work`, makes `pick` before its step `step`, lets every reply and timer land, and returns
 * each way the screen breaks the invariant.
 */
async function pickDuring(work: Work, pick: Pick, order: ReplyOrder, step: number) {
  const { handle, store, queue } = await openFixtureBook(work);
  const s = () => store.getState();
  try {
    const done = work.run(s());
    for (let i = 0; i < step; i += 1) {
      if (!(await queue.step())) return [];
    }
    await queue.settle();
    if (order === 'with the pending reply landing last') {
      const due = queue.nextDue();
      // A pick made while only a timer is due sees the same order either way.
      if (!due) return [];
      queue.hold(due.index);
    }
    const target = pickTarget(s(), pick);
    const genAtPick = s().projectGen;
    const bookAtPick = s().activeVolumeId;
    const previewAtPick = s().chapterPreview?.node_id ?? null;
    const callsAtPick = queue.calls.length;
    const picked = pick.run(s(), target);
    await queue.drain();
    await done;
    await picked;

    const end = s();
    const at = `${pick.name} ${order} before step ${step}`;
    const broken: string[] = [];
    const moot = work.replacesBook === true && end.projectGen !== genAtPick;
    const tree = end.selectedNodeId;
    // A book picked while the work ran is opened after it, so it also wins over the work's result.
    const shown = moot ? BOOKS[1][0] : target.node;
    if (tree !== shown) broken.push(`${at}: the tree shows ${tree}, picked ${target.node}`);
    if (end.activeChapter?.node_id !== shown) {
      broken.push(`${at}: Text shows ${end.activeChapter?.node_id ?? null}, selected ${shown}`);
    }
    const typeset = Boolean(end.compiledPdfBytes && end.diagnostics);
    const preview = end.chapterPreview?.node_id ?? null;
    if (end.canvasView === 'spread' && !typeset) {
      if (preview !== shown) broken.push(`${at}: Spread shows ${preview}, selected ${shown}`);
    } else {
      // Hidden behind Text or a typeset book, the preview may still be one already on its way at
      // the pick: replies are not checked against the selection, so an old chapter's preview is
      // never left standing. A render asked for after the pick is for what is selected.
      const askedBeforePick = queue.calls
        .slice(0, callsAtPick)
        .filter((c) => c.name === 'previewChapterSvg')
        .map((c) => c.args[1]);
      // Switching books clears the old preview. Text does not request a replacement until
      // the user returns to Spread, checked below.
      const clearedOnSwitch = preview === null && bookAtPick !== end.activeVolumeId;
      if (!clearedOnSwitch && preview !== shown && preview !== previewAtPick && !askedBeforePick.includes(preview)) {
        broken.push(`${at}: the hidden preview shows ${preview}, selected ${shown}`);
      }
      if (end.canvasView === 'edit' && !typeset) {
        s().switchCanvasView('spread');
        await queue.drain();
        const back = s().chapterPreview?.node_id ?? null;
        if (back !== shown) {
          broken.push(`${at}: back in Spread it shows ${back}, selected ${shown}`);
        }
      }
    }
    const settingsBook = end.volumeSettings?.volume_id;
    const asset = end.images[0]?.asset_id;
    if (settingsBook !== end.activeVolumeId || asset !== imageForBook(end.activeVolumeId)) {
      broken.push(`${at}: book ${end.activeVolumeId} shows settings ${settingsBook} and image ${asset}`);
    }
    const printed = tree !== null && Object.values(engineBooks).some((ids) => ids.includes(tree));
    if (!moot && printed && !engineBooks[end.activeVolumeId]?.includes(tree)) {
      broken.push(`${at}: book ${end.activeVolumeId} is open, chapter ${tree} prints elsewhere`);
    }
    return broken;
  } finally {
    handle.dispose();
  }
}

describe('a pick made while earlier work is pending keeps what the screen shows', () => {
  beforeEach(() => {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] });
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  it.each(['ribbon', 'canvas', 'switch'] as const)(
    'publishes the destination with the view on every %s switch',
    async (via) => {
      const { handle, store, queue } = await openFixtureBook();
      const s = store.getState;
      const change = (view: StudioStore['canvasView']) => {
        const seen: Partial<StudioStore>[] = [];
        const stop = store.subscribe(({
          canvasView, activeSpreadPage, activeSheetIndex, selectedNodeId, activeChapter, pendingTextScrollBlock,
        }) => seen.push({
          canvasView, activeSpreadPage, activeSheetIndex, selectedNodeId, activeChapter, pendingTextScrollBlock,
        }));
        if (via === 'ribbon') {
          s().setRibbonTab(({ spread: 'design', imposed: 'print', edit: 'manuscript' } as const)[view]);
        } else if (via === 'canvas') s().setCanvasView(view);
        else s().switchCanvasView(view);
        stop();
        return seen;
      };
      try {
        void s().compileActiveVolume();
        await queue.drain();
        const third = s().diagnostics!.chapters[2]!;
        expect(third).toMatchObject({ node_id: 3, start_page: 9 });
        void s().selectNode(3, true);
        await queue.drain();
        s().setTextReadingBlock(s().projectGen, 3, 0);
        store.setState({ activeSpreadPage: 1 });
        expect(change('spread')).toMatchObject([{ canvasView: 'spread', activeSpreadPage: 9 }]);

        // In a twelve-page folio page 9 is on the back of the second sheet.
        const plan = { ...BASE_SIGNATURE_PLAN, logical_pages: 12, padded_pages: 12,
          total_sheets: 3, minimum_sheets: 3, sheets_per_sig: [3] };
        store.setState({
          activeSheetIndex: 0,
          imposedOutput: renderedSheets(s().volumeSettings!, {
            plan, outputPdfPages: 6, pdfBytes: new Uint8Array(), warnings: [],
          }),
        });
        expect(change('imposed')).toMatchObject([{ canvasView: 'imposed', activeSheetIndex: 3 }]);

        // A manual sheet turn can also change the chapter Text must fetch.
        s().setActiveSheetIndex(0);
        expect(change('edit')[0]).toMatchObject({ canvasView: 'edit', selectedNodeId: 1, activeChapter: null });
        await queue.drain();
        expect(s().activeChapter?.node_id).toBe(1);

        // The loaded chapter needs its block before Text mounts.
        void s().selectNode(3, true);
        await queue.drain();
        change('spread');
        s().setActiveSpreadPage(10);
        expect(change('edit')).toMatchObject([{
          canvasView: 'edit', activeChapter: { node_id: 3 }, pendingTextScrollBlock: { nodeId: 3, blockIndex: 1 },
        }]);

        // A different chapter must never appear under the new selection, even during a held read.
        void s().selectNode(1, true);
        await queue.drain();
        change('spread');
        s().setActiveSpreadPage(third.start_page);
        expect(s().activeChapter?.node_id).toBe(1);
        const loading = change('edit');
        expect(loading[0]).toMatchObject({
          canvasView: 'edit', selectedNodeId: 3, activeChapter: null, pendingTextScrollBlock: null,
        });
        expect(loading.every((state) => state.activeChapter === null)).toBe(true);
        await queue.drain();
        expect(s()).toMatchObject({
          activeChapter: { node_id: 3 }, pendingTextScrollBlock: { nodeId: 3, blockIndex: 0 },
        });
      } finally {
        handle.dispose();
      }
    },
  );

  /** Page three of four starts at block 150, outside the opening Text window. */
  async function pageBeyondText() {
    const book = await openFixtureBook();
    const { store, queue } = book;
    const state = store.getState;
    vi.spyOn(state().client!, 'previewChapterSvg').mockResolvedValueOnce({
      ...makePreview(LONG_CHAPTER), total_chapter_pages: 4, rendered_pages: 4, svgs: Array(4).fill('<svg/>'),
    });
    void state().selectNode(LONG_CHAPTER);
    await queue.drain();
    expect(state().activeChapter?.blocks).toHaveLength(80);
    state().setPreviewSpreadPage(3);
    return { ...book, state };
  }

  it('keeps the selected text but drops the preview scroll when Typeset lands before the read', async () => {
    const { handle, state, queue } = await pageBeyondText();
    try {
      const compile = state().compileActiveVolume();
      await queue.settle();
      expect(queue.nextDue()?.name).toBe('compileBook');
      state().switchCanvasView('edit');
      await queue.step();
      expect(state().diagnostics).not.toBeNull();
      expect(queue.nextDue()?.name).toBe('readChapter');
      await queue.drain();
      await compile;
      expect(state()).toMatchObject({
        canvasView: 'edit', selectedNodeId: LONG_CHAPTER, activeChapter: { node_id: LONG_CHAPTER },
        pendingTextScrollBlock: null, previewBusyLabel: null,
      });
      expect(state().activeChapter?.blocks[150]?.index).toBe(150);
      state().switchCanvasView('spread');
      state().switchCanvasView('edit');
      expect(state().pendingTextScrollBlock).toMatchObject({ nodeId: LONG_CHAPTER, blockIndex: 150 });
    } finally {
      handle.dispose();
    }
  });

  it.each(['view switch', 'page double-click'])(
    'keeps the chapter selected by a %s when an image change invalidates its spread',
    async (via) => {
      const { handle, store, queue } = await openFixtureBook();
      const state = store.getState;
      try {
        void state().compileActiveVolume();
        await queue.drain();
        state().setActiveSpreadPage(6);
        if (via === 'page double-click') void state().jumpToPageChapter(6);
        else state().switchCanvasView('edit');
        expect(queue.nextDue()?.name).toBe('readChapter');
        queue.hold(queue.nextDue()!.index);
        void state().configureImage('figure.png', { grayscale: true });
        await queue.drain();
        expect(state()).toMatchObject({
          canvasView: 'edit', selectedNodeId: 2, activeChapter: { node_id: 2 },
          diagnostics: null, pendingTextScrollBlock: null, previewBusyLabel: null,
        });
      } finally {
        handle.dispose();
      }
    },
  );

  it.each(['unchanged', 'manual scroll'])('a delayed page jump respects later Text navigation (%s)', async (intent) => {
    const { handle, state, queue } = await pageBeyondText();
    try {
      void state().compileActiveVolume();
      await queue.drain();
      const chapter = state().activeChapter!;
      const read = state().jumpToPageChapter(3);
      await queue.settle();
      expect(queue.nextDue()?.name).toBe('readChapter');
      queue.hold(queue.nextDue()!.index);
      expect(state().activeChapter).toBe(chapter);
      if (intent === 'manual scroll') state().setTextReadingBlock(state().projectGen, chapter.node_id, 12);
      await queue.drain();
      await read;
      if (intent === 'manual scroll') {
        expect(state().activeChapter).toBe(chapter);
        expect(state().pendingTextScrollBlock).toBeNull();
      } else {
        expect(state().activeChapter?.blocks[150]?.index).toBe(150);
        expect(state().pendingTextScrollBlock).toMatchObject({ nodeId: LONG_CHAPTER, blockIndex: 150 });
      }
    } finally {
      handle.dispose();
    }
  });

  it.each(['fresh', 'cached', 'empty', 'error', 'new pick', 'new project'])(
    'publishes only the destination of a Text jump beyond the preview window (%s)',
    async (outcome) => {
      const { handle, store, queue } = await openFixtureBook();
      const state = store.getState;
      try {
        const opening = {
          ...makePreview(LONG_CHAPTER), total_chapter_pages: 20, rendered_pages: 6, svgs: Array(6).fill('<svg/>'),
        };
        const target = { ...opening, page_offset: 11 };
        state().switchCanvasView('edit');
        await queue.drain();
        store.setState({ chapterPreview: outcome === 'cached' ? opening : makePreview(2), previewSpreadPage: 4 });
        state().setTextReadingBlock(state().projectGen, LONG_CHAPTER, 165);
        const fetch = vi.spyOn(state().client!, 'previewChapterSvg');
        if (outcome !== 'cached') fetch.mockResolvedValueOnce(opening);
        let finish!: () => void;
        fetch.mockImplementationOnce(() => new Promise((resolve, reject) => {
          finish = () => {
            if (outcome === 'error') reject(new Error('Unavailable'));
            else resolve(outcome === 'empty' ? { ...target, svgs: [], rendered_pages: 0 } : target);
          };
        }));

        const pages = new Set<number>();
        store.subscribe((s) => {
          if (s.canvasView === 'spread' && s.chapterPreview?.node_id === LONG_CHAPTER) pages.add(s.previewSpreadPage);
        });
        state().switchCanvasView('spread');
        await queue.settle();
        expect(fetch).toHaveBeenLastCalledWith(1, LONG_CHAPTER, 6, 11, true);
        expect(fetch).toHaveBeenCalledTimes(outcome === 'cached' ? 1 : 2);
        expect(state()).toMatchObject({ chapterPreview: null, previewSpreadPage: 4 });
        expect(pages.size).toBe(0);

        if (outcome === 'new pick') void state().selectNode(3);
        if (outcome === 'new project') void state().closeProject();
        await queue.drain();
        finish();
        await queue.drain();
        if (outcome === 'new pick' || outcome === 'new project') {
          expect(pages.size).toBe(0);
          expect(state().chapterPreview?.node_id).toBe(outcome === 'new pick' ? 3 : undefined);
        } else {
          const fallback = outcome === 'error' || outcome === 'empty';
          expect([...pages]).toEqual([fallback ? 1 : 12]);
          expect(state().chapterPreview).toBe(fallback ? opening : target);
        }
      } finally {
        handle.dispose();
      }
    },
  );

  it('keeps a pending tree pick when Text opens before its chapter has arrived', async () => {
    const { handle, store, queue } = await openFixtureBook();
    const state = store.getState;
    try {
      void state().compileActiveVolume();
      await queue.drain();
      void state().selectNode(3);
      expect(state().activeChapter?.node_id).toBe(1);
      state().switchCanvasView('edit');
      expect(state()).toMatchObject({ selectedNodeId: 3, activeChapter: null, canvasView: 'edit' });
      await queue.drain();
      expect(state().activeChapter?.node_id).toBe(3);
    } finally {
      handle.dispose();
    }
  });

  it('publishes the compiled page together with each tree pick, before the chapter read', async () => {
    const { handle, store, queue } = await openFixtureBook();
    const state = store.getState;
    try {
      void state().compileActiveVolume();
      await queue.drain();
      for (const node of [3, 2, 1]) {
        const page = state().diagnostics!.chapters.find((chapter) => chapter.node_id === node)!.start_page;
        const seen = new Set<number>();
        const stop = store.subscribe((s) => {
          if (s.selectedNodeId === node) seen.add(s.activeSpreadPage);
        });
        void state().selectNode(node);
        expect([...seen]).toEqual([page]);
        await queue.drain();
        expect([...seen]).toEqual([page]);
        stop();
      }
    } finally {
      handle.dispose();
    }
  });

  it.each(['edit', 'imposed'] as const)('opens a fresh or cached preview from %s at the last reading block', async (from) => {
    const { handle, store, queue } = await openFixtureBook();
    const state = store.getState;
    try {
      void state().selectNode(2);
      await queue.drain();
      void state().selectNode(LONG_CHAPTER, true);
      await queue.drain();
      expect(state().activeChapter?.blocks).toHaveLength(80);
      state().setTextReadingBlock(state().projectGen, LONG_CHAPTER, 75);
      state().switchCanvasView(from);
      expect(state()).toMatchObject({ canvasView: from, diagnostics: null, chapterPreview: { node_id: 2 } });
      vi.spyOn(state().client!, 'previewChapterSvg').mockResolvedValueOnce({
        ...makePreview(LONG_CHAPTER), total_chapter_pages: 4, rendered_pages: 4, svgs: Array(4).fill('<svg/>'),
      });
      state().switchCanvasView('spread');
      await queue.drain();
      // Block 75 starts page two of four across 300 blocks, even with only 80 loaded.
      expect(state()).toMatchObject({ chapterPreview: { node_id: LONG_CHAPTER }, previewSpreadPage: 2 });

      const preview = state().chapterPreview;
      for (const [block, page] of [[0, 1], [75, 2]]) {
        state().switchCanvasView('edit');
        await queue.drain();
        state().setTextReadingBlock(state().projectGen, LONG_CHAPTER, block);
        state().switchCanvasView(from);
        state().switchCanvasView('spread');
        await queue.drain();
        expect(state().chapterPreview).toBe(preview);
        expect(state().previewSpreadPage).toBe(page);
      }
    } finally {
      handle.dispose();
    }
  });

  it.each(['refused', 'empty'])('restores the same chapter when the deeper Text read is %s', async (failure) => {
    const { handle, state, queue } = await pageBeyondText();
    try {
      const existing = state().activeChapter;
      const read = vi.spyOn(state().client!, 'readChapter');
      if (failure === 'refused') read.mockRejectedValueOnce(new Error('Chapter unavailable'));
      else read.mockResolvedValueOnce(null!);
      state().switchCanvasView('edit');
      await queue.drain();
      expect(state().activeChapter).toBe(existing);
      expect(state().pendingTextScrollBlock).toBeNull();
      expect(state().previewBusyLabel).toBeNull();
      expect(state().lastError).not.toBeNull();
    } finally {
      handle.dispose();
    }
  });

  it('keeps the first window after a page double-click if the target window fails', async () => {
    const { handle, store, queue } = await openFixtureBook();
    const state = store.getState;
    try {
      void state().selectNode(2);
      await queue.drain();
      void state().compileActiveVolume();
      await queue.drain();
      const first = readFixtureChapter(LONG_CHAPTER);
      vi.spyOn(state().client!, 'readChapter')
        .mockResolvedValueOnce(first)
        .mockRejectedValueOnce(new Error('Target unavailable'));
      await state().jumpToPageChapter(3);
      expect(state()).toMatchObject({
        canvasView: 'edit', selectedNodeId: LONG_CHAPTER, activeChapter: first,
        pendingTextScrollBlock: null, previewBusyLabel: null, lastError: 'Target unavailable',
      });
    } finally {
      handle.dispose();
    }
  });

  it('recovers a lost first read for another chapter without ever showing the previous one', async () => {
    const { handle, store, queue } = await openFixtureBook();
    const state = store.getState;
    try {
      void state().compileActiveVolume();
      await queue.drain();
      state().setActiveSpreadPage(5);
      vi.spyOn(state().client!, 'readChapter').mockRejectedValueOnce(new TypeError('Failed to fetch'));
      const shown: number[] = [];
      store.subscribe((s) => {
        if (s.canvasView === 'edit' && s.activeChapter) shown.push(s.activeChapter.node_id);
      });
      state().switchCanvasView('edit');
      await queue.drain();
      expect(state()).toMatchObject({ selectedNodeId: 2, activeChapter: { node_id: 2 }, lastError: null });
      expect(new Set(shown)).toEqual(new Set([2]));
    } finally {
      handle.dispose();
    }
  });

  it.each(['success', 'pending read', 'failure'])('clears the old Quick Preview on switching to Spread (%s)', async (outcome) => {
    const { handle, store, queue } = await openFixtureBook();
    const state = store.getState;
    try {
      void state().selectNode(3, true);
      if (outcome !== 'pending read') await queue.drain();
      expect(state()).toMatchObject({
        canvasView: 'edit', diagnostics: null, selectedNodeId: 3, chapterPreview: { node_id: 1 },
      });
      expect(state().activeChapter?.node_id).toBe(outcome === 'pending read' ? undefined : 3);
      if (outcome === 'failure') {
        vi.spyOn(state().client!, 'previewChapterSvg').mockRejectedValueOnce(new Error('Preview unavailable'));
      }
      const seen: (number | null)[] = [];
      store.subscribe((s) => {
        if (s.canvasView === 'spread') seen.push(s.chapterPreview?.node_id ?? null);
      });
      state().switchCanvasView('spread');
      expect(seen[0]).toBeNull();
      expect(state().previewBusyLabel).not.toBeNull();
      await queue.drain();
      expect(seen).not.toContain(1);
      expect(state().previewBusyLabel).toBeNull();
      if (outcome !== 'failure') expect(state().chapterPreview?.node_id).toBe(3);
      else expect(state()).toMatchObject({ chapterPreview: null, lastError: 'Preview unavailable' });
    } finally {
      handle.dispose();
    }
  });

  it.each(WORKS)('$name: a pick made while it runs decides what is shown', async (work) => {
    const steps = await countSteps(work);
    expect(steps).toBeGreaterThan(0);
    const broken: string[] = [];
    for (const pick of PICKS) {
      for (const order of REPLY_ORDERS) {
        for (let step = 0; step < steps; step += 1) {
          broken.push(...(await pickDuring(work, pick, order, step)));
        }
      }
    }
    expect(broken).toEqual([]);
  });

  it.each(['current', 'new search', 'manual scroll', 'chapter pick'])(
    'a delayed ribbon search window respects the latest navigation (%s)',
    async (intent) => {
      const { handle, store, queue } = await openFixtureBook();
      const state = store.getState;
      try {
        state().setRibbonTab('manuscript');
        await queue.drain();
        const chapter = state().activeChapter!;
        const target = chapter.total_blocks - 1;
        expect(chapter.blocks.at(-1)!.index).toBeLessThan(target);
        let current = true;
        const read = state().jumpToBlock(chapter.node_id, target, () => current);
        await queue.settle();
        expect(queue.nextDue()?.name).toBe('readChapter');
        if (intent === 'new search') current = false;
        if (intent === 'manual scroll') state().setTextReadingBlock(state().projectGen, chapter.node_id, 0);
        if (intent === 'chapter pick') void state().selectNode(2, true);
        await queue.drain();
        await read;
        if (intent === 'current') expect(state().activeChapter?.blocks.at(-1)?.index).toBe(target);
        else if (intent === 'chapter pick') expect(state().activeChapter?.node_id).toBe(2);
        else expect(state().activeChapter).toBe(chapter);
      } finally {
        handle.dispose();
      }
    },
  );

  it.each(['preview', 'compiled'])('keeps override drafts only within the selected book (%s)', async (view) => {
    const { handle, store, queue } = await openFixtureBook();
    const state = store.getState;
    const finish = async (action: Promise<unknown>) => {
      await queue.drain();
      await action;
    };
    try {
      if (view === 'compiled') await finish(state().compileActiveVolume());
      expect(Boolean(state().compiledPdfBytes)).toBe(view === 'compiled');
      state().setInspectorOverrideDraft(1, { leading_delta_pt: 0.5 });
      state().setInspectorOverrideDraft(2, { tracking_em: 0.01 });
      const drafts = state().inspectorOverrideDrafts;
      await finish(state().selectVolume(1));
      expect(state().inspectorOverrideDrafts).toEqual(drafts);
      await finish(state().selectVolume(2));
      expect(state().inspectorOverrideDrafts).toEqual({});
    } finally {
      handle.dispose();
    }
  });

  async function openForGrouping() {
    const { handle, store, queue } = await openFixtureBook();
    const s = () => store.getState();
    const check = async (action: Promise<unknown>, book: number, leaf: number, row = CREATED_NODE) => {
      await queue.drain();
      await action;
      expect(s()).toMatchObject({
        activeVolumeId: book,
        volumeSettings: { volume_id: book },
        selectedNodeId: row,
        activeChapter: { node_id: leaf },
        chapterPreview: { node_id: row },
      });
      if (leaf === LONG_CHAPTER) expect(s().activeChapter?.blocks).toHaveLength(LOADED_BLOCKS);
    };
    return { handle, store, s, queue, check };
  }

  it.each([
    { members: [1, 2], book: 1 },
    { members: [2, 3], book: 1 },
    { members: [3, 4], book: 1 },
    { members: [4, 5], book: 2 },
  ])('a group of $members previews the divider and edits and prints its opening chapter', async ({
    members, book,
  }) => {
    const { handle, s, queue, check } = await openForGrouping();
    const opening = members[0];
    try {
      await check(s().organizeGroup('part', 'Part One', members), book, opening);
      const download = s().requestExportPdf('reading');
      await queue.drain();
      await download;
      expect(queue.calls.filter((c) => c.name === 'compileBook').map((c) => c.args[0])).toEqual([book]);
      await check(s().updateNode(CREATED_NODE, 'New title'), book, opening);
      await check(s().ungroupLiterary(CREATED_NODE), book, opening, opening);
    } finally {
      handle.dispose();
    }
  });

  it('follows the first printed chapter across exclusion, undo, redo and ungrouping', async () => {
    const { handle, s, check } = await openForGrouping();
    try {
      await check(s().organizeGroup('part', 'Part One', [3, 4]), 1, 3);
      await check(s().setNodeExcluded(3, true), 2, 4);
      await check(s().undo(), 1, 3);
      await check(s().redo(), 2, 4);
      await check(s().ungroupLiterary(CREATED_NODE), 2, 4, 4);
    } finally {
      handle.dispose();
    }
  });

  it.each(['edit', 'imposed'] as const)('returns from %s to a Part divider until its chapter is scrolled', async (from) => {
    const { handle, s, queue } = await openForGrouping();
    try {
      s().switchCanvasView('edit');
      await queue.drain();
      const grouped = s().organizeGroup('part', 'Part One', [3, 4]);
      await queue.drain();
      await grouped;
      expect(s()).toMatchObject({ canvasView: 'edit', selectedNodeId: CREATED_NODE, activeChapter: { node_id: 3 } });

      s().switchCanvasView(from);
      s().switchCanvasView('spread');
      await queue.drain();
      expect(s()).toMatchObject({ selectedNodeId: CREATED_NODE, chapterPreview: { node_id: CREATED_NODE } });

      // Reading into the opening chapter moves Spread there instead.
      s().switchCanvasView('edit');
      await queue.drain();
      s().setTextReadingBlock(s().projectGen, 3, 2);
      s().switchCanvasView(from);
      s().switchCanvasView('spread');
      await queue.drain();
      expect(s()).toMatchObject({ selectedNodeId: CREATED_NODE, chapterPreview: { node_id: 3 } });
    } finally {
      handle.dispose();
    }
  });

  it('a group whose chapters are all excluded leaves Spread on its opening chapter, with no divider asked for', async () => {
    const { handle, store, s, queue } = await openForGrouping();
    try {
      s().switchCanvasView('edit');
      await queue.drain();
      const grouped = s().organizeGroup('part', 'Part One', [3, 4]);
      await queue.drain();
      await grouped;
      // Excluding both chapters takes them out of every book.
      const structure = s().structure!;
      store.setState({
        structure: {
          ...structure,
          volumes: structure.volumes.map((v) => ({ ...v, node_ids: v.node_ids?.filter((id) => id !== 3 && id !== 4) })),
        },
      });
      const dividerAsks = () =>
        queue.calls.filter((c) => c.name === 'previewChapterSvg' && c.args[1] === CREATED_NODE).length;
      const before = dividerAsks();

      s().switchCanvasView('spread');
      await queue.drain();
      expect(dividerAsks()).toBe(before);
      expect(s()).toMatchObject({ canvasView: 'spread', selectedNodeId: CREATED_NODE, activeChapter: { node_id: 3 } });
      expect(s().chapterPreview?.node_id).not.toBe(CREATED_NODE);
    } finally {
      handle.dispose();
    }
  });
});

/** Callers that update the selection synchronously before any await, so no pick can come between. */
const SYNCHRONOUS = [
  'editorSlice.ts:jumpToSpreadPage',
  'projectLifecycleSlice.ts:resetWorkspaceState',
];

const SELECTION_FIELDS = new Set([
  'selectedNodeId',
  'activeChapter',
  'chapterPreview',
  'activeVolumeId',
]);

const SELECTION_WRITE_VERBS = new Set(['pick', 'showForPick', 'refreshInPlace']);

function storeSourceFiles(): Array<{ file: string; source: ts.SourceFile }> {
  const dir = new URL('./', import.meta.url);
  const files = readdirSync(dir).filter(
    (f) => f.endsWith('.ts') && !f.endsWith('.test.ts') && !f.startsWith('test'),
  );
  return files.map((file) => ({
    file,
    source: ts.createSourceFile(
      file,
      readFileSync(new URL(file, dir), 'utf8'),
      ts.ScriptTarget.Latest,
      true,
    ),
  }));
}

function enclosingActionName(node: ts.Node, source: ts.SourceFile): string {
  const functionName = (fn: ts.Node): string | null => {
    if ((ts.isFunctionDeclaration(fn) || ts.isMethodDeclaration(fn)) && fn.name) {
      return fn.name.getText(source);
    }
    const parent = fn.parent;
    if (parent && (ts.isVariableDeclaration(parent) || ts.isPropertyAssignment(parent))) {
      return parent.name.getText(source);
    }
    return null;
  };
  const named: string[] = [];
  for (let up = node.parent; up; up = up.parent) {
    if (ts.isFunctionLike(up)) {
      const name = functionName(up);
      if (name) named.push(name);
    }
  }
  const factory = named.length > 0 && /^create/.test(named[named.length - 1]);
  const inFactory = factory ? named.slice(0, -1) : named;
  return inFactory[inFactory.length - 1] ?? named[named.length - 1] ?? '<module>';
}

/**
 * Every store file that directly writes a selection field (`selectedNodeId`, `activeChapter`,
 * `chapterPreview`, `activeVolumeId`) via object literal, shorthand property, or property assignment.
 */
function directSelectionFieldWriters(): string[] {
  const writers = new Set<string>();
  for (const { file, source } of storeSourceFiles()) {
    const visit = (node: ts.Node) => {
      if (
        (ts.isPropertyAssignment(node) || ts.isShorthandPropertyAssignment(node)) &&
        SELECTION_FIELDS.has(node.name.getText(source))
      ) {
        writers.add(`${file}:${enclosingActionName(node, source)}`);
      } else if (
        ts.isBinaryExpression(node) &&
        node.operatorToken.kind === ts.SyntaxKind.EqualsToken &&
        ts.isPropertyAccessExpression(node.left) &&
        SELECTION_FIELDS.has(node.left.name.getText(source))
      ) {
        writers.add(`${file}:${enclosingActionName(node, source)}`);
      }
      ts.forEachChild(node, visit);
    };
    visit(source);
  }
  return [...writers].sort();
}

/**
 * Every store function that calls one of `selection.ts`'s three write verbs (`pick`,
 * `showForPick`, `refreshInPlace`).
 */
function selectionVerbCallers(): string[] {
  const callers = new Set<string>();
  for (const { file, source } of storeSourceFiles()) {
    if (file === 'selection.ts') continue;
    const visit = (node: ts.Node) => {
      if (
        ts.isCallExpression(node) &&
        ts.isPropertyAccessExpression(node.expression) &&
        node.expression.expression.getText(source) === 'selection' &&
        SELECTION_WRITE_VERBS.has(node.expression.name.getText(source))
      ) {
        callers.add(`${file}:${enclosingActionName(node, source)}`);
      }
      ts.forEachChild(node, visit);
    };
    visit(source);
  }
  return [...callers].sort();
}

// Compile-time check: SliceSet must reject direct writes to every selection key.
export function _assertSliceSetRejectsSelectionKeys(set: SliceSet) {
  // @ts-expect-error selectedNodeId is owned exclusively by selection.ts
  set({ selectedNodeId: 1 });
  // @ts-expect-error activeChapter is owned exclusively by selection.ts
  set({ activeChapter: null });
  // @ts-expect-error chapterPreview is owned exclusively by selection.ts
  set({ chapterPreview: null });
  // @ts-expect-error activeVolumeId is owned exclusively by selection.ts
  set({ activeVolumeId: 2 });
}

describe('selection state has one type-enforced writer and every caller is swept', () => {
  it('allows only selection.ts to write any of the four selection fields directly', () => {
    const writers = directSelectionFieldWriters();
    expect(writers.length).toBeGreaterThan(0);
    expect(writers.every((w) => w.startsWith('selection.ts:'))).toBe(true);
    expect(writers).toEqual([
      'selection.ts:<module>',
      'selection.ts:pick',
      'selection.ts:refreshInPlace',
      'selection.ts:showForPick',
    ]);
  });

  it('lists each caller of selection write verbs under a work above or as synchronous', () => {
    const covered = new Set([...SYNCHRONOUS, ...WORKS.flatMap((w) => w.covers)]);
    expect(selectionVerbCallers()).toEqual([...covered].sort());
  });
});

describe('a book picked while the books are being renumbered', () => {
  beforeEach(() => {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] });
  });
  afterEach(() => {
    vi.useRealTimers();
  });
  /** Splits book 1 `[1, 2, 3]` at chapter 2, so book 2 `[4, 5]` becomes book 3. */
  const split = WORKS.find((w) => w.name === 'splitting a book at a chapter')!;
  const view = (s: StudioStore) => ({
    book: s.activeVolumeId,
    holds: engineBooks[s.activeVolumeId],
    tree: s.selectedNodeId,
    text: s.activeChapter?.node_id,
    spread: s.chapterPreview?.node_id,
  });
  /** Chapters the store read or rendered from call `from` on. */
  const chaptersAsked = (queue: ReplyQueue, from: number) =>
    queue.calls
      .slice(from)
      .filter((c) => c.name === 'readChapter' || c.name === 'previewChapterSvg')
      .map((c) => (c.name === 'readChapter' ? c.args[0] : c.args[1]));

  it('waits and changes nothing until the work is done', async () => {
    const { handle, store, queue } = await openFixtureBook(split);
    const s = () => store.getState();
    let finished = false;
    const done = Promise.resolve(split.run(s())).then(() => {
      finished = true;
    });
    await queue.settle();
    const picked = s().selectVolume(2);
    const callsAtPick = queue.calls.length;
    await queue.settle();
    while (!finished) {
      expect(s().activeVolumeId).toBe(1);
      expect(s().pendingVolumeId).toBe(2);
      expect(s().selectedNodeId).toBe(LONG_CHAPTER);
      expect(chaptersAsked(queue, callsAtPick)).not.toContain(4);
      if (!(await queue.step())) break;
    }
    await queue.drain();
    await done;
    await picked;
    expect(s().pendingVolumeId).toBeNull();
    expect(view(s())).toEqual({ book: 3, holds: [4, 5], tree: 4, text: 4, spread: 4 });
    handle.dispose();
  });

  it('opens the later of two books picked meanwhile and drops the earlier', async () => {
    const { handle, store, queue } = await openFixtureBook(split);
    const s = () => store.getState();
    const done = split.run(s());
    await queue.settle();
    const callsAtPick = queue.calls.length;
    const first = s().selectVolume(2);
    expect(s().pendingVolumeId).toBe(2);
    const second = s().selectVolume(1);
    expect(s().pendingVolumeId).toBe(1);
    await queue.drain();
    await Promise.all([done, first, second]);
    expect(s().pendingVolumeId).toBeNull();
    expect(view(s())).toEqual({ book: 1, holds: [1], tree: 1, text: 1, spread: 1 });
    expect(chaptersAsked(queue, callsAtPick)).not.toContain(4);
    handle.dispose();
  });

  it('keeps a chapter picked after the book and drops the book pick', async () => {
    const { handle, store, queue } = await openFixtureBook(split);
    const s = () => store.getState();
    const done = split.run(s());
    await queue.settle();
    const book = s().selectVolume(2);
    expect(s().pendingVolumeId).toBe(2);
    const chapter = s().selectNode(3);
    expect(s().pendingVolumeId).toBeNull();
    await queue.drain();
    await Promise.all([done, book, chapter]);
    expect(s().pendingVolumeId).toBeNull();
    expect(view(s())).toEqual({ book: 2, holds: [2, 3], tree: 3, text: 3, spread: 3 });
    handle.dispose();
  });

  it('leaves the entire partition intact if bulk exclusion would discard one book', async () => {
    const { handle, store, queue } = await openFixtureBook(split);
    const s = () => store.getState();
    const preparing = s().splitVolumeAtNode(3);
    await queue.drain();
    await preparing;
    const before = s().structure;
    const calls = queue.calls.length;
    const excluding = s().excludeBoilerplate();
    await queue.drain();
    await excluding;
    expect(s().structure).toBe(before);
    expect(s().lastToast).toContain('Split into Books');
    expect(queue.calls.slice(calls).some((c) => c.name === 'setPhysicalSplits')).toBe(false);
    handle.dispose();
  });

  it('drops the pick when no chapter of the picked book is left in a book', async () => {
    const work = WORKS.find((w) => w.name === 'removing a book through explicit splits')!;
    const { handle, store, queue } = await openFixtureBook(work);
    const s = () => store.getState();
    const done = work.run(s());
    await queue.settle();
    const picked = s().selectVolume(2);
    expect(s().pendingVolumeId).toBe(2);
    await queue.drain();
    await Promise.all([done, picked]);
    expect(s().pendingVolumeId).toBeNull();
    expect(view(s())).toEqual({ book: 1, holds: [1, 2, 3], tree: 1, text: 1, spread: 1 });
    handle.dispose();
  });

  it('drops the pick when another book is loaded meanwhile', async () => {
    const { handle, store, queue } = await openFixtureBook(split);
    const s = () => store.getState();
    const done = split.run(s());
    await queue.settle();
    const picked = s().selectVolume(2);
    expect(s().pendingVolumeId).toBe(2);
    // Closing explicitly discards the outstanding change. A normal Open now
    // waits for the change and asks before it can replace the book.
    const closed = s().closeProject();
    const loaded = s().importManuscript(makeFile('other.epub', EPUB_BYTES));
    await queue.drain();
    await Promise.all([done, picked, closed, loaded]);
    expect(s().pendingVolumeId).toBeNull();
    expect(s().activeVolumeId).toBe(1);
    expect(s().selectedNodeId).toBe(1);
    handle.dispose();
  });

  it('holds book picks during applyPreset and applyReplaceManuscript with pendingVolumeId', async () => {
    for (const workName of ['applying a preset', 'replacing the manuscript source']) {
      const work = WORKS.find((w) => w.name === workName)!;
      const { handle, store, queue } = await openFixtureBook(work);
      const s = () => store.getState();
      let finished = false;
      const done = Promise.resolve(work.run(s())).then(() => {
        finished = true;
      });
      await queue.settle();
      const picked = s().selectVolume(2);
      expect(s().pendingVolumeId).toBe(2);
      expect(s().activeVolumeId).toBe(1);
      while (!finished) {
        expect(s().activeVolumeId).toBe(1);
        expect(s().pendingVolumeId).toBe(2);
        if (!(await queue.step())) break;
      }
      await queue.drain();
      await Promise.all([done, picked]);
      expect(s().pendingVolumeId).toBeNull();
      expect(view(s())).toEqual({ book: 2, holds: [4, 5], tree: 4, text: 4, spread: 4 });
      handle.dispose();
    }
  });

  it('keeps a queued book switch intact when an earlier deferred Design-to-Manuscript read settles during a structural exclusion', async () => {
    const { handle, store, queue } = await openFixtureBook();
    const s = () => store.getState();
    try {
      const compiled = s().compileActiveVolume();
      await queue.drain();
      await compiled;

      // Start a deferred Design -> Manuscript read for Chapter 2 (held on the queue).
      const ch2 = s().diagnostics!.chapters.find((c) => c.node_id === 2)!;
      s().setRibbonTab('design');
      s().setActiveSpreadPage(ch2.start_page);
      s().setRibbonTab('manuscript');
      await queue.settle();
      expect(queue.nextDue()?.name).toBe('readChapter');

      // Hold a structural exclusion and queue a switch to Book 2 while the earlier read is pending.
      const excluded = s().setNodeExcluded(3, true);
      await queue.settle();
      const picked = s().selectVolume(2);
      expect(s().pendingVolumeId).toBe(2);

      // Step ONLY the earlier deferred readChapter(2): it must abort without clearing pendingVolumeId
      // or bumping userNodeSeq to cancel Book 2.
      expect(await queue.step()).toBe(true);
      expect(s().pendingVolumeId).toBe(2);
      expect(s().activeVolumeId).toBe(1);

      await queue.drain();
      await Promise.all([excluded, picked]);
      expect(s().pendingVolumeId).toBeNull();
      expect(view(s())).toEqual({ book: 2, holds: [4, 5], tree: 4, text: 4, spread: 4 });
    } finally {
      handle.dispose();
    }
  });

  it('follows the open book across renumbering when an earlier book is emptied', async () => {
    const mergeEmpty = WORKS.find(
      (w) => w.name === 'merging the only chapter of a book with the previous one',
    )!;
    const { handle, store, queue } = await openFixtureBook(mergeEmpty);
    const s = () => store.getState();
    // Open Book 3 ([5]) before Book 2 ([4]) is emptied by merging chapter 4 into chapter 3.
    const open3 = s().selectVolume(3);
    await queue.drain();
    await open3;
    expect(s().activeVolumeId).toBe(3);

    const done = mergeEmpty.run(s());
    await queue.drain();
    await done;
    // Book 3 ([5]) renumbered to Book 2 and stayed open instead of snapping back to Book 1.
    expect(s().activeVolumeId).toBe(2);
    expect(engineBooks[s().activeVolumeId]).toEqual([5]);
    handle.dispose();
  });

  it('falls back to the merge target when the selected merged chapter disappears', async () => {
    const mergeWork = WORKS.find((w) => w.name === 'merging a chapter with the previous one')!;
    const { handle, store, queue } = await openFixtureBook(mergeWork);
    const s = () => store.getState();
    // Select Chapter 3, then merge Chapter 3 into Chapter 2: fallback must be Chapter 2, not Book 1's first_node (1).
    const pick3 = s().selectNode(3, true);
    await queue.drain();
    await pick3;
    expect(s().selectedNodeId).toBe(3);

    const merged = s().mergeNodeWithPrevious(3);
    await queue.drain();
    await merged;
    expect(s().selectedNodeId).toBe(2);
    expect(s().activeChapter?.node_id).toBe(2);
    handle.dispose();
  });

  it.each(['getVolumeSettings', 'inspectImages'] as const)(
    'checks the print pass before exporting a cached book after %s failed on switch',
    async (read) => {
      const client = fixtureClient();
      const load = client.getVolumeSettings;
      client.getVolumeSettings = async (id) => {
        const settings = await load(id);
        return {
          ...settings,
          compiled_signature_plan: BASE_SIGNATURE_PLAN,
          imposition: { ...settings.imposition, duplex_mode: id === 1 ? 'backs_only' : 'duplex' },
        };
      };
      const triggerDownload = vi.fn();
      const handle = createStudioStore({
        createClient: async () => client, localStorage: null, sessionStorage: null, triggerDownload,
      });
      const s = handle.store.getState;
      try {
        await s().connectClient();
        await s().importManuscript(FIXTURE_EPUB_FILE);
        await s().compileActiveVolume();
        await s().selectVolume(2);
        vi.spyOn(client, read).mockRejectedValueOnce(new Error('offline'));
        await s().selectVolume(1);
        expect(s().volumeSettings).toBeNull();
        expect(s().diagnostics).not.toBeNull();
        vi.spyOn(client, 'getVolumeSettings').mockRejectedValueOnce(new Error('offline'));
        await s().requestExportPdf('imposed');
        expect(triggerDownload).not.toHaveBeenCalled();
        await s().requestExportPdf('imposed');
        await answerPrintCheck(s);
        expect(s().volumeSettings?.imposition.duplex_mode).toBe('backs_only');
        expect(triggerDownload).toHaveBeenCalledTimes(1);
        expect(triggerDownload.mock.calls[0]?.[1]).toContain('-backs-');
      } finally {
        handle.dispose();
      }
    },
  );

  it.each([
    ['cached', 'getVolumeSettings'],
    ['evicted', 'inspectImages'],
    ['sheets', 'readChapter'],
    ['sheets', 'compileBook'],
    ['low_memory', 'inspectImages'],
    ['low_memory', 'imposePdf'],
  ] as const)('reselecting a book keeps its pending load (%s, %s)', async (mode, reply) => {
    const client = fixtureClient();
    const settings = client.getVolumeSettings;
    const sheets = mode === 'sheets' || mode === 'low_memory';
    client.getVolumeSettings = async (id) => ({
      ...await settings(id),
      compiled_signature_plan: id === 1 && mode !== 'evicted' ? BASE_SIGNATURE_PLAN : null,
    });
    const handle = createStudioStore({
      createClient: async () => client, localStorage: null, sessionStorage: null,
      triggerDownload: NOOP_DOWNLOAD,
    });
    const s = handle.store.getState;
    try {
      await s().connectClient();
      await s().importManuscript(FIXTURE_EPUB_FILE);
      if (mode === 'low_memory') s().setMemoryProfile('low_memory');
      await s().compileActiveVolume();
      await s().selectVolume(2);
      if (sheets) {
        s().setCanvasView('imposed');
        await s().imposeActiveVolume();
      }
      const queue = createReplyQueue(client);
      const switching = s().selectVolume(1);
      const incoming = s();
      while (queue.nextDue()?.name !== reply) {
        if (!(await queue.step())) throw new Error(`Missing ${reply}`);
      }
      queue.hold(queue.nextDue()!.index);
      const repeated = s().selectVolume(1);
      await queue.drain();
      await Promise.all([switching, repeated]);

      expect(queue.calls.filter((call) => call.name === 'inspectImages')).toHaveLength(1);
      expect(s().volumeSettings?.volume_id).toBe(1);
      expect(s().images[0]?.asset_id).toBe(imageForBook(1));
      expect(s().activeChapter?.node_id).toBe(1);
      if (mode === 'evicted') {
        expect(s().compiledPdfBytes).toBeNull();
        expect(s().chapterPreview?.node_id).toBe(1);
      } else if (sheets) {
        expect(s().imposedOutput).not.toBeNull();
      } else {
        expect(s().compiledPdfBytes).not.toBeNull();
      }
      expect(incoming.volumeSettings).toBeNull();
      expect(incoming.images).toEqual([]);
      expect(incoming.chapterPreview).toBeNull();
      expect(incoming.activeChapter).toBeNull();
    } finally {
      handle.dispose();
    }
  });

  it('clears the previous book preview when an evicted cached compile is dropped after a mid-switch chapter pick', async () => {
    let book2Compiled = true;
    const baseClient = fixtureClient();
    const baseGetSettings = baseClient.getVolumeSettings;
    baseClient.getVolumeSettings = async (volId: number) => {
      const settings = await baseGetSettings(volId);
      return {
        ...settings,
        volume_id: volId,
        compiled_signature_plan: volId === 2 && book2Compiled ? BASE_SIGNATURE_PLAN : null,
      };
    };
    const handle = createStudioStore({
      createClient: async () => baseClient,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: NOOP_DOWNLOAD,
    });
    const { store } = handle;
    const s = () => store.getState();
    await s().connectClient();
    await s().importManuscript(FIXTURE_EPUB_FILE);
    // Compile Book 2 so it enters the client-side compiled volume cache, then switch back to Book 1.
    await s().selectVolume(2);
    await s().compileActiveVolume();
    await s().selectVolume(1);
    expect(s().chapterPreview?.node_id).toBe(1);

    // Simulate the engine evicting Book 2's compiled artifact while it is still in compiledByVol.
    book2Compiled = false;
    const queue = createReplyQueue(baseClient);
    const switching = s().selectVolume(2);
    await queue.settle();
    // While getVolumeSettings(2) is still pending, Book 2 looks compiled from cache; user picks Chapter 5.
    const picking = s().selectNode(5);
    await queue.settle();
    // Deliver getVolumeSettings(2) and inspectImages(2): stale Book 1 preview must clear immediately!
    let sawEvicted = false;
    while (queue.nextDue()) {
      const due = queue.nextDue()!;
      await queue.step();
      if (due.name === 'inspectImages') {
        sawEvicted = true;
        expect(s().diagnostics).toBeNull();
        expect(s().chapterPreview).toBeNull();
        break;
      }
    }
    expect(sawEvicted).toBe(true);
    await queue.drain();
    await Promise.all([switching, picking]);
    // Once settled in Spread view, Chapter 5 is shown (never Book 1's Chapter 1).
    expect(s().activeVolumeId).toBe(2);
    expect(s().selectedNodeId).toBe(5);
    expect(s().activeChapter?.node_id).toBe(5);
    expect(s().chapterPreview?.node_id).toBe(5);
    handle.dispose();
  });
});
