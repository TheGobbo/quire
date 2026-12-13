import { readdirSync, readFileSync } from 'node:fs';
import ts from 'typescript';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { ChapterView, StructureReport } from '@/client/types';
import { createStudioStore } from './createStudioStore';
import { BASE_SIGNATURE_PLAN, makeTestImageDiagnostic } from './testFixtures';
import {
  createMockClient,
  createReplyQueue,
  makeEpubReport,
  makeFile,
  type ReplyQueue,
} from './testHarness';
import type { StudioStore } from './types';

/*
 * Once the user has picked a chapter or a book, work started before that pick never changes which
 * chapter or book the tree, the Text view or the Spread preview show. It may only replace an open
 * chapter with a newer read of the same chapter, or render the preview for what is selected now.
 *
 * Every work below runs once alone to count its steps (a reply landing, or a timer firing). Then,
 * for every step, it runs again from a fresh book with a pick made just before that step, in two
 * reply orders: replies in call order, and the reply due at the pick kept back until all else has
 * landed. A new await inside a covered writer is a new step, so it is swept without a test change.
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

function fixtureReport(): StructureReport {
  const base = makeEpubReport();
  const ids = Object.values(BOOKS).flat();
  return makeEpubReport({
    total_nodes: ids.length,
    chapter_count: ids.length,
    undo_depth: 3,
    redo_depth: 1,
    tree: ids.map((id) => ({
      ...base.tree[1],
      id,
      title: `Chapter ${id}`,
      can_merge_with_previous: id > 1,
    })),
    volumes: Object.entries(BOOKS).map(([vol, nodeIds]) => ({
      ...base.volumes[0],
      volume_id: Number(vol),
      title: `Book ${vol}`,
      first_node: nodeIds[0],
      last_node: nodeIds[nodeIds.length - 1],
      node_ids: nodeIds,
    })),
    boilerplate_candidates: [
      { node_id: 3, title: 'Chapter 3', kind: 'chapter', word_count: 20, reason: 'copyright' },
    ],
  });
}

function readFixtureChapter(nodeId: number, offset = 0, limit = 80): ChapterView {
  const total = nodeId === LONG_CHAPTER ? LONG_CHAPTER_BLOCKS : 3;
  const end = Math.min(total, offset + limit);
  return {
    node_id: nodeId,
    title: `Chapter ${nodeId}`,
    kind: 'chapter',
    word_count: 600,
    total_blocks: total,
    blocks: Array.from({ length: Math.max(0, end - offset) }, (_, i) => ({
      index: offset + i,
      kind: 'paragraph' as const,
      text: `Paragraph ${offset + i} of chapter ${nodeId}.`,
    })),
  };
}

function fixtureClient() {
  return createMockClient({
    importManuscript: vi.fn(async () => fixtureReport()),
    appendManuscript: vi.fn(async () => fixtureReport()),
    inspectStructure: vi.fn(async () => fixtureReport()),
    readChapter: vi.fn(async (nodeId: number, offset?: number, limit?: number) =>
      readFixtureChapter(nodeId, offset, limit),
    ),
    replaceText: vi.fn(async (opts) => ({
      dry_run: opts.dryRun,
      replacements: 2,
      affected_nodes: [LONG_CHAPTER],
      by_node: [],
      samples: [],
      samples_total: 0,
      state_version: 1,
    })),
    applySmartTypography: vi.fn(async (opts) => ({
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
    })),
    setNodeExcluded: vi.fn(async (_nodeId: number, exclude: boolean) => exclude),
    inspectImages: vi.fn(async () => [makeTestImageDiagnostic()]),
    compileBook: vi.fn(async (volId: number) => {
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
    }),
  });
}

type Store = ReturnType<typeof createStudioStore>['store'];

interface Work {
  name: string;
  /** Store functions that write the selection on this work's path (see the writer list test). */
  covers: string[];
  /** Brings the open book to the state the work starts from, after the common opening. */
  before?: (store: Store, queue: ReplyQueue) => Promise<void>;
  run: (s: StudioStore) => Promise<unknown> | void;
  /**
   * The work selects its own result, even over a pick made while it ran: a merge or a split
   * selects the chapter it made, a new group is selected without opening anything.
   */
  selects?: { node: number; opensText: boolean };
  /** The work sets which book is open after it renumbers the books, even over a book switch. */
  choosesBook?: boolean;
  /** The work loads a new book and opens its first chapter, so a pick on the old book is moot. */
  replacesBook?: boolean;
}

