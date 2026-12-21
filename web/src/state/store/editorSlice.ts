import { formatByteLimit, formatStructuredWarning, humanizeMarkupError } from '@/client/humanizeError';
import {
  QuireError,
  type AssetBatchApplyReport,
  type AssetBatchStageReport,
  type ChangeOccurrence,
  type ChapterPreview,
  type HistoryScope,
  type ImageDiagnostic,
  type ImageSpec,
  type ImageSpecPatch,
  type NodeSummary,
  type QuireClient,
  type ReplaceTextOptions,
  type SmartTypographyOptions,
  type StagedBatchFilePayload,
  type TextFormat,
} from '@/client/types';
import {
  buildReviewGroups,
  pruneSkippedKeysForBlock,
  pruneSkippedKeysFromBlockIndex,
} from '@/features/editReview/editReviewModel';
import {
  blockIndexToSpreadPage,
  chapterForSheetPages,
  chapterForSpreadPage,
  chapterOnPage,
  isAtBookOpening,
  parseDraftKey,
  pickFirstDraftTarget,
  selectionPageInput,
  sheetIndexForTargetPage,
  sourcePagesOnPhysicalSheet,
  sourcePagesOnSheet,
  spreadPageToBlockIndex,
  targetPageForSelection,
} from '@/features/canvas/readingSync';
import { spreadStart } from '@/features/canvas/spreadMath';
import { pickIllustrationTargetNodeId } from '@/features/panels/assetNames';
import type { MessageKey, Translate } from '@/i18n';
import {
  chapterLocation,
  collectLeafIds,
  findNodeDisplayTitle,
  nodeDisplayTitle,
} from '@/state/structureTree';
import {
  MEMORY_PROFILE_VIEW,
  STUDIO_READ_CHAPTER_OPTS,
  selectCurrentSheets,
  slugFile,
  currentReport,
  structureSlicePatch,
} from './helpers';
import {
  blockEnd,
  containsBlock,
  extendChapter,
  findImageWindow,
  firstBlock,
  readChapterAt,
  rereadChapter,
  sameWindow,
} from './chapterWindow';
import { readLocalFile, type RuntimeHelpers } from './runtimeHelpers';
import type { SelectionController, SelectionPick } from './selection';
import { type BlockEdit, displayedVersion, draftLostTarget } from './textWrites';
import { outcomeUnknown, retryRead, unconfirmedWrite } from './writeRecovery';
import type {
  ApplyBookAssetBatchResult,
  CanvasViewMode,
  ReadingDestination,
  SliceSet,
  StoreGet,
  StoreInternals,
  StudioActions,
  StudioDeps,
  StudioRuntime,
  TextDraft,
} from './types';

const HISTORY_ACTION_MAP = {
  set_typography: 'toast.action.set_typography',
  set_imposition: 'toast.action.set_imposition',
  reset_settings: 'toast.action.reset_settings',
  nudge_trailing_pages: 'toast.action.nudge_trailing_pages',
  group_literary: 'toast.action.group_literary',
  ungroup_literary: 'toast.action.ungroup_literary',
  merge_literary_with_previous: 'toast.action.merge_literary_with_previous',
  split_chapter: 'toast.action.split_chapter',
  update_node: 'toast.action.update_node',
  set_physical_splits: 'toast.action.set_physical_splits',
  set_node_excluded: 'toast.action.set_node_excluded',
  auto_split_volumes: 'toast.action.auto_split_volumes',
  edit_block: 'toast.action.edit_block',
  edit_block_align: 'toast.action.edit_block_align',
  split_paragraph: 'toast.action.split_paragraph',
  join_paragraph: 'toast.action.join_paragraph',
  move_figure: 'toast.action.move_figure',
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
  set_image_dpi_caps: 'toast.action.configure_image',
} as const satisfies Record<string, MessageKey>;

export const HISTORY_ACTION_KEYS: Readonly<Record<string, MessageKey>> = HISTORY_ACTION_MAP;

/** Whether the history step reported by the engine rewrites the block an open draft edits. */
function scopeCoversDraft(scope: HistoryScope, key: string): boolean {
  if (!scope.affects_text) return false;
  const parsed = parseDraftKey(key);
  if (!parsed) return false;
  if (scope.node_ids && !scope.node_ids.includes(parsed.nodeId)) return false;
  return !scope.blocks || scope.blocks.includes(parsed.blockIndex);
}

export function formatHistoryAction(actionName: string, t: Translate): string {
  const key = HISTORY_ACTION_KEYS[actionName];
  return key ? t(key) : actionName.replace(/_/g, ' ');
}

// A settings acknowledgement identifies the saved values, but only a new inventory
// can measure them. Keep per-book membership so sibling captions stay editable.
function withoutImageMeasurements(image: ImageDiagnostic): ImageDiagnostic {
  const unmeasured = { effective_dpi: null, effective_width_percent: null, limits: null };
  return {
    ...image,
    ...unmeasured,
    page: null,
    note: null,
    severity: image.unreadable || image.raster_overflow ? image.severity : 'ok',
    occurrences: image.occurrences?.map((occ) => ({ ...occ, ...unmeasured })),
  };
}

