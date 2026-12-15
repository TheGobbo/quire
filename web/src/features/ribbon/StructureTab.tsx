import { BookMarked, EyeOff, FolderPlus, FolderMinus, Merge, Pencil, Split } from '@/ui/icons';
import { memo, useCallback, useMemo, useRef, useState } from 'react';
import type { NodeKind, NodeSummary, StructureReport } from '@/client/types';
import {
  collectSiblingGroups,
  findNodeSummary,
  findParentId,
  nodeDisplayTitle,
} from '@/state/structureTree';
import { FullTreeDialog } from '@/features/FullTreeDialog';
import { useDirtyForm, useDirtyGuard } from '@/features/useDirtyGuard';
import { useI18n } from '@/i18n';
import { useStudioShallow } from '@/state/studioStore';
import {
  QBadge,
  QBadgedIcon,
  QButton,
  QCheckbox,
  QDialog,
  QInput,
  QSelect,
  QToolbar,
  QToolbarGroup,
  QToolbarSeparator,
  QWindowedList,
  useMediaQuery,
} from '@/ui';
import styles from '@/components/studio.module.css';
import { ribbonCmdProps } from './ribbonLabels';

/**
 * One run at a time for a ribbon or dialog command: a rapid double click must not nest twice,
 * toggle twice or run twice. `pending` disables the control while the command is in flight.
 */
function useInFlight() {
  const runningRef = useRef(false);
  const [pending, setPending] = useState(false);
  const run = async (command: () => Promise<unknown>) => {
    if (runningRef.current) return;
    runningRef.current = true;
    setPending(true);
    try {
      await command();
    } finally {
      runningRef.current = false;
      setPending(false);
    }
  };
  return [pending, run] as const;
}

export type GroupKind = 'part' | 'volume' | 'book';

interface GroupForm {
  kind: GroupKind;
  title: string;
  parentId: number | null;
  selectedIds: number[];
}

function groupFormDiffers(values: GroupForm, initial: GroupForm): boolean {
  return (
    values.title.trim() !== initial.title.trim() ||
    values.kind !== initial.kind ||
    values.parentId !== initial.parentId ||
    values.selectedIds.length !== initial.selectedIds.length ||
    initial.selectedIds.some((id) => !values.selectedIds.includes(id))
  );
}

interface RenameForm {
  title: string;
  kind: NodeKind;
  included: boolean;
  /** A container has no print inclusion of its own, so `included` does not count for it. */
  container: boolean;
}

const EMPTY_RENAME_FORM: RenameForm = {
  title: '',
  kind: 'chapter',
  included: true,
  container: false,
};

function renameFormDiffers(values: RenameForm, initial: RenameForm): boolean {
  return (
    values.title.trim() !== initial.title.trim() ||
    values.kind !== initial.kind ||
    (!values.container && values.included !== initial.included)
  );
}

/** Uniform member slots include a 2px gap. The narrow layout puts metadata below the title. */
const GROUP_ROW_HEIGHT = 30;
const COARSE_GROUP_ROW_HEIGHT = 42;
const STACKED_GROUP_ROW_HEIGHT = 50;

export interface StructureDialogActions {
  openGroup: () => void;
  openRename: () => void;
}

export interface StructureDialogsProps {
  groupOpen: boolean;
  renameOpen: boolean;
  onGroupOpenChange: (open: boolean) => void;
  onRenameOpenChange: (open: boolean) => void;
  lastGroupKind: GroupKind;
  onCommitGroupKind: (kind: GroupKind) => void;
}

/**
 * Mounted by `Ribbon` only while the Group or Rename dialog is open, so chapter clicks never
 * subscribe `Ribbon` to `selectedNodeId` or walk the literary tree while dialogs are closed.
 */
export function StructureDialogs({
  groupOpen,
  renameOpen,
  onGroupOpenChange,
  onRenameOpenChange,
  lastGroupKind,
  onCommitGroupKind,
}: StructureDialogsProps) {
  const { t } = useI18n();
  return (
    <>
      {groupOpen && (
        <FullTreeDialog
          title={t('structure.groupSelected')}
          testId="group-nodes"
          onClose={() => onGroupOpenChange(false)}
        >
          {(structure) => (
            <GroupNodesDialog
              structure={structure}
              initialKind={lastGroupKind}
              onCommitKind={onCommitGroupKind}
              onOpenChange={onGroupOpenChange}
            />
          )}
        </FullTreeDialog>
      )}
      {renameOpen && <RenameNodeDialog onOpenChange={onRenameOpenChange} />}
    </>
  );
}