/** Opens Text on chapter 1 with more blocks loaded than one read, then returns to Spread. */
async function openFixtureBook(work: Work) {
  const client = fixtureClient();
  const handle = createStudioStore({
    createClient: async () => client,
    localStorage: null,
    sessionStorage: null,
    triggerDownload: vi.fn(),
  });
  const queue = createReplyQueue(client);
  const { store } = handle;
  const s = () => store.getState();
  void s().connectClient();
  await queue.drain();
  void s().importManuscript(makeFile('book.epub', EPUB_BYTES));
  await queue.drain();
  void s().jumpToBlock(LONG_CHAPTER, LOADED_BLOCKS - 20);
  await queue.drain();
  s().switchCanvasView('spread');
  await queue.drain();
  if (work.before) await work.before(store, queue);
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
    covers: ['editorSlice.ts:runHistoryStep', ...refreshCovers],
    run: (s) => s.undo(),
  },
  {
    name: 'Redo',
    covers: ['editorSlice.ts:runHistoryStep', ...refreshCovers],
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
    covers: ['structureSlice.ts:updateNode', ...refreshCovers],
    run: (s) => s.updateNode(LONG_CHAPTER, 'Renamed'),
  },
  {
    name: 'setting the book splits',
    covers: refreshCovers,
    choosesBook: true,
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
    choosesBook: true,
    run: (s) => s.splitVolumeAtNode(2),
  },
  {
    name: 'excluding boilerplate',
    covers: refreshCovers,
    choosesBook: true,
    run: (s) => s.excludeBoilerplate(),
  },
  {
    name: 'merging a chapter with the previous one',
    covers: ['structureSlice.ts:changeChapterBoundary', ...refreshCovers],
    selects: { node: 1, opensText: true },
    run: (s) => s.mergeNodeWithPrevious(2),
  },
  {
    name: 'splitting a chapter at a heading',
    covers: ['structureSlice.ts:changeChapterBoundary', ...refreshCovers],
    selects: { node: CREATED_NODE, opensText: true },
    run: (s) => s.splitChapterAtHeading(2, 1),
  },
  {
    name: 'grouping chapters',
    covers: [
      'structureSlice.ts:organizeGroup',
      'projectLifecycleSlice.ts:refreshStructureAndSettings',
    ],
    selects: { node: CREATED_NODE, opensText: false },
    run: (s) => s.organizeGroup('part', 'Part One', [2, 3]),
  },
  {
    name: 'ungrouping',
    covers: [
      'structureSlice.ts:ungroupLiterary',
      'projectLifecycleSlice.ts:refreshStructureAndSettings',
    ],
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
    covers: ['projectLifecycleSlice.ts:selectVolume'],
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
  switchesBook: boolean;
  run: (s: StudioStore, target: { node: number; volume: number }) => Promise<unknown>;
}

const PICKS: Pick[] = [
  { name: 'a tree click', switchesBook: false, run: (s, t) => s.selectNode(t.node) },
  {
    name: 'a tree click that opens Text',
    switchesBook: false,
    run: (s, t) => s.selectNode(t.node, true),
  },
  { name: 'a Find result', switchesBook: false, run: (s, t) => s.jumpToBlock(t.node, 0) },
  { name: 'a book switch', switchesBook: true, run: (s, t) => s.selectVolume(t.volume) },
];

/** The last chapter of the open book, or the first chapter of the other book for a switch. */
function pickTarget(s: StudioStore, pick: Pick) {
  if (pick.switchesBook) {
    const volume = s.activeVolumeId === 1 ? 2 : 1;
    return { node: BOOKS[volume][0], volume };
  }
  const nodeIds = BOOKS[s.activeVolumeId];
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
    const own = work.selects;
    const tree = end.selectedNodeId;
    const treeOk = moot ? tree === BOOKS[1][0] : tree === target.node || tree === own?.node;
    if (!treeOk) broken.push(`${at}: the tree shows ${tree}, picked ${target.node}`);
    // A group the work selects opens nothing, so Text keeps the chapter picked before it.
    const shown = own && tree === own.node && !own.opensText ? target.node : tree;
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
      if (preview !== shown && preview !== previewAtPick && !askedBeforePick.includes(preview)) {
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
    // A node the mock engine creates belongs to no fixture book.
    if (tree !== null && tree !== CREATED_NODE && !BOOKS[end.activeVolumeId]?.includes(tree)) {
      broken.push(`${at}: the tree shows ${tree} while book ${end.activeVolumeId} is open`);
    }
    if (pick.switchesBook && !work.choosesBook && !moot && end.activeVolumeId !== target.volume) {
      broken.push(`${at}: book ${end.activeVolumeId} is open, picked ${target.volume}`);
    }
    return broken;
  } finally {
    handle.dispose();
  }
}

const IN_ORDER = 'a book switch in call order before step';
const LANDING_LAST = 'a book switch with the pending reply landing last before step';
const BOOK_RENUMBERED_OVER_A_SWITCH = [
  `${IN_ORDER} 0: the tree shows 4 while book 1 is open`,
  `${IN_ORDER} 1: Text shows 1, selected 4`,
  `${IN_ORDER} 1: the tree shows 4 while book 1 is open`,
  `${LANDING_LAST} 0: the tree shows 4 while book 1 is open`,
  `${LANDING_LAST} 1: the tree shows 4 while book 1 is open`,
];

