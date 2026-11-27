import { FolderPlus, FolderMinus, Pencil, Scissors, Split } from '@/ui/icons';
import { useMemo, useState } from 'react';
import type { NodeKind } from '@/client/types';
import {
  collectLeafIds,
  collectSiblingGroups,
  findNodeSummary,
  findParentId,
} from '@/state/structureTree';
import { useI18n } from '@/i18n';
import { useStudio } from '@/state/studioStore';
import {
  QBadge,
  QButton,
  QCheckbox,
  QDialog,
  QInput,
  QSelect,
  QToolbar,
  QToolbarGroup,
  QToolbarSeparator,
} from '@/ui';
import styles from '@/components/studio.module.css';

export function StructureTab() {
  const { t, tp, formatNumber } = useI18n();
  const {
    structure,
    selectedNodeId,
    setPhysicalSplits,
    openAutoSplit,
    setExplicitSplitsOpen,
    organizeGroup,
    ungroupLiterary,
    updateNode,
    excludeBoilerplate,
    toggleNodeExcluded,
  } = useStudio();

  const [groupOpen, setGroupOpen] = useState(false);
  const [groupKind, setGroupKind] = useState<'part' | 'volume' | 'book'>('volume');
  const [groupTitle, setGroupTitle] = useState('');
  const [groupParentId, setGroupParentId] = useState<number | null>(null);
  const [groupSelectedIds, setGroupSelectedIds] = useState<number[]>([]);

  const [renameOpen, setRenameOpen] = useState(false);
  const [renameTitle, setRenameTitle] = useState('');
  const [renameKind, setRenameKind] = useState<NodeKind>('chapter');
  const [renameIncluded, setRenameIncluded] = useState(true);
  const [renameInitialIncluded, setRenameInitialIncluded] = useState(true);

  const hasProject = Boolean(structure);
  const selectedNode = useMemo(
    () => (structure ? findNodeSummary(structure.tree, selectedNodeId) : null),
    [structure, selectedNodeId],
  );
  const siblingGroups = useMemo(
    () => (structure ? collectSiblingGroups(structure.tree) : []),
    [structure],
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

  const isSelectedContainer = Boolean(selectedNode && selectedNode.children.length > 0);
  const boilerplateCount = useMemo(() => {
    const candidates = structure?.boilerplate_candidates ?? [];
    if (candidates.length === 0) return 0;
    const assigned = new Set<number>();
    for (const v of structure?.volumes ?? []) {
      for (const nid of v.node_ids ?? []) assigned.add(nid);
    }
    if (assigned.size === 0) return candidates.length;
    return candidates.filter((c) => assigned.has(c.node_id)).length;
  }, [structure]);

  const openRenameModal = () => {
    if (!selectedNode) return;
    setRenameTitle(selectedNode.title);
    setRenameKind(selectedNode.kind);
    const assigned = new Set<number>();
    for (const v of structure?.volumes ?? []) {
      for (const nid of v.node_ids ?? []) assigned.add(nid);
    }
    const currentlyIncluded = assigned.size === 0 || assigned.has(selectedNode.id);
    setRenameIncluded(currentlyIncluded);
    setRenameInitialIncluded(currentlyIncluded);
    setRenameOpen(true);
  };

  const handleSplitAtSelected = async () => {
    if (!structure || selectedNodeId === null) return;
    const allLeaves = collectLeafIds(structure.tree);
    const boilerplate = new Set(structure.boilerplate_candidates.map((b) => b.node_id));
    const usable = allLeaves.filter((id) => !boilerplate.has(id));
    const idx = usable.indexOf(selectedNodeId);
    if (idx <= 0) return;
    const firstPart = usable.slice(0, idx);
    const secondPart = usable.slice(idx);
    await setPhysicalSplits([
      {
        title: structure.title,
        subtitle: 'Part 1',
        author_line: structure.authors[0],
        node_ids: firstPart,
      },
      {
        title: structure.title,
        subtitle: 'Part 2',
        author_line: structure.authors[0],
        node_ids: secondPart,
      },
    ]);
  };

  return (
    <>
      <QToolbar ariaLabel={t('ribbon.tab.structure')} testId="ribbon-panel-structure">
        <QToolbarGroup label={t('structure.group.splits')} disabled={!hasProject}>
          <QButton
            variant="ribbon"
            icon={<Split size={17} />}
            title={t('tip.autoSplit')}
            disabled={!hasProject}
            testId="ribbon-auto-split"
            onClick={() => openAutoSplit()}
          >
            {t('structure.autoSplit')}
          </QButton>
          <QButton
            variant="ribbon"
            icon={<Scissors size={17} />}
            title={t('tip.editSplits')}
            disabled={!hasProject}
            testId="ribbon-explicit-splits"
            onClick={() => setExplicitSplitsOpen(true)}
          >
            {t('structure.editSplits')}
          </QButton>
          <QButton
            variant="secondary"
            size="xs"
            title={t('tip.splitHere')}
            disabled={!hasProject || selectedNodeId === null}
            testId="ribbon-split-here"
            onClick={handleSplitAtSelected}
          >
            {t('structure.splitAtCurrent')}
          </QButton>
        </QToolbarGroup>

        <QToolbarSeparator />

        <QToolbarGroup label={t('structure.group.literary')} disabled={!hasProject}>
          <QButton
            variant="ribbon"
            icon={<FolderPlus size={17} />}
            title={t('tip.groupNodes')}
            disabled={!hasProject}
            testId="ribbon-group-nodes"
            onClick={() => {
              setGroupTitle('Volume 1');
              const parentId = structure ? findParentId(structure.tree, selectedNodeId) : null;
              setGroupParentId(parentId);
              setGroupSelectedIds(selectedNodeId !== null ? [selectedNodeId] : []);
              setGroupOpen(true);
            }}
          >
            {t('structure.groupSelected')}
          </QButton>
          <QButton
            variant="ribbon"
            icon={<FolderMinus size={17} />}
            title={t('tip.ungroupNode')}
            disabled={!isSelectedContainer}
            testId="ribbon-ungroup-node"
            onClick={() => {
              if (selectedNodeId !== null) void ungroupLiterary(selectedNodeId);
            }}
          >
            {t('structure.ungroupSelected')}
          </QButton>
          <QButton
            variant="ribbon"
            icon={<Pencil size={17} />}
            title={t('tip.renameNode')}
            disabled={!selectedNode}
            testId="ribbon-rename-node"
            onClick={openRenameModal}
          >
            {t('structure.renameNode')}
          </QButton>
          {boilerplateCount > 0 && (
            <QButton
              variant="secondary"
              size="xs"
              title="Exclude detected boilerplate sections from printed volumes"
              testId="ribbon-exclude-boilerplate"
              onClick={() => void excludeBoilerplate()}
            >
              <QBadge tone="warn" testId="boilerplate-count-badge">
                {tp('structure.boilerplateCount', boilerplateCount)}
              </QBadge>
              <span>Exclude</span>
            </QButton>
          )}
        </QToolbarGroup>
      </QToolbar>

      {/* Group Literary Nodes Dialog */}
      <QDialog
        open={groupOpen}
        onOpenChange={setGroupOpen}
        title={t('structure.groupSelected')}
        testId="group-nodes-dialog"
        footer={
          <>
            <QButton variant="secondary" onClick={() => setGroupOpen(false)}>
              {t('common.cancel')}
            </QButton>
            <QButton
              variant="primary"
              disabled={!groupTitle.trim() || !groupSelectionInfo.isContiguous}
              testId="confirm-group-nodes"
              onClick={async () => {
                if (groupSelectionInfo.isContiguous && groupTitle.trim()) {
                  await organizeGroup(groupKind, groupTitle.trim(), groupSelectionInfo.orderedIds);
                  setGroupOpen(false);
                }
              }}
            >
              {t('common.apply')}
            </QButton>
          </>
        }
      >
        <div className={styles.formGrid}>
          <QSelect<'part' | 'volume' | 'book'>
            label={t('structure.nodeKind')}
            value={groupKind}
            testId="group-kind-select"
            onChange={setGroupKind}
            options={[
              { value: 'volume', label: 'Volume' },
              { value: 'part', label: 'Part' },
              { value: 'book', label: 'Book' },
            ]}
          />
          <QInput
            label={t('structure.nodeTitle')}
            value={groupTitle}
            testId="group-title-input"
            onChange={setGroupTitle}
          />
        </div>

        {siblingGroups.length > 1 && (
          <QSelect
            label={t('structure.groupParent')}
            value={groupParentId === null ? 'root' : String(groupParentId)}
            testId="select-group-parent"
            options={siblingGroups.map((g) => ({
              value: g.parentId === null ? 'root' : String(g.parentId),
              label: `${g.label} (${g.children.length})`,
            }))}
            onChange={(val) => {
              setGroupParentId(val === 'root' ? null : Number(val));
              setGroupSelectedIds([]);
            }}
          />
        )}

        <div className={styles.nodePicker}>
          <div className={styles.nodePickerHead}>
            <span className={styles.optLabel}>{t('structure.groupMembers')}</span>
            <QBadge tone={groupSelectionInfo.isContiguous ? 'accent' : 'neutral'}>
              {groupSelectionInfo.orderedIds.length} selected
            </QBadge>
          </div>

          {groupSelectionInfo.positions.length > 1 && !groupSelectionInfo.isContiguous && (
            <div className={styles.nodePickerAlert} role="alert" data-testid="group-gap-warning">
              <span>Grouped nodes must be contiguous in reading order.</span>
              <QButton
                variant="secondary"
                size="xs"
                testId="btn-fill-group-range"
                onClick={() => setGroupSelectedIds(groupSelectionInfo.rangeIds)}
              >
                Fill range ({groupSelectionInfo.rangeIds.length} nodes)
              </QButton>
            </div>
          )}

          <div className={styles.nodePickerList} data-testid="group-node-picker">
            {(activeSiblingGroup?.children ?? []).map((child) => {
              const checked = groupSelectedIds.includes(child.id);
              return (
                <div
                  key={child.id}
                  className={`${styles.nodePickerRow} ${checked ? styles.nodePickerRowActive : ''}`}
                >
                  <div className={styles.nodePickerMain}>
                    <QCheckbox
                      label={child.title}
                      checked={checked}
                      testId={`group-member-${child.id}`}
                      onChange={(nextChecked) => {
                        setGroupSelectedIds((prev) =>
                          nextChecked
                            ? prev.includes(child.id)
                              ? prev
                              : [...prev, child.id]
                            : prev.filter((id) => id !== child.id),
                        );
                      }}
                    />
                  </div>
                  <div className={styles.nodePickerMeta}>
                    <QBadge tone="neutral">{child.kind.replace('_', ' ')}</QBadge>
                    <span>
                      {child.children.length > 0
                        ? `${child.children.length} items`
                        : `${formatNumber(child.word_count)} w`}
                    </span>
                  </div>
                </div>
              );
            })}
          </div>
        </div>
      </QDialog>

      {/* Rename / Reclassify Node Dialog */}
      <QDialog
        open={renameOpen}
        onOpenChange={setRenameOpen}
        title={t('structure.renameTitle')}
        testId="rename-node-dialog"
        footer={
          <>
            <QButton variant="secondary" onClick={() => setRenameOpen(false)}>
              {t('common.cancel')}
            </QButton>
            <QButton
              variant="primary"
              testId="confirm-rename-node"
              onClick={async () => {
                if (selectedNodeId !== null) {
                  await updateNode(selectedNodeId, renameTitle.trim() || undefined, renameKind);
                  if (!isSelectedContainer && renameIncluded !== renameInitialIncluded) {
                    await toggleNodeExcluded(selectedNodeId);
                  }
                  setRenameOpen(false);
                }
              }}
            >
              {t('common.save')}
            </QButton>
          </>
        }
      >
        <QInput
          label={t('structure.nodeTitle')}
          value={renameTitle}
          testId="rename-node-title"
          onChange={setRenameTitle}
        />
        <QSelect<NodeKind>
          label={t('structure.nodeKind')}
          value={renameKind}
          testId="rename-node-kind"
          onChange={setRenameKind}
          options={[
            { value: 'front_matter', label: 'Front Matter' },
            { value: 'part', label: 'Part' },
            { value: 'volume', label: 'Volume' },
            { value: 'book', label: 'Book' },
            { value: 'chapter', label: 'Chapter' },
            { value: 'back_matter', label: 'Back Matter' },
          ]}
        />
        {!isSelectedContainer && (
          <QCheckbox
            label={t('structure.includeInPrint')}
            checked={renameIncluded}
            testId="rename-node-include"
            onChange={setRenameIncluded}
          />
        )}
      </QDialog>
    </>
  );
}
