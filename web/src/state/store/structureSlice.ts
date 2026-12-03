import type { NodeKind, PhysicalSplitSpec, VolumeEstimate } from '@/client/types';
import {
  collectLeafIds,
  findNodeSummary,
  firstLeafIdOf,
  isBareBookNumber,
} from '@/state/structureTree';
import { readChapterBlocks, volumeSpec } from './helpers';
import type { RuntimeHelpers } from './runtimeHelpers';
import type {
  StoreGet,
  StoreInternals,
  StoreSet,
  StudioActions,
  StudioDeps,
  StudioRuntime,
} from './types';

export type StructureSliceActions = Pick<
  StudioActions,
  | 'autoSplitVolumes'
  | 'setPhysicalSplits'
  | 'splitVolumeAtNode'
  | 'excludeBoilerplate'
  | 'toggleNodeExcluded'
  | 'organizeGroup'
  | 'ungroupLiterary'
  | 'updateNode'
>;

export function createStructureSlice(
  set: StoreSet,
  get: StoreGet,
  rt: StudioRuntime,
  deps: StudioDeps,
  h: RuntimeHelpers,
  internals: StoreInternals,
): StructureSliceActions {
  return {
    autoSplitVolumes: async (opts: {
      targetPages: number;
      titlePrefix?: string;
      subtitlePattern?: string;
      respectContainers: boolean;
    }): Promise<boolean> => {
      // One backend call, one undo slot: the literary tree is never regrouped from here.
      const ok = await h.runAction(
        async (client) => {
          const gen = get().projectGen;
          const vols = await client.autoSplitVolumes(opts);
          if (gen !== get().projectGen) return false;
          h.recordUndoScope('auto_split_volumes', []);
          const refreshed = await internals.refreshStructureAndSettings(vols[0]?.volume_id ?? 1);
          if (!refreshed) return false;
          await internals.invalidateCompiled(true, refreshed.volumeId, refreshed.selectedNodeId);
          h.pushToast('ok', deps.i18n.tp('toast.autoSplit', vols.length));
          return true;
        },
        deps.i18n.t('busy.autoSplit'),
        'structural',
      );
      return ok === true;
    },

    setPhysicalSplits: async (specs: PhysicalSplitSpec[]): Promise<boolean> => {
      const ok = await h.runAction(
        async (client) => {
          const gen = get().projectGen;
          const vols = await client.setPhysicalSplits(specs);
          if (gen !== get().projectGen) return false;
          h.recordUndoScope('set_physical_splits', []);
          const refreshed = await internals.refreshStructureAndSettings(vols[0]?.volume_id ?? 1);
          if (!refreshed) return false;
          await internals.invalidateCompiled(true, refreshed.volumeId, refreshed.selectedNodeId);
          h.pushToast('ok', deps.i18n.tp('toast.booksUpdated', vols.length));
          return true;
        },
        deps.i18n.t('busy.splits'),
        'structural',
      );
      return ok === true;
    },

    splitVolumeAtNode: async (nodeId: number): Promise<boolean> => {
      const state = get();
      const cur = state.structure;
      if (!cur || !state.capabilities.can_split_volumes) return false;
      const ok = await h.runAction(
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
          await client.setPhysicalSplits(specs);
          if (gen !== get().projectGen) return false;
          h.recordUndoScope('set_physical_splits', []);
          // Keep the reader on the same book: volumes after the split shift up by one.
          const activeIdx = cur.volumes.findIndex((v) => v.volume_id === get().activeVolumeId);
          const nextVol = activeIdx > volIdx ? activeIdx + 2 : Math.max(activeIdx, 0) + 1;
          const refreshed = await internals.refreshStructureAndSettings(nextVol);
          if (!refreshed) return false;
          await internals.invalidateCompiled(true, refreshed.volumeId, refreshed.selectedNodeId);
          h.pushToast('ok', deps.i18n.tp('toast.booksUpdated', specs.length));
          return true;
        },
        deps.i18n.t('busy.splits'),
        'structural',
      );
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
      await h.runAction(
        async (client) => {
          const gen = get().projectGen;
          await client.setPhysicalSplits(kept.map((k) => k.spec));
          if (gen !== get().projectGen) return;
          h.recordUndoScope('set_physical_splits', []);
          const keptActive = kept.findIndex((k) => k.fromIdx >= activeIdx);
          const nextVol = (keptActive >= 0 ? keptActive : kept.length - 1) + 1;
          const refreshed = await internals.refreshStructureAndSettings(nextVol);
          if (!refreshed) return;
          await internals.invalidateCompiled(true, refreshed.volumeId, refreshed.selectedNodeId);
          h.pushToast('ok', deps.i18n.tp('toast.excludedBoilerplate', removed));
        },
        deps.i18n.t('busy.splits'),
        'structural',
      );
    },

    toggleNodeExcluded: async (nodeId: number): Promise<boolean> => {
      const state = get();
      const cur = state.structure;
      if (!cur || !state.capabilities.can_split_volumes) return false;
      if (rt.togglingExclude.has(nodeId)) return false;
      rt.togglingExclude.add(nodeId);
      const nodeTitle =
        findNodeSummary(cur.tree, nodeId)?.title ??
        deps.i18n.t('structure.sectionFallback', { id: nodeId });
      try {
        const ok = await h.runAction(
          async (client) => {
            const gen = get().projectGen;
            const excluded = await client.toggleNodeExcluded(nodeId);
            if (gen !== get().projectGen) return false;
            h.recordUndoScope('toggle_node_excluded', []);
            const refreshed = await internals.refreshStructureAndSettings(get().activeVolumeId);
            if (!refreshed) return false;
            await internals.invalidateCompiled(
              true,
              refreshed.volumeId,
              excluded ? refreshed.selectedNodeId : nodeId,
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
        );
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
      const ok = await h.withStructuralLock(() =>
        h.runAction(async (client) => {
          const gen = get().projectGen;
          const createdId = await client.organizeLiteraryGroup(kind, title, memberIds);
          if (gen !== get().projectGen) return false;
          h.recordUndoScope('group_literary', [createdId]);
          const refreshed = await internals.refreshStructureAndSettings();
          if (!refreshed || gen !== get().projectGen) return false;
          set({
            selectedNodeId: createdId,
            lastGroupedNode: { id: createdId, token: Date.now() },
          });
          await internals.invalidateCompiled(false);
          h.pushToast('ok', deps.i18n.tp('toast.groupedNodes', memberIds.length, { title }));
          return true;
        }),
      );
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
          h.recordUndoScope('ungroup_literary', [containerId]);
          if (get().selectedNodeId === containerId) {
            set({ selectedNodeId: fallbackId });
          }
          const refreshed = await internals.refreshStructureAndSettings();
          if (!refreshed) return;
          await internals.invalidateCompiled(false);
          h.pushToast('ok', deps.i18n.t('toast.ungrouped'));
        }),
      );
    },

    updateNode: async (nodeId: number, title?: string, kind?: NodeKind): Promise<boolean> => {
      const ok = await h.withStructuralLock(() =>
        h.runAction(async (client) => {
          const gen = get().projectGen;
          await client.updateNode(nodeId, title, kind);
          if (gen !== get().projectGen) return false;
          h.recordUndoScope('update_node', []);
          set((s) => ({ renamedNodeCount: s.renamedNodeCount + 1 }));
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
            const ch = await readChapterBlocks(client, nodeId, needed);
            if (gen !== get().projectGen) return false;
            if (get().selectedNodeId === nodeId) set({ activeChapter: ch });
          }
          await internals.invalidateCompiled(true, refreshed.volumeId, nodeId);
          h.pushToast('ok', deps.i18n.t('toast.updatedNode'));
          return true;
        }),
      );
      return ok === true;
    },
  };
}
