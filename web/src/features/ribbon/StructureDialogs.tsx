import { memo, useCallback, useMemo, useState } from 'react';
import type { NodeKind, NodeSummary, StructureReport } from '@/client/types';
import {
  collectSiblingGroups,
  siblingSelection,
  findNodeSummary,
  findParentId,
  hasOwnContent,
  nodeDisplayTitle,
  printedNodeIds,
} from '@/state/structureTree';
import type { StudioModal } from '@/state/store/types';
import { nodeKindOptions } from '@/features/structure/nodeKinds';
import { FullTreeDialog } from '@/features/FullTreeDialog';
import { useDirtyForm, useDirtyGuard } from '@/features/useDirtyGuard';
import { useI18n } from '@/i18n';
import { useStudioSelector, useStudioShallow } from '@/state/studioStore';
import {
  QBadge,
  QButton,
  QCheckbox,
  type CheckboxMeta,
  useRangeSelection,
  QDialog,
  QInput,
  QSelect,
  QWindowedList,
  useMediaQuery,
} from '@/ui';
import styles from '@/components/studio.module.css';
import { useInFlight } from './useInFlight';

export type GroupKind = 'part' | 'volume' | 'book';

interface GroupForm {
  kind: GroupKind;
  title: string;
  parentId: number | null;
  selectedIds: number[];
}

function sameMembers(current: number[], initial: number[]) {
  const ids = new Set(current);
  return initial.every((id) => ids.has(id));
}

function groupFormDiffers(values: GroupForm, initial: GroupForm): boolean {
  return (
    values.title.trim() !== initial.title.trim() ||
    values.kind !== initial.kind ||
    values.parentId !== initial.parentId ||
    values.selectedIds.length !== initial.selectedIds.length ||
    !sameMembers(values.selectedIds, initial.selectedIds)
  );
}

interface RenameForm {
  title: string;
  kind: NodeKind;
  /** Only a divider without content has no print inclusion of its own. */
  included: boolean | null;
  container: boolean;
}

function renameFormDiffers(values: RenameForm, initial: RenameForm): boolean {
  return (
    values.title.trim() !== initial.title.trim() ||
    values.kind !== initial.kind ||
    values.included !== initial.included
  );
}

/** Uniform member slots include a 2px gap. The narrow layout puts metadata below the title. */
const GROUP_ROW_HEIGHT = 30;
const COARSE_GROUP_ROW_HEIGHT = 42;
const STACKED_GROUP_ROW_HEIGHT = 50;

export interface StructureDialogsProps {
  /** The open structure dialog and the node it acts on. */
  dialog: Extract<StudioModal, { kind: 'renameNode' | 'groupNodes' }>;
  onClose: () => void;
  lastGroupKind: GroupKind;
  onCommitGroupKind: (kind: GroupKind) => void;
}

/**
 * Mounted by `Ribbon` only while Group Chapters or Edit Section is the active workspace dialog,
 * so chapter clicks never subscribe `Ribbon` to the literary tree while both are closed. Each
 * acts on the node it was opened for, which need not be the selected one.
 */
export function StructureDialogs({ dialog, onClose, lastGroupKind, onCommitGroupKind }: StructureDialogsProps) {
  const { t } = useI18n();
  const onOpenChange = (open: boolean) => {
    if (!open) onClose();
  };
  if (dialog.kind === 'renameNode') {
    return <RenameNodeDialog key={dialog.nodeId} nodeId={dialog.nodeId} onOpenChange={onOpenChange} />;
  }
  return (
    <FullTreeDialog title={t('structure.groupSelected')} testId="group-nodes" onClose={onClose}>
      {(structure) => (
        <GroupNodesDialog
          key={dialog.anchorNodeId ?? 'none'}
          structure={structure}
          anchorNodeId={dialog.anchorNodeId}
          memberIds={dialog.memberIds}
          initialKind={lastGroupKind}
          onCommitKind={onCommitGroupKind}
          onOpenChange={onOpenChange}
        />
      )}
    </FullTreeDialog>
  );
}

