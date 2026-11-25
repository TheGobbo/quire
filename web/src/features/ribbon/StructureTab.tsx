import { FolderPlus, FolderMinus, Pencil, Scissors, Split } from '@/ui/icons';
import { useMemo, useState } from 'react';
import type { NodeKind, NodeSummary, PhysicalSplitSpec } from '@/client/types';
import { useI18n } from '@/i18n';
import { useStudio } from '@/state/studioStore';
import {
  QBadge,
  QButton,
  QCheckbox,
  QDialog,
  QInput,
  QNumberInput,
  QSelect,
  QToolbar,
  QToolbarGroup,
  QToolbarSeparator,
} from '@/ui';
import styles from '@/components/studio.module.css';

function findNodeSummary(nodes: NodeSummary[], id: number | null): NodeSummary | null {
  if (id === null) return null;
  for (const n of nodes) {
    if (n.id === id) return n;
    const found = findNodeSummary(n.children, id);
    if (found) return found;
  }
  return null;
}

function collectLeafIds(nodes: NodeSummary[], out: number[] = []): number[] {
  for (const n of nodes) {
    if (n.block_count > 0 || n.children.length === 0) out.push(n.id);
    collectLeafIds(n.children, out);
  }
  return out;
}

export function StructureTab() {
  const { t, tp } = useI18n();
  const {
    structure,
    selectedNodeId,
    autoSplitVolumes,
    setPhysicalSplits,
    organizeGroup,
    ungroupLiterary,
    updateNode,
  } = useStudio();

  const [autoOpen, setAutoOpen] = useState(false);
  const [targetPages, setTargetPages] = useState(260);
  const [titlePrefix, setTitlePrefix] = useState('');
  const [subtitlePattern, setSubtitlePattern] = useState('Book {n}');
  const [respectContainers, setRespectContainers] = useState(false);

  const [explicitOpen, setExplicitOpen] = useState(false);
  const [draftSplits, setDraftSplits] = useState<
    Array<{ title: string; subtitle: string; author_line: string; nodeIdsText: string }>
  >([]);

  const [groupOpen, setGroupOpen] = useState(false);
  const [groupKind, setGroupKind] = useState<'part' | 'volume' | 'book'>('volume');
  const [groupTitle, setGroupTitle] = useState('');
  const [groupMemberText, setGroupMemberText] = useState('');

  const [renameOpen, setRenameOpen] = useState(false);
  const [renameTitle, setRenameTitle] = useState('');
  const [renameKind, setRenameKind] = useState<NodeKind>('chapter');

  const hasProject = Boolean(structure);
  const selectedNode = useMemo(
    () => (structure ? findNodeSummary(structure.tree, selectedNodeId) : null),
    [structure, selectedNodeId],
  );
  const isSelectedContainer = Boolean(selectedNode && selectedNode.children.length > 0);

  const openExplicitModal = () => {
    if (!structure) return;
    const allLeaves = collectLeafIds(structure.tree);
    setDraftSplits(
      structure.volumes.map((v) => {
        const startIdx = v.first_node ? allLeaves.indexOf(v.first_node) : 0;
        const endIdx = v.last_node ? allLeaves.indexOf(v.last_node) : allLeaves.length - 1;
        const ids =
          startIdx >= 0 && endIdx >= startIdx ? allLeaves.slice(startIdx, endIdx + 1) : [];
        return {
          title: v.title,
          subtitle: v.subtitle ?? '',
          author_line: structure.authors[0] ?? '',
          nodeIdsText: ids.join(', '),
        };
      }),
    );
    setExplicitOpen(true);
  };

  const openRenameModal = () => {
    if (!selectedNode) return;
    setRenameTitle(selectedNode.title);
    setRenameKind(selectedNode.kind);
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
            disabled={!hasProject}
            testId="ribbon-auto-split"
            onClick={() => {
              setTitlePrefix(structure?.title ?? '');
              setAutoOpen(true);
            }}
          >
            {t('structure.autoSplit')}
          </QButton>
          <QButton
            variant="ribbon"
            icon={<Scissors size={17} />}
            disabled={!hasProject}
            testId="ribbon-explicit-splits"
            onClick={openExplicitModal}
          >
            {t('structure.editSplits')}
          </QButton>
          <QButton
            variant="secondary"
            size="xs"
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
            disabled={!hasProject}
            testId="ribbon-group-nodes"
            onClick={() => {
              setGroupTitle('Volume 1');
              setGroupMemberText(selectedNodeId !== null ? String(selectedNodeId) : '');
              setGroupOpen(true);
            }}
          >
            {t('structure.groupSelected')}
          </QButton>
          <QButton
            variant="ribbon"
            icon={<FolderMinus size={17} />}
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
            disabled={!selectedNode}
            testId="ribbon-rename-node"
            onClick={openRenameModal}
          >
            {t('structure.renameNode')}
          </QButton>
        </QToolbarGroup>

        <QToolbarSeparator />

        <QToolbarGroup label={t('structure.group.cleanup')}>
          <QBadge
            tone={(structure?.boilerplate_candidates.length ?? 0) > 0 ? 'warn' : 'ok'}
            testId="boilerplate-count-badge"
          >
            {tp('structure.boilerplateCount', structure?.boilerplate_candidates.length ?? 0)}
          </QBadge>
        </QToolbarGroup>
      </QToolbar>

      {/* Auto-Split Dialog */}
      <QDialog
        open={autoOpen}
        onOpenChange={setAutoOpen}
        title={t('structure.autoSplitTitle')}
        testId="auto-split-dialog"
        footer={
          <>
            <QButton variant="secondary" onClick={() => setAutoOpen(false)}>
              {t('common.cancel')}
            </QButton>
            <QButton
              variant="primary"
              testId="confirm-auto-split"
              onClick={async () => {
                await autoSplitVolumes({
                  targetPages,
                  titlePrefix: titlePrefix.trim() || undefined,
                  subtitlePattern: subtitlePattern.trim() || undefined,
                  respectContainers,
                });
                setAutoOpen(false);
              }}
            >
              {t('common.apply')}
            </QButton>
          </>
        }
      >
        <div className={styles.formGrid}>
          <QNumberInput
            label={t('structure.targetPages')}
            value={targetPages}
            min={24}
            max={1200}
            step={16}
            unit="pp"
            testId="auto-split-target-pages"
            onChange={setTargetPages}
          />
          <QInput
            label={t('structure.subtitlePattern')}
            value={subtitlePattern}
            placeholder="Book {n}"
            testId="auto-split-subtitle-pattern"
            onChange={setSubtitlePattern}
          />
        </div>
        <QInput
          label={t('structure.titlePrefix')}
          value={titlePrefix}
          testId="auto-split-title-prefix"
          onChange={setTitlePrefix}
        />
        <QCheckbox
          label={t('structure.respectContainers')}
          checked={respectContainers}
          testId="auto-split-respect-containers"
          onChange={setRespectContainers}
        />
      </QDialog>

      {/* Explicit Splits Dialog */}
      <QDialog
        open={explicitOpen}
        onOpenChange={setExplicitOpen}
        title={t('structure.explicitTitle')}
        wide
        testId="explicit-splits-dialog"
        footer={
          <>
            <QButton
              variant="secondary"
              onClick={() =>
                setDraftSplits((prev) => [
                  ...prev,
                  {
                    title: structure?.title ?? 'Untitled',
                    subtitle: `Book ${prev.length + 1}`,
                    author_line: structure?.authors[0] ?? '',
                    nodeIdsText: '',
                  },
                ])
              }
            >
              {t('structure.addVolume')}
            </QButton>
            <QButton variant="secondary" onClick={() => setExplicitOpen(false)}>
              {t('common.cancel')}
            </QButton>
            <QButton
              variant="primary"
              testId="confirm-explicit-splits"
              onClick={async () => {
                const specs: PhysicalSplitSpec[] = draftSplits
                  .map((s) => ({
                    title: s.title.trim() || structure?.title || 'Untitled',
                    subtitle: s.subtitle.trim() || undefined,
                    author_line: s.author_line.trim() || undefined,
                    node_ids: s.nodeIdsText
                      .split(/[,\s]+/)
                      .map((n) => Number(n.trim()))
                      .filter((n) => Number.isInteger(n) && n > 0),
                  }))
                  .filter((s) => s.node_ids.length > 0);
                if (specs.length > 0) {
                  await setPhysicalSplits(specs);
                  setExplicitOpen(false);
                }
              }}
            >
              {t('common.apply')}
            </QButton>
          </>
        }
      >
        {draftSplits.map((split, idx) => (
          <div key={idx} className={styles.blockCard}>
            <div className={styles.formGrid}>
              <QInput
                label={`${t('structure.volumeTitle')} #${idx + 1}`}
                value={split.title}
                onChange={(v) =>
                  setDraftSplits((prev) => prev.map((x, i) => (i === idx ? { ...x, title: v } : x)))
                }
              />
              <QInput
                label={t('structure.volumeSubtitle')}
                value={split.subtitle}
                onChange={(v) =>
                  setDraftSplits((prev) =>
                    prev.map((x, i) => (i === idx ? { ...x, subtitle: v } : x)),
                  )
                }
              />
            </div>
            <QInput
              label={t('structure.volumeNodes')}
              value={split.nodeIdsText}
              onChange={(v) =>
                setDraftSplits((prev) =>
                  prev.map((x, i) => (i === idx ? { ...x, nodeIdsText: v } : x)),
                )
              }
            />
          </div>
        ))}
      </QDialog>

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
              testId="confirm-group-nodes"
              onClick={async () => {
                const ids = groupMemberText
                  .split(/[,\s]+/)
                  .map((x) => Number(x.trim()))
                  .filter((n) => Number.isInteger(n) && n > 0);
                if (ids.length > 0 && groupTitle.trim()) {
                  await organizeGroup(groupKind, groupTitle.trim(), ids);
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
            onChange={setGroupKind}
            options={[
              { value: 'volume', label: 'Volume' },
              { value: 'part', label: 'Part' },
              { value: 'book', label: 'Book' },
            ]}
          />
          <QInput label={t('structure.nodeTitle')} value={groupTitle} onChange={setGroupTitle} />
        </div>
        <QInput
          label={t('structure.volumeNodes')}
          value={groupMemberText}
          placeholder="e.g. 2, 3, 4"
          onChange={setGroupMemberText}
        />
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
      </QDialog>
    </>
  );
}
