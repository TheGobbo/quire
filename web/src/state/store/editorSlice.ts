import { formatByteLimit, formatStructuredWarning, humanizeMarkupError } from '@/client/humanizeError';
import {
  isPatternFault,
  QuireError,
  type AssetBatchApplyReport,
  type AssetBatchStageReport,
  type ChapterPreview,
  type HistoryScope,
  type ImageDiagnostic,
  type ImageSpec,
  type ImageSpecPatch,
  type NodeSummary,
  type QuireClient,
  type ReplaceReport,
  type SmartTypographyOptions,
  type StagedBatchFilePayload,
  type StructuredWarning,
  type TextEditScope,
  type TextFormat,
} from '@/client/types';
import {
  buildReviewGroups,
  pruneSkippedKeysForBlock,
  pruneSkippedKeysFromBlockIndex,
} from '@/features/editReview/editReviewModel';
import {
  blockIndexToSpreadPage,
  chapterForSpreadPage,
  isAtBookOpening,
  parseDraftKey,
  pickFirstDraftTarget,
  resolveImposedSheetTarget,
  selectionPageInput,
  sheetIndexForTargetPage,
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
  NavAuthority,
  SliceSet,
  SliceStatePatch,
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
  accept_words: 'toast.action.accept_words',
  remove_accepted_words: 'toast.action.remove_accepted_words',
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
    let readEpoch = h.beginStructureRead();
    const [images, report, settings] = await Promise.all([
      readAfterWrite(gen, () => retryRead(
        () => client.inspectImages(volId),
        () => current() && seq === imageReadSeq && selection.isVolumePickCurrent(pick),
      )),
      readAfterWrite(gen, () => {
        readEpoch = h.beginStructureRead();
        return client.inspectStructure(0, get().treeLimit);
      }),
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
    const published = latest && applicable ? deps.browserDraftStore.withShelfTitle(applicable) : null;
    if (change.kind !== 'configure' && !report) {
      h.markStructureUnknown(gen);
    }
    set((s) => ({
      ...(published ? structureSlicePatch(published) : {}),
      ...(sameVol ? { images: images ?? recoverInventory(s.images) } : {}),
      ...(sameVol && settings && settings.state_version >= (s.volumeSettings?.state_version ?? 0)
        ? { volumeSettings: h.withQueuedOptimistic(volId, settings) } : {}),
      ...(change.kind === 'configure' ? {} : { assetVersion: s.assetVersion + 1 }),
      ...(change.kind === 'batch' ? { dryRunSummary: null } : {}),
    }));
    if (published) {
      h.noteStructureFresh(gen, published, { readEpoch, schedule: false });
    }
    h.markUnsaved();
    const { structure } = get();
    if (structure && (h.browserAutosaves() || change.kind === 'configure' || report)) {
      h.scheduleDraftSnapshot(structure.title, structure.asset_bytes);
    }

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
    if (
      rt.navAuthority?.kind === 'text' &&
      (get().selectedNodeId === nodeId || get().activeChapter?.node_id === nodeId)
    ) {
      rt.navAuthority = null;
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
          indices.reduce((first, index) => Math.min(first, index)),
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
        let warnings: StructuredWarning[] = [];
        const onWarnings = (ws: StructuredWarning[]) => {
          warnings = ws;
        };
        try {
          count = batch
            ? await client.deleteBlocks(nodeId, indices, version, onWarnings)
            : await client.deleteBlock(nodeId, indices[0], version, onWarnings).then(() => 1);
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
        for (const w of warnings) {
          h.pushToast('warn', formatStructuredWarning(w, deps.i18n));
        }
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

  const hasConflictingTextDraftsForScope = ({ scopeNodeIds, ownOnly, only }: TextEditScope): boolean => {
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
    if (tree && !ownOnly) {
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
    internals.cancelQueuedPreview();
    rt.imposeSeq += 1;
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
        const isWholeBookAssetChange =
          actionName === 'replace_book_asset' ||
          actionName === 'replace_book_asset_batch' ||
          actionName === 'append_manuscript' ||
          actionName === 'replace_manuscript_source';
        const report = await internals.refreshStructureAndSettings(undefined, get().treeLimit, {
          fromHistory: true,
          historyEvicted,
        });
        if (!report || gen !== get().projectGen) return;
        if (isWholeBookAssetChange) {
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
        await internals.refreshStructureAndSettings(undefined, get().treeLimit, {
          fromHistory: true,
        });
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
    authority: NavAuthority | null;
    version: number | undefined;
    page: number;
    nodeId: number;
    blockIndex: number;
  } | undefined;

  const linkSpreadSource = (page: number, nodeId?: number, blockIndex?: number) => {
    linkedSource = nodeId !== undefined && blockIndex !== undefined ? {
      pick: selection.snapshot(),
      authority: rt.navAuthority,
      version: get().structure?.state_version,
      page, nodeId, blockIndex,
    } : undefined;
  };

  let openChapterForPageSeq = 0;

  const openChapterForPage = async (
    nodeId: number,
    page: number,
    startPage: number,
    endPage: number,
    opts?: { switchView?: boolean; authToAck?: NavAuthority | null; view?: SliceStatePatch },
  ) => {
    const callSeq = ++openChapterForPageSeq;
    const startTextNavSeq = rt.textNavSeq;
    const startAuth = rt.navAuthority;
    const deferredSync = opts?.switchView === false;
    const existing = get().activeChapter;
    const sameLoadedChapter = existing !== null && existing.node_id === nodeId;
    const isSuperseded = () =>
      callSeq !== openChapterForPageSeq ||
      rt.navAuthority !== startAuth ||
      ((deferredSync || get().activeChapter?.node_id === nodeId) &&
        rt.textNavSeq !== startTextNavSeq);
    const source = linkedSource;
    linkedSource = undefined;
    const exact = source && source.page === page && source.nodeId === nodeId &&
      source.authority === rt.navAuthority && source.version === get().structure?.state_version &&
      selection.isPickCurrent(source.pick) ? source.blockIndex : undefined;
    const targetFor = (count: number) => exact !== undefined && exact >= 0 && exact < count
      ? exact : spreadPageToBlockIndex(page, startPage, endPage, count);
    const position = (blockIndex: number) => {
      rt.textReadingBlockByNode.set(nodeId, blockIndex);
      if (opts?.authToAck && rt.navAuthority === opts.authToAck) {
        opts.authToAck.synced.edit = true;
      } else if (opts?.switchView !== false) {
        rt.bookOpeningUntouched = false;
        rt.navAuthority = {
          kind: 'text',
          volumeId: get().activeVolumeId,
          synced: { edit: true, spread: true, imposed: false },
        };
      }
      const target = { nodeId, blockIndex, token: ++rt.textScrollToken };
      return {
        pendingTextScrollBlock: target,
        focusedBlock: exact === blockIndex ? { ...target, scrolled: true } : null,
      };
    };
    const view = opts?.view;
    const block = sameLoadedChapter ? targetFor(existing.total_blocks) : null;
    const loaded = existing && block !== null && containsBlock(existing, block);
    // A view switch owns the selection now. A re-imposition settling in an already open
    // editor must leave the reader free to scroll the current chapter until its reply arrives.
    const pickOnReply = deferredSync && !view;
    if (deferredSync && loaded) {
      if (view || get().canvasView === 'edit') {
        selection.pick({ nodeId, bumpUserPick: false, extra: { ...view, ...position(block) } });
      }
      return;
    }
    const pick = pickOnReply
      ? selection.snapshot()
      : selection.pick({
          nodeId,
          bumpUserPick: !deferredSync,
          ...((!sameLoadedChapter || view) && { chapter: null }),
          extra: { ...view, pendingTextScrollBlock: null },
        });
    const pickCurrent = () =>
      selection.isPickCurrent(pick) &&
      (!deferredSync || selection.isUserPickCurrent(pick));
    if (!deferredSync) {
      get().switchCanvasView('edit', { syncPosition: false });
      if (loaded) {
        if (get().canvasView === 'edit' && pickCurrent() && !isSuperseded()) {
          selection.showForPick(pick, { extra: position(block) });
        }
        return;
      }
    }
    // A compile can retire the page-to-block mapping without changing the chapter
    // Text already selected. Only a background re-imposition still owes a pick.
    const canShow = () => {
      if (rt.disposed || !pickCurrent()) return false;
      const { activeChapter, canvasView, selectedNodeId, structure } = get();
      if (activeChapter?.node_id === nodeId && rt.textNavSeq !== startTextNavSeq) return false;
      if (pickOnReply || canvasView !== 'edit') return !isSuperseded();
      return selectedNodeId !== null && chapterLocation(structure, selectedNodeId).leafId === nodeId;
    };
    await h.withBusy(
      deps.i18n.t('busy.openChapter'),
      async () => {
        let fallback = sameLoadedChapter ? existing : null;
        const result = await h.runAction(async (client) => {
          const first = fallback ?? await retryRead(() => readChapterAt(client, nodeId, 0), canShow);
          if (!canShow()) return null;
          fallback = first;
          const targetBlock = targetFor(first.total_blocks);
          const chapter = first.total_blocks > 0 && !containsBlock(first, targetBlock)
            ? await readChapterAt(client, nodeId, targetBlock)
            : first;
          return { chapter, targetBlock };
        });
        if (!canShow()) return;
        if (!result?.chapter) {
          if (!pickOnReply && fallback && !get().activeChapter) selection.showForPick(pick, { chapter: fallback });
          return;
        }
        const targetPick = pickOnReply
          ? selection.pick({ nodeId, bumpNode: true, bumpUserPick: false })
          : pick;
        selection.showForPick(targetPick, {
          chapter: result.chapter,
          extra: (state) => state.canvasView === 'edit' && !isSuperseded()
            ? position(result.targetBlock) : {},
        });
      },
      'preview',
    );
  };

  const syncReadingPosition: StoreInternals['syncReadingPosition'] = (fromView, toView) => {
    const s = get();
    if (!s.structure || s.isPdfProject || !s.capabilities.can_edit_text) return;

    const auth = rt.navAuthority?.volumeId === s.activeVolumeId ? rt.navAuthority : null;
    const selectedLoc = s.selectedNodeId !== null ? chapterLocation(s.structure, s.selectedNodeId) : null;
    const selectedExcluded =
      selectedLoc?.volumeId === null && s.structure.volumes.some((v) => (v.node_ids?.length ?? 0) > 0);
    const activeLeafId = selectedLoc ? selectedLoc.leafId : (s.activeChapter?.node_id ?? null);
    const activeReadingBlock =
      activeLeafId !== null ? (rt.textReadingBlockByNode.get(activeLeafId) ?? 0) : 0;
    const activeTotalBlocks = s.activeChapter?.node_id === activeLeafId ? s.activeChapter.total_blocks : 1;
    const clampPage = (page: number) =>
      Math.max(1, Math.min(Math.max(1, s.diagnostics?.total_pages ?? 1), Math.round(page)));
    const currentImposedSource = () => {
      const sheets = selectCurrentSheets(s);
      if (sheets) return sheets;
      if (s.impositionPending || s.reimposeOwed) return null;
      return rt.lastImposedMeta?.volumeId === s.activeVolumeId && !rt.lastImposedMeta.stale
        ? rt.lastImposedMeta
        : null;
    };
    const openText = (nodeId: number, page: number, start: number, end: number) =>
      (view: SliceStatePatch) => {
        void openChapterForPage(nodeId, page, start, end, { switchView: false, authToAck: auth, view });
      };
    const syncEditFromImposedSheet = () => {
      const sheets = currentImposedSource();
      const hit = resolveImposedSheetTarget(s.diagnostics, sheets, s.activeSheetIndex, null)?.chapterHit;
      if (hit) return openText(hit.chapter.node_id, hit.page, hit.chapter.start_page, hit.chapter.end_page);
    };
    const pendingForSpread =
      auth !== null && (auth.kind === 'text' || auth.kind === 'chapter_pick') && !auth.synced.spread;
    const readingBlock = auth?.kind === 'chapter_pick' ? 0 : activeReadingBlock;
    const previewPosition = (preview: ChapterPreview) => {
      const targetPage = blockIndexToSpreadPage(
        readingBlock, activeTotalBlocks, 1, Math.max(1, preview.total_chapter_pages),
      );
      const winStart = (preview.page_offset ?? 0) + 1;
      const winEnd = winStart + Math.max(1, preview.svgs?.length ?? preview.rendered_pages ?? 1) - 1;
      return { targetPage, winStart, inWindow: targetPage >= winStart && targetPage <= winEnd };
    };
    const openPreview = (nodeId: number, known?: ChapterPreview) => (view: SliceStatePatch) => {
      internals.cancelQueuedPreview();
      const volId = s.activeVolumeId;
      const previewPick = selection.beginPreview({ pick: selection.snapshot(), volumeId: volId });
      selection.showForPick(previewPick, { preview: null, extra: view });
      void h.runAction(async (client) => {
        const previewPages = MEMORY_PROFILE_VIEW[s.memoryProfile].previewPages;
        const prev = known ?? await client.previewChapterSvg(volId, nodeId, previewPages, 0, true).catch((err) => {
          if (!rt.disposed && selection.isPickCurrent(previewPick)) throw err;
          return null;
        });
        if (!prev || !selection.isPickCurrent(previewPick)) return;
        const { targetPage, winStart, inWindow } = previewPosition(prev);
        // The opening window gives us the page count. Only publish it if it is
        // the destination or the requested window cannot be recovered.
        const target = inWindow ? prev : await client.previewChapterSvg(
          volId, nodeId, previewPages, Math.max(0, targetPage - 1), true,
        ).catch(() => null);
        const offset = target?.page_offset ?? 0;
        const landed = target && targetPage > offset && targetPage <= offset + (target.svgs?.length ?? 0);
        const applied = selection.showForPick(previewPick, {
          preview: landed ? target : prev,
          extra: { previewSpreadPage: landed ? targetPage : winStart },
        });
        if (applied && auth && rt.navAuthority === auth) auth.synced.spread = true;
      }, deps.i18n.t('busy.preview'), 'preview');
    };

    const syncPreview = () => {
      const nodeId = activeLeafId;
      if (nodeId === null || !s.capabilities.can_preview_chapter) return;

      const picked = s.selectedNodeId;
      const preview = s.chapterPreview;
      if (auth?.synced.spread && auth.kind !== 'text' && (picked === null || preview?.node_id === picked)) return;

      // A selected Part or Book keeps its divider until the reader moves into its opening chapter.
      // A container with no printed chapters has no divider.
      if (picked !== null && selectedLoc?.container && selectedLoc.volumeId !== null && readingBlock === 0) {
        if (preview?.node_id !== picked) return openPreview(picked);
        if (auth) auth.synced.spread = true;
        return;
      }

      if (preview?.node_id !== nodeId) return openPreview(nodeId);
      if (!pendingForSpread) return;
      const { targetPage, inWindow } = previewPosition(preview);
      if (!inWindow) return openPreview(nodeId, preview);
      auth.synced.spread = true;
      return (view: SliceStatePatch) => set({ ...view, previewSpreadPage: targetPage });
    };

    // A chapter picked in Spread or Sheets can still be loading when Text opens.
    // Its read already owns the selection, so keep the pick and clear only the old text.
    if (toView === 'edit' && auth?.kind === 'chapter_pick' && auth.synced.edit &&
        s.previewBusyLabel && s.activeChapter && s.activeChapter.node_id !== activeLeafId) {
      return (view) => { selection.showForPick(selection.snapshot(), { chapter: null, extra: view }); };
    }

    if (fromView === 'spread' && toView === 'edit') {
      if (s.diagnostics && !selectedExcluded) {
        if (auth?.synced.edit) return;
        // Dispatch on the live authority kind: if a manual Print sheet turn still owns navigation
        // (e.g. Print -> Design -> Manuscript without turning a page in Design), resolve from the
        // imposed sheet identically to direct Print -> Manuscript.
        if (auth?.kind === 'imposed') {
          return syncEditFromImposedSheet();
        }
        const page = clampPage(s.activeSpreadPage);
        const hit = chapterForSpreadPage(s.diagnostics, page, s.selectedNodeId);
        if (!hit) return;
        const pendingForEdit = auth !== null && !auth.synced.edit;
        const chapterChanged = s.activeChapter?.node_id !== hit.chapter.node_id;
        if (!chapterChanged && !pendingForEdit) {
          if (auth) auth.synced.edit = true;
          return;
        }
        // Acknowledge `auth.synced.edit` only when openChapterForPage commits while on Text view.
        return openText(hit.chapter.node_id, hit.page, hit.chapter.start_page, hit.chapter.end_page);
      }

      if (s.chapterPreview) {
        const previewNodeId = s.chapterPreview.node_id;
        // Quick Preview renders one chapter asynchronously; ignore a stale preview whose node
        // no longer matches the user's current selection (e.g. switching to Text before preview finishes).
        if (s.selectedNodeId !== null && previewNodeId !== s.selectedNodeId) return;
        const { leafId } = chapterLocation(s.structure, previewNodeId);
        const pendingForEdit = auth !== null && !auth.synced.edit && auth.kind === 'preview';
        const chapterChanged = s.activeChapter?.node_id !== leafId;
        if (!chapterChanged && !pendingForEdit) {
          if (auth) auth.synced.edit = true;
          return;
        }
        const totalPreviewPages =
          previewNodeId === leafId ? Math.max(1, s.chapterPreview.total_chapter_pages) : 1;
        const previewPage =
          previewNodeId === leafId
            ? Math.max(1, Math.min(totalPreviewPages, s.previewSpreadPage))
            : 1;
        return openText(leafId, previewPage, 1, totalPreviewPages);
      }
      return;
    }

    if (fromView === 'edit' && toView === 'spread') {
      // Passive return from Manuscript after landing there from Design or Print: keep the
      // resolved Spread page instead of snapping back to a stale chapter boundary.
      if (s.diagnostics && !selectedExcluded && auth && auth.kind !== 'text') {
        if (auth.synced.spread) return;
        if (auth.kind === 'imposed') {
          const sheets = currentImposedSource();
          const target = resolveImposedSheetTarget(s.diagnostics, sheets, s.activeSheetIndex, null);
          if (target) {
            auth.synced.spread = true;
            return (view) => set({ ...view, activeSpreadPage: target.page });
          }
          return;
        }
      }

      const nodeId = activeLeafId;
      if (nodeId === null) return;

      // When compiled diagnostics exist (even while reading PDF bytes are lazily fetched via
      // getCompiledPdf after Print or Low Memory), sync `activeSpreadPage` directly via the
      // shared target resolver whenever Text moved or Spread is pointing at a different chapter.
      const compiledTarget = !selectedExcluded
        ? targetPageForSelection(
            selectionPageInput(s, {
              readingBlock,
              includePreviewOffset: false,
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
            openingUntouched: rt.bookOpeningUntouched,
          });
        if (auth) auth.synced.spread = true;
        if (!keepOpening && (pendingForSpread || !pageMatchesTarget)) {
          return (view) => set({ ...view, activeSpreadPage: compiledTarget.page });
        }
        return;
      }

      return syncPreview();
    }

    if (fromView === 'spread' && toView === 'imposed') {
      if (!s.diagnostics || selectedExcluded) return;
      const sheets = selectCurrentSheets(s);
      if (auth?.synced.imposed) {
        if (!sheets?.plan && (auth.kind !== 'imposed' || auth.synced.spread)) {
          // Low Memory dropped imposedOutput while on Spread: let fresh impose land on `activeSpreadPage`.
          auth.synced.imposed = false;
        }
        return;
      }
      const targetPage = clampPage(s.activeSpreadPage);
      if (sheets?.plan) {
        const resolved = sheetIndexForTargetPage(
          sheets.plan,
          targetPage,
          sheets.imposition.duplex_mode,
          sheets.imposition.reverse_manual_backs,
          sheets.outputPdfPages,
        );
        if (resolved) {
          if (auth) auth.synced.imposed = true;
          return (view) => set({ ...view, activeSheetIndex: resolved.sheetIndex });
        }
      }
      return;
    }

    if (fromView === 'edit' && toView === 'imposed') {
      if (!s.diagnostics || selectedExcluded) return;
      const sheets = selectCurrentSheets(s);
      if (auth && auth.kind !== 'text' && auth.synced.imposed) {
        if (!sheets?.plan && (auth.kind !== 'imposed' || auth.synced.spread)) {
          auth.synced.imposed = false;
        }
        return;
      }
      let targetPage: number;
      if (auth && (auth.kind === 'spread' || (auth.kind === 'chapter_pick' && auth.synced.spread))) {
        targetPage = clampPage(s.activeSpreadPage);
      } else {
        const ch = s.activeChapter;
        const nodeId = ch?.node_id ?? activeLeafId;
        if (nodeId === null) return;
        const pendingForImposed =
          auth !== null && (auth.kind === 'text' || auth.kind === 'chapter_pick') && !auth.synced.imposed;
        const readingBlock =
          auth?.kind === 'chapter_pick' ? 0 : (rt.textReadingBlockByNode.get(nodeId) ?? 0);
        const target = targetPageForSelection(
          selectionPageInput(s, {
            readingBlock,
            includePreviewOffset: false,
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
            openingUntouched: rt.bookOpeningUntouched,
          });
        targetPage = keepOpening ? 1 : target.page;
      }
      const patch: { activeSpreadPage?: number; activeSheetIndex?: number } = {};
      if (targetPage !== s.activeSpreadPage) patch.activeSpreadPage = targetPage;
      if (auth) auth.synced.spread = true;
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
          if (auth) auth.synced.imposed = true;
        }
      }
      return (view) => set({ ...view, ...patch });
    }

    if (fromView === 'imposed' && toView === 'spread') {
      if (s.diagnostics && !selectedExcluded) {
        if (auth) {
          if (auth.synced.spread) return;
          if (auth.kind === 'imposed') {
            const sheets = currentImposedSource();
            const target = resolveImposedSheetTarget(s.diagnostics, sheets, s.activeSheetIndex, null);
            if (target) {
              auth.synced.spread = true;
              return (view) => set({ ...view, activeSpreadPage: target.page });
            }
            return;
          }
          if (auth.kind === 'text' || auth.kind === 'chapter_pick') {
            const target = targetPageForSelection(
              selectionPageInput(s, {
                readingBlock,
                includePreviewOffset: false,
              }),
            );
            if (target) {
              const nextPage = clampPage(target.page);
              auth.synced.spread = true;
              return (view) => set({ ...view, activeSpreadPage: nextPage });
            }
            return;
          }
          return;
        }

        // No explicit authority recorded yet: keep opening at Page 1, otherwise align Spread to
        // the selected chapter if it drifted.
        const selectedTarget = targetPageForSelection(
          selectionPageInput(s, { readingBlock: activeReadingBlock, includePreviewOffset: false }),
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
              openingUntouched: rt.bookOpeningUntouched,
            });
          const currentHit = chapterForSpreadPage(s.diagnostics, s.activeSpreadPage, s.selectedNodeId);
          const matchesSelection =
            selectedTarget.kind === 'divider'
              ? s.activeSpreadPage === selectedTarget.page
              : currentHit?.chapter.node_id === activeLeafId;
          if (!keepOpening && !matchesSelection) {
            return (view) => set({ ...view, activeSpreadPage: selectedTarget.page });
          }
        }
        return;
      }
      return syncPreview();
    }

    if (fromView === 'imposed' && toView === 'edit') {
      if (!s.diagnostics || selectedExcluded) return;
      if (!auth || auth.synced.edit) return;
      if (auth.kind === 'spread' || (auth.kind === 'chapter_pick' && auth.synced.spread)) {
        const hit = chapterForSpreadPage(
          s.diagnostics,
          clampPage(s.activeSpreadPage),
          s.selectedNodeId,
        );
        if (!hit) return;
        return openText(hit.chapter.node_id, hit.page, hit.chapter.start_page, hit.chapter.end_page);
      }
      if (auth.kind === 'imposed') {
        return syncEditFromImposedSheet();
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
    rt.bookOpeningUntouched = false;
    rt.navAuthority = {
      kind: 'text',
      volumeId: get().activeVolumeId,
      synced: { edit: true, spread: false, imposed: false },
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
          rt.bookOpeningUntouched = false;
          rt.navAuthority = {
            kind: 'text',
            volumeId: get().activeVolumeId,
            synced: { edit: true, spread: false, imposed: false },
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
      const cur = get();
      if (cur.projectGen !== projectGen) return;
      // Ignore stale scroll events from an outgoing chapter whose load has been replaced.
      if (fromUser && cur.activeChapter?.node_id !== nodeId) return;
      const clamped = Math.max(0, blockIndex);
      rt.textReadingBlockByNode.set(nodeId, clamped);
      if (fromUser) {
        rt.textNavSeq += 1;
        rt.bookOpeningUntouched = false;
        rt.navAuthority = {
          kind: 'text',
          volumeId: cur.activeVolumeId,
          synced: { edit: true, spread: false, imposed: false },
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
      linkSpreadSource(page, nodeId, blockIndex);
      state.switchCanvasView('spread', { syncPosition: false });
    },

    selectNode: async (nodeId, switchToEdit = false, opts) => {
      const switching = internals.switchBookForNode(nodeId);
      const switched = switching && await switching;
      if (switching && (!switched || !selection.isPickCurrent(switched))) return;
      if (opts?.stayOnCanvas && !switchToEdit) {
        if (!switched) selection.pick({ nodeId, extra: { pendingTextScrollBlock: null } });
        return;
      }
      rt.bookOpeningUntouched = false;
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
      // A chapter without a current sheet opens in Spread. Commit its page
      // alongside the tree selection, before the view or the text read changes.
      if (targetView === 'imposed' && (targetPage === undefined || !plan)) targetView = 'spread';
      const duplexMode = s.volumeSettings?.imposition.duplex_mode ?? 'duplex';
      const resolved = targetView === 'imposed' && targetPage !== undefined && plan
        ? sheetIndexForTargetPage(
            plan, targetPage, duplexMode, s.volumeSettings?.imposition.reverse_manual_backs ?? true,
            currentSheets.outputPdfPages,
          )
        : null;
      const position = {
        ...(targetPage !== undefined && targetView !== 'edit' && { activeSpreadPage: targetPage }),
        ...(resolved && { activeSheetIndex: resolved.sheetIndex }),
      };
      const pick = switched ?? selection.pick({
        nodeId,
        chapter: targetView === 'edit' && s.activeChapter?.node_id !== leafId ? null : undefined,
        preview: targetView === 'spread' && s.chapterPreview?.node_id !== nodeId ? null : undefined,
        extra: { pendingTextScrollBlock: null, ...position },
      });
      if (switched) selection.showForPick(pick, { extra: position });
      if (switchToEdit || targetView !== s.canvasView) s.switchCanvasView(targetView, { syncPosition: false });

      if (targetView === 'edit') {
        rt.textNavSeq += 1;
        rt.navAuthority = {
          kind: resume > 0 ? 'text' : 'chapter_pick',
          volumeId: volId,
          synced: { edit: true, spread: false, imposed: false },
        };
      }

      if (targetView === 'spread' && compiled && figurePage !== undefined && occurrence) {
        s.jumpToSpreadPage(figurePage, occurrence.node_id, occurrence.block_index);
        return;
      }
      if (targetView !== 'edit') {
        rt.navAuthority = {
          kind: 'chapter_pick',
          volumeId: volId,
          synced: { edit: !(occurrence || (targetPage === undefined && opts?.atEnd)), spread: true, imposed: !!resolved },
        };
        if (occurrence && targetPage !== undefined) linkSpreadSource(targetPage, occurrence.node_id, occurrence.block_index);
      }
      if (targetView === 'imposed' && targetPage !== undefined) {
        const pageRange = s.volumeSettings?.imposition.page_range;
        const labelTitle =
          target?.divider?.title ?? target?.chapter?.title ?? (summary ? nodeDisplayTitle(summary) : '');
        if (resolved && !resolved.omittedSide) {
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
      if (previewIt) internals.cancelQueuedPreview();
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
              const offsetJump = Boolean(opts?.atEnd || hasFigure);
              rt.navAuthority = {
                kind: offsetJump ? 'preview' : 'chapter_pick',
                volumeId: volId,
                synced: { edit: !offsetJump, spread: true, imposed: false },
              };
              if (hasFigure && occurrence && !opts?.atEnd) {
                linkSpreadSource(previewPage, occurrence.node_id, occurrence.block_index);
              }
            }
          } catch {
            // An empty chapter or missing font can leave the selection without a preview.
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

    replaceText: async (opts, onPatternFault) => {
      if (!opts.dryRun && hasConflictingTextDraftsForScope(opts)) {
        h.pushToast('warn', deps.i18n.t('toast.replaceBlockedByDrafts'));
        return null;
      }
      return h.runAction(
        async (client) => {
          const gen = get().projectGen;
          if (!opts.dryRun && hasConflictingTextDraftsForScope(opts)) {
            h.pushToast('warn', deps.i18n.t('toast.replaceBlockedByDrafts'));
            return null;
          }
          const apply = () => client.replaceText(opts);
          let report: ReplaceReport;
          try {
            report = opts.dryRun
              ? await retryRead(apply, () => gen === get().projectGen && !rt.disposed)
              : await h.writeBook(client, apply);
          } catch (error) {
            if (!onPatternFault || !isPatternFault(error)) throw error;
            onPatternFault(error);
            return null;
          }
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
      if (!opts.dryRun && hasConflictingTextDraftsForScope(opts)) {
        h.pushToast('warn', deps.i18n.t('toast.smartTypographyBlockedByDrafts'));
        return null;
      }
      return h.runAction(
        async (client) => {
          const gen = get().projectGen;
          if (!opts.dryRun && hasConflictingTextDraftsForScope(opts)) {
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
      rt.bookOpeningUntouched = false;
      rt.navAuthority = {
        kind: 'text',
        volumeId: get().activeVolumeId,
        synced: { edit: true, spread: false, imposed: false },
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
