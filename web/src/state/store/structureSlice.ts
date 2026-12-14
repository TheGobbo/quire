import { formatStructuredWarning } from '@/client/humanizeError';
import type { NodeKind, PhysicalSplitSpec, QuireClient, VolumeEstimate } from '@/client/types';
import { pruneSkippedKeysForNodes } from '@/features/editReview/editReviewModel';
import { splitImpact } from '@/features/splits/splitsModel';
import {
  collectLeafIds,
  findNodeDisplayTitle,
  findNodeSummary,
  firstLeafIdOf,
  isBareBookNumber,
  nodeDisplayTitle,
} from '@/state/structureTree';
import { readChapterBlocks, volumeSpec } from './helpers';
import type { RuntimeHelpers } from './runtimeHelpers';
import type { SelectionController } from './selection';
import type {
  SliceSet,
  StoreGet,
  StoreInternals,
  StudioActions,
  StudioDeps,
  StudioRuntime,
} from './types';

export type StructureSliceActions = Pick<
  StudioActions,
  | 'setPhysicalSplits'
  | 'splitVolumeAtNode'
  | 'excludeBoilerplate'
  | 'setNodeExcluded'
  | 'organizeGroup'
  | 'ungroupLiterary'
  | 'updateNode'
  | 'mergeNodeWithPrevious'
  | 'splitChapterAtHeading'
>;

