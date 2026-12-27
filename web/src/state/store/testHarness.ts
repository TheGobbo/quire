import { vi } from 'vitest';
import type {
  ChapterBreakCandidate,
  ChapterBreakReport,
  ChapterPreview,
  ChapterView,
  QuireClient,
  SplitLiteraryResult,
  SplitPoint,
  StructureReport,
  VolumeSettingsView,
} from '@/client/types';
import { applyOptimisticTypography } from './helpers';
import type { StudioStore } from './types';
import {
  BASE_SIGNATURE_PLAN,
  makeTestImageDiagnostic,
  makeTestVolumeSettings,
  TEST_CONTRACT_BOUNDS,
} from './testFixtures';

export function makeEpubReport(overrides?: Partial<StructureReport>): StructureReport {
  return {
    quire_version: '2026.11.25',
    source_kind: 'epub',
    capabilities: {
      can_edit_structure: true,
      can_edit_text: true,
      can_typeset: true,
      can_impose: true,
      can_configure_images: true,
      can_split_volumes: true,
      can_preview_chapter: true,
      can_nudge_trailing_pages: true,
    },
    title: 'Bindery Test Book',
    authors: ['Jane Binder'],
    total_nodes: 2,
    chapter_count: 2,
    single_chapter_split_hint: false,
    excluded_node_count: 0,
    total_words: 1200,
    asset_count: 0,
    asset_bytes: 0,
    loaded_font_families: ['EB Garamond'],
    undo_depth: 0,
    redo_depth: 0,
    state_version: 0,
    review_version: overrides?.state_version ?? 0,
    bounds: TEST_CONTRACT_BOUNDS,
    volumes: [
      {
        volume_id: 1,
        title: 'Bindery Test Book',
        chapter_count: 2,
        node_count: 2,
        word_count: 1200,
        estimated_pages: 8,
        estimated_spine_mm: 1.2,
        literary_containers: [],
        estimated_signature_plan: BASE_SIGNATURE_PLAN,
        first_node: 1,
        last_node: 2,
        node_ids: [1, 2],
      },
    ],
    boilerplate_candidates: [],
    tree_truncated: false,
    tree: [
      {
        id: 1,
        kind: 'chapter',
        title: 'Chapter 1',
        word_count: 600,
        block_count: 3,
        can_merge_with_previous: false,
        children: [],
      },
      {
        id: 2,
        kind: 'chapter',
        title: 'Chapter 2',
        word_count: 600,
        block_count: 3,
        can_merge_with_previous: true,
        children: [],
      },
    ],
    ...overrides,
  };
}

export function makeChapter(nodeId: number): ChapterView {
  return {
    node_id: nodeId,
    title: `Chapter ${nodeId}`,
    kind: 'chapter',
    word_count: 600,
    total_blocks: 2,
    blocks: [
      { index: 0, kind: 'paragraph', text: 'First paragraph.' },
      { index: 1, kind: 'paragraph', text: 'Second paragraph.' },
    ],
  };
}

export function makePreview(nodeId: number): ChapterPreview {
  return {
    node_id: nodeId,
    title: `Chapter ${nodeId}`,
    format: 'svg',
    page_offset: 0,
    rendered_pages: 1,
    total_chapter_pages: 1,
    total_pages_estimated: false,
    truncated: false,
    svgs: ['<svg></svg>'],
    warnings: [],
  };
}

/** A chapter break at `blockIndex`; block 0 renames its chapter instead of adding one. */
export function makeChapterBreak(
  nodeId: number,
  blockIndex: number,
  extra?: Partial<ChapterBreakCandidate>,
): ChapterBreakCandidate {
  return {
    node_id: nodeId,
    block_index: blockIndex,
    block_kind: 'paragraph',
    centered: false,
    bold: false,
    title: `Chapter ${blockIndex}`,
    retitles_opening: blockIndex === 0,
    resulting_words: 100,
    preview_snippet: 'It was a dark night.',
    ...extra,
  };
}