// If the refresh fails, a later per-occurrence edit must still see the accepted overrides.
// Otherwise migrating an old shared caption again can overwrite the first correction.
function acceptedImageSettings(image: ImageDiagnostic, spec: ImageSpec): ImageDiagnostic {
  const { occurrence_caption_overrides: overrides, ...settings } = spec;
  return {
    ...image,
    ...settings,
    page: null,
    occurrences: image.occurrences?.map((occ) => ({
      ...occ,
      caption_override: overrides?.[occ.occurrence_key] ?? spec.caption_override,
      effective_caption: undefined,
    })),
  };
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
  | 'applyTextDraft'
  | 'setTextSelection'
  | 'markFocusedBlockScrolled'
  | 'selectNode'
  | 'jumpToSpreadPage'
  | 'jumpToBlock'
  | 'loadMoreBlocks'
  | 'deleteBlock'
  | 'deleteBlocks'
  | 'replaceText'
  | 'applySmartTypography'
  | 'toggleKeepWithNext'
  | 'undo'
  | 'redo'
  | 'rewindHistory'
  | 'configureImage'
  | 'setImageDpiCaps'
  | 'replaceBookAsset'
  | 'stageBookAssetBatch'
  | 'applyBookAssetBatch'
  | 'downloadBookAsset'
  | 'downloadAllBookAssetsZip'
  | 'showImageInView'
> & { editBlock: BlockEdit };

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
  set: SliceSet,
  get: StoreGet,
  rt: StudioRuntime,
  deps: StudioDeps,
  h: RuntimeHelpers,
  internals: StoreInternals,
  selection: SelectionController,
): {
  actions: EditorSliceActions;
  refreshLoadedChapter: StoreInternals['refreshLoadedChapter'];
  syncReadingPosition: StoreInternals['syncReadingPosition'];
  openChapterForPage: StoreInternals['openChapterForPage'];
} {
  // After a text-wide edit, re-read every block the Text view has loaded (not only the first
  // page), so the paragraphs on screen show the new text.
  const refreshLoadedChapter = async (client: QuireClient) => {
    const snap = selection.snapshot();
    const loaded = get().activeChapter;
    const nodeId = get().selectedNodeId;
    if (loaded) {
      const ch = await readAfterWrite(snap.gen, () =>
        rereadChapter(client, loaded.node_id, loaded),
      );
      if (!sameWindow(loaded, get().activeChapter)) return;
      selection.refreshInPlace({
        expectedGen: snap.gen,
        chapter: ch ?? null,
        onlyIfLoadedNode: loaded.node_id,
      });
    } else if (nodeId !== null) {
      const { leafId } = chapterLocation(get().structure, nodeId);
      const ch = await readAfterWrite(snap.gen, () =>
        client.readChapter(leafId, 0, 80, STUDIO_READ_CHAPTER_OPTS),
      );
      selection.showForPick(snap, { chapter: ch ?? null });
    }
  };

  // A read after a committed write can fail independently. Report it and still run
  // the normal history, snapshot and preview updates for the accepted change.
  const readAfterWrite = async <T>(gen: number, read: () => Promise<T>): Promise<T | undefined> => {
    try {
      return await read();
    } catch (error) {
      if (gen === get().projectGen && !rt.disposed) h.reportProblem(error, null);
      return undefined;
    }
  };

  let imageReadSeq = 0;
  const refreshAfterImageEdit = async (
    client: QuireClient,
    gen: number,
    change:
      | {
          kind: 'configure';
          patch: ImageSpecPatch;
          recover: (image: ImageDiagnostic) => ImageDiagnostic;
        }
      | { kind: 'replace' | 'batch'; prevUndoDepth: number; volumeId: number; diagnostics: ImageDiagnostic[] },
  ) => {
    const current = () => gen === get().projectGen && !rt.disposed;
    if (!current()) return false;
    const seq = ++imageReadSeq;
    // Image bytes and overrides are shared across books. Retire all compiled
    // pages on acknowledgement, even if another book is already on screen.
    void internals.invalidateCompiled(false);
    const pick = selection.snapshot();
    const volId = pick.volumeId;
    const [images, report, settings] = await Promise.all([
      readAfterWrite(gen, () => retryRead(
        () => client.inspectImages(volId),
        () => current() && seq === imageReadSeq && selection.isVolumePickCurrent(pick),
      )),
      readAfterWrite(gen, () => client.inspectStructure(0, get().treeLimit)),
      change.kind === 'configure'
        ? undefined
        : readAfterWrite(gen, () => client.getVolumeSettings(volId)),
    ]);
    if (!current()) return false;
    if (!report || (change.kind !== 'configure' && report.undo_depth !== change.prevUndoDepth + 1)) {
      rt.savedUndoDepth = null;
    }
    // A later edit may have published a newer history while this inventory was loading.
    const applicable = report && currentReport(get().structure, report);
    const latest = seq === imageReadSeq && applicable !== null;
    const sameVol = latest && selection.isVolumePickCurrent(pick);
    const recoverInventory = (previous: ImageDiagnostic[]) => {
      const replacements = new Map(change.kind === 'configure' ? [] :
        change.diagnostics.map((image) => [image.asset_id, image] as const));
      return previous.map((image) => {
        if (change.kind === 'configure') {
          const accepted = change.recover(image);
          if (accepted !== image) return withoutImageMeasurements(accepted);
        } else {
          const replacement = replacements.get(image.asset_id);
          if (replacement) return change.volumeId === volId ? replacement : withoutImageMeasurements(replacement);
        }
        return image.page == null ? image : { ...image, page: null };
      });
    };
    set((s) => ({
      ...(latest && applicable ? structureSlicePatch(deps.browserDraftStore.withShelfTitle(applicable)) : {}),
      ...(sameVol ? { images: images ?? recoverInventory(s.images) } : {}),
      ...(sameVol && settings && settings.state_version >= (s.volumeSettings?.state_version ?? 0)
        ? { volumeSettings: h.withQueuedOptimistic(volId, settings) } : {}),
      ...(change.kind === 'configure' ? {} : { assetVersion: s.assetVersion + 1 }),
      ...(change.kind === 'batch' ? { dryRunSummary: null } : {}),
    }));
    h.markUnsaved();
    const { structure } = get();
    if (structure) h.scheduleDraftSnapshot(structure.title, structure.asset_bytes);

    if (
      change.kind === 'configure' &&
      (change.patch.caption_override !== undefined || change.patch.occurrence_caption_overrides !== undefined)
    ) {
      await refreshLoadedChapter(client);
    }
    if (!current()) return false;
    if (selection.isVolumePickCurrent(pick)) {
      if (get().activeModal?.kind === 'images') rt.pendingPreviewRefresh = true;
      else await internals.refreshQuickPreview(volId, get().selectedNodeId);
    }
    return current();
  };

  // Only an explicit Save after seeing the newer text may replace it.
  const reportConflict = (nodeId: number, draftIndex?: number) => {
    const { activeChapter, textDrafts, textSelection, focusedBlock } = get();
    if (textSelection?.nodeId === nodeId) set({ textSelection: null });
    if (focusedBlock?.nodeId === nodeId) set({ focusedBlock: null });
    const key = `${nodeId}:${draftIndex}`;
    if (draftIndex === undefined || !textDrafts[key]) {
      h.pushToast('warn', deps.i18n.t('toast.chapterChanged'));
      return;
    }
    if (activeChapter?.node_id === nodeId) {
      if (draftLostTarget(textDrafts[key], activeChapter, draftIndex)) {
        h.pushToast('warn', deps.i18n.t('edit.draftMoved'));
        return;
      }
      const block = activeChapter.blocks.find((b) => b.index === draftIndex);
      if (block) rt.textDraftBases.set(key, { text: block.text, markup: block.markup ?? null });
    }
    set((s) => ({
      textBlockErrors: { ...s.textBlockErrors, [key]: deps.i18n.t('errors.draftConflict') },
    }));
    h.pushToast('warn', deps.i18n.t('toast.draftSaveConflict'));
  };

  const refreshConflict = async (
    client: QuireClient,
    gen: number,
    nodeId: number,
    draftIndex?: number,
  ) => {
    if (gen !== get().projectGen) return;
    if (get().activeChapter?.node_id === nodeId) await refreshLoadedChapter(client);
    if (gen !== get().projectGen) return;
    reportConflict(nodeId, draftIndex);
    void internals.invalidateCompiled(false);
    await readAfterWrite(gen, () => internals.refreshStructureAndSettings());
  };

  // A rescan may be the first indication of an edit from another session.
  const checkReviewVersion = async (client: QuireClient, gen: number, version: number) => {
    const known = get().structure?.state_version;
    if (known === undefined || version <= known) return;
    await h.reconcileUnconfirmedWrite(client, gen, known, undefined, 'review');
  };

  const writeImage = async <T>(client: QuireClient, gen: number, write: () => Promise<T>) => {
    const version = get().structure?.state_version;
    try {
      return await write();
    } catch (error) {
      if (outcomeUnknown(error) && gen === get().projectGen && !rt.disposed) {
        const seq = ++imageReadSeq;
        // A late gallery read must not restore measurements from before the write.
        const pending = get().images.map(withoutImageMeasurements);
        set({ images: pending });
        await h.reconcileUnconfirmedWrite(client, gen, version);
        const current = () => gen === get().projectGen && seq === imageReadSeq && !rt.disposed;
        if (current() && get().images === pending) {
          const pick = selection.snapshot();
          const images = await readAfterWrite(gen, () => client.inspectImages(pick.volumeId));
          if (images && current() && get().images === pending && selection.isVolumePickCurrent(pick)) {
            set({ images });
          }
        }
        if (current() && get().activeModal?.kind === 'images') rt.pendingPreviewRefresh = true;
        throw unconfirmedWrite(error);
      }
      throw error;
    }
  };

  const refreshAfterDeletion = async (
    client: QuireClient,
    gen: number,
    initialSelectedNodeId: number | null,
    nodeId: number,
    indices: number[],
  ) => {
    if (gen !== get().projectGen) return;
    const isStillViewingNode = () =>
      get().selectedNodeId === nodeId ||
      (get().activeChapter?.node_id === nodeId && get().selectedNodeId === initialSelectedNodeId);
    const loaded = get().activeChapter;
    const chapter = isStillViewingNode()
      ? await readAfterWrite(gen, () => rereadChapter(client, nodeId, loaded))
      : undefined;
    if (gen !== get().projectGen) return;
    const replace = isStillViewingNode() && sameWindow(loaded, get().activeChapter);
    h.remapChapterTextDrafts(nodeId, indices, replace ? chapter ?? null : undefined);
    if (rt.readingDest?.source === 'edit' && rt.readingDest.leafId === nodeId) {
      rt.readingDest = null;
    }
    await internals.refreshStructureAndSettings();
    if (gen !== get().projectGen) return;
    await internals.invalidateCompiled(true, get().activeVolumeId, get().selectedNodeId);
    if (gen !== get().projectGen) return;
    const cur = get();
    if (cur.activeModal?.kind === 'proofing' || cur.editTool.findQuery) {
      if (cur.editTool.skippedKeys.length > 0 && indices.length > 0) {
        const { nextSkipped, prunedCount } = pruneSkippedKeysFromBlockIndex(
          cur.editTool.skippedKeys,
          nodeId,
          Math.min(...indices),
        );
        if (prunedCount > 0) {
          cur.patchEditTool({
            skippedKeys: nextSkipped,
            skipsResetChapter: cur.structure ? findNodeDisplayTitle(cur.structure.tree, nodeId) : null,
          });
        }
      }
      cur.triggerEditToolRescan(nodeId);
    }
  };

  const removeBlocks = async (nodeId: number, indices: number[], batch: boolean) => {
    const { projectGen, selectedNodeId, textRewrite } = get();
    if (!indices.length || textRewrite !== null || rt.bookChanges) return false;
    const current = () => projectGen === get().projectGen && !rt.disposed;
    const hasDraft = () => {
      const { textDrafts } = get();
      if (!indices.some((i) => textDrafts[`${nodeId}:${i}`] !== undefined)) return false;
      h.pushToast('warn', deps.i18n.t('toast.deleteBlockedByDrafts'));
      return true;
    };
    if (hasDraft()) return false;

    const ok = await h.textWrites.rewrite(nodeId, () =>
      h.withStructuralLock(() => h.runAction(async (client) => {
        if (!current() || hasDraft()) return false;
        const loaded = get().activeChapter;
        const version = loaded?.node_id === nodeId && loaded.state_version !== undefined
          ? await displayedVersion(client, loaded, indices)
          : get().structure?.state_version;
        if (!current()) return false;
        if (version === null) {
          await refreshConflict(client, projectGen, nodeId);
          return false;
        }
        let count;
        try {
          count = batch
            ? await client.deleteBlocks(nodeId, indices, version)
            : await client.deleteBlock(nodeId, indices[0], version).then(() => 1);
        } catch (error) {
          if (outcomeUnknown(error)) {
            await h.reconcileUnconfirmedWrite(client, projectGen, version, nodeId);
            throw unconfirmedWrite(error);
          }
          if (!(error instanceof QuireError && error.code === 'stale_preview')) throw error;
          await refreshConflict(client, projectGen, nodeId);
          return false;
        }
        if (!count || !current()) return false;
        await refreshAfterDeletion(client, projectGen, selectedNodeId, nodeId, indices);
        if (!current()) return false;
        if (batch) h.pushToast('ok', deps.i18n.tp('toast.deletedBlocks', count));
        return true;
      })),
    );
    return ok === true;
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

  // Timers and follow-ups scheduled against the state a history move is about to replace.
  const dropLayoutFollowUps = () => {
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
  };

  const runHistoryStep = (direction: 'undo' | 'redo', requestedVersion?: number): Promise<void> => {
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
      // A lost reply or another writer can leave the cached history pointing at a different
      // paragraph. Hold the editor through inspection and apply exactly the inspected step.
      let expectedVersion = requestedVersion;
      const drafts = Object.keys(get().textDrafts);
      if (drafts.length) {
        const live = await h.runAction((client) => client.inspectStructure(0, 0));
        if (!live || queuedGen !== get().projectGen || rt.disposed) return;
        const scope = direction === 'undo' ? live.undo_scope : live.redo_scope;
        if (!scope || !Number.isSafeInteger(live.state_version) ||
            (requestedVersion !== undefined && live.state_version !== requestedVersion)) {
          h.pushToast('warn', deps.i18n.t('toast.historyChanged'));
          return;
        }
        if (drafts.some((key) => scopeCoversDraft(scope, key))) {
          h.pushToast('warn', deps.i18n.t(
            direction === 'undo' ? 'toast.undoBlockedByDrafts' : 'toast.redoBlockedByDrafts',
          ));
          return;
        }
        expectedVersion = live.state_version;
      }
      dropLayoutFollowUps();

      const gen = get().projectGen;
      const prevUndoDepth = get().structure?.undo_depth ?? null;
      await h.runAction(async (client) => {
        const previousVersion = expectedVersion ?? get().structure?.state_version;
        const result = await client[direction](expectedVersion).catch(async (error: unknown) => {
          if (outcomeUnknown(error)) {
            await h.reconcileUnconfirmedWrite(client, gen, previousVersion);
            throw unconfirmedWrite(error);
          }
          if (!(error instanceof QuireError && error.code === 'stale_preview')) throw error;
          if (gen === get().projectGen && !rt.disposed) {
            h.pushToast('warn', deps.i18n.t('toast.historyChanged'));
          }
          return null;
        });
        if (!result || gen !== get().projectGen) return;
        const undo = 'reverted_action' in result;
        const actionName = undo ? result.reverted_action : result.reapplied_action;
        const depth = undo ? result.remaining_undo_depth : result.undo_depth;
        const historyEvicted = prevUndoDepth !== null && depth !== prevUndoDepth + (undo ? -1 : 1);
        const { scope } = result;
        const affectedNodeIds = scope.node_ids ?? null;
        if (scope.affects_text) h.invalidateReviewTargets(scope);
        const { textSelection } = get();
        if (scope.affects_text && !scope.blocks && textSelection &&
            (!affectedNodeIds || affectedNodeIds.includes(textSelection.nodeId))) {
          set({ textSelection: null });
        }
        const report = await internals.refreshStructureAndSettings(undefined, get().treeLimit, {
          fromHistory: true,
          historyEvicted,
        });
        if (!report || gen !== get().projectGen) return;
        if (
          actionName === 'replace_book_asset' ||
          actionName === 'replace_book_asset_batch' ||
          actionName === 'append_manuscript' ||
          actionName === 'replace_manuscript_source'
        ) {
          set((s) => ({ assetVersion: s.assetVersion + 1 }));
        }
        if (scope.affects_text) {
          const cur = get();
          if (cur.activeModal?.kind === 'proofing' || cur.editTool.findQuery) {
            const singleNode =
              affectedNodeIds && affectedNodeIds.length === 1 ? affectedNodeIds[0] : null;
            cur.triggerEditToolRescan(singleNode);
          }
        }
        if (!get().isPdfProject) await internals.invalidateCompiled(true);
        const label = formatHistoryAction(actionName, deps.i18n.t);
        const warningNotes = result.structured_warnings?.length
          ? result.structured_warnings.map((w) => formatStructuredWarning(w, deps.i18n))
          : result.warnings ?? [];
        if (warningNotes.length > 0) {
          h.pushToast('warn', warningNotes.join(' '));
        } else {
          h.pushToast(
            'neutral',
            deps.i18n.t(direction === 'undo' ? 'toast.undid' : 'toast.redid', { action: label }),
          );
        }
      });
    };
    return h.whileBooksChange(async () => {
      await h.textWrites.rewrite('all', step);
    });
  };

  const rewindHistory = (depth: number): Promise<'done' | 'refused' | 'failed'> => {
    const gen = get().projectGen;
    let outcome: 'done' | 'refused' | 'failed' = 'refused';
    const rewind = async () => {
      if (!get().structure || gen !== get().projectGen) return;
      await h.waitForPendingPatches();
      if (gen !== get().projectGen) return;
      // A draft is text the learner has not applied yet. Undo would leave it describing a
      // paragraph that no longer exists, so ask for it first instead of dropping it.
      if (Object.keys(get().textDrafts).length) {
        h.pushToast('warn', deps.i18n.t('toast.undoBlockedByDrafts'));
        return;
      }
      let undone = 0;
      let textChanged = false;
      const finished = await h.runAction(async (client) => {
        const start = await client.inspectStructure(0, 0);
        const count = start.undo_depth - depth;
        if (gen !== get().projectGen || count <= 0 || !Number.isSafeInteger(start.state_version)) return false;
        dropLayoutFollowUps();
        let version = start.state_version;
        for (let i = 0; i < count; i += 1) {
          // Each move names the state it expects, so a writer between moves stops the rewind.
          const result = await client.undo(version).catch(async (error: unknown) => {
            if (outcomeUnknown(error)) {
              await h.reconcileUnconfirmedWrite(client, gen, version);
              throw unconfirmedWrite(error);
            }
            if (!(error instanceof QuireError && error.code === 'stale_preview')) throw error;
            return null;
          });
          if (!result) return 'moved';
          undone += 1;
          if (result.scope.affects_text) {
            textChanged = true;
            h.invalidateReviewTargets(result.scope);
          }
          if (i + 1 < count) {
            const live = await client.inspectStructure(0, 0);
            if (live.undo_depth !== start.undo_depth - undone) return 'moved';
            version = live.state_version;
          }
        }
        return true;
      });
      if (gen !== get().projectGen || rt.disposed) return;
      if (undone > 0) {
        if (textChanged) set({ textSelection: null });
        await internals.refreshStructureAndSettings(undefined, get().treeLimit, { fromHistory: true });
        if (gen !== get().projectGen) return;
        if (textChanged) {
          const cur = get();
          if (cur.activeModal?.kind === 'proofing' || cur.editTool.findQuery) cur.triggerEditToolRescan(null);
        }
        if (!get().isPdfProject) await internals.invalidateCompiled(true);
        h.pushToast('neutral', deps.i18n.tp('toast.undidSince', undone, { count: undone }));
      }
      if (finished === 'moved') h.pushToast('warn', deps.i18n.t('toast.historyChanged'));
      outcome = finished === true ? 'done' : finished === false ? 'refused' : 'failed';
    };
    return h.whileBooksChange(async () => {
      await h.textWrites.rewrite('all', rewind);
    }).then(() => outcome);
  };

  // Keep the exact source of a printed finding for the next switch to Text.
  // A different page, selection or book revision retires the link.
  let linkedSource: {
    pick: SelectionPick;
    dest: ReadingDestination | null;
    version: number | undefined;
    page: number;
    nodeId: number;
    blockIndex: number;
  } | undefined;

  const linkSpreadSource = (page: number, nodeId?: number, blockIndex?: number) => {
    linkedSource = nodeId !== undefined && blockIndex !== undefined ? {
      pick: selection.snapshot(),
      dest: rt.readingDest,
      version: get().structure?.state_version,
      page, nodeId, blockIndex,
    } : undefined;
  };

  const openChapterForPage = async (
    nodeId: number,
    page: number,
    startPage: number,
    endPage: number,
    opts?: { switchView?: boolean; destToAck?: ReadingDestination | null },
  ) => {
    const source = linkedSource;
    linkedSource = undefined;
    const exact = source && source.page === page && source.nodeId === nodeId &&
      source.dest === rt.readingDest && source.version === get().structure?.state_version &&
      selection.isPickCurrent(source.pick) ? source.blockIndex : undefined;
    const targetFor = (count: number) => exact !== undefined && exact >= 0 && exact < count
      ? exact : spreadPageToBlockIndex(page, startPage, endPage, count);
    const position = (blockIndex: number) => {
      rt.textReadingBlockByNode.set(nodeId, blockIndex);
      if (opts?.destToAck && rt.readingDest === opts.destToAck) {
        opts.destToAck.applied.edit = true;
      } else if (opts?.switchView !== false) {
        rt.readingDest = {
          volId: get().activeVolumeId,
          structureVersion: get().structure?.state_version,
          source: 'edit',
          nodeId,
          leafId: nodeId,
          blockIndex,
          page,
          applied: { edit: true, spread: true, imposed: false },
        };
      }
      const target = { nodeId, blockIndex, token: ++rt.textScrollToken };
      return {
        pendingTextScrollBlock: target,
        focusedBlock: exact === blockIndex ? { ...target, scrolled: true } : null,
      };
    };
    const pick = selection.pick({ nodeId, extra: { pendingTextScrollBlock: null } });
    if (opts?.switchView !== false) {
      get().switchCanvasView('edit', { syncPosition: false });
    }
    const existing = get().activeChapter;
    if (existing && existing.node_id === nodeId) {
      const targetBlock = targetFor(existing.total_blocks);
      if (containsBlock(existing, targetBlock)) {
        if (get().canvasView === 'edit') set(position(targetBlock));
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
          if (!selection.isPickCurrent(pick)) return;
          const targetBlock = targetFor(ch.total_blocks);
          if (ch.total_blocks > 0 && !containsBlock(ch, targetBlock)) {
            ch = await readChapterAt(client, nodeId, targetBlock);
            if (!selection.isPickCurrent(pick)) return;
          }
          selection.showForPick(pick, {
            chapter: ch,
            extra: (state) => state.canvasView === 'edit' ? position(targetBlock) : {},
          });
        });
      },
      'preview',
    );
  };

  const syncReadingPosition = (fromView: CanvasViewMode, toView: CanvasViewMode) => {
    const s = get();
    if (!s.structure || s.isPdfProject || !s.capabilities.can_edit_text) return;

    const rawDest = rt.readingDest;
    const dest =
      rawDest &&
      rawDest.volId === s.activeVolumeId &&
      (rawDest.structureVersion === undefined ||
        s.structure.state_version === undefined ||
        rawDest.structureVersion === s.structure.state_version)
        ? rawDest
        : null;
    const selectedLoc = s.selectedNodeId !== null ? chapterLocation(s.structure, s.selectedNodeId) : null;
    const selectedExcluded =
      selectedLoc?.volumeId === null && s.structure.volumes.some((v) => (v.node_ids?.length ?? 0) > 0);
    const activeLeafId = selectedLoc ? selectedLoc.leafId : (s.activeChapter?.node_id ?? null);
    const activeReadingBlock =
      activeLeafId !== null ? (rt.textReadingBlockByNode.get(activeLeafId) ?? 0) : 0;
    const clampPage = (page: number) =>
      Math.max(1, Math.min(Math.max(1, s.diagnostics?.total_pages ?? 1), Math.round(page)));

    if (fromView === 'spread' && toView === 'edit') {
      if (s.diagnostics && !selectedExcluded) {
        if (dest?.applied.edit) return;
        const page = dest && !dest.applied.edit && dest.page !== undefined
          ? clampPage(dest.page)
          : s.activeSpreadPage;
        const hit = chapterForSpreadPage(
          s.diagnostics,
          page,
          dest?.nodeId !== undefined ? dest.nodeId : s.selectedNodeId,
        );
        if (!hit) {
          if (dest) dest.applied.edit = true;
          return;
        }
        const pendingForEdit = dest !== null && !dest.applied.edit;
        const chapterChanged = s.activeChapter?.node_id !== hit.chapter.node_id;
        if (!chapterChanged && !pendingForEdit) {
          if (dest) dest.applied.edit = true;
          return;
        }
        // Acknowledge `dest.applied.edit` only when openChapterForPage commits while on Text view.
        void openChapterForPage(
          hit.chapter.node_id,
          hit.page,
          hit.chapter.start_page,
          hit.chapter.end_page,
          { switchView: false, destToAck: dest },
        );
        return;
      }

      if (s.chapterPreview) {
        const previewNodeId = s.chapterPreview.node_id;
        // Quick Preview renders one chapter asynchronously; ignore a stale preview whose node
        // no longer matches the user's current selection (e.g. switching to Text before preview finishes).
        if (s.selectedNodeId !== null && previewNodeId !== s.selectedNodeId) return;
        const { leafId } = chapterLocation(s.structure, previewNodeId);
        const pendingForEdit = dest !== null && !dest.applied.edit && dest.source === 'spread';
        const chapterChanged = s.activeChapter?.node_id !== leafId;
        if (!chapterChanged && !pendingForEdit) {
          if (dest) dest.applied.edit = true;
          return;
        }
        const totalPreviewPages =
          previewNodeId === leafId ? Math.max(1, s.chapterPreview.total_chapter_pages) : 1;
        const previewPage =
          previewNodeId === leafId
            ? Math.max(1, Math.min(totalPreviewPages, dest?.previewPage ?? s.previewSpreadPage))
            : 1;
        void openChapterForPage(leafId, previewPage, 1, totalPreviewPages, {
          switchView: false,
          destToAck: dest,
        });
      }
      return;
    }

    if (fromView === 'edit' && toView === 'spread') {
      // Passive return from Manuscript after landing there from Design or Print: keep the
      // resolved Spread page instead of snapping back to a stale chapter boundary. Only skip
      // uncompiled Quick Preview sync when the preview already shows the current selection.
      if (dest && dest.source !== 'edit') {
        if (s.diagnostics && !selectedExcluded) {
          if (dest.applied.spread) {
            if (dest.page !== undefined) {
              const target = clampPage(dest.page);
              if (target !== s.activeSpreadPage) set({ activeSpreadPage: target });
            }
            return;
          }
          if (dest.page !== undefined) {
            const target = clampPage(dest.page);
            dest.page = target;
            dest.applied.spread = true;
            if (target !== s.activeSpreadPage) set({ activeSpreadPage: target });
            return;
          }
        } else if (
          dest.applied.spread &&
          (s.selectedNodeId === null || s.chapterPreview?.node_id === s.selectedNodeId)
        ) {
          return;
        }
      }

      const ch = s.activeChapter;
      const nodeId = ch?.node_id ?? activeLeafId;
      if (nodeId === null) return;
      const editDestMatches = dest !== null && dest.source === 'edit' && dest.leafId === nodeId;
      const pendingForSpread = editDestMatches && !dest.applied.spread;
      const totalBlocks = Math.max(1, ch?.total_blocks ?? 1);
      const readingBlock =
        editDestMatches && dest.blockIndex !== undefined
          ? dest.blockIndex
          : (rt.textReadingBlockByNode.get(nodeId) ?? 0);

      // When compiled diagnostics exist (even while reading PDF bytes are lazily fetched via
      // getCompiledPdf after Print or Low Memory), sync `activeSpreadPage` directly via the
      // shared target resolver whenever Text moved or Spread is pointing at a different chapter.
      const compiledTarget = !selectedExcluded
        ? targetPageForSelection(
            selectionPageInput(s, {
              nodeId: editDestMatches && dest.nodeId !== undefined ? dest.nodeId : s.selectedNodeId,
              readingBlock,
            }),
          )
        : null;
      if (s.diagnostics && compiledTarget) {
        const currentHit = chapterForSpreadPage(s.diagnostics, s.activeSpreadPage, s.selectedNodeId);
        const pageMatchesTarget =
          compiledTarget.kind === 'divider'
            ? s.activeSpreadPage === compiledTarget.page
            : currentHit?.chapter.node_id === nodeId;
        const keepOpening =
          !pendingForSpread &&
          s.activeSpreadPage <= 1 &&
          isAtBookOpening({
            structure: s.structure,
            volumeId: s.activeVolumeId,
            diagnostics: s.diagnostics,
            nodeId: s.selectedNodeId,
            readingBlock,
            previewSpreadPage: 1,
          });
        if (!keepOpening && (pendingForSpread || !pageMatchesTarget)) {
          set({ activeSpreadPage: compiledTarget.page });
          if (dest) dest.page = compiledTarget.page;
        }
        if (dest) dest.applied.spread = true;
        return;
      }

      // A Part or Book picked in the tree opens its first chapter in Text. Until the reader moves
      // into that chapter, Spread shows the container's own divider page, as a pick on Spread does.
      // A container whose chapters are all excluded prints no divider: Spread follows the chapter.
      const picked = s.selectedNodeId;
      const pickedAt = picked !== null && picked !== nodeId ? chapterLocation(s.structure, picked) : null;
      if (
        picked !== null && pickedAt?.container && pickedAt.volumeId !== null &&
        pickedAt.leafId === nodeId && readingBlock === 0
      ) {
        if (s.capabilities.can_preview_chapter) {
          if (dest) dest.applied.spread = true;
          if (s.chapterPreview?.node_id !== picked) void internals.refreshQuickPreview(s.activeVolumeId, picked);
          return;
        }
      }

      if (!s.capabilities.can_preview_chapter) return;
      const samePreviewChapter = s.chapterPreview?.node_id === nodeId;
      if (samePreviewChapter && s.chapterPreview) {
        if (!pendingForSpread) return;
        const totalPreviewPages = Math.max(1, s.chapterPreview.total_chapter_pages);
        const targetPage = blockIndexToSpreadPage(readingBlock, totalBlocks, 1, totalPreviewPages);
        const winStart = (s.chapterPreview.page_offset ?? 0) + 1;
        const winEnd =
          winStart +
          Math.max(1, s.chapterPreview.svgs?.length ?? s.chapterPreview.rendered_pages ?? 1) -
          1;
        if (dest) dest.applied.spread = true;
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
      const volId = s.activeVolumeId;
      const previewPick = selection.beginPreview({ volumeId: volId, checkNodeSeq: false });
      if (dest) dest.applied.spread = true;
      const previewPages = MEMORY_PROFILE_VIEW[s.memoryProfile].previewPages;
      void client
        .previewChapterSvg(volId, nodeId, previewPages, 0, true)
        .then((prev) => {
          const totalPreviewPages = Math.max(1, prev.total_chapter_pages);
          const targetPage = blockIndexToSpreadPage(readingBlock, totalBlocks, 1, totalPreviewPages);
          const winStart = (prev.page_offset ?? 0) + 1;
          const winEnd =
            winStart + Math.max(1, prev.svgs?.length ?? prev.rendered_pages ?? 1) - 1;
          const inWindow = targetPage >= winStart && targetPage <= winEnd;
          const applied = selection.showForPick(previewPick, {
            preview: prev,
            extra: { previewSpreadPage: inWindow ? targetPage : winStart },
          });
          if (applied && !inWindow) {
            void get().loadPreviewWindow(Math.max(0, targetPage - 1), {
              targetSpreadPage: targetPage,
              fromSync: true,
            });
          }
        })
        .catch(() => {
          // Keep current preview if the newly selected chapter cannot render yet.
        });
      return;
    }

    if (fromView === 'spread' && toView === 'imposed') {
      if (!s.diagnostics || selectedExcluded) return;
      const sheets = selectCurrentSheets(s);
      if (dest?.applied.imposed) {
        if (!sheets?.plan) {
          // Low Memory dropped imposedOutput while on Spread: let fresh impose land on `dest`.
          dest.applied.imposed = false;
        }
        return;
      }
      const targetPage = clampPage(dest?.page ?? s.activeSpreadPage);
      if (sheets?.plan) {
        const resolved = sheetIndexForTargetPage(
          sheets.plan,
          targetPage,
          sheets.imposition.duplex_mode,
          sheets.imposition.reverse_manual_backs,
          sheets.outputPdfPages,
        );
        if (resolved) {
          set({ activeSheetIndex: resolved.sheetIndex });
          if (dest) {
            dest.sheet = { sheetNum: resolved.location.sheetNum, side: resolved.shownSide };
            dest.applied.imposed = true;
          }
        }
      }
      return;
    }

    if (fromView === 'edit' && toView === 'imposed') {
      if (!s.diagnostics || selectedExcluded) return;
      const sheets = selectCurrentSheets(s);
      if (dest && dest.source !== 'edit' && dest.applied.imposed) {
        if (!sheets?.plan) dest.applied.imposed = false;
        return;
      }
      let targetPage: number;
      if (dest && dest.source !== 'edit' && dest.page !== undefined) {
        targetPage = clampPage(dest.page);
      } else {
        const ch = s.activeChapter;
        const nodeId = ch?.node_id ?? activeLeafId;
        if (nodeId === null) return;
        const editDestMatches = dest !== null && dest.source === 'edit' && dest.leafId === nodeId;
        const pendingForImposed = editDestMatches && !dest.applied.imposed;
        const readingBlock =
          editDestMatches && dest.blockIndex !== undefined
            ? dest.blockIndex
            : (rt.textReadingBlockByNode.get(nodeId) ?? 0);
        const target = targetPageForSelection(
          selectionPageInput(s, {
            nodeId: editDestMatches && dest.nodeId !== undefined ? dest.nodeId : s.selectedNodeId,
            readingBlock,
          }),
        );
        if (!target) return;
        const keepOpening =
          !pendingForImposed &&
          s.activeSpreadPage <= 1 &&
          isAtBookOpening({
            structure: s.structure,
            volumeId: s.activeVolumeId,
            diagnostics: s.diagnostics,
            nodeId: s.selectedNodeId,
            readingBlock,
            previewSpreadPage: 1,
          });
        targetPage = keepOpening ? 1 : target.page;
      }
      const patch: { activeSpreadPage?: number; activeSheetIndex?: number } = {};
      if (targetPage !== s.activeSpreadPage) patch.activeSpreadPage = targetPage;
      if (dest) {
        dest.page = targetPage;
        dest.applied.spread = true;
      }
      if (sheets?.plan) {
        const resolved = sheetIndexForTargetPage(
          sheets.plan,
          targetPage,
          sheets.imposition.duplex_mode,
          sheets.imposition.reverse_manual_backs,
          sheets.outputPdfPages,
        );
        if (resolved) {
          patch.activeSheetIndex = resolved.sheetIndex;
          if (dest) {
            dest.sheet = { sheetNum: resolved.location.sheetNum, side: resolved.shownSide };
            dest.applied.imposed = true;
          }
        }
      }
      if (Object.keys(patch).length > 0) set(patch);
      return;
    }

    if (fromView === 'imposed' && toView === 'spread') {
      if (s.diagnostics && !selectedExcluded) {
        if (dest) {
          if (dest.applied.spread) {
            if (dest.page !== undefined) {
              const target = clampPage(dest.page);
              if (target !== s.activeSpreadPage) set({ activeSpreadPage: target });
            }
            return;
          }
          let nextPage: number | null = null;
          if (dest.page !== undefined) {
            nextPage = clampPage(dest.page);
          } else if (dest.source === 'imposed') {
            const sheets = selectCurrentSheets(s);
            if (sheets?.plan) {
              const sheetInfo = dest.sheet
                ? sourcePagesOnPhysicalSheet(sheets.plan, dest.sheet.sheetNum, dest.sheet.side)
                : sourcePagesOnSheet(
                    sheets.plan,
                    s.activeSheetIndex,
                    sheets.imposition.duplex_mode,
                    sheets.imposition.reverse_manual_backs,
                  );
              const first = sheetInfo.sidePages[0] ?? sheetInfo.sheetPages[0];
              if (first !== undefined) nextPage = clampPage(first);
            }
          } else if (dest.source === 'edit') {
            const readingBlock = dest.blockIndex ?? activeReadingBlock;
            const target = targetPageForSelection(
              selectionPageInput(s, {
                nodeId: dest.nodeId !== undefined ? dest.nodeId : s.selectedNodeId,
                readingBlock,
              }),
            );
            if (target) nextPage = clampPage(target.page);
          }
          if (nextPage !== null) {
            dest.page = nextPage;
            dest.applied.spread = true;
            if (nextPage !== s.activeSpreadPage) set({ activeSpreadPage: nextPage });
          } else {
            dest.applied.spread = true;
          }
          return;
        }

        // No explicit destination recorded yet (e.g. initial open / direct state setup): keep
        // opening at Page 1, otherwise align Spread to the selected chapter if it drifted.
        const selectedTarget = targetPageForSelection(
          selectionPageInput(s, { readingBlock: activeReadingBlock }),
        );
        if (selectedTarget) {
          const keepOpening =
            s.activeSpreadPage <= 1 &&
            isAtBookOpening({
              structure: s.structure,
              volumeId: s.activeVolumeId,
              diagnostics: s.diagnostics,
              nodeId: s.selectedNodeId,
              readingBlock: activeReadingBlock,
              previewSpreadPage: 1,
            });
          const currentHit = chapterForSpreadPage(s.diagnostics, s.activeSpreadPage, s.selectedNodeId);
          const matchesSelection =
            selectedTarget.kind === 'divider'
              ? s.activeSpreadPage === selectedTarget.page
              : currentHit?.chapter.node_id === activeLeafId;
          if (!keepOpening && !matchesSelection) {
            set({ activeSpreadPage: selectedTarget.page });
          }
        }
        return;
      }
      if (
        s.capabilities.can_preview_chapter &&
        s.selectedNodeId !== null &&
        s.chapterPreview?.node_id !== s.selectedNodeId
      ) {
        void internals.refreshQuickPreview(s.activeVolumeId, s.selectedNodeId);
      }
      return;
    }

    if (fromView === 'imposed' && toView === 'edit') {
      if (!s.diagnostics || selectedExcluded) return;
      if (!dest || dest.applied.edit) return;
      if (dest.source === 'spread' && dest.page !== undefined) {
        const hit = chapterForSpreadPage(
          s.diagnostics,
          clampPage(dest.page),
          dest.nodeId !== undefined ? dest.nodeId : s.selectedNodeId,
        );
        if (!hit) {
          dest.applied.edit = true;
          return;
        }
        void openChapterForPage(
          hit.chapter.node_id,
          hit.page,
          hit.chapter.start_page,
          hit.chapter.end_page,
          { switchView: false, destToAck: dest },
        );
        return;
      }
      if (dest.source === 'imposed') {
        if (dest.explicitPick && dest.page !== undefined) {
          const hit = chapterOnPage(
            s.diagnostics.chapters,
            clampPage(dest.page),
            dest.leafId ?? dest.nodeId ?? s.selectedNodeId,
          );
          if (!hit) {
            dest.applied.edit = true;
            return;
          }
          void openChapterForPage(
            hit.node_id,
            clampPage(dest.page),
            hit.start_page,
            hit.end_page,
            { switchView: false, destToAck: dest },
          );
          return;
        }
        const sheets = selectCurrentSheets(s);
        if (!sheets?.plan) return;
        const { sidePages, sheetPages } = dest.sheet
          ? sourcePagesOnPhysicalSheet(sheets.plan, dest.sheet.sheetNum, dest.sheet.side)
          : sourcePagesOnSheet(
              sheets.plan,
              s.activeSheetIndex,
              sheets.imposition.duplex_mode,
              sheets.imposition.reverse_manual_backs,
            );
        // Resolve exact printed chapters on the visible side first, then on the reverse side of
        // the same physical sheet, never inventing a facing page excluded from the imposed range.
        const hit = chapterForSheetPages(
          s.diagnostics,
          sidePages,
          sheetPages,
          s.selectedNodeId,
          dest.page,
        );
        if (!hit) {
          dest.applied.edit = true;
          return;
        }
        void openChapterForPage(
          hit.chapter.node_id,
          hit.page,
          hit.chapter.start_page,
          hit.chapter.end_page,
          { switchView: false, destToAck: dest },
        );
      }
    }
  };

  const revealTextBlock = async (nodeId: number, blockIndex: number, reviewDraft = false) => {
    const switching = internals.switchBookForNode(nodeId);
    const pick = switching ? await switching : selection.pick({ nodeId, extra: { pendingTextScrollBlock: null } });
    if (!pick || !selection.isPickCurrent(pick)) return;
    const clampedBlock = Math.max(0, blockIndex);
    rt.textReadingBlockByNode.set(nodeId, clampedBlock);
    rt.textNavSeq += 1;
    rt.readingDest = {
      volId: get().activeVolumeId,
      structureVersion: get().structure?.state_version,
      source: 'edit',
      nodeId,
      leafId: nodeId,
      blockIndex: clampedBlock,
      applied: { edit: true, spread: false, imposed: false },
    };
    get().switchCanvasView('edit', { syncPosition: false });
    await h.runAction(async (client) => {
      const active = get().activeChapter;
      const ch = active?.node_id === nodeId && containsBlock(active, blockIndex)
        ? await rereadChapter(client, nodeId, active)
        : await readChapterAt(client, nodeId, blockIndex);
      selection.showForPick(pick, {
        chapter: ch,
        extra: { focusedBlock: { nodeId, blockIndex, token: Date.now(), scrolled: false, reviewDraft } },
      });
    });
  };

  const actions: EditorSliceActions = {
    setTextDraft: (key: string, draft: TextDraft | string | null) => {
      if (get().openingProject) return;
      if (draft !== null && h.textWrites.blocked(parseDraftKey(key)?.nodeId)) return;
      let normalized: TextDraft | null =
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
          rt.readingDest = {
            volId: get().activeVolumeId,
            structureVersion: get().structure?.state_version,
            source: 'edit',
            nodeId: parsed.nodeId,
            leafId: parsed.nodeId,
            blockIndex: parsed.blockIndex,
            applied: { edit: true, spread: false, imposed: false },
          };
          const original = get().textDrafts[key]?.target;
          if (original) normalized = { ...normalized, target: original };
          if (!rt.textDraftBases.has(key)) {
            const active = get().activeChapter;
            if (active && active.node_id === parsed.nodeId) {
              const block = active.blocks.find((b) => b.index === parsed.blockIndex);
              if (block) {
                if (active.state_version !== undefined && !original) {
                  normalized = { ...normalized, target: { count: active.total_blocks, kind: block.kind } };
                }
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
        return {
          textDrafts: next,
          textBlockErrors: nextErrors,
          hasUnsavedChanges: dirty,
          focusedBlock: normalized ? null : s.focusedBlock,
        };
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

    setTextScrollTop: (projectGen, nodeId, top, first = 0) => {
      set((s) => {
        const saved = s.textScrollPositions[nodeId];
        if (s.projectGen !== projectGen || (saved?.top === top && saved.first === first)) return s;
        return { textScrollPositions: { ...s.textScrollPositions, [nodeId]: { top, first } } };
      });
    },

    setTextReadingBlock: (
      projectGen: number,
      nodeId: number,
      blockIndex: number,
      fromUser = true,
    ) => {
      if (get().projectGen !== projectGen) return;
      const clamped = Math.max(0, blockIndex);
      rt.textReadingBlockByNode.set(nodeId, clamped);
      if (fromUser) {
        rt.textNavSeq += 1;
        const s = get();
        rt.readingDest = {
          volId: s.activeVolumeId,
          structureVersion: s.structure?.state_version,
          source: 'edit',
          nodeId: s.selectedNodeId ?? nodeId,
          leafId: nodeId,
          blockIndex: clamped,
          applied: { edit: true, spread: false, imposed: false },
        };
      }
    },

    clearPendingTextScroll: (token: number) => {
      set((s) =>
        s.pendingTextScrollBlock?.token === token ? { pendingTextScrollBlock: null } : s,
      );
    },

    applyTextDraft: async (key) => {
      const { projectGen, textDrafts, editBlock } = get();
      const draft = textDrafts[key];
      const target = parseDraftKey(key);
      if (!draft || !target) return false;
      const result = await editBlock(target.nodeId, target.blockIndex, {
        newText: draft.value, format: draft.format,
      });
      const state = get();
      // Even identical text may have been discarded and retyped while the write was pending.
      if (!result || rt.disposed || state.projectGen !== projectGen || state.openingProject ||
          state.savingText[key] || state.textDrafts[key] !== draft) return false;
      state.setTextDraft(key, null);
      return true;
    },

    jumpToTextDraft: async () => {
      const s = get();
      if (!s.structure || s.isPdfProject || !s.capabilities.can_edit_text) return;
      const orderedLeafIds = collectLeafIds(s.structure.tree);
      const visible = s.canvasView === 'edit' ? s.activeChapter : null;
      const target = pickFirstDraftTarget(s.textDrafts, orderedLeafIds, {
        preferredNodeId: s.selectedNodeId,
        excludeNodeId: visible?.node_id,
        visibleRange: visible && { start: firstBlock(visible), end: blockEnd(visible) },
      });
      if (!target) return;
      await revealTextBlock(target.nodeId, target.blockIndex, true);
    },

    setTextSelection: (selection) => set({ textSelection: selection }),

    markFocusedBlockScrolled: (token: number) => {
      set((s) =>
        s.focusedBlock?.token === token ? { focusedBlock: { ...s.focusedBlock, scrolled: true } } : s,
      );
    },

    jumpToSpreadPage: (page, nodeId, blockIndex) => {
      const state = get();
      const { diagnostics, structure, selectedNodeId } = state;
      if (!diagnostics || page < 1 || page > diagnostics.total_pages) return;
      // Leave excluded previews and retain the finding's chapter on shared pages.
      const excluded = selectedNodeId !== null && chapterLocation(structure, selectedNodeId).volumeId === null;
      if (excluded || (nodeId !== undefined && nodeId !== selectedNodeId)) {
        selection.pick({
          nodeId: chapterForSpreadPage(diagnostics, page, nodeId)?.chapter.node_id ?? null,
          chapter: null,
          preview: null,
          extra: { pendingTextScrollBlock: null },
        });
      }
      state.setActiveSpreadPage(page);
      if (rt.readingDest && nodeId !== undefined) {
        rt.readingDest.nodeId = nodeId;
        rt.readingDest.leafId = nodeId;
        if (blockIndex !== undefined) rt.readingDest.blockIndex = blockIndex;
      }
      linkSpreadSource(page, nodeId, blockIndex);
      state.switchCanvasView('spread', { syncPosition: false });
    },

    selectNode: async (nodeId, switchToEdit = false, opts) => {
      const switching = internals.switchBookForNode(nodeId);
      const pick = switching ? await switching : selection.pick({ nodeId, extra: { pendingTextScrollBlock: null } });
      if (!pick || !selection.isPickCurrent(pick)) return;
      if (opts?.stayOnCanvas && !switchToEdit) return;
      if (switchToEdit) get().switchCanvasView('edit', { syncPosition: false });
      const s = get();
      let targetView: CanvasViewMode = switchToEdit ? 'edit' : s.canvasView;
      const compiled = Boolean(s.compiledPdfBytes && s.diagnostics);
      const curStruct = s.structure;
      const volId = s.activeVolumeId;

      // Resolve leaf node for container items (used for Text View & volume membership), while
      // letting Spread View preview/jump straight to the container's printed half-title divider!
      const { leafId, summary, container: isContainer, volumeId } = chapterLocation(curStruct, nodeId);
      const resume = targetView === 'edit' && !switchToEdit && !isContainer
        ? rt.textReadingBlockByNode.get(leafId) ?? 0 : 0;
      rt.textReadingBlockByNode.set(leafId, resume);
      const occurrence = opts?.occurrence;
      // Explicit chapter picks must never inherit a stale Quick Preview page offset.
      const target = targetPageForSelection(
        selectionPageInput(s, {
          nodeId,
          readingBlock: 0,
          occurrenceKey: occurrence?.occurrence_key,
          includePreviewOffset: false,
        }),
      );
      const figurePage = target?.kind === 'figure' ? target.page : undefined;
      const targetPage = target?.page;
      const currentSheets = selectCurrentSheets(s);
      const plan = currentSheets?.plan;
      if (targetView === 'imposed' && (targetPage === undefined || !plan)) {
        // No current sheet shows this item, so Spread does, by its usual rules.
        targetView = 'spread';
        s.switchCanvasView('spread', { syncPosition: false });
      }

      if (targetView === 'edit') {
        rt.textNavSeq += 1;
        rt.readingDest = {
          volId,
          structureVersion: curStruct?.state_version,
          source: 'edit',
          nodeId,
          leafId,
          blockIndex: resume,
          explicitPick: true,
          applied: { edit: true, spread: false, imposed: false },
        };
      }

      if (targetView === 'spread' && compiled && figurePage !== undefined && occurrence) {
        s.jumpToSpreadPage(figurePage, occurrence.node_id, occurrence.block_index);
        return;
      }
      if (targetView === 'spread' && targetPage !== undefined) {
        // Low Memory may still be fetching the reading PDF. It opens on this page when it lands.
        rt.readingDest = {
          volId,
          structureVersion: curStruct?.state_version,
          source: 'spread',
          nodeId,
          leafId,
          page: targetPage,
          kind: target?.kind,
          explicitPick: true,
          applied: { edit: !occurrence, spread: true, imposed: false },
        };
        if (occurrence) linkSpreadSource(targetPage, occurrence.node_id, occurrence.block_index);
        set({ activeSpreadPage: targetPage });
      } else if (targetView === 'imposed' && targetPage !== undefined && plan) {
        const duplexMode = s.volumeSettings?.imposition.duplex_mode ?? 'duplex';
        const reverseBacks = s.volumeSettings?.imposition.reverse_manual_backs ?? true;
        const pageRange = s.volumeSettings?.imposition.page_range;
        const resolved = sheetIndexForTargetPage(
          plan,
          targetPage,
          duplexMode,
          reverseBacks,
          currentSheets?.outputPdfPages,
        );
        const labelTitle =
          target?.divider?.title ?? target?.chapter?.title ?? (summary ? nodeDisplayTitle(summary) : '');
        if (resolved) {
          rt.readingDest = {
            volId,
            structureVersion: curStruct?.state_version,
            source: 'imposed',
            nodeId,
            leafId,
            page: targetPage,
            kind: target?.kind,
            sheet: { sheetNum: resolved.location.sheetNum, side: resolved.shownSide },
            explicitPick: true,
            applied: { edit: !occurrence, spread: false, imposed: true },
          };
          if (occurrence) linkSpreadSource(targetPage, occurrence.node_id, occurrence.block_index);
        }
        if (resolved && !resolved.omittedSide) {
          set({ activeSheetIndex: resolved.sheetIndex });
          const side =
            resolved.location.side === 'back'
              ? deps.i18n.t('canvas.sheetBack')
              : deps.i18n.t('canvas.sheetFront');
          h.pushToast(
            'neutral',
            deps.i18n.t('toast.sheetJump', {
              title: labelTitle,
              page: targetPage,
              sheet: resolved.location.sheetNum,
              side,
            }),
          );
        } else if (resolved && resolved.omittedSide) {
          set({ activeSheetIndex: resolved.sheetIndex });
          const omittedSide =
            resolved.location.side === 'back'
              ? deps.i18n.t('canvas.sheetBack')
              : deps.i18n.t('canvas.sheetFront');
          const shownSide =
            resolved.shownSide === 'back'
              ? deps.i18n.t('canvas.sheetBack')
              : deps.i18n.t('canvas.sheetFront');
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
              sheet: resolved.location.sheetNum,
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
      }

      const isExcludedLeaf = volumeId === null;

      const previewTargetId = isContainer ? nodeId : leafId;
      const previewIt = targetView === 'spread' && (!compiled || isExcludedLeaf);
      await h.withBusy(
        previewIt ? deps.i18n.t('busy.preview') : deps.i18n.t('busy.openChapter'),
        async () => {
          await h.runAction(async (client) => {
            const ch = await readChapterAt(client, leafId, resume);
            // A pixel offset from a different window is meaningless. Resume at the
            // reading block when a fresh chapter read has a different starting point.
            const saved = get().textScrollPositions[leafId];
            const reposition = resume > 0 && (!saved || saved.first !== firstBlock(ch));
            selection.showForPick(pick, {
              chapter: ch,
              extra: reposition ? {
                pendingTextScrollBlock: {
                  nodeId: leafId, blockIndex: Math.min(resume, Math.max(0, ch.total_blocks - 1)),
                  token: ++rt.textScrollToken,
                },
              } : undefined,
            });
          });
          const client = get().client;
          if (!previewIt || !client) return;
          if (!selection.isPickCurrent(pick)) return;
          const previewPick = selection.beginPreview({ pick, volumeId: volId });
          const windowEnd = (p: ChapterPreview) =>
            (p.page_offset ?? 0) + Math.max(1, p.svgs?.length ?? p.rendered_pages ?? 1);
          try {
            const previewPages = MEMORY_PROFILE_VIEW[get().memoryProfile].previewPages;
            let prev = await client.previewChapterSvg(
              volId,
              previewTargetId,
              isContainer ? 1 : previewPages,
              0,
              true,
            );
            const lastPage = Math.max(1, prev.total_chapter_pages);
            const previewFigure = () => occurrence ? prev.image_pages?.[occurrence.occurrence_key] : undefined;
            const requestedPage = opts?.atEnd ? lastPage : previewFigure();
            if (requestedPage && requestedPage > windowEnd(prev) && selection.isPickCurrent(previewPick)) {
              // Keep the facing pair together when the target is outside the opening window.
              const start = Math.min(requestedPage, Math.max(1, lastPage - previewPages + 1));
              const offset = spreadStart(start, lastPage) - 1;
              prev = await client.previewChapterSvg(
                volId,
                previewTargetId,
                Math.min(lastPage - offset, previewPages + 1),
                offset,
                true,
              );
            }
            const previewPage = previewFigure();
            const firstPage = (prev.page_offset ?? 0) + 1;
            const hasFigure = previewPage != null && previewPage >= firstPage && previewPage <= windowEnd(prev);
            const landedPreviewPage = opts?.atEnd ? windowEnd(prev) : hasFigure ? previewPage : firstPage;
            const applied = selection.showForPick(previewPick, {
              preview: prev,
              extra: {
                previewSpreadPage: landedPreviewPage,
              },
            });
            if (applied) {
              rt.readingDest = {
                volId,
                structureVersion: get().structure?.state_version,
                source: 'spread',
                nodeId,
                leafId,
                previewPage: landedPreviewPage,
                explicitPick: true,
                applied: { edit: !(opts?.atEnd || hasFigure), spread: true, imposed: false },
              };
              if (hasFigure && occurrence && !opts?.atEnd) {
                linkSpreadSource(previewPage, occurrence.node_id, occurrence.block_index);
              }
            }
          } catch {
            // Keep current spread if preview fails (e.g. empty chapter or missing font).
          }
        },
        'preview',
      );
    },

    jumpToBlock: async (nodeId, blockIndex, forCurrentMatch) => {
      if (forCurrentMatch) {
        // An automatic reveal owns neither the chapter selection nor a newer scroll.
        const active = get().activeChapter;
        if (active?.node_id !== nodeId || containsBlock(active, blockIndex)) return;
        const pick = selection.snapshot();
        const seq = rt.textNavSeq;
        const version = get().structure?.state_version;
        await h.runAction(async (client) => {
          const chapter = await readChapterAt(client, nodeId, blockIndex);
          if (!forCurrentMatch() || rt.textNavSeq !== seq || get().structure?.state_version !== version ||
            chapter.state_version !== version || !containsBlock(chapter, blockIndex)) return;
          selection.showForPick(pick, { chapter: (current) => current === active ? chapter : undefined });
        });
        return;
      }
      await revealTextBlock(nodeId, blockIndex);
    },

    loadMoreBlocks: async (edge = 'after') => {
      const s = get();
      const ch = s.activeChapter;
      const earlier = edge === 'before';
      if (!ch || (earlier ? !firstBlock(ch) : blockEnd(ch) >= ch.total_blocks)) return;
      const snap = selection.snapshot();
      const nodeId = ch.node_id;
      const initialSelectedNodeId = s.selectedNodeId;
      const inFlightKey = `${snap.gen}:${nodeId}:${firstBlock(ch)}:${blockEnd(ch)}`;
      if (rt.loadingMoreBlocks.has(inFlightKey)) return;
      rt.loadingMoreBlocks.add(inFlightKey);
      try {
        await h.runAction(async (client) => {
          const next = await extendChapter(client, ch, earlier);
          const applied = selection.showForPick(snap, {
            expectedSelectedNodeId: initialSelectedNodeId,
            chapter: (cur) => cur === ch ? next : undefined,
            extra: earlier ? {
              pendingTextScrollBlock: { nodeId, blockIndex: firstBlock(next), token: ++rt.textScrollToken },
            } : undefined,
          });
          if (applied && earlier) rt.textReadingBlockByNode.set(nodeId, firstBlock(next));
        });
      } finally {
        rt.loadingMoreBlocks.delete(inFlightKey);
      }
    },

    editBlock: async (nodeId, blockIndex, opts, submitted) => {
      const draftKey = `${nodeId}:${blockIndex}`;
      return h.runAction(async (client) => {
        const gen = get().projectGen;
        const initialSelectedNodeId = get().selectedNodeId;
        const isStillViewingNode = () =>
          get().selectedNodeId === nodeId ||
          (get().activeChapter?.node_id === nodeId &&
            get().selectedNodeId === initialSelectedNodeId);
        const hasText = opts.newText !== undefined;
        const base = hasText ? rt.textDraftBases.get(draftKey) : undefined;
        const displayed = get().activeChapter;
        let version = opts.expectedStateVersion ?? get().structure?.state_version;
        if (base) {
          const live = await client.readChapter(nodeId, blockIndex, 1, { ...STUDIO_READ_CHAPTER_OPTS, includeNeighbors: false });
          if (gen !== get().projectGen) return null;
          const block = live.blocks.find((b) => b.index === blockIndex);
          if (
            !block || draftLostTarget(get().textDrafts[draftKey], live, blockIndex) ||
            block.text !== base.text ||
            (base.markup !== null && block.markup !== undefined && block.markup !== base.markup)
          ) {
            await refreshConflict(client, gen, nodeId, blockIndex);
            return null;
          }
          version = live.state_version ?? version;
        } else if (displayed?.node_id === nodeId && displayed.state_version !== undefined) {
          const checked = await displayedVersion(client, displayed, [blockIndex]);
          if (gen !== get().projectGen) return null;
          if (checked === null) {
            await refreshConflict(client, gen, nodeId);
            return null;
          }
          version = checked;
        }
        let res;
        try {
          res = await client.editBlock(nodeId, blockIndex, { ...opts, expectedStateVersion: version });
        } catch (err) {
          if (err instanceof QuireError && err.code === 'stale_preview') {
            await refreshConflict(client, gen, nodeId, hasText ? blockIndex : undefined);
            return null;
          }
          if (outcomeUnknown(err)) {
            await h.reconcileUnconfirmedWrite(client, gen, version, nodeId);
            throw unconfirmedWrite(err);
          }
          const raw = err instanceof Error ? err.message : String(err);
          const isTransportErr =
            (err instanceof QuireError &&
              (err.code === 'wasm_panic' ||
                err.code === 'wasm_oom' ||
                err.code === 'session_expired' ||
                err.code === 'server_busy' ||
                err.code === 'session_limit')) ||
            /^(?:WASM (?:worker|panic:|out of memory)|Session expired|Unknown or expired Mcp-Session-Id)/i.test(raw);
          let msg: string;
          if (opts.format === 'markup' && !isTransportErr) {
            msg =
              err instanceof QuireError && err.detail.markup
                ? humanizeMarkupError(err.detail.markup, deps.i18n.t)
                : err instanceof QuireError && err.detail.reason === 'invalid_inline_markup'
                  ? deps.i18n.t('errors.markupInvalid')
                  : raw;
          } else if (err instanceof QuireError && err.code === 'plain_newline_unsupported') {
            msg = deps.i18n.t('errors.plainNewlineUnsupported');
          } else {
            throw err;
          }
          // A draft can be replaced or discarded while its Save is still queued.
          if (gen === get().projectGen && get().textDrafts[draftKey] === submitted) {
            set((s) => ({ textBlockErrors: { ...s.textBlockErrors, [draftKey]: msg } }));
          }
          return null;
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
        const loaded = get().activeChapter;
        const full = isStillViewingNode() && (!loaded || loaded.node_id !== nodeId || containsBlock(loaded, blockIndex));
        const refreshed = full
          ? await readAfterWrite(gen, () => rereadChapter(client, nodeId, loaded))
          : hasText && draftKey in get().textDrafts
            ? await readAfterWrite(gen, () =>
                client.readChapter(nodeId, blockIndex, 1, { ...STUDIO_READ_CHAPTER_OPTS, includeNeighbors: false }))
            : undefined;
        if (gen !== get().projectGen) return res;
        if (full && isStillViewingNode() && sameWindow(loaded, get().activeChapter)) {
          selection.refreshInPlace({ expectedGen: gen, chapter: refreshed ?? null });
        }
        let conflict = false;
        if (hasText && refreshed && draftKey in get().textDrafts) {
          const block = refreshed.blocks.find((b) => b.index === blockIndex);
          // A peer can edit the same paragraph after this save commits but before this read.
          // Do not adopt its text as the baseline for the user's next queued Save.
          const newer = res.state_version !== undefined && refreshed.state_version !== res.state_version;
          const saved = opts.format === 'markup' ? block?.markup : block?.text;
          conflict = !block || (newer && (saved !== opts.newText ||
            draftLostTarget(get().textDrafts[draftKey], refreshed, blockIndex)));
          if (conflict) reportConflict(nodeId, blockIndex);
          else if (block) rt.textDraftBases.set(draftKey, { text: block.text, markup: block.markup ?? null });
        }
        await readAfterWrite(gen, () => internals.refreshStructureAndSettings());
        if (gen !== get().projectGen) return res;
        // The editor clears the submitted draft on acknowledgement. A slow preview must
        // not leave the saved paragraph in the discard prompt while the user goes Home.
        void internals.invalidateCompiled(true, get().activeVolumeId, get().selectedNodeId);
        if (opts.newText !== undefined) {
          const cur = get();
          if (cur.activeModal?.kind === 'proofing' || cur.editTool.findQuery) {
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
            h.pushToast('warn', formatStructuredWarning(w, deps.i18n));
          }
        }
        return conflict ? null : res;
      });
    },

    deleteBlock: (nodeId, blockIndex) => removeBlocks(nodeId, [blockIndex], false),
    deleteBlocks: (nodeId, indices) => removeBlocks(nodeId, indices, true),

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
          const apply = () => client.replaceText(opts);
          const report = opts.dryRun
            ? await retryRead(apply, () => gen === get().projectGen && !rt.disposed)
            : await h.writeBook(client, apply);
          if (gen !== get().projectGen) return report;
          if (opts.dryRun) {
            await checkReviewVersion(client, gen, report.state_version);
            if (gen !== get().projectGen) return null;
          } else if (report.replacements > 0) {
            const node_ids = buildReviewGroups(report.by_node).map((group) => group.nodeId);
            h.invalidateReviewTargets({ node_ids }, opts.only);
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
          const apply = () => client.applySmartTypography(opts);
          const report = opts.dryRun
            ? await retryRead(apply, () => gen === get().projectGen && !rt.disposed)
            : await h.writeBook(client, apply);
          if (gen !== get().projectGen) return report;
          if (opts.dryRun) {
            await checkReviewVersion(client, gen, report.state_version);
            if (gen !== get().projectGen) return null;
          } else if (report.blocks_modified > 0 || report.titles_modified > 0) {
            const node_ids = buildReviewGroups(report.by_node).map((group) => group.nodeId);
            h.invalidateReviewTargets({ node_ids }, opts.only);
            set((s) => ({
              dryRunSummary: null,
              // Any real pass counts for the tutorial, whether it covered the book or one chapter.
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
      if (h.textWrites.blocked(nodeId)) return;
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

    undo: (version) => runHistoryStep('undo', version),
    redo: () => runHistoryStep('redo'),
    rewindHistory,

    configureImage: async (assetId: string, patch: ImageSpecPatch): Promise<boolean> => {
      const ok = await h.runAction(async (client) => {
        const gen = get().projectGen;
        const spec = await writeImage(client, gen, () => client.configureImage(assetId, patch));
        return refreshAfterImageEdit(client, gen, {
          kind: 'configure',
          patch,
          recover: (image) => image.asset_id === assetId ? acceptedImageSettings(image, spec) : image,
        });
      });
      return ok === true;
    },

    setImageDpiCaps: async (enabled) => {
      const ok = await h.runAction(async (client) => {
        const gen = get().projectGen;
        const { changed } = await writeImage(client, gen, () => client.setImageDpiCaps(enabled));
        if (gen !== get().projectGen || rt.disposed) return false;
        if (!changed) return true;
        return refreshAfterImageEdit(client, gen, {
          kind: 'configure',
          patch: { cap_to_natural_size: enabled },
          recover: (image) => image.dpi_cap_eligible
            ? { ...image, cap_to_natural_size: enabled, page: null }
            : image,
        });
      }, deps.i18n.t('images.dpiLimits'));
      return ok === true;
    },

    replaceBookAsset: async (assetId: string, file: File) => {
      return h.runAction(
        async (client) => {
          const gen = get().projectGen;
          const volId = get().activeVolumeId;
          const prevUndoDepth = get().structure?.undo_depth ?? 0;
          let bytes: Uint8Array;
          try {
            bytes = await readLocalFile(file);
          } catch (error) {
            if (gen !== get().projectGen || rt.disposed) return null;
            throw error;
          }
          if (gen !== get().projectGen || rt.disposed) return null;
          const updated = await writeImage(client, gen, () => client.replaceBookAsset(
            assetId,
            file.name,
            bytes,
            file.type || undefined,
            volId,
          ));
          const current = await refreshAfterImageEdit(client, gen, {
            kind: 'replace', prevUndoDepth, volumeId: volId, diagnostics: [updated],
          });
          if (!current) return null;
          h.pushToast('ok', deps.i18n.t('toast.imageReplaced', { name: updated.export_name ?? assetId }));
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

    stageBookAssetBatch: async (files, signal) => {
      const { projectGen, activeVolumeId, activeModal, volumeSettings, structure } = get();
      const limits = (volumeSettings?.bounds ?? structure?.bounds)?.image;
      if (!files.length || !limits) return null;
      if (files.length > limits.max_batch_files) {
        h.pushToast('danger', deps.i18n.t('errors.archiveCauseTooManyFiles'));
        return null;
      }
      if (files.reduce((sum, file) => sum + file.size, 0) > limits.max_batch_input_bytes) {
        h.pushToast('danger', deps.i18n.t('errors.requestTooLarge', {
          size: formatByteLimit(limits.max_batch_input_bytes, deps.i18n.t),
        }));
        return null;
      }

      const label = deps.i18n.t('busy.checkImages');
      return h.runAction(async (client) => {
        const current = () => {
          const state = get();
          return !signal.aborted && !rt.disposed && !state.openingProject &&
            state.projectGen === projectGen && state.client === client &&
            state.activeVolumeId === activeVolumeId && state.activeModal === activeModal;
        };
        const first = files[0];
        const singleZip = files.length === 1 &&
          (first.name.toLowerCase().endsWith('.zip') || first.type === 'application/zip');
        const payloads: StagedBatchFilePayload[] = [];
        for (const file of files) {
          let bytes: Uint8Array | undefined;
          // Oversize images are still reviewable rows. Never read their bytes.
          if (singleZip || file.size <= limits.max_asset_bytes) {
            try {
              bytes = await readLocalFile(file);
            } catch (err) {
              if (current()) h.reportProblem(err, label, deps.i18n.t('errors.replaceAllRefused', { detail: file.name }));
              return null;
            }
            if (!current()) return null;
          }
          payloads.push({ filename: file.name, mime: file.type || undefined, bytes, declaredSizeBytes: file.size });
        }
        if (!current()) return null;
        let report: AssetBatchStageReport;
        try {
          report = singleZip
            ? await client.stageBookAssetBatchZip(first.name, payloads[0].bytes!, activeVolumeId)
            : await client.stageBookAssetBatchFiles(payloads, activeVolumeId);
        } catch (error) {
          if (!current()) return null;
          throw error;
        }
        // An old reply belongs to the client that accepted the bytes, even after reconnect.
        const discard = () => client.discardBookAssetBatch(report.batch_id).catch(() => false);
        if (!current()) {
          await discard();
          return null;
        }
        const skipped = report.total_files - report.matched_count;
        set({ dryRunSummary: `replace_book_assets dry-run: ${report.matched_count} to replace, ${skipped} skipped` });
        return { report, discard };
      }, label);
    },

    applyBookAssetBatch: async (
      batchId: string,
      opts?: { selectedAssetIds?: string[]; expectedStateVersion?: number },
    ): Promise<ApplyBookAssetBatchResult> => {
      let errorCode: string | undefined;
      const report = await h.runAction(
        async (client) => {
          const gen = get().projectGen;
          const prevUndoDepth = get().structure?.undo_depth ?? 0;
          const volumeId = get().activeVolumeId;
          let applied: AssetBatchApplyReport;
          try {
            applied = await writeImage(client, gen, () => client.applyBookAssetBatch(batchId, opts));
          } catch (err) {
            if (err instanceof QuireError) errorCode = err.code;
            if (gen !== get().projectGen || rt.disposed) return null;
            // The review handles these refusals inline and refreshes the picked files.
            if (errorCode === 'stale_preview' || errorCode === 'invalid_input') return null;
            throw err;
          }
          const current = await refreshAfterImageEdit(client, gen, {
            kind: 'batch', prevUndoDepth, volumeId, diagnostics: applied.diagnostics,
          });
          if (!current) return null;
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

    downloadBookAsset: async (assetId: string) => {
      await h.runAction(async (client) => {
        const { projectGen, activeModal, selectedImageAssetId, assetVersion, images } = get();
        const expected = images.find((image) => image.asset_id === assetId)?.export_name;
        if (!expected) throw new QuireError('Missing book illustration', 'asset_not_found');
        const current = () => {
          const state = get();
          return !rt.disposed && !state.openingProject && state.client === client &&
            state.projectGen === projectGen && state.assetVersion === assetVersion &&
            state.activeModal === activeModal && state.selectedImageAssetId === selectedImageAssetId;
        };
        const bin = await client.getAssetBytes(assetId).catch((err) => {
          if (current()) throw err;
          return null;
        });
        if (!bin || !current()) return;
        if (!bin.export_name) throw new QuireError('Missing book illustration', 'asset_not_found');
        if (bin.export_name !== expected) throw new QuireError('Illustration name changed', 'stale_preview');
        deps.triggerDownload(bin.bytes, bin.export_name, bin.mime || 'application/octet-stream');
        h.pushToast('ok', deps.i18n.t('toast.downloaded', { filename: bin.export_name }));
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
      occurrenceKey?: string | null,
    ) => {
      const initial = get();
      if (!initial.structure || initial.isPdfProject) return;
      const activeVol = initial.structure.volumes.find(
        (v) => v.volume_id === initial.activeVolumeId,
      );
      const activeNodeIds = new Set(activeVol?.node_ids ?? []);
      const item = initial.images.find((i) => i.asset_id === assetId);
      const requested = item?.occurrences?.find((occ) => occ.occurrence_key === occurrenceKey);
      const resolvedNodeId = explicitTargetNodeId ?? requested?.node_id ??
        (item ? pickIllustrationTargetNodeId(item, activeNodeIds) : null);
      if (resolvedNodeId === null) return;
      const occurrence = (requested?.node_id === resolvedNodeId ? requested : undefined) ??
        item?.occurrences?.find((occ) => occ.node_id === resolvedNodeId && occ.occurrence_key === item.occurrence_key) ??
        item?.occurrences?.find((occ) => occ.node_id === resolvedNodeId);

      const gen = initial.projectGen;
      const hadPendingPreview = rt.pendingPreviewRefresh;
      rt.pendingPreviewRefresh = false;
      if (initial.activeModal?.kind === 'images') {
        set({ activeModal: null });
      }

      if (view === 'spread') {
        get().switchCanvasView('spread', { syncPosition: false });
        await get().selectNode(resolvedNodeId, false, { occurrence });
        return;
      }

      if (occurrence) {
        await get().jumpToBlock(resolvedNodeId, occurrence.block_index);
        if (hadPendingPreview && gen === get().projectGen) {
          void internals.refreshQuickPreview(get().activeVolumeId, get().selectedNodeId);
        }
        return;
      }

      // Compatibility with reports that only include chapter references.
      const switching = internals.switchBookForNode(resolvedNodeId);
      if (switching) {
        const switched = await switching;
        if (!switched || !selection.isPickCurrent(switched)) return;
      }
      rt.textNavSeq += 1;
      const pick = selection.pick({
        nodeId: resolvedNodeId,
        extra: { pendingTextScrollBlock: null },
      });
      rt.readingDest = {
        volId: get().activeVolumeId,
        structureVersion: get().structure?.state_version,
        source: 'edit',
        nodeId: resolvedNodeId,
        leafId: resolvedNodeId,
        blockIndex: 0,
        applied: { edit: true, spread: false, imposed: false },
      };
      get().switchCanvasView('edit', { syncPosition: false });
      await h.withBusy(
        deps.i18n.t('busy.openChapter'),
        async () => {
          await h.runAction(async (client) => {
            const match = await findImageWindow(client, resolvedNodeId, assetId, () => selection.isPickCurrent(pick));
            if (!match || !selection.isPickCurrent(pick)) return;
            const { chapter, index } = match;
            if (index !== undefined) {
              rt.textReadingBlockByNode.set(resolvedNodeId, index);
              if (rt.readingDest?.leafId === resolvedNodeId) rt.readingDest.blockIndex = index;
            }
            selection.showForPick(pick, {
              chapter,
              extra: index !== undefined
                ? {
                    focusedBlock: {
                      nodeId: resolvedNodeId,
                      blockIndex: index,
                      token: Date.now(),
                      scrolled: false,
                    },
                  }
                : undefined,
            });
          });
        },
        'preview',
      );
      if (hadPendingPreview && gen === get().projectGen) {
        void internals.refreshQuickPreview(get().activeVolumeId, get().selectedNodeId);
      }
    },
  };

  return { actions, refreshLoadedChapter, syncReadingPosition, openChapterForPage };
}
