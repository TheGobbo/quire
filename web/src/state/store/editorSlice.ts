import {
  MEMORY_PROFILE_LIMITS,
  formatStructuredWarning,
  humanizeWarningText,
} from '@/client/humanizeError';
import {
  QuireError,
  type AssetBatchApplyReport,
  type ChangeOccurrence,
  type ChapterPreview,
  type EditBlockOptions,
  type ImageSpecPatch,
  type NodeSummary,
  type QuireClient,
  type ReplaceTextOptions,
  type SmartTypographyOptions,
  type StagedBatchFilePayload,
  type StructuredWarning,
  type TextFormat,
} from '@/client/types';
import {
  pruneSkippedKeysForBlock,
  pruneSkippedKeysForNodes,
  pruneSkippedKeysFromBlockIndex,
} from '@/features/editReview/editReviewModel';
import {
  blockIndexToSpreadPage,
  chapterForSpreadPage,
  parseDraftKey,
  pickFirstDraftTarget,
  spreadPageToBlockIndex,
} from '@/features/canvas/readingSync';
import {
  encodeOutputSide,
  resolveSelectedPages,
  sheetIndexForPage,
  sheetLocationForPage,
  spreadStart,
} from '@/features/canvas/spreadMath';
import {
  bookAssetDownloadFilename,
  pickIllustrationTargetNodeId,
  shortAssetName,
} from '@/features/panels/assetNames';
import type { MessageKey, Translate } from '@/i18n';
import {
  collectLeafIds,
  findNodeDisplayTitle,
  findNodeSummary,
  firstLeafIdOf,
  nodeDisplayTitle,
} from '@/state/structureTree';
import {
  ENGINE_MAX_UNDO_DEPTH,
  STUDIO_READ_CHAPTER_OPTS,
  readChapterBlocks,
  slugFile,
  structureSlicePatch,
} from './helpers';
import type { RuntimeHelpers } from './runtimeHelpers';
import type {
  ApplyBookAssetBatchResult,
  CanvasViewMode,
  StoreGet,
  StoreInternals,
  StoreSet,
  StudioActions,
  StudioDeps,
  StudioRuntime,
  TextDraft,
} from './types';

const HISTORY_ACTION_MAP = {
  set_typography: 'toast.action.set_typography',
  set_imposition: 'toast.action.set_imposition',
  nudge_trailing_pages: 'toast.action.nudge_trailing_pages',
  group_literary: 'toast.action.group_literary',
  ungroup_literary: 'toast.action.ungroup_literary',
  merge_literary_with_previous: 'toast.action.merge_literary_with_previous',
  split_literary_at_heading: 'toast.action.split_literary_at_heading',
  update_node: 'toast.action.update_node',
  set_physical_splits: 'toast.action.set_physical_splits',
  toggle_node_excluded: 'toast.action.toggle_node_excluded',
  auto_split_volumes: 'toast.action.auto_split_volumes',
  edit_block: 'toast.action.edit_block',
  edit_block_align: 'toast.action.edit_block_align',
  delete_block: 'toast.action.delete_block',
  delete_blocks: 'toast.action.delete_blocks',
  replace_text: 'toast.action.replace_text',
  apply_smart_typography: 'toast.action.apply_smart_typography',
  replace_book_asset: 'toast.action.replace_book_asset',
  replace_book_asset_batch: 'toast.action.replace_book_asset_batch',
  append_manuscript: 'toast.action.append_manuscript',
  replace_manuscript_source: 'toast.action.replace_manuscript_source',
  apply_preset: 'toast.action.apply_preset',
  configure_image: 'toast.action.configure_image',
} as const satisfies Record<string, MessageKey>;

export const HISTORY_ACTION_KEYS: Readonly<Record<string, MessageKey>> = HISTORY_ACTION_MAP;

type HistoryActionName = keyof typeof HISTORY_ACTION_MAP;

const TEXT_MUTATING_HISTORY_ACTIONS: ReadonlySet<string> = new Set<HistoryActionName>([
  'edit_block',
  'delete_block',
  'delete_blocks',
  'replace_text',
  'apply_smart_typography',
  'group_literary',
  'ungroup_literary',
  'merge_literary_with_previous',
  'split_literary_at_heading',
  'replace_manuscript_source',
]);

export function formatHistoryAction(actionName: string, t: Translate): string {
  const key = HISTORY_ACTION_KEYS[actionName];
  return key ? t(key) : actionName.replace(/_/g, ' ');
}

export type EditorSliceActions = Pick<
  StudioActions,
  | 'setTextDraft'
  | 'setTextEditFormat'
  | 'clearTextBlockError'
  | 'setTextScrollTop'
  | 'setTextReadingBlock'
  | 'clearPendingTextScroll'
  | 'jumpToTextDraft'
  | 'setTextSelection'
  | 'markFocusedBlockScrolled'
  | 'selectNode'
  | 'jumpToBlock'
  | 'loadMoreBlocks'
  | 'editBlock'
  | 'deleteBlock'
  | 'deleteBlocks'
  | 'replaceText'
  | 'applySmartTypography'
  | 'toggleKeepWithNext'
  | 'undo'
  | 'redo'
  | 'configureImage'
  | 'replaceBookAsset'
  | 'stageBookAssetBatchZip'
  | 'stageBookAssetBatchFiles'
  | 'applyBookAssetBatch'
  | 'discardBookAssetBatch'
  | 'downloadBookAsset'
  | 'downloadAllBookAssetsZip'
  | 'showImageInView'
>;

export function formatSmartTypographyToast(
  blocks: number,
  titles: number,
  i18n: StudioDeps['i18n'],
): string {
  if (blocks <= 0 && titles <= 0) {
    return i18n.t('toast.smartTypographyNone');
  }
  const summary =
    blocks > 0 && titles > 0
      ? i18n.t('toast.smartTypographyJoin', {
          blocks: i18n.tp('toast.smartTypographyBlocks', blocks),
          titles: i18n.tp('toast.smartTypographyTitles', titles),
        })
      : blocks > 0
        ? i18n.tp('toast.smartTypographyBlocks', blocks)
        : i18n.tp('toast.smartTypographyTitles', titles);
  return i18n.t('toast.smartTypography', { summary });
}