export function makeChapterBreakReport(
  candidates: ChapterBreakCandidate[],
  stateVersion = 0,
): ChapterBreakReport {
  const byNode = new Map<number, number>();
  for (const c of candidates) byNode.set(c.node_id, (byNode.get(c.node_id) ?? 0) + 1);
  return {
    state_version: stateVersion,
    total_candidates: candidates.length,
    truncated: false,
    by_node: [...byNode].map(([node_id, count]) => ({ node_id, candidates: count })),
    candidates,
  };
}

/**
 * The split of chapter 1 at `points`, as the core reports it: the source chapter, then one new
 * chapter (ids from 100, `10 * block` words) per point past block 0.
 */
export function makeSplitPlan(points: readonly Pick<SplitPoint, 'node_id' | 'block_index'>[]): SplitLiteraryResult {
  const created = points.filter((p) => p.block_index > 0);
  return {
    state_version: 0,
    nodes_created: created.length,
    nodes_retitled: points.length - created.length,
    created_node_ids: created.map((_, i) => 100 + i),
    retitled_node_ids: points.filter((p) => p.block_index === 0).map((p) => p.node_id),
    first_affected_node_id: points[0]?.node_id ?? 1,
    chapters: [
      { node_id: 1, title: 'Chapter 0', words: 50, blocks: 2, created: false },
      ...created.map((p, i) => ({
        node_id: 100 + i,
        title: `Chapter ${p.block_index}`,
        words: 10 * p.block_index,
        blocks: 2,
        created: true,
      })),
    ],
  };
}

/** A confirmed save point for undo and navigation tests, independent of browser downloads. */
export function createShelfClient(overrides?: Partial<QuireClient>) {
  const entry = {
    project_id: 'book', title: 'Book', authors: [], volume_count: 1, total_words: 100,
    archive_bytes: 2048, saved_at_unix: 1_700_000_000, checkpoints: [],
  };
  const client = createMockClient({
    listBookshelf: async () => [entry],
    saveToBookshelf: async () => entry,
    ...overrides,
  });
  client.info.mode = 'local_native';
  client.info.capabilities.bookshelf = true;
  return client;
}

