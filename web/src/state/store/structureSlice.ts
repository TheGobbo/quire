import { formatBookChanges, formatStructuredWarning } from '@/client/humanizeError';
import {
  BeforeCommandError,
  QuireError,
  type BlockRepairResult,
  type NodeKind,
  type PhysicalSplitSpec,
  type QuireClient,
  type SplitLiteraryResult,
  type SplitPoint,
  type StructureReport,
  type StructuredWarning,
  type VolumeEstimate,
} from '@/client/types';
import { pruneSkippedKeysForNodes } from '@/features/editReview/editReviewModel';
import { currentBookSpecs, splitImpact } from '@/features/splits/splitsModel';
import {
  bulkBoilerplateIds,
  chapterLocation,
  collectLeafIds,
  findNodeDisplayTitle,
  findNodeSummary,
  nodeDisplayTitle,
} from '@/state/structureTree';
import { containsBlock } from './chapterWindow';
import { proofingToolOf } from './helpers';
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
  | 'checkSplitSource'
  | 'setPhysicalSplits'
  | 'splitVolumeAtNode'
  | 'excludeBoilerplate'
  | 'setNodeExcluded'
  | 'organizeGroup'
  | 'ungroupLiterary'
  | 'updateNode'
  | 'mergeNodeWithPrevious'
  | 'splitParagraph'
  | 'joinParagraph'
  | 'moveFigure'
  | 'splitChaptersAt'
>;