/**
 * Races still open. A merge or a split at a heading selects its own result, and a book split or a
 * boilerplate exclusion sets the open book after it renumbers the books, each without a pick of its
 * own; so a book switch made while it runs leaves the tree, Text and the open book on different
 * books. Closing them needs a decision on which side wins. Until then this list keeps each one in
 * view, and the test fails when one closes or another opens.
 */
const OPEN_RACES: Record<string, string[]> = {
  'setting the book splits': BOOK_RENUMBERED_OVER_A_SWITCH,
  'splitting a book at a chapter': BOOK_RENUMBERED_OVER_A_SWITCH,
  'excluding boilerplate': BOOK_RENUMBERED_OVER_A_SWITCH,
  'merging a chapter with the previous one': [
    `${IN_ORDER} 0: the tree shows 1 while book 2 is open`,
    `${IN_ORDER} 1: the tree shows 1 while book 2 is open`,
    `${IN_ORDER} 2: Text shows 4, selected 1`,
    `${IN_ORDER} 2: Spread shows 4, selected 1`,
    `${IN_ORDER} 2: the tree shows 1 while book 2 is open`,
    `${IN_ORDER} 3: Text shows 4, selected 1`,
    `${IN_ORDER} 3: Spread shows 4, selected 1`,
    `${IN_ORDER} 3: the tree shows 1 while book 2 is open`,
    `${LANDING_LAST} 0: the tree shows 1 while book 2 is open`,
    `${LANDING_LAST} 1: the tree shows 1 while book 2 is open`,
    `${LANDING_LAST} 2: the tree shows 1 while book 2 is open`,
    `${LANDING_LAST} 3: the tree shows 1 while book 2 is open`,
  ],
  'splitting a chapter at a heading': [
    `${IN_ORDER} 2: Text shows 4, selected ${CREATED_NODE}`,
    `${IN_ORDER} 2: Spread shows 4, selected ${CREATED_NODE}`,
    `${IN_ORDER} 3: Text shows 4, selected ${CREATED_NODE}`,
    `${IN_ORDER} 3: Spread shows 4, selected ${CREATED_NODE}`,
  ],
};

describe('a pick made while earlier work is pending keeps what the screen shows', () => {
  beforeEach(() => {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] });
  });
  afterEach(() => {
    vi.useRealTimers();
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
    expect(broken).toEqual(OPEN_RACES[work.name] ?? []);
  });
});

/** Writers that set the selection before any await, so no pick can come between. */
const SYNCHRONOUS = [
  'createStudioStore.ts:createStudioStore',
  'projectLifecycleSlice.ts:projectResetBasePatch',
  'projectLifecycleSlice.ts:resetWorkspaceState',
];

const SELECTION_FIELDS = new Set([
  'selectedNodeId',
  'activeChapter',
  'chapterPreview',
  'activeVolumeId',
]);

/**
 * Names each store function that writes a selection field as `file:function`, by the outermost
 * named function inside the module's factory, so a helper closure counts as its action.
 */
function selectionWriters(): string[] {
  const dir = new URL('./', import.meta.url);
  const files = readdirSync(dir).filter(
    (f) => f.endsWith('.ts') && !f.endsWith('.test.ts') && !f.startsWith('test'),
  );
  const writers = new Set<string>();
  for (const file of files) {
    const source = ts.createSourceFile(
      file,
      readFileSync(new URL(file, dir), 'utf8'),
      ts.ScriptTarget.Latest,
      true,
    );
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
    const writerOf = (node: ts.Node): string => {
      const named: string[] = [];
      for (let up = node.parent; up; up = up.parent) {
        if (ts.isFunctionLike(up)) {
          const name = functionName(up);
          if (name) named.push(name);
        }
      }
      // The outermost name is the module's factory when the write sits inside one.
      const factory = named.length > 0 && /^create/.test(named[named.length - 1]);
      const inFactory = factory ? named.slice(0, -1) : named;
      return inFactory[inFactory.length - 1] ?? named[named.length - 1] ?? '<module>';
    };
    const visit = (node: ts.Node) => {
      if (
        (ts.isPropertyAssignment(node) || ts.isShorthandPropertyAssignment(node)) &&
        SELECTION_FIELDS.has(node.name.getText(source))
      ) {
        writers.add(`${file}:${writerOf(node)}`);
      }
      ts.forEachChild(node, visit);
    };
    visit(source);
  }
  return [...writers].sort();
}

describe('every store writer of the selection is swept', () => {
  it('lists each writer under a work above or as writing before any await', () => {
    const covered = new Set([...SYNCHRONOUS, ...WORKS.flatMap((w) => w.covers)]);
    expect(selectionWriters()).toEqual([...covered].sort());
  });
});