export function createMockClient(
  overrides?: Partial<QuireClient>,
  opts?: { spy?: boolean },
): QuireClient {
  let currentSettings: VolumeSettingsView = makeTestVolumeSettings();
  let currentReport = makeEpubReport();

  const info = {
    mode: 'browser_wasm' as const,
    version: '2026.11.25',
    capabilities: {
      bookshelf: false,
      localAssets: false,
      localMcp: false,
      customThemeCss: false,
      canShutdown: false,
      draftRecovery: false,
    },
    importBounds: { ...TEST_CONTRACT_BOUNDS.import },
  };

  const defaults: QuireClient = {
    info,
    init: async () => info,
    closeProject: async () => undefined,
    importManuscript: async () => currentReport,
    importManuscripts: async () => currentReport,
    appendManuscript: async () => currentReport,
    importPdf: async () =>
      makeEpubReport({
        source_kind: 'pdf',
        capabilities: {
          can_edit_structure: false,
          can_edit_text: false,
          can_typeset: false,
          can_impose: true,
          can_configure_images: false,
          can_split_volumes: false,
          can_preview_chapter: false,
          can_nudge_trailing_pages: false,
        },
        pdf_source: {
          page_count: 8,
          page_width_mm: 140,
          page_height_mm: 210,
          mixed_page_sizes: false,
        },
      }),
    loadProjectArchive: async () => currentReport,
    exportProjectArchive: async () => new Uint8Array([1, 2, 3]),
    exportProjectArchiveWithReport: async () => ({
      bytes: new Uint8Array([1, 2, 3]),
      warnings: [],
      structured_warnings: [],
    }),
    exportManuscript: async (args) => ({
      format: args.format,
      filename_ext:
        args.format === 'epub'
          ? 'epub'
          : args.format === 'docx'
            ? 'docx'
            : args.format === 'markdown'
              ? 'md'
              : 'zip',
      mime_type:
        args.format === 'epub'
          ? 'application/epub+zip'
          : args.format === 'docx'
            ? 'application/vnd.openxmlformats-officedocument.wordprocessingml.document'
            : args.format === 'markdown'
              ? 'text/markdown; charset=utf-8'
              : 'application/zip',
      hidden_images_omitted: 0,
      warnings: [],
      structured_warnings: [],
      bytes: new Uint8Array([0x50, 0x4b, 0x03, 0x04]),
    }),
    exportPreset: async (args) => ({
      name: args?.name ?? 'Craft Preset',
      preset_json: JSON.stringify({ schema_version: 1, name: args?.name ?? 'Craft Preset' }),
      bytes: 48,
      warnings: [],
      structured_warnings: [],
    }),
    inspectPreset: async () => {
      throw new Error('Provide a preset inspection fixture');
    },
    applyPreset: async (_presetJson, applyOpts) => ({
      preset_name: 'Craft Preset',
      volumes_updated: applyOpts?.volumeId ? [applyOpts.volumeId] : [1],
      kept: [],
      direction_applied: Boolean(applyOpts?.applyDirection),
      pdf_imposition_only: false,
      state_version: 2,
      warnings: [],
      structured_warnings: [],
    }),
    stageReplaceManuscript: async (_filename, _bytes, replaceOpts) => ({
      stage_id: 'replace-1',
      state_version: 1,
      source_digest: 'a'.repeat(64),
      options: {
        preserve_nudges: Boolean(replaceOpts?.preserve_nudges),
        image_conflict_policy: replaceOpts?.image_conflict_policy ?? 'preserve_quire_replaced',
        chrome_asset_policy: replaceOpts?.chrome_asset_policy ?? 'promote_to_custom',
        structure_policy: replaceOpts?.structure_policy ?? 'auto',
      },
      before_chapters: 2,
      after_chapters: 3,
      matched_chapters: 2,
      matched_by_position_fallback: 0,
      added_chapters: ['Chapter 3'],
      added_chapters_omitted: 0,
      removed_chapters: [],
      removed_chapters_omitted: 0,
      splits_status: 'preserved' as const,
      replaced_image_conflicts: [],
      replaced_image_conflicts_omitted: 0,
      lost_containers: [],
      lost_containers_omitted: 0,
      lost_user_renames_or_exclusions: [],
      lost_user_renames_or_exclusions_omitted: 0,
      chrome_assets: [],
      chrome_assets_omitted: 0,
      images_preserved_overrides: 0,
      images_dropped_overrides: 0,
      chapter_overrides_migrated: 0,
      chapter_overrides_dropped: 0,
      divider_overrides_migrated: 0,
      divider_overrides_dropped: 0,
      added_pages_preserved: 0,
      added_pages_dropped: [],
      added_pages_dropped_omitted: 0,
      keep_with_next_cleared: 0,
      excluded_chapters_kept: 0,
      review_rows: [],
      review_rows_omitted: 0,
      undo_available: true,
      undo_warning: null,
      import_warnings: [],
      structured_import_warnings: [],
    }),
    applyReplaceManuscript: async () => currentReport,
    discardReplaceManuscript: async (_stageId?: string) => true,
    inspectStructure: async () => currentReport,
    readChapter: async (nodeId: number) => makeChapter(nodeId),
    editBlock: async () => ({ changed: true, warnings: [] }),
    splitParagraph: async (_n, block_index) => ({ block_index, state_version: 1 }),
    joinParagraph: async (_n, block_index) => ({ block_index, state_version: 1 }),
    moveFigure: async (_n, block_index) => ({ block_index, state_version: 1 }),
    deleteBlock: async () => undefined,
    deleteBlocks: async (_n: number, indices: number[]) => indices.length,
    replaceText: async () => ({
      dry_run: true,
      matches: 0,
      replacements: 0,
      affected_nodes: [],
      by_node: [],
      samples: [],
      samples_total: 0,
      state_version: 0,
    }),
    listDictionaries: async () => [],
    installDictionaryArchive: async () => { throw new Error('Unexpected dictionary archive'); },
    installDictionaryPair: async () => { throw new Error('Unexpected dictionary pair'); },
    removeDictionary: async (id) => ({ removed: false, id }),
    listAcceptedWords: async (_filter?: string) => ({ words: [], total: 0, state_version: currentReport.state_version }),
    acceptWords: async () => { throw new Error('Unexpected word acceptance'); },
    removeAcceptedWords: async () => { throw new Error('Unexpected word restoration'); },
    reviewWords: async () => ({
      state_version: currentReport.state_version, groups: [], total_groups: 0, total_occurrences: 0,
      total_words_scanned: 0, skipped_code_blocks: 0, artifact_groups: 0, unknown_groups: 0,
      accepted_count: 0, offset: 0, limit: 10, has_more: false,
    }),
    listWordOccurrences: async ({ key, reason }) => ({
      word: key, suggestions: [], whole_word_replaceable: false, has_shared_caption: false, acceptable: false,
      state_version: currentReport.state_version, key, reason, items: [], total: 0,
      offset: 0, limit: 10, has_more: false,
    }),
    applySmartTypography: async () => ({
      dry_run: true,
      substitutions: 0,
      blocks_modified: 0,
      titles_modified: 0,
      affected_nodes: [],
      by_rule: {},
      by_node: [],
      samples: [],
      samples_total: 0,
      state_version: 0,
    }),
    undo: async () => {
      currentReport = { ...currentReport, undo_depth: Math.max(0, currentReport.undo_depth - 1) };
      return {
        reverted_action: 'set_typography',
        scope: { affects_text: false },
        remaining_undo_depth: currentReport.undo_depth,
        redo_depth: 1,
      };
    },
    redo: async () => {
      currentReport = { ...currentReport, undo_depth: currentReport.undo_depth + 1 };
      return {
        reapplied_action: 'set_typography',
        scope: { affects_text: false },
        undo_depth: currentReport.undo_depth,
        remaining_redo_depth: 0,
      };
    },
    autoSplitVolumes: async () => currentReport.volumes,
    previewAutoSplits: async () => ({
      dry_run: true,
      volumes: currentReport.volumes,
      leaves: [],
      state_version: 0,
      bounds: TEST_CONTRACT_BOUNDS,
    }),
    setPhysicalSplits: async () => currentReport.volumes,
    previewPhysicalSplits: async () => ({
      dry_run: true,
      volumes: currentReport.volumes,
      leaves: [],
      state_version: 0,
      bounds: TEST_CONTRACT_BOUNDS,
    }),
    setNodeExcluded: async (_id, excluded) => excluded,
    setNodesExcluded: async (ids) => ids.length,
    organizeLiteraryGroup: async () => 99,
    ungroupLiterary: async () => 2,
    updateNode: async () => undefined,
    mergeLiteraryWithPrevious: async (nodeId: number) => ({
      merged_node_id: nodeId,
      target_node_id: nodeId - 1,
    }),
    splitAt: async (points) => ({
      state_version: currentReport.state_version + 1,
      nodes_created: 1,
      nodes_retitled: 0,
      created_node_ids: [99],
      retitled_node_ids: [],
      first_affected_node_id: points[0]!.node_id,
      chapters: [
        { node_id: points[0]!.node_id, title: 'First Half', words: 10, blocks: 2, created: false },
        { node_id: 99, title: 'Second Half', words: 12, blocks: 3, created: true },
      ],
    }),
    findChapterBreaks: async () => ({
      state_version: currentReport.state_version,
      total_candidates: 0,
      truncated: false,
      by_node: [],
      candidates: [],
    }),
    getVolumeSettings: async () => currentSettings,
    setTypography: async (_volId, patch) => {
      currentSettings = applyOptimisticTypography(currentSettings, patch);
      currentReport = { ...currentReport, undo_depth: Math.min(30, currentReport.undo_depth + 1) };
      return currentSettings;
    },
    previewTypographyImpact: async (volId) => ({
      volume_id: volId,
      state_version: currentSettings.state_version,
      before_pages: 8,
      after_pages: 8,
      delta_pages: 0,
      before_sheets: 2,
      after_sheets: 2,
      delta_sheets: 0,
      before_blanks: 0,
      after_blanks: 0,
      estimated_spine_mm: 1.2,
      estimated_signature_plan: BASE_SIGNATURE_PLAN,
      book_pages: [],
    }),
    setImposition: async () => currentSettings,
    resetSettings: async () => currentSettings,
    inspectImages: async () => [],
    configureImage: async () => ({ ...makeTestImageDiagnostic(), caption_override: null }),
    setImageDpiCaps: async () => ({ eligible: 0, changed: 0 }),
    replaceBookAsset: async (assetId: string) => makeTestImageDiagnostic({ asset_id: assetId }),
    stageBookAssetBatchZip: async (_filename, _bytes, volId = 1) => ({
      batch_id: 'batch-1',
      volume_id: volId,
      state_version: currentSettings.state_version,
      total_files: 0,
      matched_count: 0,
      unchanged_count: 0,
      too_large_count: 0,
      unreadable_count: 0,
      ambiguous_count: 0,
      unmatched_count: 0,
      unmatched_omitted: 0,
      project_headroom_bytes: 256 * 1024 * 1024,
      projected_delta_bytes: 0,
      over_limit_bytes: 0,
      rows: [],
    }),
    stageBookAssetBatchFiles: async (_files, volId = 1) => ({
      batch_id: 'batch-1',
      volume_id: volId,
      state_version: currentSettings.state_version,
      total_files: 0,
      matched_count: 0,
      unchanged_count: 0,
      too_large_count: 0,
      unreadable_count: 0,
      ambiguous_count: 0,
      unmatched_count: 0,
      unmatched_omitted: 0,
      project_headroom_bytes: 256 * 1024 * 1024,
      projected_delta_bytes: 0,
      over_limit_bytes: 0,
      rows: [],
    }),
    previewBookAssetBatch: async (batchId, selection) => ({
      batch_id: batchId,
      state_version: selection.expectedStateVersion,
      projected_delta_bytes: 0,
      over_limit_bytes: 0,
      dpi: [],
    }),
    applyBookAssetBatch: async () => ({
      replaced_count: 0,
      replaced_asset_ids: [],
      diagnostics: [],
      state_version: currentSettings.state_version,
    }),
    discardBookAssetBatch: async () => true,
    exportBookAssetsZip: async () => new Uint8Array([0x50, 0x4b, 0x03, 0x04]),
    getAssetBytes: async () => ({ mime: 'image/png', bytes: new Uint8Array([1]) }),
    getAssetPreview: async () => ({ mime: 'image/png', bytes: new Uint8Array([1]) }),
    previewChapterSvg: async (_volId, nodeId) => makePreview(nodeId ?? 1),
    compileBook: async (_volId, compileOpts) => ({
      diagnostics: {
        total_pages: 8,
        blank_verso_pages: [],
        estimated_spine_mm: 1.2,
        signature_plan: BASE_SIGNATURE_PLAN,
        chapters: [],
        short_trailing_pages: [],
        widows_and_orphans: [],
        image_warnings: [],
        warnings: [],
        structured_warnings: [],
      },
      pdfBytes: compileOpts?.fetchPdf === false ? null : new Uint8Array([0x25, 0x50, 0x44, 0x46]),
    }),
    imposePdf: async () => ({
      pdfBytes: new Uint8Array([0x25, 0x50, 0x44, 0x46]),
      warnings: [],
      outputPdfPages: 4,
      plan: BASE_SIGNATURE_PLAN,
    }),
    previewImposition: async () => ({
      sig_index: 0,
      sheet_index: 0,
      sheet: {
        sheet_w: 297,
        sheet_h: 210,
        cols: 2,
        rows: 1,
        margin: 5,
        cells: [],
        rotate_180: false,
        off_x: 0,
        off_y: 0,
        vertical_folds: [148.5],
        horizontal_folds: [],
        marks: {
          fold: [],
          trim: [],
          spine_bounds: [],
          collation: [],
          sewing_lines: [],
          sewing_dots: [],
        },
      },
      plan: BASE_SIGNATURE_PLAN,
      bifolium_creep_mm: [0, 0],
      summary: {
        pages_per_sheet: 4,
        spine_fold_layers: 1,
        max_sewing_stations: 5,
        back_needs_180: false,
        centerfold_is_back: true,
        vertical_fold_fracs: [0.5],
        horizontal_fold_fracs: [],
        trim_suppressed: false,
        spine_bounds_suppressed: false,
        trim_clearance_mm: 5,
        trim_min_margin_mm: 3,
        suggested_creep_mm: 0,
        effective_creep_mm: 0,
        creep_step_mm: 0,
        page_scale: 1,
        page_room_width_mm: 143.5,
        page_room_height_mm: 200,
      },
      structured_warnings: [],
    }),
    exportAllSignaturesZip: async () => ({ bytes: new Uint8Array([0x50, 0x4b]), structured_warnings: [] }),
    exportTestPrintPdf: async () => ({
      bytes: new Uint8Array([0x25, 0x50, 0x44, 0x46]),
      structured_warnings: [],
    }),
    calibrationSheetPdf: async () => new Uint8Array([0x25, 0x50, 0x44, 0x46]),
    nudgeTrailingPages: async () => ({
      dry_run: true,
      volume_id: 1,
      before_pages: 8,
      after_pages: 8,
      before_sheets: 2,
      after_sheets: 2,
      before_short_trailing: 0,
      after_short_trailing: 0,
      actions: [],
      state_version: 0,
    }),
    identifyInitials: async () => ({}),
    ornamentUploadId: async (_, typed) => typed,
    listLocalAssets: async () => ({
      fonts: [],
      initials: [],
      ornaments: [],
      pages: [],
      loaded_font_families: ['EB Garamond'],
      quarantined_fonts: [],
    }),
    reenableQuarantinedFont: async () => ({ changed: true }),
    registerUserFont: async (filename: string) => ({
      families: ['EB Garamond'],
      filenames: [filename],
      skippedVariableCount: 0,
    }),
    registerCraftAsset: async () => ({ project_changed: false }),
    getTraces: async () => [],
    dispose: async () => undefined,
  };

  if (opts?.spy !== false) {
    const slots = defaults as unknown as Record<string, unknown>;
    for (const key of Object.keys(slots)) {
      if (key === 'info' || (overrides && key in overrides)) continue;
      const val = slots[key];
      if (typeof val === 'function') {
        slots[key] = vi.fn(val as (...args: unknown[]) => unknown);
      }
    }
  }

  return overrides ? { ...defaults, ...overrides } : defaults;
}