export function createStructureSlice(
  set: SliceSet,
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
      h.pushToast('warn', formatBookChanges(impact, deps.i18n));
    } else {
      h.pushToast('ok', message);
    }
  };

  // A fresh dry run can still describe a partition built from an older tree.
  // Both the tree and its preview must match the book when the engine applies it.
  const writePartition = (
    client: QuireClient,
    specs: PhysicalSplitSpec[],
    treeVersion: number,
    opts?: Parameters<QuireClient['setPhysicalSplits']>[1],
  ) => h.writeBook(client, () => {
    if ((opts?.expectedStateVersion !== undefined && opts.expectedStateVersion !== treeVersion) ||
        (get().structure?.state_version ?? 0) > treeVersion) {
      throw new QuireError('Book changed while previewing splits', 'stale_preview');
    }
    return client.setPhysicalSplits(specs, { ...opts, expectedStateVersion: treeVersion });
  });

  // The ribbon edits the partition shown in the sidebar, without a preview.
  // A newer layout is fine. A different set of printed chapters or titles
  // would turn this shortcut into an overwrite of someone else's changes.
  const readPartition = async (
    client: QuireClient, shown: StructureReport, gen: number, target: number | 'boilerplate',
  ) => {
    if (h.hasPendingPatches()) await h.waitForPendingPatches();
    if (rt.disposed || get().projectGen !== gen) return null;
    const container = target !== 'boilerplate' && !shown.volumes.some((v) => v.node_ids?.includes(target));
    const live = await client.inspectStructure(0, container ? shown.total_nodes + 1 : 0);
    if (rt.disposed || get().projectGen !== gen) return null;
    if (live.state_version !== shown.state_version) {
      const sameBooks = JSON.stringify(currentBookSpecs(shown.volumes)) === JSON.stringify(currentBookSpecs(live.volumes));
      const sameTarget = target === 'boilerplate'
        ? JSON.stringify(shown.boilerplate_candidates) === JSON.stringify(live.boilerplate_candidates)
        : !container || chapterLocation(shown, target).leafId === chapterLocation(live, target).leafId;
      if (!sameBooks || !sameTarget) {
        await h.reconcileUnconfirmedWrite(client, gen, shown.state_version);
        throw new QuireError('Chapter list changed', 'stale_preview');
      }
    }
    return live;
  };

  /**
   * Moves blocks within or between chapters, then selects the resulting chapter
   * (unless the user picked another chapter meanwhile) and re-reads its text. Text drafts are
   * keyed by block index, so a boundary change refuses to run while any draft is open rather than
   * leave drafts pointing at moved blocks.
   */
  const changeBlockPositions = async <R>(
    sourceIds: readonly number[],
    run: (client: QuireClient) => Promise<R>,
    describe: (res: R) => {
      nodeIds: number[];
      selectId: number;
      repair?: BlockRepairResult;
      toast: string;
    },
  ): Promise<boolean> => {
    const state = get();
    if (!state.structure || !state.capabilities.can_typeset || state.textRewrite !== null) return false;
    if (Object.keys(state.textDrafts).length > 0) {
      h.pushToast('warn', deps.i18n.t('structure.saveDraftsFirst'));
      return false;
    }
    const startPick = selection.snapshot();
    const editingSource = startPick.nodeId !== null &&
      sourceIds.includes(chapterLocation(state.structure, startPick.nodeId).leafId);
    const ok = await h.whileBooksChange(() =>
      h.textWrites.rewrite('all', () => h.withStructuralLock(() =>
        h.runAction(async (client) => {
          await h.waitForPendingPatches();
          if (startPick.gen !== get().projectGen) return false;
          const outcome = describe(await h.writeBook(client, () => run(client)));
          if (startPick.gen !== get().projectGen) return false;
          const refreshed = await internals.refreshStructureAndSettings(undefined, undefined, {
            selectResult: editingSource ? { started: startPick, nodeId: outcome.selectId } : undefined,
            changedChapters: outcome.nodeIds,
            fallbackNodeId: outcome.selectId,
          });
          if (!refreshed || startPick.gen !== get().projectGen) return false;
          await internals.invalidateCompiled(true);
          if (startPick.gen !== get().projectGen || rt.disposed) return false;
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
                  findNodeDisplayTitle(cur.structure.tree, outcome.selectId))
                : null;
              cur.patchEditTool({
                skippedKeys: nextSkipped,
                skipsResetChapter: chapterTitle,
              });
            }
          }
          // Split candidates are keyed by block index, which the change moved in these chapters.
          const moved = new Set(outcome.nodeIds);
          const keptChecks = cur.splitTool.excludedKeys.filter(
            (key) => !moved.has(Number(key.slice(0, key.indexOf(':')))),
          );
          if (keptChecks.length !== cur.splitTool.excludedKeys.length) {
            set((s) => ({ splitTool: { ...s.splitTool, excludedKeys: keptChecks, activeCandidateKey: null } }));
          }
          // So are the Text view's selected blocks.
          if (cur.textSelection && moved.has(cur.textSelection.nodeId)) set({ textSelection: null });
          if (cur.activeModal?.kind === 'proofing' || cur.editTool.findQuery) {
            cur.triggerEditToolRescan(null);
          }
          const repair = outcome.repair;
          const version = repair?.state_version;
          const current = version !== undefined && version === cur.structure?.state_version;
          if (repair && current && selection.isUserPickCurrent(startPick) &&
              cur.activeChapter?.node_id === outcome.selectId && cur.canvasView === 'edit') {
            if (containsBlock(cur.activeChapter, repair.block_index)) {
              set({ focusedBlock: {
                nodeId: outcome.selectId, blockIndex: repair.block_index, scrolled: false, token: ++rt.textScrollToken,
              } });
            } else {
              await cur.jumpToBlock(outcome.selectId, repair.block_index);
              if (startPick.gen !== get().projectGen || rt.disposed) return false;
            }
          }
          h.pushToast('ok', outcome.toast, current && refreshed.undo_depth > 0 ? {
            label: deps.i18n.t('topbar.undo'),
            onClick: () => {
              if (startPick.gen === get().projectGen) void get().undo(version);
            },
          } : undefined);
          return true;
        }),
      )),
    );
    return ok === true;
  };

  const repairBlock = (
    nodeId: number,
    version: number,
    run: (client: QuireClient, expected: number) => Promise<BlockRepairResult>,
    toast: string,
  ) => {
    if (get().structuralBusy || rt.bookChanges) return Promise.resolve(false);
    const gen = get().projectGen;
    return changeBlockPositions([nodeId], async (client) => {
      // A layout edit can advance history without reloading Text. Only the core
      // can confirm that no intervening edit could have moved a block or caret.
      const { structure, volumeSettings } = get();
      const report = (volumeSettings?.state_version ?? 0) > (structure?.state_version ?? 0)
        ? await client.inspectStructure(0, 0).catch((error) => { throw new BeforeCommandError(error); })
        : structure;
      if (!report || gen !== get().projectGen || rt.disposed) throw new BeforeCommandError('Project changed');
      if (report.review_version > version) {
        await h.reconcileUnconfirmedWrite(client, gen, version, nodeId);
        throw new QuireError('Chapter changed', 'stale_preview');
      }
      return run(client, Math.max(version, report.state_version));
    }, (repair) => ({ nodeIds: [nodeId], selectId: nodeId, toast, repair }));
  };

  const splitToast = (res: SplitLiteraryResult): string => {
    const titleOf = (nodeId: number | undefined) =>
      res.chapters.find((chapter) => chapter.node_id === nodeId)?.title.trim() ?? '';
    if (res.nodes_created === 0) {
      const title = res.nodes_retitled === 1 ? titleOf(res.retitled_node_ids[0]) : '';
      return title
        ? deps.i18n.t('toast.splitRenamedChapter', { title })
        : deps.i18n.tp('toast.splitRenamedChapters', res.nodes_retitled);
    }
    if (res.nodes_created > 1) return deps.i18n.tp('toast.splitNewChapters', res.nodes_created);
    const title = titleOf(res.created_node_ids[0]);
    return title
      ? deps.i18n.t('toast.splitAtHeading', { title })
      : deps.i18n.t('toast.splitAtHeadingUntitled');
  };

  return {
    checkSplitSource: async (sourceVersion) => {
      const { client, projectGen, structure } = get();
      if (!client || !structure || structure.state_version > sourceVersion) return;
      await h.reconcileUnconfirmedWrite(client, projectGen, sourceVersion, undefined, 'split');
    },

    setPhysicalSplits: async (
      specs: PhysicalSplitSpec[],
      opts?: Parameters<QuireClient['setPhysicalSplits']>[1],
      sourceVersion?: number,
    ): Promise<boolean> => {
      const ok = await h.whileBooksChange(() => h.runAction(
        async (client) => {
          const { projectGen: gen, structure } = get();
          if (!structure?.capabilities.can_split_volumes) return false;
          const vols = await writePartition(client, specs, sourceVersion ?? structure.state_version, opts);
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
      const shown = state.structure;
      if (!shown || !state.capabilities.can_split_volumes) return false;
      const ok = await h.whileBooksChange(() => h.runAction(
        async (client) => {
          const gen = state.projectGen;
          const cur = await readPartition(client, shown, gen, nodeId);
          if (!cur) return false;
          const { leafId } = chapterLocation(cur, nodeId);
          const volIdx = cur.volumes.findIndex((v) => (v.node_ids ?? []).includes(leafId));
          if (volIdx < 0) return false;
          const target = cur.volumes[volIdx];
          const ids = target.node_ids ?? [];
          const at = ids.indexOf(leafId);
          if (at <= 0) return false;
          const { specs, subtitlePattern } = currentBookSpecs(
            cur.volumes,
            deps.i18n.t('structure.subtitlePatternDefault'),
          );
          specs[volIdx].node_ids = ids.slice(0, at);
          specs.splice(volIdx + 1, 0, { ...specs[volIdx], subtitle: undefined, node_ids: ids.slice(at) });
          const vols = await writePartition(client, specs, cur.state_version, { subtitlePattern });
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
      const bp = bulkBoilerplateIds(cur?.boilerplate_candidates ?? []);
      if (!cur || !state.capabilities.can_split_volumes || bp.size === 0) return;
      // Work from each volume's complete node_ids, never the (possibly truncated) tree, so chapters
      // beyond the tree window, manual exclusions and volume titles all survive.
      let removed = 0;
      const { specs, subtitlePattern } = currentBookSpecs(cur.volumes);
      for (const spec of specs) {
        const ids = spec.node_ids;
        spec.node_ids = ids.filter((id) => !bp.has(id));
        removed += ids.length - spec.node_ids.length;
      }
      if (removed === 0) return;
      // Omitting an emptied book from the split request would discard
      // that book's own pages and print settings without asking.
      if (specs.some((s) => s.node_ids.length === 0)) {
        h.pushToast('warn', deps.i18n.t('errors.wouldEmptyBook', { dialog: deps.i18n.t('structure.explicitTitle') }));
        return;
      }
      await h.whileBooksChange(() => h.runAction(
        async (client) => {
          const gen = state.projectGen;
          const live = await readPartition(client, cur, gen, 'boilerplate');
          if (!live) return;
          const vols = await writePartition(client, specs, live.state_version, { subtitlePattern });
          if (gen !== get().projectGen) return;
          const refreshed = await internals.refreshStructureAndSettings();
          if (!refreshed) return;
          await internals.invalidateCompiled(true);
          reportPartition(vols, deps.i18n.tp('toast.excludedBoilerplate', removed));
        },
        deps.i18n.t('busy.splits'),
        'structural',
      ));
    },

    setNodeExcluded: async (target, exclude, sourceVersion): Promise<boolean> => {
      const { structure, capabilities, projectGen } = get();
      if (!structure || !capabilities.can_split_volumes) return false;
      const ids = typeof target === 'number' ? [target] : [...new Set(target)];
      if (!ids.length || ids.some((id) => rt.togglingExclude.has(id))) return false;
      for (const id of ids) rt.togglingExclude.add(id);
      try {
        const ok = await h.whileBooksChange(() => h.runAction(
          async (client) => {
            if (rt.disposed || get().projectGen !== projectGen) return false;
            const updated = typeof target === 'number'
              ? Number(await h.writeBook(client, () => client.setNodeExcluded(target, exclude)) === exclude)
              : await h.writeBook(client, () => client.setNodesExcluded(ids, exclude, sourceVersion ?? structure.state_version));
            if (rt.disposed || get().projectGen !== projectGen || !updated) return false;
            if (!await internals.refreshStructureAndSettings() || get().projectGen !== projectGen) return false;
            await internals.invalidateCompiled(true);
            if (rt.disposed || get().projectGen !== projectGen) return false;
            if (typeof target === 'number') {
              const found = findNodeSummary(structure.tree, target);
              const title = (found && nodeDisplayTitle(found)) ||
                deps.i18n.t('structure.sectionFallback', { id: target });
              h.pushToast(exclude ? 'neutral' : 'ok',
                deps.i18n.t(exclude ? 'toast.excludedNode' : 'toast.includedNode', { title }));
            } else {
              h.pushToast(exclude ? 'neutral' : 'ok',
                deps.i18n.tp(exclude ? 'toast.excludedNodes' : 'toast.includedNodes', updated));
            }
            return true;
          },
          deps.i18n.t('busy.splits'),
          'structural',
        ));
        return ok === true;
      } finally {
        for (const id of ids) rt.togglingExclude.delete(id);
      }
    },

    organizeGroup: async (
      kind: Extract<NodeKind, 'part' | 'volume' | 'book'>,
      title: string,
      memberIds: number[],
    ): Promise<boolean> => {
      const started = selection.snapshot();
      const ok = await h.whileBooksChange(() => h.withStructuralLock(() =>
        h.runAction(async (client) => {
          const createdId = await h.writeBook(client, () =>
            client.organizeLiteraryGroup(kind, title, memberIds),
          );
          if (started.gen !== get().projectGen) return false;
          const refreshed = await internals.refreshStructureAndSettings(undefined, undefined, {
            selectResult: { started, nodeId: createdId },
          });
          if (!refreshed || started.gen !== get().projectGen) return false;
          set({ lastGroupedNode: { id: createdId, token: Date.now() } });
          await internals.invalidateCompiled(true);
          h.pushToast('ok', deps.i18n.tp('toast.groupedNodes', memberIds.length, { title }));
          return true;
        }),
      ));
      return ok === true;
    },

    ungroupLiterary: async (containerId: number) => {
      const ok = await h.whileBooksChange(() => h.withStructuralLock(() =>
        h.runAction(async (client) => {
          const gen = get().projectGen;
          // Resolve where the selection lands before the container disappears from the tree.
          const { summary, leafId } = chapterLocation(get().structure, containerId);
          const fallbackId = summary?.children.find((child) =>
            collectLeafIds([child]).includes(leafId),
          )?.id;
          let warnings: StructuredWarning[] = [];
          await h.writeBook(client, () =>
            client.ungroupLiterary(containerId, (ws) => {
              warnings = ws;
            }),
          );
          if (gen !== get().projectGen) return false;
          const refreshed = await internals.refreshStructureAndSettings(undefined, undefined, {
            fallbackNodeId: fallbackId,
            removedNodeId: containerId,
          });
          if (!refreshed) return false;
          await internals.invalidateCompiled(true);
          h.pushToast('ok', deps.i18n.t('toast.ungrouped'));
          for (const w of warnings) {
            h.pushToast('warn', formatStructuredWarning(w, deps.i18n));
          }
          return true;
        }),
      ));
      return ok === true;
    },

    updateNode: async (
      nodeId: number,
      title?: string,
      kind?: NodeKind,
      excluded?: boolean,
      onInvalid?: Parameters<StudioActions['updateNode']>[4],
    ): Promise<boolean> => {
      // An exclusion change shares setNodeExcluded's re-entry guard and its toast wording.
      const togglesExclusion = excluded !== undefined;
      if (togglesExclusion) {
        if (rt.togglingExclude.has(nodeId)) return false;
        rt.togglingExclude.add(nodeId);
      }
      const ok = await h.whileBooksChange(() => h.withStructuralLock(() =>
        h.runAction(async (client) => {
          const gen = get().projectGen;
          try {
            await h.writeBook(client, () => client.updateNode(nodeId, title, kind, excluded));
          } catch (error) {
            if (onInvalid && gen === get().projectGen && error instanceof QuireError &&
                !(error instanceof BeforeCommandError) && error.code === 'invalid_input') {
              h.reportFieldRefusal(error, onInvalid);
              return false;
            }
            throw error;
          }
          if (gen !== get().projectGen) return false;
          const refreshed = await internals.refreshStructureAndSettings(undefined, undefined, {
            changedChapters: [nodeId],
          });
          if (!refreshed || gen !== get().projectGen) return false;
          await internals.invalidateCompiled(true);
          if (togglesExclusion) {
            const node = findNodeSummary(refreshed.tree, nodeId);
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
      changeBlockPositions(
        [nodeId],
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

    splitParagraph: (nodeId, blockIndex, charOffset, version) =>
      repairBlock(nodeId, version, (client, expected) =>
        client.splitParagraph(nodeId, blockIndex, charOffset, expected), deps.i18n.t('toast.paragraphSplit')),

    joinParagraph: (nodeId, blockIndex, version) =>
      repairBlock(nodeId, version, (client, expected) =>
        client.joinParagraph(nodeId, blockIndex, expected), deps.i18n.t('toast.paragraphJoined')),

    moveFigure: (nodeId, blockIndex, direction, version) =>
      repairBlock(nodeId, version, (client, expected) =>
        client.moveFigure(nodeId, blockIndex, direction, expected), deps.i18n.t('toast.figureMoved')),

    splitChaptersAt: async (points: SplitPoint[], expectedStateVersion?: number) => {
      const version = expectedStateVersion ??
        (points.length > 1 ? get().structure?.state_version : undefined);
      const ok = await changeBlockPositions(
        [...new Set(points.map((p) => p.node_id))],
        (client) => client.splitAt(points, version),
        (res) => {
          // One point selects the chapter its block now opens; many keep the reader at the first.
          const opened = res.chapters[res.chapters.length - 1];
          return {
            nodeIds: res.chapters.map((chapter) => chapter.node_id),
            selectId: points.length === 1 && opened ? opened.node_id : res.first_affected_node_id,
            toast: splitToast(res),
          };
        },
      );
      // A refused split can mean the book moved on since the scan: read the candidates again.
      if (!ok && proofingToolOf(get()) === 'chapters') void get().scanChapterBreaks({ force: true });
      return ok;
    },
  };
}
