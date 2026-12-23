import { expect, onTestFinished, vi } from 'vitest';
import type { ImpositionSpec, QuireClient, SignaturePlan, VolumeSettingsView } from '@/client/types';
import { decodeOutputSide } from '@/features/canvas/spreadMath';
import { createStudioStore } from './createStudioStore';
import { BASE_SIGNATURE_PLAN, makeTestVolumeSettings, TEST_IMPOSITION_DEFAULTS } from './testFixtures';
import { createMockClient, makeEpubReport, makeFile, makePreview, makeSplitPlan } from './testHarness';

/** A chapter by node id with its first and last printed page. One with no pages is left out. */
export type PrintedChapter = readonly [nodeId: number, first?: number, last?: number];

/** A 16-page book on four quarto sheets: Sheet 2 Front prints [3, 14], Sheet 2 Back [4, 13]. */
export const SIXTEEN_PAGES: PrintedChapter[] = [[1, 3, 8], [2, 9, 12], [3, 13, 16]];

/** The PDF of `pages` printed pages. Two PDFs of the same length are the same file. */
export const pdfOf = (pages: number) => new Uint8Array([0x25, 0x50, 0x44, 0x46, pages]);

function signaturePlan(totalPages: number, range: string | null | undefined): SignaturePlan {
  const all = Array.from({ length: totalPages }, (_, i) => i);
  const [from, to] = range?.split('-').map(Number) ?? [];
  const printed = range?.startsWith('!')
    ? all.filter((i) => i !== Number(range.slice(1)) - 1)
    : all.slice(from ? from - 1 : 0, to);
  const sheets = Math.ceil(printed.length / 4);
  const signatures = Math.ceil(sheets / 4);
  const padded = sheets * 4;
  return {
    ...BASE_SIGNATURE_PLAN,
    logical_pages: printed.length,
    padded_pages: padded,
    blank_pages: padded - printed.length,
    trailing_blank_pages: padded - printed.length,
    sheets_per_sig: Array.from({ length: signatures }, (_, i) => Math.ceil((sheets - i) / signatures)),
    minimum_sheets: sheets,
    total_sheets: sheets,
    ...(range && { source_page_indices: printed }),
  };
}

/**
 * Keeps the reply of the next `method` call (about `id`, when given) until `release`. The mock
 * runs at once, so the engine changes in request order and only the answer is late.
 */
export function holdReply(client: QuireClient, method: keyof QuireClient, id?: number) {
  const slots = client as unknown as Record<string, (...args: unknown[]) => Promise<unknown>>;
  const answer = slots[method];
  let release!: () => void;
  let enter!: () => void;
  const gate = new Promise<void>((resolve) => { release = resolve; });
  const entered = new Promise<void>((resolve) => { enter = resolve; });
  slots[method] = async (...args) => {
    if (id !== undefined && args[0] !== id) return answer(...args);
    slots[method] = answer;
    const reply = await answer(...args);
    enter();
    await gate;
    return reply;
  };
  return { entered, release };
}

/**
 * The Studio on an engine that prints `books` on real page and sheet numbers. Every write advances
 * the state version and the undo history as the core does. A test whose write moves pages sets
 * `engine.books` to the new layout first.
 */