/** Dispatch a browser edit through the native setter so React observes it. */
export function setInputValue(input: HTMLInputElement, value: string) {
  const proto = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value');
  proto?.set?.call(input, value);
  input.dispatchEvent(new Event('input', { bubbles: true }));
  input.dispatchEvent(new Event('change', { bubbles: true }));
}

/** Print Sheets PDF stops at its check every time. Answers an open one with Download. */
export async function answerPrintCheck(get: () => StudioStore) {
  const check = get().exportPreflight;
  if (check?.kind === 'imposed' && !check.delivery) await get().confirmExportPreflight();
}

export function makeFile(name: string, bytes: number[] | string): File {
  const buf = typeof bytes === 'string' ? new TextEncoder().encode(bytes) : new Uint8Array(bytes);
  return new File([buf.buffer], name);
}

/** One client call the reply queue logged, in the order the store made it. */
export interface QueuedCall {
  index: number;
  name: string;
  args: unknown[];
}

/**
 * Takes over the replies of `client` so a test decides when each one lands. Every client function
 * still runs when it is called, so the mock's state changes in request order the way the engine's
 * would, but its reply waits in a queue. `step()` delivers the oldest reply, or fires the next fake
 * timer once no reply is waiting, so replies land in call order as the WASM worker sends them and
 * a debounce fires only while no reply is due. A reply passed to `hold()` lands only after every
 * other reply and timer, the way a slow reply lands after later ones on Local Native.
 *
 * Timers are those of `vi.useFakeTimers()`; the caller turns them on.
 */