function GroupNodesDialog({
  structure,
  initialKind,
  onCommitKind,
  onOpenChange,
}: {
  structure: StructureReport;
  initialKind: GroupKind;
  onCommitKind: (kind: GroupKind) => void;
  onOpenChange: (open: boolean) => void;
}) {
  const { t } = useI18n();
  const coarsePointer = useMediaQuery('(pointer: coarse)');
  const stacked = useMediaQuery('(max-width: 480px)');
  const rowHeight = stacked ? STACKED_GROUP_ROW_HEIGHT : coarsePointer ? COARSE_GROUP_ROW_HEIGHT : GROUP_ROW_HEIGHT;
  const { selectedNodeId, organizeGroup } = useStudioShallow((s) => ({
    selectedNodeId: s.selectedNodeId,
    organizeGroup: s.organizeGroup,
  }));

  const [initialForm] = useState<GroupForm>(() => ({
    kind: initialKind,
    title: t('structure.groupTitleDefault'),
    parentId: findParentId(structure.tree, selectedNodeId),
    selectedIds: selectedNodeId !== null ? [selectedNodeId] : [],
  }));
  const group = useDirtyForm(initialForm, groupFormDiffers);
  const {
    kind: groupKind,
    title: groupTitle,
    parentId: groupParentId,
    selectedIds: groupSelectedIds,
  } = group.values;
  const updateGroup = group.update;
  const [groupPending, runGroup] = useInFlight();

  const siblingGroups = useMemo(
    () => collectSiblingGroups(structure.tree, t('structure.topLevel')),
    [structure, t],
  );
  const activeSiblingGroup = useMemo(
    () => siblingGroups.find((g) => g.parentId === groupParentId) ?? siblingGroups[0] ?? null,
    [siblingGroups, groupParentId],
  );
  const groupSelectionInfo = useMemo(() => {
    const children = activeSiblingGroup?.children ?? [];
    const selSet = new Set(groupSelectedIds);
    const positions: number[] = [];
    children.forEach((child, idx) => {
      if (selSet.has(child.id)) positions.push(idx);
    });
    const minPos = positions.length > 0 ? positions[0] : -1;
    const maxPos = positions.length > 0 ? positions[positions.length - 1] : -1;
    const isContiguous = positions.length > 0 && maxPos - minPos + 1 === positions.length;
    const orderedIds = positions.map((p) => children[p].id);
    const rangeIds =
      minPos >= 0 && maxPos >= minPos
        ? children.slice(minPos, maxPos + 1).map((c) => c.id)
        : [];
    return { positions, minPos, maxPos, isContiguous, orderedIds, rangeIds };
  }, [activeSiblingGroup, groupSelectedIds]);

  const groupSelectedSet = useMemo(() => new Set(groupSelectedIds), [groupSelectedIds]);
  // Opening the dialog keeps the kind last used, so a discard restores the kind it opened on.
  const groupGuard = useDirtyGuard(group.dirty, () => group.reset(group.initial), group.isDirty);
  const groupFirstSelectedIndex = Math.max(0, groupSelectionInfo.minPos);
  const toggleGroupMember = useCallback(
    (id: number, checked: boolean) =>
      updateGroup((prev) => ({
        ...prev,
        selectedIds: checked
          ? prev.selectedIds.includes(id)
            ? prev.selectedIds
            : [...prev.selectedIds, id]
          : prev.selectedIds.filter((x) => x !== id),
      })),
    [updateGroup],
  );

  const submitGroup = () =>
    runGroup(async () => {
      if (!groupSelectionInfo.isContiguous || !groupTitle.trim()) return;
      const ok = await organizeGroup(groupKind, groupTitle.trim(), groupSelectionInfo.orderedIds);
      if (ok) {
        onCommitKind(groupKind);
        onOpenChange(false);
      }
    });

  return (
    <QDialog
      open
      onOpenChange={onOpenChange}
      title={t('structure.groupSelected')}
      testId="group-nodes-dialog"
      dirtyGuard={groupGuard}
      footer={({ requestClose }) => (
        <>
          <QButton variant="secondary" dialogDismiss onClick={requestClose}>
            {t('common.cancel')}
          </QButton>
          <QButton
            variant="primary"
            disabled={!groupTitle.trim() || !groupSelectionInfo.isContiguous}
            busy={groupPending}
            testId="confirm-group-nodes"
            onClick={submitGroup}
          >
            {t('common.apply')}
          </QButton>
        </>
      )}
    >
      <div className={styles.formGrid}>
        <QSelect<GroupKind>
          label={t('structure.nodeKind')}
          value={groupKind}
          testId="group-kind-select"
          onChange={(kind) => updateGroup((prev) => ({ ...prev, kind }))}
          options={[
            { value: 'volume', label: t('structure.kind.volume') },
            { value: 'part', label: t('structure.kind.part') },
            { value: 'book', label: t('structure.kind.book') },
          ]}
        />
        <QInput
          label={t('structure.nodeTitle')}
          value={groupTitle}
          testId="group-title-input"
          onChange={(title) => updateGroup((prev) => ({ ...prev, title }))}
          onEnter={() => void submitGroup()}
        />
      </div>

      {siblingGroups.length > 1 && (
        <QSelect
          label={t('structure.groupParent')}
          value={groupParentId === null ? 'root' : String(groupParentId)}
          userText
          testId="select-group-parent"
          options={siblingGroups.map((g) => ({
            value: g.parentId === null ? 'root' : String(g.parentId),
            label: `${g.label} (${g.children.length})`,
          }))}
          onChange={(val) =>
            updateGroup((prev) => ({
              ...prev,
              parentId: val === 'root' ? null : Number(val),
              selectedIds: [],
            }))
          }
        />
      )}

      <div className={styles.nodePicker} data-stacked={stacked ? '' : undefined}>
        <div className={styles.nodePickerHead}>
          <span className={styles.optLabel}>{t('structure.groupMembers')}</span>
          <QBadge tone={groupSelectionInfo.isContiguous ? 'accent' : 'neutral'}>
            {t('structure.groupSelectedCount', { count: groupSelectionInfo.orderedIds.length })}
          </QBadge>
        </div>

        {groupSelectionInfo.positions.length > 1 && !groupSelectionInfo.isContiguous && (
          <div className={styles.nodePickerAlert} role="alert" data-testid="group-gap-warning">
            <span>{t('structure.groupContiguous')}</span>
            <QButton
              variant="secondary"
              size="xs"
              testId="btn-fill-group-range"
              onClick={() =>
                updateGroup((prev) => ({ ...prev, selectedIds: groupSelectionInfo.rangeIds }))
              }
            >
              {t('structure.groupFillRange')}
            </QButton>
          </div>
        )}

        <QWindowedList
          key={activeSiblingGroup?.parentId ?? 'root'}
          items={activeSiblingGroup?.children ?? []}
          rowHeight={rowHeight}
          initialIndex={groupFirstSelectedIndex}
          className={styles.nodePickerList}
          testId="group-node-picker"
          itemKey={(child) => child.id}
          renderItem={(child) => (
            <GroupMemberRow
              node={child}
              checked={groupSelectedSet.has(child.id)}
              onToggle={toggleGroupMember}
            />
          )}
        />
      </div>
    </QDialog>
  );
}