export async function openPagedBook(
  books: PrintedChapter[][],
  { blocks = {}, createClient = createMockClient }: {
    blocks?: Record<number, number>;
    createClient?: (overrides: Partial<QuireClient>) => QuireClient;
  } = {},
) {
  const engine = { books, version: 1 };
  const history: VolumeSettingsView[] = [];
  const settings = new Map(books.map((_, i) => [i + 1, { ...makeTestVolumeSettings(), volume_id: i + 1 }]));
  const blocksOf = (nodeId: number) => blocks[nodeId] ?? 20;
  const printed = (volume: number) =>
    engine.books[volume - 1].flatMap(([id, first, last]) => (first && last ? [{ id, first, last }] : []));
  const totalPages = (volume: number) => Math.max(...printed(volume).map(({ last }) => last));
  const planOf = (volume: number) =>
    signaturePlan(totalPages(volume), settings.get(volume)!.imposition.page_range);
  const settingsOf = (volume: number) => ({ ...settings.get(volume)!, state_version: engine.version });

  const report = () => {
    const base = makeEpubReport();
    const tree = engine.books.flat().map(([id]) => ({
      ...base.tree[1], id, title: `Chapter ${id}`, block_count: blocksOf(id), can_merge_with_previous: id !== 1,
    }));
    return makeEpubReport({
      state_version: engine.version,
      undo_depth: history.length,
      total_nodes: tree.length,
      chapter_count: tree.length,
      tree,
      volumes: engine.books.map((_, i) => {
        const ids = printed(i + 1).map(({ id }) => id);
        return {
          ...base.volumes[0],
          volume_id: i + 1,
          title: `Book ${i + 1}`,
          chapter_count: ids.length,
          node_count: ids.length,
          first_node: ids[0],
          last_node: ids[ids.length - 1],
          node_ids: ids,
          estimated_signature_plan: signaturePlan(totalPages(i + 1), null),
        };
      }),
    });
  };
  const writeImposition = (volume: number, patch: Partial<ImpositionSpec>) => {
    const before = settings.get(volume)!;
    const imposition = { ...before.imposition, ...patch };
    history.push(before);
    engine.version += 1;
    settings.set(volume, {
      ...before,
      imposition,
      non_default: { ...before.non_default, imposition: imposition.page_range ? ['page_range'] : [] },
    });
    return settingsOf(volume);
  };

  const client = createClient({
    checkLibrary: vi.fn(async () => {}),
    importManuscript: vi.fn(async () => report()),
    inspectStructure: vi.fn(async () => report()),
    getVolumeSettings: vi.fn(async (volume) => settingsOf(volume)),
    setImposition: vi.fn(async (volume, patch) => writeImposition(volume, patch as Partial<ImpositionSpec>)),
    resetSettings: vi.fn(async (volume, fields) => writeImposition(volume, Object.fromEntries(
      (fields.imposition ?? []).map((field: keyof ImpositionSpec) => [field, TEST_IMPOSITION_DEFAULTS[field]]),
    ))),
    undo: vi.fn(async () => {
      const before = history.pop()!;
      settings.set(before.volume_id, before);
      engine.version += 1;
      return {
        reverted_action: 'set_imposition',
        scope: { affects_text: false },
        remaining_undo_depth: history.length,
        redo_depth: 1,
      };
    }),
    setNodeExcluded: vi.fn(async (_nodeId, exclude) => {
      engine.version += 1;
      return exclude;
    }),
    splitAt: vi.fn(async (points) => {
      engine.version += 1;
      return { ...makeSplitPlan(points), state_version: engine.version };
    }),
    readChapter: vi.fn(async (nodeId, offset = 0, limit = 80) => ({
      node_id: nodeId,
      title: `Chapter ${nodeId}`,
      kind: 'chapter' as const,
      word_count: 900,
      total_blocks: blocksOf(nodeId),
      blocks: Array.from({ length: blocksOf(nodeId) }, (_, index) => ({
        index, kind: 'paragraph' as const, text: `Chapter ${nodeId} block ${index}`,
      })).slice(offset, offset + limit),
    })),
    previewChapterSvg: vi.fn(async (volume, nodeId = 1) => {
      const { first, last } = printed(volume).find(({ id }) => id === nodeId)!;
      const pages = last - first + 1;
      return {
        ...makePreview(nodeId),
        rendered_pages: pages,
        total_chapter_pages: pages,
        svgs: Array.from({ length: pages }, () => '<svg></svg>'),
      };
    }),
    compileBook: vi.fn(async (volume, opts) => ({
      diagnostics: {
        total_pages: totalPages(volume),
        blank_verso_pages: [2],
        estimated_spine_mm: 1,
        chapters: printed(volume).map(({ id, first, last }) => ({
          node_id: id,
          title: `Chapter ${id}`,
          start_page: first,
          end_page: last,
          page_span: last - first + 1,
          trailing_lines: 10,
          trailing_fill_ratio: 0.5,
        })),
        short_trailing_pages: [],
        widows_and_orphans: [],
        image_warnings: [],
        signature_plan: signaturePlan(totalPages(volume), null),
        warnings: [],
        structured_warnings: [],
      },
      pdfBytes: opts?.fetchPdf === false ? null : pdfOf(totalPages(volume)),
    })),
    imposePdf: vi.fn(async (volume) => {
      const plan = planOf(volume);
      const oneSide = settings.get(volume)!.imposition.duplex_mode.endsWith('_only');
      return {
        plan,
        warnings: [],
        pdfBytes: pdfOf(plan.logical_pages),
        outputPdfPages: plan.total_sheets * (oneSide ? 1 : 2),
      };
    }),
  });
  const triggerDownload = vi.fn();
  const { store, dispose } = createStudioStore({
    createClient: async () => client, localStorage: null, sessionStorage: null, triggerDownload,
  });
  onTestFinished(dispose);
  const state = store.getState;
  await state().connectClient();
  await state().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));

  const expectChapter = async (nodeId: number, blockIndex?: number) => {
    await vi.waitFor(() => expect(state().activeChapter?.node_id).toBe(nodeId));
    expect(state().selectedNodeId).toBe(nodeId);
    if (blockIndex !== undefined) {
      expect(state().pendingTextScrollBlock).toMatchObject({ nodeId, blockIndex });
    }
  };

  return {
    client,
    engine,
    state,
    setState: store.setState,
    triggerDownload,
    /** The side in view, decoded by the settings the engine holds rather than those the store shows. */
    sideInView: () => {
      const volume = state().activeVolumeId;
      const { sheetNum, side } = decodeOutputSide(
        state().activeSheetIndex,
        planOf(volume).total_sheets,
        settings.get(volume)!.imposition.duplex_mode,
        true,
      );
      return `Sheet ${sheetNum} ${side}`;
    },
    /** Goes to Print, where the sheets must come out as planned, turned to `index` when given. */
    showSheets: async (index?: number) => {
      state().setRibbonTab('print');
      const sheets = await state().imposeActiveVolume();
      expect(sheets?.plan).toEqual(planOf(state().activeVolumeId));
      if (index !== undefined) state().setActiveSheetIndex(index);
      return sheets;
    },
    /** What Low Memory does once Print is left: the sheets go, their numbers stay. */
    releaseSheets: () => store.setState({ imposedOutput: null }),
    /** Waits for Manuscript to move to `nodeId`, scrolled to `blockIndex` when given. */
    expectChapter,
    /** Opens Manuscript, which then moves there. */
    expectManuscriptOpens: async (nodeId: number, blockIndex?: number) => {
      state().setRibbonTab('manuscript');
      await expectChapter(nodeId, blockIndex);
    },
  };
}