export function createReplyQueue(client: QuireClient) {
  const calls: QueuedCall[] = [];
  const pending: Array<{ index: number; deliver: () => void }> = [];
  const held = new Set<number>();
  const slots = client as unknown as Record<string, unknown>;
  for (const name of Object.keys(slots)) {
    const original = slots[name];
    if (typeof original !== 'function' || name === 'dispose') continue;
    slots[name] = (...args: unknown[]) => {
      const index = calls.length;
      calls.push({ index, name, args });
      let reply: Promise<unknown>;
      try {
        reply = Promise.resolve(original.apply(client, args));
      } catch (err) {
        reply = Promise.reject(err);
      }
      reply.catch(() => undefined);
      return new Promise((resolve, reject) => {
        pending.push({ index, deliver: () => void reply.then(resolve, reject) });
      });
    };
  }

  /** Lets the store run every continuation the last reply or timer unblocked. */
  const quiesce = async () => {
    for (;;) {
      const before = calls.length;
      for (let i = 0; i < 12; i += 1) {
        await Promise.resolve();
      }
      if (calls.length === before) return;
    }
  };

  const deliverAt = async (pos: number) => {
    const [entry] = pending.splice(pos, 1);
    held.delete(entry.index);
    entry.deliver();
    await quiesce();
  };

  /** Lands the next reply or timer. Resolves false once nothing is left to land. */
  const stepInternal = async (alreadyQuiesced: boolean): Promise<boolean> => {
    if (!alreadyQuiesced) await quiesce();
    const next = pending.findIndex((p) => !held.has(p.index));
    if (next >= 0) {
      await deliverAt(next);
      return true;
    }
    if (vi.isFakeTimers() && vi.getTimerCount() > 0) {
      vi.advanceTimersToNextTimer();
      await quiesce();
      return true;
    }
    if (pending.length > 0) {
      await deliverAt(0);
      return true;
    }
    return false;
  };

  const step = (): Promise<boolean> => stepInternal(false);

  return {
    calls: calls as readonly QueuedCall[],
    /** Lets the store run to its next await without landing anything. */
    settle: quiesce,
    step,
    /** Lands replies and timers until nothing is left; returns how many steps that took. */
    drain: async (limit = 10_000): Promise<number> => {
      let steps = 0;
      let quiesced = false;
      while (await stepInternal(quiesced)) {
        quiesced = true;
        steps += 1;
        if (steps > limit) {
          throw new Error(`the store still had replies or timers after ${limit} steps`);
        }
      }
      return steps;
    },
    /** Keeps the reply of call `index` back until every other reply and timer has landed. */
    hold: (index: number) => {
      held.add(index);
    },
    /** The oldest call whose reply has not landed and is not held, if any. */
    nextDue: (): QueuedCall | undefined => {
      const next = pending.find((p) => !held.has(p.index));
      return next ? calls[next.index] : undefined;
    },
  };
}

export type ReplyQueue = ReturnType<typeof createReplyQueue>;