function GroupNodesDialog({
  structure,
  anchorNodeId,
  memberIds,
  initialKind,
  onCommitKind,
  onOpenChange,
}: {
  structure: StructureReport;
  anchorNodeId: number | null;
  memberIds?: number[];
  initialKind: GroupKind;
  onCommitKind: (kind: GroupKind) => void;
  onOpenChange: (open: boolean) => void;
}) {
  const { t, tp } = useI18n();
  const coarsePointer = useMediaQuery('(pointer: coarse)');
  const stacked = useMediaQuery('(max-width: 480px)');
  const rowHeight = stacked ? STACKED_GROUP_ROW_HEIGHT : coarsePointer ? COARSE_GROUP_ROW_HEIGHT : GROUP_ROW_HEIGHT;
  const organizeGroup = useStudioSelector((s) => s.organizeGroup);

  const [initialForm] = useState<GroupForm>(() => ({
    kind: initialKind,
    title: t('structure.groupTitleDefault'),
    parentId: findParentId(structure.tree, anchorNodeId),
    selectedIds: memberIds ?? (anchorNodeId !== null ? [anchorNodeId] : []),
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
  const groupSelectedSet = useMemo(() => new Set(groupSelectedIds), [groupSelectedIds]);
  const groupSelectionInfo = useMemo(
    () => siblingSelection(activeSiblingGroup?.children ?? [], groupSelectedSet),
    [activeSiblingGroup, groupSelectedSet],
  );
  // Opening the dialog keeps the kind last used, so a discard restores the kind it opened on.
  const groupGuard = useDirtyGuard(group.dirty, () => group.reset(group.initial), group.isDirty);
  const groupFirstSelectedIndex = Math.max(0, groupSelectionInfo.minPos);
  const memberIdsInOrder = useMemo(() => activeSiblingGroup?.children.map((node) => node.id) ?? [], [activeSiblingGroup]);
  const { range } = useRangeSelection(memberIdsInOrder, groupParentId);
  const toggleGroupMember = useCallback(
    (id: number, checked: boolean, meta?: CheckboxMeta) => {
      const { update } = range(id, checked, meta);
      updateGroup((prev) => ({ ...prev, selectedIds: [...update(prev.selectedIds)] }));
    },
    [range, updateGroup],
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
      dismissDisabled={groupPending}
      dirtyGuard={groupGuard}
      footer={({ requestClose }) => (
        <>
          <QButton variant="secondary" dialogDismiss disabled={groupPending} onClick={requestClose}>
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
          disabled={groupPending}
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
          readOnly={groupPending}
          testId="group-title-input"
          onChange={(title) => updateGroup((prev) => ({ ...prev, title }))}
          onEnter={() => void submitGroup()}
        />
      </div>

      {siblingGroups.length > 1 && (
        <QSelect
          label={t('structure.groupParent')}
          disabled={groupPending}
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
            {tp('structure.groupSelectedCount', groupSelectionInfo.orderedIds.length)}
          </QBadge>
        </div>

        {groupSelectionInfo.orderedIds.length > 1 && !groupSelectionInfo.isContiguous && (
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
              disabled={groupPending}
              onToggle={toggleGroupMember}
            />
          )}
        />
      </div>
    </QDialog>
  );
}

function RenameNodeDialog({
  nodeId,
  onOpenChange,
}: {
  nodeId: number;
  onOpenChange: (open: boolean) => void;
}) {
  const { t } = useI18n();
  const { structure, active } = useStudioShallow((s) => ({
    structure: s.structure,
    active: s.activeChapter?.node_id === nodeId ? s.activeChapter : null,
  }));
  if (!structure) return null;
  const renderForm = (report: StructureReport) => {
    const node = findNodeSummary(report.tree, nodeId) ?? active;
    if (!node) return null;
    const assigned = printedNodeIds(report.volumes);
    return (
      <RenameFormDialog
        nodeId={nodeId}
        onOpenChange={onOpenChange}
        initial={{
          title: node.title, kind: node.kind,
          included: hasOwnContent(node) ? assigned.size === 0 || assigned.has(nodeId) : null,
          container: 'children' in node ? node.children.length > 0 : Boolean(node.is_container),
        }}
        placeholder={node.display_title ?? undefined}
      />
    );
  };
  const form = renderForm(structure);
  if (form || !structure.tree_truncated) return form;
  return (
    <FullTreeDialog retainDuringRefresh title={t('structure.renameTitle')} testId="rename-node"
      onClose={() => onOpenChange(false)}>
      {renderForm}
    </FullTreeDialog>
  );
}

function RenameFormDialog({ nodeId, initial, placeholder, onOpenChange }: {
  nodeId: number;
  initial: RenameForm;
  placeholder?: string;
  onOpenChange: (open: boolean) => void;
}) {
  const { t } = useI18n();
  const updateNode = useStudioSelector((s) => s.updateNode);
  const setNodeExcluded = useStudioSelector((s) => s.setNodeExcluded);

  const rename = useDirtyForm(initial, renameFormDiffers);
  const { title: renameTitle, kind: renameKind, included: renameIncluded } = rename.values;
  const [renamePending, runRename] = useInFlight();
  const renameGuard = useDirtyGuard(rename.dirty, undefined, rename.isDirty);

  const renameTitleInvalid = rename.initial.title.trim() !== '' && !renameTitle.trim();
  const renameHasChanges = renameFormDiffers(rename.values, rename.initial);

  const submitRename = () =>
    runRename(async () => {
      const title = renameTitle.trim();
      const was = rename.initial;
      if (!renameHasChanges || (was.title.trim() !== '' && !title)) {
        return;
      }
      const titleChanged = title !== was.title.trim();
      const kindChanged = renameKind !== was.kind;
      const exclusionChanged = renameIncluded !== was.included;
      // One call per submit, so the edit is one undo step and applies whole or not at all.
      const ok =
        titleChanged || kindChanged
          ? await updateNode(
              nodeId,
              titleChanged ? title : undefined,
              kindChanged ? renameKind : undefined,
              exclusionChanged ? !renameIncluded : undefined,
            )
          : await setNodeExcluded(nodeId, !renameIncluded);
      if (ok) onOpenChange(false);
    });

  return (
    <QDialog
      open
      onOpenChange={onOpenChange}
      title={t('structure.renameTitle')}
      testId="rename-node-dialog"
      dismissDisabled={renamePending}
      dirtyGuard={renameGuard}
      footer={({ requestClose }) => (
        <>
          <QButton variant="secondary" dialogDismiss disabled={renamePending} onClick={requestClose}>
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
        readOnly={renamePending}
        placeholder={placeholder}
        testId="rename-node-title"
        onChange={(title) => rename.update((prev) => ({ ...prev, title }))}
        onEnter={() => void submitRename()}
      />
      <QSelect<NodeKind>
        label={t('structure.nodeKind')}
        value={renameKind}
        disabled={renamePending}
        testId="rename-node-kind"
        onChange={(kind) => rename.update((prev) => ({ ...prev, kind }))}
        options={nodeKindOptions(rename.initial.kind, rename.initial.container, t)}
      />
      {renameIncluded !== null && (
        <QCheckbox
          label={t('structure.includeInPrint')}
          checked={renameIncluded}
          disabled={renamePending}
          testId="rename-node-include"
          onChange={(included) => rename.update((prev) => ({ ...prev, included }))}
        />
      )}
    </QDialog>
  );
}

const GroupMemberRow = memo(function GroupMemberRow({
  node,
  checked,
  disabled,
  onToggle,
}: {
  node: NodeSummary;
  checked: boolean;
  disabled: boolean;
  onToggle: (id: number, checked: boolean, meta?: CheckboxMeta) => void;
}) {
  const { t, tp, formatNumber } = useI18n();
  return (
    <div
      className={`${styles.nodePickerRow} ${styles.nodePickerRowFixed} ${checked ? styles.nodePickerRowActive : ''}`}
    >
      <div className={styles.nodePickerMain}>
        <QCheckbox
          label={nodeDisplayTitle(node)}
          title={nodeDisplayTitle(node)}
          checked={checked}
          disabled={disabled}
          testId={`group-member-${node.id}`}
          onChange={(next, meta) => onToggle(node.id, next, meta)}
        />
      </div>
      <div className={styles.nodePickerMeta}>
        <QBadge tone="neutral">{t(`structure.kind.${node.kind}`)}</QBadge>
        <span>
          {node.children.length > 0
            ? tp('edit.itemsCount', node.children.length)
            : tp('structure.wordsShort', node.word_count, { count: formatNumber(node.word_count) })}
        </span>
      </div>
    </div>
  );
});
