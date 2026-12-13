import { vi } from 'vitest';
import type {
  ChapterPreview,
  ChapterView,
  QuireClient,
  StructureReport,
  VolumeSettingsView,
} from '@/client/types';
import { settle } from '@/client/testBrowserStorage';
import { applyOptimisticTypography } from './helpers';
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
    total_words: 1200,
    asset_count: 0,
    asset_bytes: 0,
    loaded_font_families: ['EB Garamond'],
    undo_depth: 0,
    redo_depth: 0,
    state_version: 0,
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

export function createMockClient(overrides?: Partial<QuireClient>): QuireClient {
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
  };

  const client: QuireClient = {
    info,
    init: vi.fn(async () => info),
    closeProject: vi.fn(async () => undefined),
    importManuscript: vi.fn(async () => currentReport),
    importManuscripts: vi.fn(async () => currentReport),
    appendManuscript: vi.fn(async () => currentReport),
    importPdf: vi.fn(async () =>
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
    ),
    loadProjectArchive: vi.fn(async () => currentReport),
    exportProjectArchive: vi.fn(async () => new Uint8Array([1, 2, 3])),
    exportProjectArchiveWithReport: vi.fn(async () => ({
      bytes: new Uint8Array([1, 2, 3]),
      warnings: [],
      structured_warnings: [],
    })),
    exportManuscript: vi.fn(async (args) => ({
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
    })),
    exportPreset: vi.fn(async (args) => ({
      name: args?.name ?? 'Craft Preset',
      preset_json: JSON.stringify({ schema_version: 1, name: args?.name ?? 'Craft Preset' }),
      bytes: 48,
      warnings: [],
      structured_warnings: [],
    })),
    applyPreset: vi.fn(async (_presetJson, opts) => ({
      preset_name: 'Craft Preset',
      volumes_updated: opts?.volumeId ? [opts.volumeId] : [1],
      direction_applied: Boolean(opts?.applyDirection),
      pdf_imposition_only: false,
      state_version: 2,
      warnings: [],
      structured_warnings: [],
    })),
    stageReplaceManuscript: vi.fn(async (_filename, _bytes, opts) => ({
      stage_id: 'replace-1',
      state_version: 1,
      source_digest: 'a'.repeat(64),
      options: {
        preserve_nudges: Boolean(opts?.preserve_nudges),
        image_conflict_policy: opts?.image_conflict_policy ?? 'preserve_quire_replaced',
        chrome_asset_policy: opts?.chrome_asset_policy ?? 'promote_to_custom',
        structure_policy: opts?.structure_policy ?? 'auto',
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
      review_rows: [],
      review_rows_omitted: 0,
      undo_available: true,
      undo_warning: null,
      import_warnings: [],
      structured_import_warnings: [],
    })),
    applyReplaceManuscript: vi.fn(async () => currentReport),
    discardReplaceManuscript: vi.fn(async (_stageId?: string) => true),
    inspectStructure: vi.fn(async () => currentReport),
    readChapter: vi.fn(async (nodeId: number) => makeChapter(nodeId)),
    editBlock: vi.fn(async () => ({ changed: true, warnings: [] })),
    deleteBlock: vi.fn(async () => undefined),
    deleteBlocks: vi.fn(async (_n: number, indices: number[]) => indices.length),
    replaceText: vi.fn(async () => ({
      dry_run: true,
      replacements: 0,
      affected_nodes: [],
      by_node: [],
      samples: [],
      samples_total: 0,
      state_version: 0,
    })),
    applySmartTypography: vi.fn(async () => ({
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
    })),
    undo: vi.fn(async () => {
      currentReport = { ...currentReport, undo_depth: Math.max(0, currentReport.undo_depth - 1) };
      return {
        reverted_action: 'set_typography',
        scope: { affects_text: false },
        remaining_undo_depth: currentReport.undo_depth,
        redo_depth: 1,
      };
    }),
    redo: vi.fn(async () => {
      currentReport = { ...currentReport, undo_depth: currentReport.undo_depth + 1 };
      return {
        reapplied_action: 'set_typography',
        scope: { affects_text: false },
        undo_depth: currentReport.undo_depth,
        remaining_redo_depth: 0,
      };
    }),
    autoSplitVolumes: vi.fn(async () => currentReport.volumes),
    previewAutoSplits: vi.fn(async () => ({
      dry_run: true,
      volumes: currentReport.volumes,
      leaves: [],
      state_version: 0,
      bounds: TEST_CONTRACT_BOUNDS,
    })),
    setPhysicalSplits: vi.fn(async () => currentReport.volumes),
    previewPhysicalSplits: vi.fn(async () => ({
      dry_run: true,
      volumes: currentReport.volumes,
      leaves: [],
      state_version: 0,
      bounds: TEST_CONTRACT_BOUNDS,
    })),
    setNodeExcluded: vi.fn(async () => true),
    organizeLiteraryGroup: vi.fn(async () => 99),
    ungroupLiterary: vi.fn(async () => 2),
    updateNode: vi.fn(async () => undefined),
    mergeLiteraryWithPrevious: vi.fn(async (nodeId: number) => ({
      merged_node_id: nodeId,
      target_node_id: nodeId - 1,
    })),
    splitLiteraryAtHeading: vi.fn(async (nodeId: number) => ({
      original_node_id: nodeId,
      created_node_id: 99,
      title: 'Second Half',
    })),
    getVolumeSettings: vi.fn(async () => currentSettings),
    setTypography: vi.fn(async (_volId, patch) => {
      currentSettings = applyOptimisticTypography(currentSettings, patch);
      currentReport = { ...currentReport, undo_depth: Math.min(30, currentReport.undo_depth + 1) };
      return currentSettings;
    }),
    previewTypographyImpact: vi.fn(async (volId) => ({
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
    })),
    setImposition: vi.fn(async () => currentSettings),
    inspectImages: vi.fn(async () => []),
    configureImage: vi.fn(async () => undefined),
    replaceBookAsset: vi.fn(async (assetId: string) =>
      makeTestImageDiagnostic({ asset_id: assetId }),
    ),
    stageBookAssetBatchZip: vi.fn(async (_filename, _bytes, volId = 1) => ({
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
    })),
    stageBookAssetBatchFiles: vi.fn(async (_files, volId = 1) => ({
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
    })),
    applyBookAssetBatch: vi.fn(async () => ({
      replaced_count: 0,
      replaced_asset_ids: [],
      diagnostics: [],
      state_version: currentSettings.state_version,
    })),
    discardBookAssetBatch: vi.fn(async () => true),
    exportBookAssetsZip: vi.fn(async () => new Uint8Array([0x50, 0x4b, 0x03, 0x04])),
    getAssetBytes: vi.fn(async () => ({ mime: 'image/png', bytes: new Uint8Array([1]) })),
    previewChapterSvg: vi.fn(async (_volId, nodeId) => makePreview(nodeId ?? 1)),
    compileBook: vi.fn(async () => ({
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
      pdfBytes: new Uint8Array([0x25, 0x50, 0x44, 0x46]),
    })),
    imposePdf: vi.fn(async () => ({
      pdfBytes: new Uint8Array([0x25, 0x50, 0x44, 0x46]),
      warnings: [],
      outputPdfPages: 4,
      plan: BASE_SIGNATURE_PLAN,
    })),
    previewImposition: vi.fn(async () => ({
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
      },
      structured_warnings: [],
    })),
    exportAllSignaturesZip: vi.fn(async () => new Uint8Array([0x50, 0x4b])),
    exportTestPrintPdf: vi.fn(async () => new Uint8Array([0x25, 0x50, 0x44, 0x46])),
    calibrationSheetPdf: vi.fn(async () => new Uint8Array([0x25, 0x50, 0x44, 0x46])),
    nudgeTrailingPages: vi.fn(async () => ({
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
    })),
    listLocalAssets: vi.fn(async () => ({
      fonts: [],
      initials: [],
      ornaments: [],
      pages: [],
      loaded_font_families: ['EB Garamond'],
      quarantined_fonts: [],
    })),
    reenableQuarantinedFont: vi.fn(async () => true),
    registerUserFont: vi.fn(async (filename: string) => ({
      families: ['EB Garamond'],
      filenames: [filename],
      skippedVariableCount: 0,
    })),
    registerCraftAsset: vi.fn(async () => undefined),
    getTraces: vi.fn(async () => []),
    dispose: vi.fn(async () => undefined),
    ...overrides,
  };
  return client;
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
      await settle();
      await settle();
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
  const step = async (): Promise<boolean> => {
    await quiesce();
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

  return {
    calls: calls as readonly QueuedCall[],
    /** Lets the store run to its next await without landing anything. */
    settle: quiesce,
    step,
    /** Lands replies and timers until nothing is left; returns how many steps that took. */
    drain: async (limit = 10_000): Promise<number> => {
      let steps = 0;
      while (await step()) {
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