export function createStructureSlice(
  _set: SliceSet,
  get: StoreGet,
  rt: StudioRuntime,
  deps: StudioDeps,
  h: RuntimeHelpers,
  internals: StoreInternals,
  selection: SelectionController,
): StructureSliceActions {
  const reportPartition = (books: VolumeEstimate[], message: string) => {
    const impact = splitImpact(books);
    if (impact.length) {
      h.pushToast('warn', impact.map((w) => formatStructuredWarning(w, deps.i18n)).join(' '));
    } else {
      h.pushToast('ok', message);
    }
  };

  /**
   * Runs a merge or split that moves blocks between chapters, then selects the resulting chapter
   * (unless the user picked another chapter meanwhile) and re-reads its text. Text drafts are
   * keyed by block index, so a boundary change refuses to run while any draft is open rather than
   * leave drafts pointing at moved blocks.
   */
  const changeChapterBoundary = async <R>(
    run: (client: QuireClient) => Promise<R>,
    describe: (res: R) => {
      nodeIds: number[];
      selectId: number;
      toast: string;
    },
  ): Promise<boolean> => {
    const state = get();
    if (!state.structure || !state.capabilities.can_typeset) return false;
    if (Object.keys(state.textDrafts).length > 0) {
      h.pushToast('warn', deps.i18n.t('structure.saveDraftsFirst'));
      return false;
    }
    const ok = await h.whileBooksChange(() =>
      h.withStructuralLock(() =>
        h.runAction(async (client) => {
          const startPick = selection.snapshot();
          await h.waitForPendingPatches();
          if (startPick.gen !== get().projectGen) return false;
          const outcome = describe(await run(client));
          if (startPick.gen !== get().projectGen) return false;
          const refreshed = await internals.refreshStructureAndSettings(undefined, undefined, {
            fallbackNodeId: outcome.selectId,
          });
          if (!refreshed || startPick.gen !== get().projectGen) return false;
          const selectId = outcome.selectId;
          const noPickSinceStart = selection.isUserPickCurrent(startPick);
          const fellBackToResult = refreshed.nodeReplaced && get().selectedNodeId === selectId;
          if (noPickSinceStart || fellBackToResult) {
            const resultPick = noPickSinceStart
              ? selection.refreshInPlace({
                  expectedGen: startPick.gen,
                  nodeId: selectId,
                  bumpNode: true,
                }).pick
              : selection.snapshot();
            if (get().canvasView === 'edit' || get().activeChapter !== null) {
              const prevLoaded = get().activeChapter;
              const needed =
                prevLoaded && prevLoaded.node_id === selectId
                  ? Math.max(80, prevLoaded.blocks.length)
                  : 80;
              const ch = await h.runAction((c) => readChapterBlocks(c, selectId, needed));
              if (startPick.gen !== get().projectGen) return false;
              selection.showForPick(resultPick, { chapter: ch });
            }
          }
          await internals.invalidateCompiled(true);
        const cur = get();
        if (cur.editTool.skippedKeys.length > 0) {
          const invalidByNode = new Map<number, ReadonlySet<string> | null>();
          for (const nid of outcome.nodeIds) invalidByNode.set(nid, null);
          const { nextSkipped, prunedCount, prunedNodeIds } = pruneSkippedKeysForNodes(
            cur.editTool.skippedKeys,
            invalidByNode,
          );
          if (prunedCount > 0) {
            const firstPruned = prunedNodeIds[0];
            const chapterTitle = cur.structure
              ? (findNodeDisplayTitle(cur.structure.tree, firstPruned) ??
                findNodeDisplayTitle(cur.structure.tree, selectId))
              : null;
            cur.patchEditTool({
              skippedKeys: nextSkipped,
              skipsResetChapter: chapterTitle,
            });
          }
        }
        if (cur.rightToolPanel !== null || cur.editFindBarOpen) {
          cur.triggerEditToolRescan(null);
        }
        h.pushToast('ok', outcome.toast);
        return true;
      }),
    ));
    return ok === true;
  };

  return {
    setPhysicalSplits: async (
      specs: PhysicalSplitSpec[],
      opts?: { subtitlePattern?: string; expectedStateVersion?: number },
    ): Promise<boolean> => {
      const ok = await h.whileBooksChange(() => h.runAction(
        async (client) => {
          const gen = get().projectGen;
          const vols = await client.setPhysicalSplits(specs, opts);
          if (gen !== get().projectGen) return false;
          const refreshed = await internals.refreshStructureAndSettings(vols[0]?.volume_id ?? 1);
          if (!refreshed) return false;
          await internals.invalidateCompiled(true);
          reportPartition(vols, deps.i18n.tp('toast.booksUpdated', vols.length));
          return true;
        },
        deps.i18n.t('busy.splits'),
        'structural',
      ));
      return ok === true;
    },

    splitVolumeAtNode: async (nodeId: number): Promise<boolean> => {
      const state = get();
      const cur = state.structure;
      if (!cur || !state.capabilities.can_split_volumes) return false;
      const ok = await h.whileBooksChange(() => h.runAction(
        async (client) => {
          const gen = get().projectGen;
          const inVolume = (id: number) => cur.volumes.some((v) => (v.node_ids ?? []).includes(id));
          let leafId = nodeId;
          if (!inVolume(nodeId)) {
            // A container (or a node beyond the tree window): split at its first printed leaf.
            let summary = findNodeSummary(cur.tree, nodeId);
            if (!summary && cur.tree_truncated) {
              const full = await client.inspectStructure(0, cur.total_nodes + 1);
              if (gen !== get().projectGen) return false;
              summary = findNodeSummary(full.tree, nodeId);
            }
            const firstLeaf = summary ? collectLeafIds([summary]).find(inVolume) : undefined;
            if (firstLeaf === undefined) return false;
            leafId = firstLeaf;
          }
          const volIdx = cur.volumes.findIndex((v) => (v.node_ids ?? []).includes(leafId));
          if (volIdx < 0) return false;
          const target = cur.volumes[volIdx];
          const ids = target.node_ids ?? [];
          const at = ids.indexOf(leafId);
          if (at <= 0) return false;
          // The new second half is numbered by position, as is any book whose subtitle is only its
          // old sequence number, so a printed "Book N" always matches the book's place after the split.
          const parts: { v: VolumeEstimate; ids: number[]; numbered: boolean }[] = [];
          cur.volumes.forEach((v, idx) => {
            const bare = !v.subtitle?.trim() ? cur.volumes.length === 1 : isBareBookNumber(v.subtitle);
            if (idx !== volIdx) {
              parts.push({ v, ids: v.node_ids ?? [], numbered: bare });
              return;
            }
            parts.push({ v, ids: ids.slice(0, at), numbered: bare });
            parts.push({ v, ids: ids.slice(at), numbered: true });
          });
          // Renumbering keeps the user's wording ("Volume 2" stays a "Volume"); only a book with no
          // numbered subtitle to follow gets the default "Book N".
          const numberedSubtitle = (v: VolumeEstimate, n: number) =>
            isBareBookNumber(v.subtitle)
              ? v.subtitle!.trim().replace(/\d+$/, String(n))
              : deps.i18n.t('structure.splitBookSubtitle', { n });
          const specs: PhysicalSplitSpec[] = parts.map((p, pos) =>
            volumeSpec(p.v, p.ids, p.numbered ? numberedSubtitle(p.v, pos + 1) : undefined),
          );
          const vols = await client.setPhysicalSplits(specs);
          if (gen !== get().projectGen) return false;
          // Keep the reader on the same book: volumes after the split shift up by one.
          const activeIdx = cur.volumes.findIndex((v) => v.volume_id === get().activeVolumeId);
          const nextVol = activeIdx > volIdx ? activeIdx + 2 : Math.max(activeIdx, 0) + 1;
          const refreshed = await internals.refreshStructureAndSettings(nextVol);
          if (!refreshed) return false;
          await internals.invalidateCompiled(true);
          reportPartition(vols, deps.i18n.tp('toast.booksUpdated', specs.length));
          return true;
        },
        deps.i18n.t('busy.splits'),
        'structural',
      ));
      return ok === true;
    },

    excludeBoilerplate: async () => {
      const state = get();
      const cur = state.structure;
      if (!cur || !state.capabilities.can_split_volumes || cur.boilerplate_candidates.length === 0) {
        return;
      }
      const bp = new Set(cur.boilerplate_candidates.map((b) => b.node_id));
      // Work from each volume's complete node_ids, never the (possibly truncated) tree, so chapters
      // beyond the tree window, manual exclusions and volume titles all survive.
      const activeIdx = cur.volumes.findIndex((v) => v.volume_id === state.activeVolumeId);
      let removed = 0;
      const kept: Array<{ spec: PhysicalSplitSpec; fromIdx: number }> = [];
      cur.volumes.forEach((v, idx) => {
        const ids = v.node_ids ?? [];
        const keep = ids.filter((id) => !bp.has(id));
        removed += ids.length - keep.length;
        if (keep.length > 0) kept.push({ spec: volumeSpec(v, keep), fromIdx: idx });
      });
      if (removed === 0) return;
      if (kept.length === 0) {
        h.pushToast('warn', deps.i18n.t('toast.cannotExcludeAll'));
        return;
      }
      await h.whileBooksChange(() => h.runAction(
        async (client) => {
          const gen = get().projectGen;
          const vols = await client.setPhysicalSplits(kept.map((k) => k.spec));
          if (gen !== get().projectGen) return;
          const keptActive = kept.findIndex((k) => k.fromIdx >= activeIdx);
          const nextVol = (keptActive >= 0 ? keptActive : kept.length - 1) + 1;
          const refreshed = await internals.refreshStructureAndSettings(nextVol);
          if (!refreshed) return;
          await internals.invalidateCompiled(true);
          reportPartition(vols, deps.i18n.tp('toast.excludedBoilerplate', removed));
        },
        deps.i18n.t('busy.splits'),
        'structural',
      ));
    },

    setNodeExcluded: async (nodeId: number, exclude: boolean): Promise<boolean> => {
      const state = get();
      const cur = state.structure;
      if (!cur || !state.capabilities.can_split_volumes) return false;
      if (rt.togglingExclude.has(nodeId)) return false;
      rt.togglingExclude.add(nodeId);
      const found = findNodeSummary(cur.tree, nodeId);
      const nodeTitle =
        (found && nodeDisplayTitle(found)) ||
        deps.i18n.t('structure.sectionFallback', { id: nodeId });
      try {
        const ok = await h.whileBooksChange(() => h.runAction(
          async (client) => {
            const startPick = selection.snapshot();
            const excluded = await client.setNodeExcluded(nodeId, exclude);
            if (startPick.gen !== get().projectGen) return false;
            const refreshed = await internals.refreshStructureAndSettings();
            if (!refreshed) return false;
            // An included chapter shows its preview unless the user picked another one meanwhile.
            await internals.invalidateCompiled(
              true,
              get().activeVolumeId,
              excluded || !selection.isUserPickCurrent(startPick) ? get().selectedNodeId : nodeId,
            );
            h.pushToast(
              excluded ? 'neutral' : 'ok',
              deps.i18n.t(excluded ? 'toast.excludedNode' : 'toast.includedNode', {
                title: nodeTitle,
              }),
            );
            return true;
          },
          deps.i18n.t('busy.splits'),
          'structural',
        ));
        return ok === true;
      } finally {
        rt.togglingExclude.delete(nodeId);
      }
    },

    organizeGroup: async (
      kind: Extract<NodeKind, 'part' | 'volume' | 'book'>,
      title: string,
      memberIds: number[],
    ): Promise<boolean> => {
      const ok = await h.whileBooksChange(() => h.withStructuralLock(() =>
        h.runAction(async (client) => {
          const gen = get().projectGen;
          const createdId = await client.organizeLiteraryGroup(kind, title, memberIds);
          if (gen !== get().projectGen) return false;
          const refreshed = await internals.refreshStructureAndSettings();
          if (!refreshed || gen !== get().projectGen) return false;
          selection.refreshInPlace({
            expectedGen: gen,
            nodeId: createdId,
            extra: { lastGroupedNode: { id: createdId, token: Date.now() } },
          });
          await internals.invalidateCompiled(false);
          h.pushToast('ok', deps.i18n.tp('toast.groupedNodes', memberIds.length, { title }));
          return true;
        }),
      ));
      return ok === true;
    },

    ungroupLiterary: async (containerId: number) => {
      await h.withStructuralLock(() =>
        h.runAction(async (client) => {
          const gen = get().projectGen;
          // Resolve where the selection lands before the container disappears from the tree.
          const before = get().structure;
          const container = before ? findNodeSummary(before.tree, containerId) : null;
          const fallbackId =
            container?.children[0]?.id ??
            (before ? firstLeafIdOf(before.tree, containerId) : null);
          await client.ungroupLiterary(containerId);
          if (gen !== get().projectGen) return;
          const refreshed = await internals.refreshStructureAndSettings(undefined, undefined, {
            fallbackNodeId: fallbackId,
            removedNodeId: containerId,
          });
          if (!refreshed) return;
          await internals.invalidateCompiled(false);
          h.pushToast('ok', deps.i18n.t('toast.ungrouped'));
        }),
      );
    },

    updateNode: async (
      nodeId: number,
      title?: string,
      kind?: NodeKind,
      excluded?: boolean,
    ): Promise<boolean> => {
      // An exclusion change shares setNodeExcluded's re-entry guard and its toast wording.
      const togglesExclusion = excluded !== undefined;
      if (togglesExclusion) {
        if (rt.togglingExclude.has(nodeId)) return false;
        rt.togglingExclude.add(nodeId);
      }
      const ok = await h.whileBooksChange(() => h.withStructuralLock(() =>
        h.runAction(async (client) => {
          const startPick = selection.snapshot();
          const gen = startPick.gen;
          await client.updateNode(nodeId, title, kind, excluded);
          if (gen !== get().projectGen) return false;
          const refreshed = await internals.refreshStructureAndSettings();
          if (!refreshed || gen !== get().projectGen) return false;
          // Text view shows a leaf chapter; re-read it only when that is what was renamed.
          const node = findNodeSummary(refreshed.report.tree, nodeId);
          const isLeaf = Boolean(node && (node.block_count > 0 || node.children.length === 0));
          if (isLeaf && get().selectedNodeId === nodeId) {
            const prevLoaded = get().activeChapter;
            const needed =
              prevLoaded && prevLoaded.node_id === nodeId
                ? Math.max(80, prevLoaded.blocks.length)
                : 80;
            const ch = await h.runAction((c) => readChapterBlocks(c, nodeId, needed));
            if (gen !== get().projectGen) return false;
            selection.refreshInPlace({
              expectedGen: gen,
              chapter: ch,
              onlyIfSelectedNode: nodeId,
            });
          }
          await internals.invalidateCompiled(
            true,
            get().activeVolumeId,
            excluded || !selection.isUserPickCurrent(startPick) ? get().selectedNodeId : nodeId,
          );
          if (togglesExclusion) {
            const nodeTitle =
              (node && nodeDisplayTitle(node)) ||
              deps.i18n.t('structure.sectionFallback', { id: nodeId });
            h.pushToast(
              excluded ? 'neutral' : 'ok',
              deps.i18n.t(excluded ? 'toast.excludedNode' : 'toast.includedNode', {
                title: nodeTitle,
              }),
            );
          } else {
            h.pushToast('ok', deps.i18n.t('toast.updatedNode'));
          }
          return true;
        }),
      )).finally(() => {
        if (togglesExclusion) rt.togglingExclude.delete(nodeId);
      });
      return ok === true;
    },

    mergeNodeWithPrevious: (nodeId: number) =>
      changeChapterBoundary(
        (client) => client.mergeLiteraryWithPrevious(nodeId),
        (res) => ({
          nodeIds: [res.target_node_id, res.merged_node_id],
          selectId: res.target_node_id,
          toast:
            res.removed_volume_id != null
              ? deps.i18n.t('toast.mergedWithPreviousRemovedBook', {
                  volume: res.removed_volume_id,
                })
              : deps.i18n.t('toast.mergedWithPrevious'),
        }),
      ),

    splitChapterAtHeading: (nodeId: number, blockIndex: number) =>
      changeChapterBoundary(
        (client) => client.splitLiteraryAtHeading(nodeId, blockIndex),
        (res) => ({
          nodeIds: [res.original_node_id, res.created_node_id],
          selectId: res.created_node_id,
          toast: res.title.trim()
            ? deps.i18n.t('toast.splitAtHeading', { title: res.title.trim() })
            : deps.i18n.t('toast.splitAtHeadingUntitled'),
        }),
      ),
  };
}