function RenameNodeDialog({ onOpenChange }: { onOpenChange: (open: boolean) => void }) {
  const { t } = useI18n();
  const { structure, selectedNodeId, updateNode, setNodeExcluded } = useStudioShallow((s) => ({
    structure: s.structure,
    selectedNodeId: s.selectedNodeId,
    updateNode: s.updateNode,
    setNodeExcluded: s.setNodeExcluded,
  }));

  const selectedNode = useMemo(
    () => (structure ? findNodeSummary(structure.tree, selectedNodeId) : null),
    [structure, selectedNodeId],
  );
  const isSelectedContainer = Boolean(selectedNode && selectedNode.children.length > 0);

  const [initialState] = useState<{ form: RenameForm; placeholder: string | undefined }>(() => {
    if (!selectedNode) {
      return { form: EMPTY_RENAME_FORM, placeholder: undefined };
    }
    const assigned = new Set<number>();
    for (const v of structure?.volumes ?? []) {
      for (const nid of v.node_ids ?? []) assigned.add(nid);
    }
    return {
      form: {
        title: selectedNode.title,
        kind: selectedNode.kind,
        included: assigned.size === 0 || assigned.has(selectedNode.id),
        container: selectedNode.children.length > 0,
      },
      placeholder: selectedNode.display_title ?? undefined,
    };
  });

  const rename = useDirtyForm(initialState.form, renameFormDiffers);
  const { title: renameTitle, kind: renameKind, included: renameIncluded } = rename.values;
  const [renamePending, runRename] = useInFlight();
  const renameGuard = useDirtyGuard(rename.dirty, undefined, rename.isDirty);

  const renameTitleInvalid = rename.initial.title.trim() !== '' && !renameTitle.trim();
  const renameHasChanges =
    renameTitle.trim() !== rename.initial.title.trim() ||
    renameKind !== rename.initial.kind ||
    (!rename.initial.container && renameIncluded !== rename.initial.included);

  const submitRename = () =>
    runRename(async () => {
      const title = renameTitle.trim();
      const was = rename.initial;
      if (selectedNodeId === null || !renameHasChanges || (was.title.trim() !== '' && !title)) {
        return;
      }
      const titleChanged = title !== was.title.trim();
      const kindChanged = renameKind !== was.kind;
      const exclusionChanged = !was.container && renameIncluded !== was.included;
      // One call per submit, so the edit is one undo step and applies whole or not at all.
      const ok =
        titleChanged || kindChanged
          ? await updateNode(
              selectedNodeId,
              titleChanged ? title : undefined,
              kindChanged ? renameKind : undefined,
              exclusionChanged ? !renameIncluded : undefined,
            )
          : await setNodeExcluded(selectedNodeId, !renameIncluded);
      if (ok) onOpenChange(false);
    });

  return (
    <QDialog
      open
      onOpenChange={onOpenChange}
      title={t('structure.renameTitle')}
      testId="rename-node-dialog"
      dirtyGuard={renameGuard}
      footer={({ requestClose }) => (
        <>
          <QButton variant="secondary" dialogDismiss onClick={requestClose}>
            {t('common.cancel')}
          </QButton>
          <QButton
            variant="primary"
            disabled={renameTitleInvalid || !renameHasChanges}
            busy={renamePending}
            testId="confirm-rename-node"
            onClick={submitRename}
          >
            {t('common.save')}
          </QButton>
        </>
      )}
    >
      <QInput
        label={t('structure.nodeTitle')}
        value={renameTitle}
        placeholder={initialState.placeholder}
        testId="rename-node-title"
        onChange={(title) => rename.update((prev) => ({ ...prev, title }))}
        onEnter={() => void submitRename()}
      />
      <QSelect<NodeKind>
        label={t('structure.nodeKind')}
        value={renameKind}
        testId="rename-node-kind"
        onChange={(kind) => rename.update((prev) => ({ ...prev, kind }))}
        options={[
          { value: 'front_matter', label: t('structure.kind.front_matter') },
          { value: 'part', label: t('structure.kind.part') },
          { value: 'volume', label: t('structure.kind.volume') },
          { value: 'book', label: t('structure.kind.book') },
          { value: 'chapter', label: t('structure.kind.chapter') },
          { value: 'back_matter', label: t('structure.kind.back_matter') },
        ]}
      />
      {!isSelectedContainer && (
        <QCheckbox
          label={t('structure.includeInPrint')}
          checked={renameIncluded}
          testId="rename-node-include"
          onChange={(included) => rename.update((prev) => ({ ...prev, included }))}
        />
      )}
    </QDialog>
  );
}