export function createEditorSlice(
  set: StoreSet,
  get: StoreGet,
  rt: StudioRuntime,
  deps: StudioDeps,
  h: RuntimeHelpers,
  internals: StoreInternals,
): {
  actions: EditorSliceActions;
  refreshLoadedChapter: StoreInternals['refreshLoadedChapter'];
  syncReadingPosition: StoreInternals['syncReadingPosition'];
  openChapterForPage: StoreInternals['openChapterForPage'];
} {
  // After a text-wide edit, re-read every block the Text view has loaded (not only the first
  // page), so the paragraphs on screen show the new text.
  const refreshLoadedChapter = async (client: QuireClient) => {
    const gen = get().projectGen;
    const nodeSeq = rt.selectNodeSeq;
    const loaded = get().activeChapter;
    const nodeId = get().selectedNodeId;
    if (loaded) {
      const ch = await readChapterBlocks(client, loaded.node_id, Math.max(80, loaded.blocks.length));
      if (get().projectGen === gen && nodeSeq === rt.selectNodeSeq) set({ activeChapter: ch });
    } else if (nodeId !== null) {
      const ch = await client.readChapter(nodeId, 0, 80, STUDIO_READ_CHAPTER_OPTS);
      if (get().projectGen === gen && nodeSeq === rt.selectNodeSeq) set({ activeChapter: ch });
    }
  };

  const matchesHistoryAction = (recorded: string, actual: string): boolean =>
    recorded === actual || (recorded === 'edit_block' && actual === 'edit_block_align');

  const hasConflictingTextDrafts = (direction: 'undo' | 'redo'): boolean => {
    const draftKeys = Object.keys(get().textDrafts);
    if (draftKeys.length === 0) return false;
    const struct = get().structure;
    const expectedDepth =
      direction === 'undo' ? (struct?.undo_depth ?? 0) : (struct?.redo_depth ?? 0);
    if (expectedDepth <= 0) return false;
    const stack = direction === 'undo' ? rt.undoScopes : rt.redoScopes;
    const top = stack[stack.length - 1];
    // If local scope tracking is behind the engine (e.g. an external MCP edit), refuse
    // conservatively rather than risking silent loss of unsaved drafts.
    if (!top || stack.length < expectedDepth) return true;
    if (!TEXT_MUTATING_HISTORY_ACTIONS.has(top.action)) return false;
    if (top.blockKeys !== undefined) {
      return top.blockKeys.some((key) => key in get().textDrafts);
    }
    if (top.nodeIds === null) return true;
    const affected = new Set(top.nodeIds);
    return draftKeys.some((key) => {
      const parsed = parseDraftKey(key);
      return parsed !== null && affected.has(parsed.nodeId);
    });
  };

  const collectSubtreeNodeIds = (
    nodes: readonly NodeSummary[],
    targets: ReadonlySet<number>,
    out: Set<number>,
    insideMatch = false,
  ) => {
    for (const node of nodes) {
      const matched = insideMatch || targets.has(node.id);
      if (matched) out.add(node.id);
      if (node.children.length > 0) {
        collectSubtreeNodeIds(node.children, targets, out, matched);
      }
    }
  };

  const hasConflictingTextDraftsForScope = (
    scopeNodeIds?: readonly number[],
    only?: readonly ChangeOccurrence[],
  ): boolean => {
    const draftKeys = Object.keys(get().textDrafts);
    if (draftKeys.length === 0) return false;
    if (only && only.length > 0) {
      return draftKeys.some((key) => {
        const parsed = parseDraftKey(key);
        if (!parsed) return false;
        return only.some(
          (occ) =>
            occ.node_id === parsed.nodeId &&
            (occ.block_index == null || occ.block_index === parsed.blockIndex),
        );
      });
    }
    if (!scopeNodeIds || scopeNodeIds.length === 0) {
      return true;
    }
    const targetSet = new Set(scopeNodeIds);
    const expanded = new Set<number>(scopeNodeIds);
    const tree = get().structure?.tree;
    if (tree) {
      collectSubtreeNodeIds(tree, targetSet, expanded);
    }
    return draftKeys.some((key) => {
      const parsed = parseDraftKey(key);
      return parsed !== null && expanded.has(parsed.nodeId);
    });
  };

  const runHistoryStep = (direction: 'undo' | 'redo'): Promise<void> => {
    // Serialize Ctrl+Z / Ctrl+Y: a press made while a step is in flight runs once that step
    // settles, so a quick Undo-then-Redo is never dropped. Presses from an earlier book are skipped.
    const queuedGen = get().projectGen;
    const step = async () => {
      if (!get().structure || queuedGen !== get().projectGen) return;
      // Let every queued settings patch reach the engine first, so each one owns its undo step
      // and this press reverts the latest edit. Then drop the timers those patches scheduled
      // against the pre-undo state.
      await h.waitForPendingPatches();
      if (queuedGen !== get().projectGen) return;
      if (hasConflictingTextDrafts(direction)) {
        h.pushToast(
          'warn',
          deps.i18n.t(
            direction === 'undo' ? 'toast.undoBlockedByDrafts' : 'toast.redoBlockedByDrafts',
          ),
        );
        return;
      }
      if (rt.imposeTimer !== null) {
        globalThis.clearTimeout(rt.imposeTimer);
        rt.imposeTimer = null;
      }
      if (rt.previewDebounceTimer !== null) {
        globalThis.clearTimeout(rt.previewDebounceTimer);
        rt.previewDebounceTimer = null;
      }
      rt.imposeSeq += 1;
      rt.previewFollowUp = null;
      rt.pendingReimpose = false;

      const gen = get().projectGen;
      const prevUndoDepth = get().structure?.undo_depth ?? null;
      const pdfImpose = { seq: null as number | null, volId: 0 };
      const done = await h.runAction(async (client) => {
        let actionName: string;
        let affectedNodeIds: readonly number[] | null = null;
        let affectedBlockKeys: readonly string[] | undefined;
        let historyWarnings: readonly StructuredWarning[];
        let fallbackWarningStrings: readonly string[];
        let historyEvicted = false;
        if (direction === 'undo') {
          const report = await client.undo();
          if (gen !== get().projectGen) return;
          actionName = report.reverted_action;
          historyWarnings = report.structured_warnings ?? [];
          fallbackWarningStrings = report.warnings ?? [];
          if (prevUndoDepth !== null && report.remaining_undo_depth !== prevUndoDepth - 1) {
            historyEvicted = true;
          }
          const top = rt.undoScopes[rt.undoScopes.length - 1];
          if (
            top &&
            rt.undoScopes.length >= report.remaining_undo_depth + 1 &&
            matchesHistoryAction(top.action, actionName)
          ) {
            rt.undoScopes.pop();
            const synced = top.blockKeys
              ? { action: actionName, nodeIds: top.nodeIds, blockKeys: top.blockKeys }
              : { action: actionName, nodeIds: top.nodeIds };
            rt.redoScopes.push(synced);
            if (rt.redoScopes.length > ENGINE_MAX_UNDO_DEPTH) rt.redoScopes.shift();
            affectedNodeIds = synced.nodeIds;
            affectedBlockKeys = synced.blockKeys;
          } else {
            // Engine history diverged from local scope tracking (e.g. external MCP edit).
            rt.undoScopes.length = 0;
            rt.redoScopes.length = 0;
          }
        } else {
          const report = await client.redo();
          if (gen !== get().projectGen) return;
          actionName = report.reapplied_action;
          historyWarnings = report.structured_warnings ?? [];
          fallbackWarningStrings = report.warnings ?? [];
          if (prevUndoDepth !== null && report.undo_depth !== prevUndoDepth + 1) {
            historyEvicted = true;
          }
          const top = rt.redoScopes[rt.redoScopes.length - 1];
          if (
            top &&
            rt.redoScopes.length >= report.remaining_redo_depth + 1 &&
            matchesHistoryAction(top.action, actionName)
          ) {
            rt.redoScopes.pop();
            const synced = top.blockKeys
              ? { action: actionName, nodeIds: top.nodeIds, blockKeys: top.blockKeys }
              : { action: actionName, nodeIds: top.nodeIds };
            rt.undoScopes.push(synced);
            if (rt.undoScopes.length > ENGINE_MAX_UNDO_DEPTH) rt.undoScopes.shift();
            affectedNodeIds = synced.nodeIds;
            affectedBlockKeys = synced.blockKeys;
          } else {
            rt.undoScopes.length = 0;
            rt.redoScopes.length = 0;
          }
        }
        // Only drop open text drafts when block indices or unknown-scope text changed; single-block
        // `edit_block` history preserves drafts on every sibling block in the same chapter.
        if (TEXT_MUTATING_HISTORY_ACTIONS.has(actionName) && affectedBlockKeys === undefined) {
          if (affectedNodeIds !== null) {
            h.clearTextDrafts(affectedNodeIds);
          } else {
            h.clearTextDrafts();
          }
        }
        const refreshed = await internals.refreshStructureAndSettings(
          get().activeVolumeId,
          get().treeLimit,
          { fromHistory: true, historyEvicted },
        );
        if (!refreshed || gen !== get().projectGen) return;
        // Prune any open drafts, block errors, or selections whose node IDs no longer exist in
        // the post-undo/redo tree (e.g. after undoing an appended manuscript).
        const curDraftState = get();
        const draftNodeIds = new Set<number>();
        for (const key of Object.keys(curDraftState.textDrafts)) {
          const parsed = parseDraftKey(key);
          if (parsed !== null) draftNodeIds.add(parsed.nodeId);
        }
        for (const key of Object.keys(curDraftState.textBlockErrors)) {
          const parsed = parseDraftKey(key);
          if (parsed !== null) draftNodeIds.add(parsed.nodeId);
        }
        if (curDraftState.textSelection) {
          draftNodeIds.add(curDraftState.textSelection.nodeId);
        }
        if (draftNodeIds.size > 0) {
          const report = refreshed.report;
          const assignedAll = new Set<number>();
          for (const v of report.volumes) {
            for (const nid of v.node_ids ?? []) assignedAll.add(nid);
          }
          let missingIds = Array.from(draftNodeIds).filter(
            (nid) => findNodeSummary(report.tree, nid) === null && !assignedAll.has(nid),
          );
          if (missingIds.length > 0 && report.tree_truncated) {
            const full = await client.inspectStructure(0, report.total_nodes + 1);
            if (gen !== get().projectGen) return;
            missingIds = missingIds.filter((nid) => findNodeSummary(full.tree, nid) === null);
          }
          if (missingIds.length > 0) {
            h.clearTextDrafts(missingIds);
          }
        }
        if (
          actionName === 'replace_book_asset' ||
          actionName === 'replace_book_asset_batch' ||
          actionName === 'append_manuscript' ||
          actionName === 'replace_manuscript_source'
        ) {
          set((s) => ({ assetVersion: s.assetVersion + 1 }));
        }
        if (TEXT_MUTATING_HISTORY_ACTIONS.has(actionName)) {
          const cur = get();
          if (cur.rightToolPanel !== null || cur.editFindBarOpen) {
            const singleNode =
              affectedNodeIds && affectedNodeIds.length === 1 ? affectedNodeIds[0] : null;
            if (cur.editTool.skippedKeys.length > 0) {
              let nextSkipped: string[] = cur.editTool.skippedKeys;
              let prunedCount = 0;
              let firstPrunedNodeId: number | null = singleNode;
              if (affectedNodeIds === null) {
                const parsed = Number(nextSkipped[0]?.split(':')[0]);
                firstPrunedNodeId = Number.isFinite(parsed) ? parsed : null;
                prunedCount = nextSkipped.length;
                nextSkipped = [];
              } else if (affectedBlockKeys && affectedBlockKeys.length > 0) {
                for (const key of affectedBlockKeys) {
                  const parsed = parseDraftKey(key);
                  if (!parsed) continue;
                  const res = pruneSkippedKeysForBlock(
                    nextSkipped,
                    parsed.nodeId,
                    parsed.blockIndex,
                  );
                  if (res.prunedCount > 0 && firstPrunedNodeId === null) {
                    firstPrunedNodeId = parsed.nodeId;
                  }
                  nextSkipped = res.nextSkipped;
                  prunedCount += res.prunedCount;
                }
              } else if (affectedNodeIds.length > 0) {
                const invalidByNode = new Map<number, ReadonlySet<string> | null>();
                for (const nid of affectedNodeIds) invalidByNode.set(nid, null);
                const res = pruneSkippedKeysForNodes(nextSkipped, invalidByNode);
                nextSkipped = res.nextSkipped;
                prunedCount = res.prunedCount;
                if (res.prunedNodeIds.length > 0) firstPrunedNodeId = res.prunedNodeIds[0];
              }
              if (prunedCount > 0) {
                const chapterTitle =
                  firstPrunedNodeId !== null && cur.structure
                    ? findNodeDisplayTitle(cur.structure.tree, firstPrunedNodeId)
                    : null;
                cur.patchEditTool({
                  skippedKeys: nextSkipped,
                  skipsResetChapter: chapterTitle,
                });
              }
            }
            cur.triggerEditToolRescan(singleNode);
          }
        }
        const volId = refreshed.volumeId;
        const nodeId = refreshed.selectedNodeId;
        if (get().isPdfProject) {
          const impSeq = ++rt.imposeSeq;
          const compiled = await client.compileBook(volId);
          if (gen !== get().projectGen || get().activeVolumeId !== volId) return;
          set({
            diagnostics: compiled.diagnostics,
            compiledPdfBytes: compiled.pdfBytes,
          });
          const curState = get();
          if (curState.canvasView === 'imposed' || curState.imposedOutput !== null) {
            set({ compileState: 'imposing' });
            pdfImpose.seq = impSeq;
            pdfImpose.volId = volId;
            const imposed = await client.imposePdf(volId);
            if (
              gen !== get().projectGen ||
              impSeq !== rt.imposeSeq ||
              get().activeVolumeId !== volId
            ) {
              return;
            }
            const dropReading = get().memoryProfile === 'low_memory';
            set((s) => ({
              compiledPdfBytes: dropReading ? null : s.compiledPdfBytes,
              imposedOutput: imposed,
              activeSheetIndex: imposed.outputPdfPages
                ? Math.max(0, Math.min(imposed.outputPdfPages - 1, s.activeSheetIndex))
                : s.activeSheetIndex,
              compileState: 'ready',
            }));
          } else {
            set({ imposedOutput: null });
          }
        } else {
          const leafId =
            nodeId === null ? null : (firstLeafIdOf(refreshed.report.tree, nodeId) ?? nodeId);
          if (leafId !== null) {
            try {
              const prevLoaded = get().activeChapter;
              const needed =
                prevLoaded && prevLoaded.node_id === leafId
                  ? Math.max(80, prevLoaded.blocks.length)
                  : 80;
              const ch = await readChapterBlocks(client, leafId, needed);
              if (gen === get().projectGen) set({ activeChapter: ch });
            } catch {
              if (gen === get().projectGen) set({ activeChapter: null });
            }
          } else {
            set({ activeChapter: null });
          }
          if (gen !== get().projectGen) return;
          await internals.invalidateCompiled(true, volId, nodeId);
        }
        const label = formatHistoryAction(actionName, deps.i18n.t);
        const warningNotes =
          historyWarnings.length > 0
            ? historyWarnings.map((w) => formatStructuredWarning(w, deps.i18n))
            : fallbackWarningStrings;
        if (warningNotes.length > 0) {
          h.pushToast('warn', warningNotes.join(' '));
        } else {
          h.pushToast(
            'neutral',
            deps.i18n.t(direction === 'undo' ? 'toast.undid' : 'toast.redid', { action: label }),
          );
        }
        return true;
      });
      // A failed PDF re-impose must not leave the Sheets card spinning on 'imposing'.
      if (
        done === null &&
        pdfImpose.seq !== null &&
        gen === get().projectGen &&
        pdfImpose.seq === rt.imposeSeq &&
        get().activeVolumeId === pdfImpose.volId
      ) {
        set({ compileState: 'error' });
      }
    };
    const next = rt.historyChain.then(step, step);
    rt.historyChain = next.catch(() => undefined);
    return next;
  };

  const openChapterForPage = async (
    nodeId: number,
    page: number,
    startPage: number,
    endPage: number,
    opts?: { switchView?: boolean },
  ) => {
    const gen = get().projectGen;
    const nodeSeq = ++rt.selectNodeSeq;
    set({ selectedNodeId: nodeId, pendingTextScrollBlock: null });
    if (opts?.switchView !== false) {
      get().switchCanvasView('edit', { syncPosition: false });
    }
    const existing = get().activeChapter;
    if (existing && existing.node_id === nodeId) {
      const targetBlock = spreadPageToBlockIndex(page, startPage, endPage, existing.total_blocks);
      if (targetBlock < existing.blocks.length) {
        rt.textReadingBlockByNode.set(nodeId, targetBlock);
        rt.lastSyncedSpreadSeq = rt.spreadNavSeq;
        rt.lastSyncedTextSeq = rt.textNavSeq;
        set({
          pendingTextScrollBlock: {
            nodeId,
            blockIndex: targetBlock,
            token: ++rt.textScrollToken,
          },
        });
        return;
      }
    }
    await h.withBusy(
      deps.i18n.t('busy.openChapter'),
      async () => {
        await h.runAction(async (client) => {
          let ch =
            existing && existing.node_id === nodeId
              ? existing
              : await client.readChapter(nodeId, 0, 80, STUDIO_READ_CHAPTER_OPTS);
          if (nodeSeq !== rt.selectNodeSeq || gen !== get().projectGen) return;
          const targetBlock = spreadPageToBlockIndex(page, startPage, endPage, ch.total_blocks);
          if (targetBlock >= ch.blocks.length && ch.blocks.length < ch.total_blocks) {
            const needed = Math.min(2000, Math.max(80, targetBlock + 20));
            ch = await readChapterBlocks(client, nodeId, needed);
            if (nodeSeq !== rt.selectNodeSeq || gen !== get().projectGen) return;
          }
          rt.textReadingBlockByNode.set(nodeId, targetBlock);
          rt.lastSyncedSpreadSeq = rt.spreadNavSeq;
          rt.lastSyncedTextSeq = rt.textNavSeq;
          set({
            activeChapter: ch,
            ...(get().canvasView === 'edit'
              ? {
                  pendingTextScrollBlock: {
                    nodeId,
                    blockIndex: targetBlock,
                    token: ++rt.textScrollToken,
                  },
                }
              : {}),
          });
        });
      },
      'preview',
    );
  };

  const syncReadingPosition = (fromView: CanvasViewMode, toView: CanvasViewMode) => {
    const s = get();
    if (!s.structure || s.isPdfProject || !s.capabilities.can_edit_text) return;

    if (fromView === 'spread' && toView === 'edit') {
      const spreadMoved = rt.spreadNavSeq > rt.lastSyncedSpreadSeq;
      if (s.compiledPdfBytes && s.diagnostics) {
        const hit = chapterForSpreadPage(s.diagnostics, s.activeSpreadPage);
        if (!hit) {
          rt.lastSyncedSpreadSeq = rt.spreadNavSeq;
          return;
        }
        const chapterChanged = s.activeChapter?.node_id !== hit.chapter.node_id;
        if (!chapterChanged && !spreadMoved) {
          rt.lastSyncedSpreadSeq = rt.spreadNavSeq;
          return;
        }
        rt.lastSyncedSpreadSeq = rt.spreadNavSeq;
        rt.lastSyncedTextSeq = rt.textNavSeq;
        void openChapterForPage(
          hit.chapter.node_id,
          hit.page,
          hit.chapter.start_page,
          hit.chapter.end_page,
          { switchView: false },
        );
        return;
      }

      if (s.chapterPreview) {
        const previewNodeId = s.chapterPreview.node_id;
        // Quick Preview renders one chapter asynchronously; ignore a stale preview whose node
        // no longer matches the user's current selection (e.g. switching to Text before preview finishes).
        if (s.selectedNodeId !== null && previewNodeId !== s.selectedNodeId) {
          rt.lastSyncedSpreadSeq = rt.spreadNavSeq;
          return;
        }
        const leafId = firstLeafIdOf(s.structure.tree, previewNodeId) ?? previewNodeId;
        const chapterChanged = s.activeChapter?.node_id !== leafId;
        if (!chapterChanged && !spreadMoved) {
          rt.lastSyncedSpreadSeq = rt.spreadNavSeq;
          return;
        }
        rt.lastSyncedSpreadSeq = rt.spreadNavSeq;
        rt.lastSyncedTextSeq = rt.textNavSeq;
        const totalPreviewPages =
          previewNodeId === leafId ? Math.max(1, s.chapterPreview.total_chapter_pages) : 1;
        const previewPage =
          previewNodeId === leafId
            ? Math.max(1, Math.min(totalPreviewPages, s.previewSpreadPage))
            : 1;
        void openChapterForPage(leafId, previewPage, 1, totalPreviewPages, { switchView: false });
      }
      return;
    }

    if (fromView === 'edit' && toView === 'spread') {
      const spreadJustNavigated =
        rt.lastNavSource === 'spread' && rt.spreadNavSeq > rt.lastSyncedSpreadSeq;
      if (spreadJustNavigated) {
        rt.lastSyncedSpreadSeq = rt.spreadNavSeq;
        rt.lastSyncedTextSeq = rt.textNavSeq;
        return;
      }
      const ch = s.activeChapter;
      if (!ch) return;
      const textMoved = rt.textNavSeq > rt.lastSyncedTextSeq;
      const nodeId = ch.node_id;
      const totalBlocks = Math.max(1, ch.total_blocks);
      const readingBlock = rt.textReadingBlockByNode.get(nodeId) ?? 0;

      if (s.compiledPdfBytes && s.diagnostics) {
        if (!textMoved) return;
        const metric = s.diagnostics.chapters.find((c) => c.node_id === nodeId);
        if (!metric) return;
        const targetPage = blockIndexToSpreadPage(
          readingBlock,
          totalBlocks,
          metric.start_page,
          metric.end_page,
        );
        rt.lastSyncedSpreadSeq = rt.spreadNavSeq;
        rt.lastSyncedTextSeq = rt.textNavSeq;
        set({ activeSpreadPage: targetPage });
        return;
      }

      if (!s.capabilities.can_preview_chapter) return;
      const samePreviewChapter = s.chapterPreview?.node_id === nodeId;
      if (samePreviewChapter && s.chapterPreview) {
        if (!textMoved) return;
        const totalPreviewPages = Math.max(1, s.chapterPreview.total_chapter_pages);
        const targetPage = blockIndexToSpreadPage(readingBlock, totalBlocks, 1, totalPreviewPages);
        const winStart = (s.chapterPreview.page_offset ?? 0) + 1;
        const winEnd =
          winStart +
          Math.max(1, s.chapterPreview.svgs?.length ?? s.chapterPreview.rendered_pages ?? 1) -
          1;
        rt.lastSyncedSpreadSeq = rt.spreadNavSeq;
        rt.lastSyncedTextSeq = rt.textNavSeq;
        if (targetPage >= winStart && targetPage <= winEnd) {
          set({ previewSpreadPage: targetPage });
        } else {
          void get().loadPreviewWindow(Math.max(0, targetPage - 1), {
            targetSpreadPage: targetPage,
            fromSync: true,
          });
        }
        return;
      }

      // Quick Preview was showing a different chapter than the one edited in Text view.
      const client = s.client;
      if (!client) return;
      const reqSeq = ++rt.previewReqSeq;
      const gen = s.projectGen;
      const volId = s.activeVolumeId;
      rt.lastSyncedSpreadSeq = rt.spreadNavSeq;
      rt.lastSyncedTextSeq = rt.textNavSeq;
      const previewPages = MEMORY_PROFILE_LIMITS[s.memoryProfile].previewPages;
      void client
        .previewChapterSvg(volId, nodeId, previewPages, 0, true)
        .then((prev) => {
          if (
            reqSeq !== rt.previewReqSeq ||
            gen !== get().projectGen ||
            get().activeVolumeId !== volId
          ) {
            return;
          }
          const totalPreviewPages = Math.max(1, prev.total_chapter_pages);
          const targetPage = blockIndexToSpreadPage(readingBlock, totalBlocks, 1, totalPreviewPages);
          const winStart = (prev.page_offset ?? 0) + 1;
          const winEnd =
            winStart + Math.max(1, prev.svgs?.length ?? prev.rendered_pages ?? 1) - 1;
          if (targetPage >= winStart && targetPage <= winEnd) {
            set({ chapterPreview: prev, previewSpreadPage: targetPage });
          } else {
            set({ chapterPreview: prev, previewSpreadPage: winStart });
            void get().loadPreviewWindow(Math.max(0, targetPage - 1), {
              targetSpreadPage: targetPage,
              fromSync: true,
            });
          }
        })
        .catch(() => {
          // Keep current preview if the newly selected chapter cannot render yet.
        });
    }
  };

  const actions: EditorSliceActions = {
    setTextDraft: (key: string, draft: TextDraft | string | null) => {
      const normalized: TextDraft | null =
        draft === null
          ? null
          : typeof draft === 'string'
            ? { value: draft, format: get().textEditFormat }
            : draft;
      if (normalized === null) {
        rt.textDraftBases.delete(key);
      } else {
        const parsed = parseDraftKey(key);
        if (parsed) {
          rt.textReadingBlockByNode.set(parsed.nodeId, parsed.blockIndex);
          rt.textNavSeq += 1;
          rt.lastNavSource = 'text';
          if (!rt.textDraftBases.has(key)) {
            const active = get().activeChapter;
            if (active && active.node_id === parsed.nodeId) {
              const block = active.blocks.find((b) => b.index === parsed.blockIndex);
              if (block) {
                rt.textDraftBases.set(key, {
                  text: block.text,
                  markup: block.markup ?? null,
                });
              }
            }
          }
        }
      }
      set((s) => {
        const next = { ...s.textDrafts };
        if (normalized === null) {
          delete next[key];
        } else {
          next[key] = normalized;
        }
        const nextErrors =
          key in s.textBlockErrors
            ? (() => {
                const copy = { ...s.textBlockErrors };
                delete copy[key];
                return copy;
              })()
            : s.textBlockErrors;
        const dirty = rt.editRevision !== rt.savedRevision || Object.keys(next).length > 0;
        return { textDrafts: next, textBlockErrors: nextErrors, hasUnsavedChanges: dirty };
      });
    },

    setTextEditFormat: (format: TextFormat) => {
      set({ textEditFormat: format });
    },

    clearTextBlockError: (key: string) => {
      set((s) => {
        if (!(key in s.textBlockErrors)) return s;
        const copy = { ...s.textBlockErrors };
        delete copy[key];
        return { textBlockErrors: copy };
      });
    },

    setTextScrollTop: (projectGen: number, nodeId: number, scrollTop: number) => {
      set((s) =>
        s.projectGen !== projectGen || s.textScrollTops[nodeId] === scrollTop
          ? s
          : { textScrollTops: { ...s.textScrollTops, [nodeId]: scrollTop } },
      );
    },

    setTextReadingBlock: (
      projectGen: number,
      nodeId: number,
      blockIndex: number,
      fromUser = true,
    ) => {
      if (get().projectGen !== projectGen) return;
      rt.textReadingBlockByNode.set(nodeId, Math.max(0, blockIndex));
      if (fromUser) {
        rt.textNavSeq += 1;
        rt.lastNavSource = 'text';
      }
    },

    clearPendingTextScroll: (token: number) => {
      set((s) =>
        s.pendingTextScrollBlock?.token === token ? { pendingTextScrollBlock: null } : s,
      );
    },

    jumpToTextDraft: async () => {
      const s = get();
      if (!s.structure || s.isPdfProject || !s.capabilities.can_edit_text) return;
      const orderedLeafIds = collectLeafIds(s.structure.tree);
      const target = pickFirstDraftTarget(s.textDrafts, orderedLeafIds, {
        preferredNodeId: s.selectedNodeId,
        excludeNodeId: s.canvasView === 'edit' ? (s.activeChapter?.node_id ?? null) : null,
      });
      if (!target) return;
      const gen = s.projectGen;
      const targetVol = s.structure.volumes.find((v) => (v.node_ids ?? []).includes(target.nodeId));
      if (targetVol && targetVol.volume_id !== s.activeVolumeId) {
        await get().selectVolume(targetVol.volume_id);
        if (get().projectGen !== gen) return;
      }
      await get().jumpToBlock(target.nodeId, target.blockIndex);
    },

    setTextSelection: (selection) => set({ textSelection: selection }),

    markFocusedBlockScrolled: (token: number) => {
      set((s) =>
        s.focusedBlock?.token === token ? { focusedBlock: { ...s.focusedBlock, scrolled: true } } : s,
      );
    },

    selectNode: async (
      nodeId: number,
      switchToEdit = false,
      opts?: { atEnd?: boolean; stayOnCanvas?: boolean },
    ) => {
      set({ selectedNodeId: nodeId, pendingTextScrollBlock: null });
      if (opts?.stayOnCanvas && !switchToEdit) return;
      if (switchToEdit) get().switchCanvasView('edit', { syncPosition: false });
      const s = get();
      const targetView: CanvasViewMode = switchToEdit ? 'edit' : s.canvasView;
      const compiled = Boolean(s.compiledPdfBytes && s.diagnostics);
      const curStruct = s.structure;
      const nodeSeq = ++rt.selectNodeSeq;
      const gen = s.projectGen;
      const volId = s.activeVolumeId;

      // Resolve leaf node for container items (used for Text View & volume membership), while
      // letting Spread View preview/jump straight to the container's printed half-title divider!
      const summary = curStruct ? findNodeSummary(curStruct.tree, nodeId) : null;
      const isContainer = Boolean(summary && summary.children.length > 0);
      // A container split across books resolves to its first chapter in the active book, so a
      // "(cont.)" row opens this book's part of it (node_ids is complete even past the tree window).
      const containerLeaves = isContainer ? collectLeafIds(summary!.children) : [];
      const activeIds = new Set(curStruct?.volumes.find((v) => v.volume_id === volId)?.node_ids ?? []);
      const leafId = isContainer
        ? (containerLeaves.find((id) => activeIds.has(id)) ?? containerLeaves[0] ?? nodeId)
        : nodeId;
      rt.textReadingBlockByNode.set(leafId, 0);
      if (targetView === 'edit') {
        rt.textNavSeq += 1;
        rt.lastNavSource = 'text';
      } else {
        rt.lastSyncedSpreadSeq = rt.spreadNavSeq;
        rt.lastSyncedTextSeq = rt.textNavSeq;
      }
      const dividerMarker = isContainer
        ? s.diagnostics?.special_pages?.find(
            (p) => p.kind === 'divider_page' && p.node_id === nodeId,
          )
        : undefined;
      const chapterMetric = s.diagnostics?.chapters.find((c) => c.node_id === leafId);
      const targetPage = dividerMarker?.page ?? chapterMetric?.start_page;

      if (targetView === 'spread' && compiled && targetPage !== undefined) {
        set({ activeSpreadPage: targetPage });
      } else if (targetView === 'imposed') {
        if (targetPage !== undefined && s.imposedOutput?.plan) {
          const duplexMode = s.volumeSettings?.imposition.duplex_mode ?? 'duplex';
          const reverseBacks = s.volumeSettings?.imposition.reverse_manual_backs ?? true;
          const pageRange = s.volumeSettings?.imposition.page_range;
          const totalPages = s.diagnostics?.total_pages ?? s.imposedOutput.plan.logical_pages;
          let logicalPage: number | null = targetPage;
          if (pageRange?.trim()) {
            const selected = resolveSelectedPages(pageRange, totalPages);
            const selectedIdx = selected.indexOf(targetPage);
            logicalPage = selectedIdx >= 0 ? selectedIdx + 1 : null;
          }
          const loc =
            logicalPage !== null ? sheetLocationForPage(s.imposedOutput.plan, logicalPage) : null;
          const sheetIdx =
            logicalPage !== null
              ? sheetIndexForPage(s.imposedOutput.plan, logicalPage, duplexMode, reverseBacks)
              : null;
          const labelTitle =
            dividerMarker?.title ?? chapterMetric?.title ?? (summary ? nodeDisplayTitle(summary) : '');
          if (sheetIdx !== null && loc) {
            set({ activeSheetIndex: sheetIdx });
            const side =
              loc.side === 'back' ? deps.i18n.t('canvas.sheetBack') : deps.i18n.t('canvas.sheetFront');
            h.pushToast(
              'neutral',
              deps.i18n.t('toast.sheetJump', {
                title: labelTitle,
                page: targetPage,
                sheet: loc.sheetNum,
                side,
              }),
            );
          } else if (loc && (duplexMode === 'fronts_only' || duplexMode === 'backs_only')) {
            const printedSide = duplexMode === 'fronts_only' ? 'front' : 'back';
            const fallbackIdx = encodeOutputSide(
              loc.sheetNum,
              printedSide,
              s.imposedOutput.plan.total_sheets,
              duplexMode,
              reverseBacks,
            );
            set({ activeSheetIndex: fallbackIdx });
            const omittedSide =
              loc.side === 'back' ? deps.i18n.t('canvas.sheetBack') : deps.i18n.t('canvas.sheetFront');
            const shownSide =
              printedSide === 'back' ? deps.i18n.t('canvas.sheetBack') : deps.i18n.t('canvas.sheetFront');
            const mode =
              duplexMode === 'fronts_only'
                ? deps.i18n.t('impose.duplexFronts')
                : deps.i18n.t('impose.duplexBacks');
            h.pushToast(
              'neutral',
              deps.i18n.t('toast.sheetJumpOmitted', {
                title: labelTitle,
                page: targetPage,
                omittedSide,
                mode,
                sheet: loc.sheetNum,
                shownSide,
              }),
            );
          } else if (pageRange?.trim()) {
            h.pushToast(
              'neutral',
              deps.i18n.t('toast.sheetJumpOutOfRange', {
                title: labelTitle,
                page: targetPage,
                range: pageRange,
              }),
            );
          }
        } else {
          // Not compiled/imposed yet: switch to Spread (and its Typeset tab) so the chapter/divider is visibly shown.
          get().switchCanvasView('spread', { syncPosition: false });
        }
      }

      const assignedIds = new Set<number>();
      for (const v of curStruct?.volumes ?? []) {
        for (const nid of v.node_ids ?? []) assignedIds.add(nid);
      }
      const isExcludedLeaf = assignedIds.size > 0 && !assignedIds.has(leafId);

      const previewTargetId = isContainer ? nodeId : leafId;
      const previewIt =
        (targetView === 'spread' || (targetView === 'imposed' && targetPage === undefined)) &&
        (!compiled || isExcludedLeaf);
      await h.withBusy(
        previewIt ? deps.i18n.t('busy.preview') : deps.i18n.t('busy.openChapter'),
        async () => {
          await h.runAction(async (client) => {
            const ch = await client.readChapter(leafId, 0, 80, STUDIO_READ_CHAPTER_OPTS);
            if (nodeSeq === rt.selectNodeSeq && gen === get().projectGen) {
              set({ activeChapter: ch });
            }
          });
          const client = get().client;
          if (!previewIt || !client) return;
          if (nodeSeq !== rt.selectNodeSeq || gen !== get().projectGen) return;
          const reqSeq = ++rt.previewReqSeq;
          const isCurrent = () =>
            reqSeq === rt.previewReqSeq &&
            nodeSeq === rt.selectNodeSeq &&
            gen === get().projectGen &&
            get().activeVolumeId === volId;
          const windowEnd = (p: ChapterPreview) =>
            (p.page_offset ?? 0) + Math.max(1, p.svgs?.length ?? p.rendered_pages ?? 1);
          try {
            const previewPages = MEMORY_PROFILE_LIMITS[get().memoryProfile].previewPages;
            let prev = await client.previewChapterSvg(
              volId,
              previewTargetId,
              isContainer ? 1 : previewPages,
              0,
              true,
            );
            const lastPage = Math.max(1, prev.total_chapter_pages);
            if (opts?.atEnd && lastPage > windowEnd(prev) && isCurrent()) {
              // Start the last window on a spread so the final facing pair renders whole.
              const offset = spreadStart(Math.max(1, lastPage - previewPages + 1), lastPage) - 1;
              prev = await client.previewChapterSvg(
                volId,
                previewTargetId,
                lastPage - offset,
                offset,
                true,
              );
            }
            if (isCurrent()) {
              if (opts?.atEnd) {
                rt.spreadNavSeq += 1;
                rt.lastNavSource = 'spread';
              }
              set({
                chapterPreview: prev,
                previewSpreadPage: opts?.atEnd ? windowEnd(prev) : (prev.page_offset ?? 0) + 1,
              });
            }
          } catch {
            // Keep current spread if preview fails (e.g. empty chapter or missing font).
          }
        },
        'preview',
      );
    },

    jumpToBlock: async (nodeId: number, blockIndex: number) => {
      const nodeSeq = ++rt.selectNodeSeq;
      const gen = get().projectGen;
      rt.textReadingBlockByNode.set(nodeId, Math.max(0, blockIndex));
      rt.textNavSeq += 1;
      rt.lastNavSource = 'text';
      set({ selectedNodeId: nodeId, pendingTextScrollBlock: null });
      get().switchCanvasView('edit', { syncPosition: false });
      await h.runAction(async (client) => {
        const ch = await readChapterBlocks(client, nodeId, Math.max(80, blockIndex + 20));
        if (nodeSeq !== rt.selectNodeSeq || get().projectGen !== gen) return;
        set({
          activeChapter: ch,
          focusedBlock: { nodeId, blockIndex, token: Date.now(), scrolled: false },
        });
      });
    },

    loadMoreBlocks: async () => {
      const s = get();
      const ch = s.activeChapter;
      if (!ch || ch.blocks.length >= ch.total_blocks) return;
      const gen = s.projectGen;
      const nodeId = ch.node_id;
      const offset = ch.blocks.length;
      const nodeSeq = rt.selectNodeSeq;
      const initialSelectedNodeId = s.selectedNodeId;
      const inFlightKey = `${gen}:${nodeId}:${offset}`;
      if (rt.loadingMoreBlocks.has(inFlightKey)) return;
      rt.loadingMoreBlocks.add(inFlightKey);
      try {
        await h.runAction(async (client) => {
          const next = await client.readChapter(nodeId, offset, 80, STUDIO_READ_CHAPTER_OPTS);
          if (
            get().projectGen !== gen ||
            nodeSeq !== rt.selectNodeSeq ||
            get().selectedNodeId !== initialSelectedNodeId
          ) {
            return;
          }
          set((cur) => {
            if (
              !cur.activeChapter ||
              cur.activeChapter.node_id !== nodeId ||
              cur.activeChapter.blocks.length !== offset
            ) {
              return cur;
            }
            return {
              activeChapter: { ...next, blocks: [...cur.activeChapter.blocks, ...next.blocks] },
            };
          });
        });
      } finally {
        rt.loadingMoreBlocks.delete(inFlightKey);
      }
    },

    editBlock: async (
      nodeId: number,
      blockIndex: number,
      patch: string | EditBlockOptions,
    ) => {
      const opts: EditBlockOptions = typeof patch === 'string' ? { newText: patch } : patch;
      const draftKey = `${nodeId}:${blockIndex}`;
      return h.runAction(async (client) => {
        const gen = get().projectGen;
        const initialSelectedNodeId = get().selectedNodeId;
        const isStillViewingNode = () =>
          get().selectedNodeId === nodeId ||
          (get().activeChapter?.node_id === nodeId &&
            get().selectedNodeId === initialSelectedNodeId);
        // Defensively guard against overwriting a block that changed in the engine underneath an
        // open draft (e.g. via external MCP edit or another session write).
        if (opts.newText !== undefined) {
          const base = rt.textDraftBases.get(draftKey);
          if (base) {
            const liveCh = await client.readChapter(nodeId, blockIndex, 1, STUDIO_READ_CHAPTER_OPTS);
            if (gen !== get().projectGen) return null;
            const liveBlock = liveCh.blocks.find((b) => b.index === blockIndex);
            const changedUnderneath =
              liveBlock !== undefined &&
              (liveBlock.text !== base.text ||
                (base.markup !== null &&
                  liveBlock.markup !== undefined &&
                  liveBlock.markup !== base.markup));
            if (changedUnderneath && liveBlock) {
              rt.textDraftBases.set(draftKey, {
                text: liveBlock.text,
                markup: liveBlock.markup ?? null,
              });
              if (isStillViewingNode()) {
                const loadedCount =
                  get().activeChapter?.node_id === nodeId
                    ? get().activeChapter!.blocks.length
                    : 80;
                const ch = await readChapterBlocks(client, nodeId, Math.max(80, loadedCount));
                if (gen === get().projectGen && isStillViewingNode()) {
                  set({ activeChapter: ch });
                }
              }
              if (gen === get().projectGen) {
                set((s) => ({
                  textBlockErrors: {
                    ...s.textBlockErrors,
                    [draftKey]: deps.i18n.t('errors.draftConflict'),
                  },
                }));
                h.pushToast('warn', deps.i18n.t('toast.draftSaveConflict'));
              }
              return null;
            }
          }
        }
        let res;
        try {
          res = await client.editBlock(nodeId, blockIndex, opts);
        } catch (err) {
          const raw = err instanceof Error ? err.message : String(err);
          const isTransportErr =
            (err instanceof QuireError &&
              (err.code === 'wasm_panic' ||
                err.code === 'wasm_oom' ||
                err.code === 'session_expired' ||
                err.code === 'server_busy' ||
                err.code === 'request_timeout' ||
                err.code === 'network_error' ||
                err.code === 'internal')) ||
            /^(?:TypeError:\s*)?(?:Failed to fetch|NetworkError|Load failed)\b|^Failed to reach Local Native server|^WASM (?:worker|panic:|out of memory)|^(?:Session expired|Unknown or expired Mcp-Session-Id)|^HTTP 5\d\d\b/i.test(
              raw,
            );
          if (opts.format === 'markup' && !isTransportErr) {
            if (gen === get().projectGen) {
              set((s) => ({ textBlockErrors: { ...s.textBlockErrors, [draftKey]: raw } }));
            }
            return null;
          }
          if (err instanceof QuireError && err.code === 'plain_newline_unsupported') {
            if (gen === get().projectGen) {
              set((s) => ({
                textBlockErrors: {
                  ...s.textBlockErrors,
                  [draftKey]: deps.i18n.t('errors.plainNewlineUnsupported'),
                },
              }));
            }
            return null;
          }
          throw err;
        }
        if (gen !== get().projectGen) return res;
        if (opts.newText !== undefined && draftKey in get().textBlockErrors) {
          set((s) => {
            const copy = { ...s.textBlockErrors };
            delete copy[draftKey];
            return { textBlockErrors: copy };
          });
        }
        if (!res.changed) return res;
        h.recordUndoScope(
          opts.newText !== undefined ? 'edit_block' : 'edit_block_align',
          opts.newText !== undefined ? [nodeId] : [],
          opts.newText !== undefined ? [draftKey] : undefined,
        );
        if (isStillViewingNode()) {
          const loadedCount =
            get().activeChapter?.node_id === nodeId ? get().activeChapter!.blocks.length : 80;
          const ch = await readChapterBlocks(client, nodeId, Math.max(80, loadedCount));
          if (gen !== get().projectGen) return res;
          if (isStillViewingNode()) {
            set({ activeChapter: ch });
          }
          if (opts.newText !== undefined) {
            const refreshed = ch.blocks.find((b) => b.index === blockIndex);
            if (refreshed && draftKey in get().textDrafts) {
              rt.textDraftBases.set(draftKey, {
                text: refreshed.text,
                markup: refreshed.markup ?? null,
              });
            } else {
              rt.textDraftBases.delete(draftKey);
            }
          }
        } else if (opts.newText !== undefined) {
          if (draftKey in get().textDrafts) {
            const single = await client.readChapter(nodeId, blockIndex, 1, STUDIO_READ_CHAPTER_OPTS);
            if (gen !== get().projectGen) return res;
            const refreshed = single.blocks.find((b) => b.index === blockIndex);
            if (refreshed && draftKey in get().textDrafts) {
              rt.textDraftBases.set(draftKey, {
                text: refreshed.text,
                markup: refreshed.markup ?? null,
              });
            } else {
              rt.textDraftBases.delete(draftKey);
            }
          } else {
            rt.textDraftBases.delete(draftKey);
          }
        }
        await internals.refreshStructureAndSettings();
        if (gen !== get().projectGen) return res;
        await internals.invalidateCompiled(true, get().activeVolumeId, get().selectedNodeId);
        if (opts.newText !== undefined) {
          const cur = get();
          if (cur.rightToolPanel !== null || cur.editFindBarOpen) {
            if (cur.editTool.skippedKeys.length > 0) {
              const { nextSkipped, prunedCount } = pruneSkippedKeysForBlock(
                cur.editTool.skippedKeys,
                nodeId,
                blockIndex,
              );
              if (prunedCount > 0) {
                const chapterTitle = cur.structure
                  ? findNodeDisplayTitle(cur.structure.tree, nodeId)
                  : null;
                cur.patchEditTool({
                  skippedKeys: nextSkipped,
                  skipsResetChapter: chapterTitle,
                });
              }
            }
            cur.triggerEditToolRescan(nodeId);
          }
        }
        if (res.warnings && res.warnings.length > 0) {
          for (const w of res.warnings) {
            h.pushToast('warn', humanizeWarningText(w, deps.i18n.t));
          }
        }
        return res;
      });
    },

    deleteBlock: async (nodeId: number, blockIndex: number) => {
      await h.runAction(async (client) => {
        const gen = get().projectGen;
        const initialSelectedNodeId = get().selectedNodeId;
        const isStillViewingNode = () =>
          get().selectedNodeId === nodeId ||
          (get().activeChapter?.node_id === nodeId &&
            get().selectedNodeId === initialSelectedNodeId);
        await client.deleteBlock(nodeId, blockIndex);
        if (gen !== get().projectGen) return;
        h.recordUndoScope('delete_block', [nodeId]);
        if (isStillViewingNode()) {
          let ch;
          try {
            const loadedCount =
              get().activeChapter?.node_id === nodeId ? get().activeChapter!.blocks.length : 80;
            ch = await readChapterBlocks(client, nodeId, Math.max(80, loadedCount));
          } catch (err) {
            if (gen === get().projectGen) h.remapChapterTextDrafts(nodeId, [blockIndex]);
            throw err;
          }
          if (gen !== get().projectGen) return;
          h.remapChapterTextDrafts(nodeId, [blockIndex], isStillViewingNode() ? ch : undefined);
        } else {
          h.remapChapterTextDrafts(nodeId, [blockIndex]);
        }
        await internals.refreshStructureAndSettings();
        if (gen !== get().projectGen) return;
        await internals.invalidateCompiled(true, get().activeVolumeId, get().selectedNodeId);
        const cur = get();
        if (cur.rightToolPanel !== null || cur.editFindBarOpen) {
          if (cur.editTool.skippedKeys.length > 0) {
            const { nextSkipped, prunedCount } = pruneSkippedKeysFromBlockIndex(
              cur.editTool.skippedKeys,
              nodeId,
              blockIndex,
            );
            if (prunedCount > 0) {
              const chapterTitle = cur.structure
                ? findNodeDisplayTitle(cur.structure.tree, nodeId)
                : null;
              cur.patchEditTool({
                skippedKeys: nextSkipped,
                skipsResetChapter: chapterTitle,
              });
            }
          }
          cur.triggerEditToolRescan(nodeId);
        }
      });
    },

    deleteBlocks: async (nodeId: number, indices: number[]) => {
      await h.runAction(async (client) => {
        const gen = get().projectGen;
        const initialSelectedNodeId = get().selectedNodeId;
        const isStillViewingNode = () =>
          get().selectedNodeId === nodeId ||
          (get().activeChapter?.node_id === nodeId &&
            get().selectedNodeId === initialSelectedNodeId);
        const n = await client.deleteBlocks(nodeId, indices);
        if (gen !== get().projectGen) return;
        h.recordUndoScope('delete_blocks', [nodeId]);
        if (isStillViewingNode()) {
          let ch;
          try {
            const loadedCount =
              get().activeChapter?.node_id === nodeId ? get().activeChapter!.blocks.length : 80;
            ch = await readChapterBlocks(client, nodeId, Math.max(80, loadedCount));
          } catch (err) {
            if (gen === get().projectGen) h.remapChapterTextDrafts(nodeId, indices);
            throw err;
          }
          if (gen !== get().projectGen) return;
          h.remapChapterTextDrafts(nodeId, indices, isStillViewingNode() ? ch : undefined);
        } else {
          h.remapChapterTextDrafts(nodeId, indices);
        }
        await internals.refreshStructureAndSettings();
        if (gen !== get().projectGen) return;
        await internals.invalidateCompiled(true, get().activeVolumeId, get().selectedNodeId);
        const cur = get();
        if (cur.rightToolPanel !== null || cur.editFindBarOpen) {
          if (cur.editTool.skippedKeys.length > 0 && indices.length > 0) {
            const { nextSkipped, prunedCount } = pruneSkippedKeysFromBlockIndex(
              cur.editTool.skippedKeys,
              nodeId,
              Math.min(...indices),
            );
            if (prunedCount > 0) {
              const chapterTitle = cur.structure
                ? findNodeDisplayTitle(cur.structure.tree, nodeId)
                : null;
              cur.patchEditTool({
                skippedKeys: nextSkipped,
                skipsResetChapter: chapterTitle,
              });
            }
          }
          cur.triggerEditToolRescan(nodeId);
        }
        h.pushToast('ok', deps.i18n.tp('toast.deletedBlocks', n));
      });
    },

    replaceText: async (opts: ReplaceTextOptions) => {
      if (!opts.dryRun && hasConflictingTextDraftsForScope(opts.scopeNodeIds, opts.only)) {
        h.pushToast('warn', deps.i18n.t('toast.replaceBlockedByDrafts'));
        return null;
      }
      return h.runAction(
        async (client) => {
          const gen = get().projectGen;
          if (!opts.dryRun && hasConflictingTextDraftsForScope(opts.scopeNodeIds, opts.only)) {
            h.pushToast('warn', deps.i18n.t('toast.replaceBlockedByDrafts'));
            return null;
          }
          const report = await client.replaceText(opts);
          if (gen !== get().projectGen) return report;
          if (opts.dryRun) {
            set({
              dryRunSummary: `replace_text dry-run: ${report.replacements} replacement(s) across ${report.affected_nodes.length} chapter(s)`,
            });
          } else if (report.replacements > 0) {
            h.recordUndoScope('replace_text', report.affected_nodes);
            set({ dryRunSummary: null });
            await internals.refreshStructureAndSettings();
            if (gen !== get().projectGen) return report;
            await refreshLoadedChapter(client);
            if (gen !== get().projectGen) return report;
            await internals.invalidateCompiled(true, get().activeVolumeId, get().selectedNodeId);
            h.pushToast('ok', deps.i18n.tp('toast.replaced', report.replacements));
          }
          return report;
        },
        opts.dryRun ? undefined : deps.i18n.t('busy.replace'),
        'structural',
      );
    },

    applySmartTypography: async (opts: SmartTypographyOptions) => {
      if (!opts.dryRun && hasConflictingTextDraftsForScope(opts.scopeNodeIds, opts.only)) {
        h.pushToast('warn', deps.i18n.t('toast.smartTypographyBlockedByDrafts'));
        return null;
      }
      return h.runAction(
        async (client) => {
          const gen = get().projectGen;
          if (!opts.dryRun && hasConflictingTextDraftsForScope(opts.scopeNodeIds, opts.only)) {
            h.pushToast('warn', deps.i18n.t('toast.smartTypographyBlockedByDrafts'));
            return null;
          }
          const report = await client.applySmartTypography(opts);
          if (gen !== get().projectGen) return report;
          if (opts.dryRun) {
            set({
              dryRunSummary: `smart_typography dry-run: ${report.blocks_modified} block(s), ${report.titles_modified} title(s)`,
            });
          } else if (report.blocks_modified > 0 || report.titles_modified > 0) {
            h.recordUndoScope(
              'apply_smart_typography',
              report.by_node.map((n) => n.node_id),
            );
            set((s) => ({
              dryRunSummary: null,
              // Any real pass counts for the tour, whether it covered the book or one chapter.
              smartTypographyCount: s.smartTypographyCount + 1,
            }));
            await internals.refreshStructureAndSettings();
            if (gen !== get().projectGen) return report;
            await refreshLoadedChapter(client);
            if (gen !== get().projectGen) return report;
            await internals.invalidateCompiled(true, get().activeVolumeId, get().selectedNodeId);
            h.pushToast(
              'ok',
              formatSmartTypographyToast(report.blocks_modified, report.titles_modified, deps.i18n),
            );
          } else {
            h.pushToast(
              'neutral',
              formatSmartTypographyToast(report.blocks_modified, report.titles_modified, deps.i18n),
            );
          }
          return report;
        },
        opts.dryRun ? undefined : deps.i18n.t('busy.smartTypography'),
        'structural',
      );
    },

    toggleKeepWithNext: async (nodeId: number, blockIndex: number) => {
      const existing =
        get().volumeSettings?.layout.keep_with_next_blocks?.[String(nodeId)] ?? [];
      const has = existing.includes(blockIndex);
      const next = has
        ? existing.filter((i) => i !== blockIndex)
        : [...existing, blockIndex].sort((a, b) => a - b);
      const ok = await get().updateTypography(
        {
          keep_with_next_blocks: {
            [String(nodeId)]: next.length > 0 ? next : null,
          },
        },
        false,
      );
      if (ok) {
        h.pushToast(
          'neutral',
          deps.i18n.t(has ? 'toast.keepWithNextRemoved' : 'toast.keepWithNextAdded'),
        );
      }
    },

    undo: () => runHistoryStep('undo'),
    redo: () => runHistoryStep('redo'),

    configureImage: async (assetId: string, patch: ImageSpecPatch): Promise<boolean> => {
      const ok = await h.runAction(async (client) => {
        const gen = get().projectGen;
        const volId = get().activeVolumeId;
        const prevUndoDepth = get().structure?.undo_depth ?? 0;
        await client.configureImage(assetId, patch);
        if (gen !== get().projectGen) return false;
        const [imgs, struct] = await Promise.all([
          client.inspectImages(volId),
          client.inspectStructure(0, get().treeLimit),
        ]);
        if (gen !== get().projectGen) return false;
        if (struct.undo_depth > prevUndoDepth || prevUndoDepth >= ENGINE_MAX_UNDO_DEPTH) {
          h.recordUndoScope('configure_image', []);
        }
        const sameVol = get().activeVolumeId === volId;
        set({
          ...(sameVol ? { images: imgs } : {}),
          ...structureSlicePatch(struct),
        });
        if (
          patch.caption_override !== undefined ||
          patch.occurrence_caption_overrides !== undefined
        ) {
          await refreshLoadedChapter(client);
        }
        if (gen !== get().projectGen) return false;
        h.markUnsaved();
        const s = get();
        if (s.activeVolumeId === volId) {
          if (s.imagesModalOpen) {
            rt.pendingPreviewRefresh = true;
            await internals.invalidateCompiled(false, volId, s.selectedNodeId);
          } else {
            await internals.invalidateCompiled(true, volId, s.selectedNodeId);
          }
        }
        h.scheduleDraftSnapshot(struct.title, struct.asset_bytes);
        return true;
      });
      return ok === true;
    },

    replaceBookAsset: async (assetId: string, file: File) => {
      return h.runAction(
        async (client) => {
          const gen = get().projectGen;
          const volId = get().activeVolumeId;
          const prevUndoDepth = get().structure?.undo_depth ?? 0;
          const bytes = new Uint8Array(await file.arrayBuffer());
          const updated = await client.replaceBookAsset(
            assetId,
            file.name,
            bytes,
            file.type || undefined,
            volId,
          );
          if (gen !== get().projectGen) return updated;
          const [imgs, struct, settings] = await Promise.all([
            client.inspectImages(volId),
            client.inspectStructure(0, get().treeLimit),
            client.getVolumeSettings(volId),
          ]);
          if (gen !== get().projectGen) return updated;
          if (struct.undo_depth !== prevUndoDepth + 1) {
            rt.savedUndoDepth = null;
          }
          if (struct.undo_depth > prevUndoDepth || prevUndoDepth >= ENGINE_MAX_UNDO_DEPTH) {
            h.recordUndoScope('replace_book_asset', []);
          } else if (struct.undo_depth === 0) {
            rt.undoScopes.length = 0;
            rt.redoScopes.length = 0;
          }
          const sameVol = get().activeVolumeId === volId;
          set((s) => ({
            ...(sameVol
              ? {
                  images: imgs,
                  volumeSettings: h.withQueuedOptimistic(volId, settings),
                }
              : {}),
            ...structureSlicePatch(struct),
            assetVersion: s.assetVersion + 1,
          }));
          h.markUnsaved();
          const s = get();
          if (s.activeVolumeId === volId) {
            if (s.imagesModalOpen) {
              rt.pendingPreviewRefresh = true;
              await internals.invalidateCompiled(false, volId, s.selectedNodeId);
            } else {
              await internals.invalidateCompiled(true, volId, s.selectedNodeId);
            }
          }
          h.scheduleDraftSnapshot(struct.title, struct.asset_bytes);
          h.pushToast('ok', deps.i18n.t('toast.imageReplaced', { name: shortAssetName(assetId) }));
          for (const warn of updated.structured_warnings ?? []) {
            if (warn.detail?.kind === 'undo_budget_exceeded') {
              h.pushToast('warn', formatStructuredWarning(warn, deps.i18n));
            }
          }
          return updated;
        },
        deps.i18n.t('busy.replaceImage'),
        'structural',
      );
    },

    stageBookAssetBatchZip: async (file: File) => {
      return h.runAction(
        async (client) => {
          const gen = get().projectGen;
          const volId = get().activeVolumeId;
          const bytes = new Uint8Array(await file.arrayBuffer());
          const report = await client.stageBookAssetBatchZip(file.name, bytes, volId);
          if (gen !== get().projectGen) return report;
          const skipped = Math.max(0, report.total_files - report.matched_count);
          set({
            dryRunSummary: `replace_book_assets dry-run: ${report.matched_count} to replace, ${skipped} skipped`,
          });
          return report;
        },
        deps.i18n.t('busy.checkImages'),
        'structural',
      );
    },

    stageBookAssetBatchFiles: async (files: StagedBatchFilePayload[]) => {
      return h.runAction(
        async (client) => {
          const gen = get().projectGen;
          const volId = get().activeVolumeId;
          const report = await client.stageBookAssetBatchFiles(files, volId);
          if (gen !== get().projectGen) return report;
          const skipped = Math.max(0, report.total_files - report.matched_count);
          set({
            dryRunSummary: `replace_book_assets dry-run: ${report.matched_count} to replace, ${skipped} skipped`,
          });
          return report;
        },
        deps.i18n.t('busy.checkImages'),
        'structural',
      );
    },

    applyBookAssetBatch: async (
      batchId: string,
      opts?: { selectedAssetIds?: string[]; expectedStateVersion?: number },
    ): Promise<ApplyBookAssetBatchResult> => {
      let errorCode: string | undefined;
      const report = await h.runAction(
        async (client) => {
          const gen = get().projectGen;
          const volId = get().activeVolumeId;
          const prevUndoDepth = get().structure?.undo_depth ?? 0;
          let applied: AssetBatchApplyReport;
          try {
            applied = await client.applyBookAssetBatch(batchId, opts);
          } catch (err) {
            if (err instanceof QuireError) errorCode = err.code;
            throw err;
          }
          if (gen !== get().projectGen) return applied;
          const [imgs, struct, settings] = await Promise.all([
            client.inspectImages(volId),
            client.inspectStructure(0, get().treeLimit),
            client.getVolumeSettings(volId),
          ]);
          if (gen !== get().projectGen) return applied;
          if (struct.undo_depth !== prevUndoDepth + 1) {
            rt.savedUndoDepth = null;
          }
          if (struct.undo_depth > prevUndoDepth || prevUndoDepth >= ENGINE_MAX_UNDO_DEPTH) {
            h.recordUndoScope('replace_book_asset_batch', []);
          } else if (struct.undo_depth === 0) {
            rt.undoScopes.length = 0;
            rt.redoScopes.length = 0;
          }
          const sameVol = get().activeVolumeId === volId;
          set((s) => ({
            ...(sameVol
              ? {
                  images: imgs,
                  volumeSettings: h.withQueuedOptimistic(volId, settings),
                }
              : {}),
            ...structureSlicePatch(struct),
            assetVersion: s.assetVersion + 1,
            dryRunSummary: null,
          }));
          h.markUnsaved();
          const s = get();
          if (s.activeVolumeId === volId) {
            if (s.imagesModalOpen) {
              rt.pendingPreviewRefresh = true;
              await internals.invalidateCompiled(false, volId, s.selectedNodeId);
            } else {
              await internals.invalidateCompiled(true, volId, s.selectedNodeId);
            }
          }
          h.scheduleDraftSnapshot(struct.title, struct.asset_bytes);
          h.pushToast('ok', deps.i18n.tp('toast.imagesReplaced', applied.replaced_count));
          for (const warn of applied.structured_warnings ?? []) {
            if (warn.detail?.kind === 'undo_budget_exceeded') {
              h.pushToast('warn', formatStructuredWarning(warn, deps.i18n));
            }
          }
          return applied;
        },
        deps.i18n.t('busy.replaceImages'),
        'structural',
      );
      return report ? { ok: true, report } : { ok: false, code: errorCode };
    },

    discardBookAssetBatch: async (batchId?: string): Promise<boolean> => {
      const client = get().client;
      if (!client) return false;
      try {
        return await client.discardBookAssetBatch(batchId);
      } catch {
        return false;
      }
    },

    downloadBookAsset: async (assetId: string) => {
      await h.runAction(async (client) => {
        const gen = get().projectGen;
        const bin = await client.getAssetBytes(assetId);
        if (gen !== get().projectGen) return;
        const fname = bookAssetDownloadFilename(assetId, bin.mime);
        deps.triggerDownload(bin.bytes, fname, bin.mime || 'application/octet-stream');
        h.pushToast('ok', deps.i18n.t('toast.downloaded', { filename: fname }));
      });
    },

    downloadAllBookAssetsZip: async () => {
      await h.runAction(
        async (client) => {
          const gen = get().projectGen;
          const zipBytes = await client.exportBookAssetsZip();
          if (gen !== get().projectGen) return;
          const title = get().structure?.title ?? 'book';
          const fname = slugFile(title, 'illustrations.zip');
          deps.triggerDownload(zipBytes, fname, 'application/zip');
          h.pushToast('ok', deps.i18n.t('toast.downloadedAllImages', { filename: fname }));
        },
        deps.i18n.t('busy.exportImagesZip'),
        'structural',
      );
    },

    showImageInView: async (
      assetId: string,
      view: 'edit' | 'spread',
      explicitTargetNodeId?: number | null,
      page?: number | null,
    ) => {
      const initial = get();
      if (!initial.structure || initial.isPdfProject) return;
      const activeVol = initial.structure.volumes.find(
        (v) => v.volume_id === initial.activeVolumeId,
      );
      const activeNodeIds = new Set(activeVol?.node_ids ?? []);
      const resolvedNodeId =
        explicitTargetNodeId !== undefined && explicitTargetNodeId !== null
          ? explicitTargetNodeId
          : (() => {
              const item = initial.images.find((i) => i.asset_id === assetId);
              return item ? pickIllustrationTargetNodeId(item, activeNodeIds) : null;
            })();
      if (resolvedNodeId === null) return;

      const gen = initial.projectGen;
      const hadPendingPreview = rt.pendingPreviewRefresh;
      rt.pendingPreviewRefresh = false;
      if (initial.imagesModalOpen) {
        set({ imagesModalOpen: false });
      }

      const targetVol = initial.structure.volumes.find((v) =>
        (v.node_ids ?? []).includes(resolvedNodeId),
      );

      if (targetVol && targetVol.volume_id !== get().activeVolumeId) {
        await get().selectVolume(targetVol.volume_id);
        if (get().projectGen !== gen) return;
      }

      if (view === 'spread') {
        get().switchCanvasView('spread', { syncPosition: false });
        const compiled = Boolean(get().compiledPdfBytes && get().diagnostics);
        if (compiled && typeof page === 'number' && page > 0) {
          set({ selectedNodeId: resolvedNodeId });
          get().setActiveSpreadPage(page);
          return;
        }
        await get().selectNode(resolvedNodeId, false);
        return;
      }

      const nodeSeq = ++rt.selectNodeSeq;
      rt.textNavSeq += 1;
      rt.lastNavSource = 'text';
      set({ selectedNodeId: resolvedNodeId, pendingTextScrollBlock: null });
      get().switchCanvasView('edit', { syncPosition: false });
      await h.withBusy(
        deps.i18n.t('busy.openChapter'),
        async () => {
          await h.runAction(async (client) => {
            const pageSize = 80;
            const maxBlocksToScan = 2000;
            let loaded = await client.readChapter(
              resolvedNodeId,
              0,
              pageSize,
              STUDIO_READ_CHAPTER_OPTS,
            );
            if (nodeSeq !== rt.selectNodeSeq || gen !== get().projectGen) return;
            let match = loaded.blocks.find(
              (b) => b.kind === 'image' && b.asset_id?.trim() === assetId,
            );
            while (
              !match &&
              loaded.blocks.length < loaded.total_blocks &&
              loaded.blocks.length < maxBlocksToScan
            ) {
              const next = await client.readChapter(
                resolvedNodeId,
                loaded.blocks.length,
                pageSize,
                STUDIO_READ_CHAPTER_OPTS,
              );
              if (nodeSeq !== rt.selectNodeSeq || gen !== get().projectGen) return;
              if (next.blocks.length === 0) break;
              loaded = { ...next, blocks: [...loaded.blocks, ...next.blocks] };
              match = next.blocks.find(
                (b) => b.kind === 'image' && b.asset_id?.trim() === assetId,
              );
            }
            if (nodeSeq !== rt.selectNodeSeq || gen !== get().projectGen) return;
            if (match) {
              rt.textReadingBlockByNode.set(resolvedNodeId, match.index);
            }
            set({
              activeChapter: loaded,
              ...(match
                ? {
                    focusedBlock: {
                      nodeId: resolvedNodeId,
                      blockIndex: match.index,
                      token: Date.now(),
                      scrolled: false,
                    },
                  }
                : {}),
            });
          });
        },
        'preview',
      );
      if (hadPendingPreview && gen === get().projectGen) {
        const previewVolId = targetVol?.volume_id ?? get().activeVolumeId;
        void internals.refreshQuickPreview(previewVolId, resolvedNodeId);
      }
    },
  };

  return { actions, refreshLoadedChapter, syncReadingPosition, openChapterForPage };
}