/** First content-bearing leaf beneath `node` that belongs to a printed volume, returning its volume index. */
function findFirstVolumeLeafIndex(
  node: NodeSummary,
  volumeIndexByNode: ReadonlyMap<number, number>,
): number | undefined {
  if (node.block_count > 0 || node.children.length === 0) {
    const pos = volumeIndexByNode.get(node.id);
    if (pos !== undefined) return pos;
  }
  for (const child of node.children) {
    const pos = findFirstVolumeLeafIndex(child, volumeIndexByNode);
    if (pos !== undefined) return pos;
  }
  return undefined;
}

export function StructureTab({
  dialogController,
}: {
  dialogController: StructureDialogActions;
}) {
  const { locale, t, tp } = useI18n();
  const cmdLabel = (label: string, explicitAriaLabel?: string) =>
    ribbonCmdProps(label, locale, explicitAriaLabel);
  const {
    structure,
    canSplitVolumes,
    structuralBusy,
    selectedNodeId,
    splitVolumeAtNode,
    openSplitEditor,
    ungroupLiterary,
    excludeBoilerplate,
    canTypeset,
    hasTextDrafts,
    mergeNodeWithPrevious,
  } = useStudioShallow((s) => ({
    structure: s.structure,
    canSplitVolumes: s.capabilities.can_split_volumes,
    structuralBusy: s.structuralBusy,
    selectedNodeId: s.selectedNodeId,
    splitVolumeAtNode: s.splitVolumeAtNode,
    openSplitEditor: s.openSplitEditor,
    ungroupLiterary: s.ungroupLiterary,
    excludeBoilerplate: s.excludeBoilerplate,
    canTypeset: s.capabilities.can_typeset,
    hasTextDrafts: Object.keys(s.textDrafts).length > 0,
    mergeNodeWithPrevious: s.mergeNodeWithPrevious,
  }));

  const { openGroup, openRename } = dialogController;

  const [splitPending, runSplit] = useInFlight();
  const [ungroupPending, runUngroup] = useInFlight();
  const [excludePending, runExclude] = useInFlight();
  const [mergePending, runMerge] = useInFlight();

  const hasProject = Boolean(structure);
  const selectedNode = useMemo(
    () => (structure ? findNodeSummary(structure.tree, selectedNodeId) : null),
    [structure, selectedNodeId],
  );
  const isSelectedContainer = Boolean(selectedNode && selectedNode.children.length > 0);
  const canMerge = Boolean(canTypeset && selectedNode?.can_merge_with_previous);
  const mergeTip = !canMerge
    ? t('tip.mergePreviousUnavailable')
    : hasTextDrafts
      ? t('structure.saveDraftsFirst')
      : t('tip.mergePrevious');
  const volumeIndexByNode = useMemo(() => {
    const map = new Map<number, number>();
    for (const v of structure?.volumes ?? []) {
      const ids = v.node_ids ?? [];
      for (let i = 0; i < ids.length; i += 1) {
        const prev = map.get(ids[i]);
        if (prev === undefined || i > prev) {
          map.set(ids[i], i);
        }
      }
    }
    return map;
  }, [structure]);

  const boilerplateCount = useMemo(() => {
    const candidates = structure?.boilerplate_candidates ?? [];
    if (candidates.length === 0) return 0;
    if (volumeIndexByNode.size === 0) return candidates.length;
    return candidates.filter((c) => volumeIndexByNode.has(c.node_id)).length;
  }, [structure, volumeIndexByNode]);

  // Mirrors the store's splitVolumeAtNode: a container splits at its first printed chapter, and
  // a chapter that already opens its book has nothing to split.
  const canSplitHere = useMemo(() => {
    if (!structure || selectedNodeId === null || !canSplitVolumes) return false;
    const directPos = volumeIndexByNode.get(selectedNodeId);
    if (directPos !== undefined) return directPos > 0;
    // Outside the loaded tree window: let the store load the full tree and decide.
    if (!selectedNode) return structure.tree_truncated;
    const leafPos = findFirstVolumeLeafIndex(selectedNode, volumeIndexByNode);
    return leafPos !== undefined && leafPos > 0;
  }, [structure, selectedNodeId, selectedNode, canSplitVolumes, volumeIndexByNode]);

  return (
    <QToolbar
      ariaLabel={t('ribbon.tab.structure')}
      testId="ribbon-panel-structure"
      scrollLeftLabel={t('ribbon.scrollLeft')}
      scrollRightLabel={t('ribbon.scrollRight')}
    >
        <QToolbarGroup label={t('structure.group.splits')} disabled={!hasProject}>
          <QButton
            variant="ribbon"
            icon={<Split />}
            title={structuralBusy ? t('busy.splits') : t('tip.editSplits')}
            disabled={!hasProject}
            held={hasProject && structuralBusy}
            testId="ribbon-split-books"
            onClick={() => openSplitEditor()}
            {...cmdLabel(t('structure.editSplits'))}
          />
          <QButton
            variant="ribbon"
            icon={<BookMarked />}
            title={t('tip.splitHere')}
            disabled={!canSplitHere || structuralBusy}
            busy={splitPending}
            testId="ribbon-split-here"
            onClick={() => {
              if (selectedNodeId !== null) void runSplit(() => splitVolumeAtNode(selectedNodeId));
            }}
            {...cmdLabel(t('structure.splitAtCurrent'))}
          />
          {/* Always present, so the ribbon never reflows when the last candidate is excluded. */}
          <QButton
            variant="ribbon"
            icon={
              <QBadgedIcon
                icon={<EyeOff />}
                count={boilerplateCount}
                tone="accent"
                testId="boilerplate-count-badge"
              />
            }
            title={
              boilerplateCount > 0
                ? t('tip.excludeBoilerplate', {
                    candidates: tp('structure.boilerplateCount', boilerplateCount),
                  })
                : t('tip.excludeBoilerplateNone')
            }
            disabled={boilerplateCount === 0 || structuralBusy}
            busy={excludePending}
            testId="ribbon-exclude-boilerplate"
            onClick={() => void runExclude(excludeBoilerplate)}
            {...cmdLabel(
              t('structure.excludeBoilerplate'),
              boilerplateCount > 0
                ? `${t('structure.excludeBoilerplate')} (${tp('structure.boilerplateCount', boilerplateCount)})`
                : undefined,
            )}
          />
        </QToolbarGroup>

        <QToolbarSeparator />

        <QToolbarGroup label={t('structure.group.literary')} disabled={!hasProject}>
          <QButton
            variant="ribbon"
            icon={<FolderPlus />}
            title={t('tip.groupNodes')}
            disabled={!hasProject || structuralBusy}
            testId="ribbon-group-nodes"
            onClick={openGroup}
            {...cmdLabel(t('structure.groupSelected'))}
          />
          <QButton
            variant="ribbon"
            icon={<FolderMinus />}
            title={t('tip.ungroupNode')}
            disabled={!isSelectedContainer || structuralBusy}
            busy={ungroupPending}
            testId="ribbon-ungroup-node"
            onClick={() => {
              if (selectedNodeId !== null) void runUngroup(() => ungroupLiterary(selectedNodeId));
            }}
            {...cmdLabel(t('structure.ungroupSelected'))}
          />
          <QButton
            variant="ribbon"
            icon={<Merge />}
            title={mergeTip}
            disabled={!canMerge || hasTextDrafts || structuralBusy}
            busy={mergePending}
            testId="ribbon-merge-previous"
            onClick={() => {
              if (selectedNodeId !== null) {
                void runMerge(() => mergeNodeWithPrevious(selectedNodeId));
              }
            }}
            {...cmdLabel(t('structure.mergePrevious'))}
          />
          <QButton
            variant="ribbon"
            icon={<Pencil />}
            title={t('tip.renameNode')}
            disabled={!selectedNode || structuralBusy}
            testId="ribbon-rename-node"
            onClick={() => {
              if (selectedNode) openRename();
            }}
            {...cmdLabel(t('structure.renameTitle'))}
          />
        </QToolbarGroup>
      </QToolbar>
  );
}

const GroupMemberRow = memo(function GroupMemberRow({
  node,
  checked,
  onToggle,
}: {
  node: NodeSummary;
  checked: boolean;
  onToggle: (id: number, checked: boolean) => void;
}) {
  const { t, formatNumber } = useI18n();
  return (
    <div
      className={`${styles.nodePickerRow} ${styles.nodePickerRowFixed} ${checked ? styles.nodePickerRowActive : ''}`}
    >
      <div className={styles.nodePickerMain}>
        <QCheckbox
          label={nodeDisplayTitle(node)}
          title={nodeDisplayTitle(node)}
          checked={checked}
          testId={`group-member-${node.id}`}
          onChange={(next) => onToggle(node.id, next)}
        />
      </div>
      <div className={styles.nodePickerMeta}>
        <QBadge tone="neutral">{t(`structure.kind.${node.kind}`)}</QBadge>
        <span>
          {node.children.length > 0
            ? t('structure.groupItemsCount', { count: node.children.length })
            : t('structure.wordsShort', { words: formatNumber(node.word_count) })}
        </span>
      </div>
    </div>
  );
});
