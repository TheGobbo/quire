import { Book, FileText, FolderTree } from '@/ui/icons';
import { useMemo, useState } from 'react';
import type { NodeSummary } from '@/client/types';
import { useI18n } from '@/i18n';
import { findAncestorIds } from '@/state/structureTree';
import { type LeftPaneTab, useStudio } from '@/state/studioStore';
import { QBadge, QButton, QSegmentedControl, QTree, QTreeItem } from '@/ui';
import styles from './studio.module.css';

export function LeftPane() {
  const { t, tp, formatNumber } = useI18n();
  const {
    structure,
    leftPaneTab,
    activeVolumeId,
    selectedNodeId,
    lastGroupedNode,
    setLeftPaneTab,
    selectNode,
    selectVolume,
    loadMoreTreeNodes,
  } = useStudio();

  const [expandedIds, setExpandedIds] = useState<string[]>([]);
  const [prevRevealKey, setPrevRevealKey] = useState('');
  const [prevGroupedToken, setPrevGroupedToken] = useState<number>(0);
  const revealKey = `${selectedNodeId ?? ''}:${structure?.total_nodes ?? 0}`;
  const groupedToken = lastGroupedNode?.token ?? 0;
  if (revealKey !== prevRevealKey || groupedToken !== prevGroupedToken) {
    const isFreshGroup = groupedToken !== prevGroupedToken && lastGroupedNode !== null;
    if (revealKey !== prevRevealKey) setPrevRevealKey(revealKey);
    if (groupedToken !== prevGroupedToken) setPrevGroupedToken(groupedToken);
    if (structure) {
      const toExpand = new Set(expandedIds);
      for (const anc of findAncestorIds(structure.tree, selectedNodeId)) {
        toExpand.add(String(anc));
      }
      // Expand a newly grouped container ONCE when created so user collapse sticks afterward.
      if (isFreshGroup) {
        for (const anc of findAncestorIds(structure.tree, lastGroupedNode.id)) {
          toExpand.add(String(anc));
        }
        toExpand.add(String(lastGroupedNode.id));
      }
      if (toExpand.size !== expandedIds.length) {
        setExpandedIds(Array.from(toExpand));
      }
    }
  }

  const boilerplateIds = useMemo(
    () => new Set((structure?.boilerplate_candidates ?? []).map((b) => b.node_id)),
    [structure?.boilerplate_candidates],
  );

  // Map first_node of each physical volume so inline split boundaries appear inside the Literary Tree.
  const volumeStartByNode = useMemo(() => {
    const map = new Map<number, number>();
    for (const v of structure?.volumes ?? []) {
      if (v.first_node !== null && v.first_node !== undefined) {
        map.set(v.first_node, v.volume_id);
      }
    }
    return map;
  }, [structure?.volumes]);

  const renderNodes = (nodes: NodeSummary[]) =>
    nodes.map((node) => {
      const isContainer = node.children.length > 0;
      const isBoilerplate = boilerplateIds.has(node.id);
      const volStart = volumeStartByNode.get(node.id);
      return (
        <QTreeItem
          key={node.id}
          value={String(node.id)}
          label={node.title}
          active={selectedNodeId === node.id}
          testId={`tree-node-${node.id}`}
          leading={
            isContainer ? (
              <FolderTree size={13} aria-hidden="true" />
            ) : (
              <FileText size={13} aria-hidden="true" />
            )
          }
          trailing={
            <span style={{ display: 'inline-flex', alignItems: 'center', gap: 4 }}>
              {volStart !== undefined && (structure?.volumes.length ?? 0) > 1 && (
                <>
                  <span className="q-sr-only"> · </span>
                  <QBadge tone="accent">{t('pane.volBadge', { id: volStart })}</QBadge>
                </>
              )}
              {isBoilerplate && (
                <>
                  <span className="q-sr-only"> · </span>
                  <QBadge tone="warn">{t('pane.boilerplateTag')}</QBadge>
                </>
              )}
              <span className="q-sr-only"> · </span>
              <span className={styles.nodeMeta}>{formatNumber(node.word_count, 0)}</span>
            </span>
          }
        >
          {isContainer ? renderNodes(node.children) : undefined}
        </QTreeItem>
      );
    });

  return (
    <aside className={styles.leftPane} aria-label="Book navigation" data-testid="left-pane">
      <div className={styles.leftPaneHeader}>
        <QSegmentedControl<LeftPaneTab>
          ariaLabel="Navigation mode"
          value={leftPaneTab}
          onChange={setLeftPaneTab}
          testId="left-pane-switch"
          options={[
            { value: 'literary', label: t('pane.literary'), testId: 'left-tab-literary' },
            { value: 'physical', label: t('pane.physical'), testId: 'left-tab-physical' },
          ]}
        />
      </div>

      <div className={styles.leftPaneScroll}>
        {!structure ? (
          <div style={{ padding: 14, fontSize: 'var(--q-text-xs)', color: 'var(--q-ink-muted)' }}>
            {t('status.noProject')}
          </div>
        ) : leftPaneTab === 'literary' ? (
          <>
            <QTree
              ariaLabel={t('pane.literary')}
              value={selectedNodeId !== null ? String(selectedNodeId) : null}
              expanded={expandedIds}
              onExpandedChange={setExpandedIds}
              testId="literary-tree"
              onChange={() => {
                // Handled by onActivate so clicking the already-selected chapter also navigates.
              }}
              onActivate={(val) => {
                if (val) void selectNode(Number(val));
              }}
            >
              {renderNodes(structure.tree)}
            </QTree>
            {structure.tree_truncated && (
              <div style={{ padding: 8 }}>
                <QButton
                  variant="secondary"
                  size="xs"
                  testId="btn-load-more-nodes"
                  onClick={loadMoreTreeNodes}
                >
                  {t('pane.loadMore', {
                    shown: structure.tree.length,
                    total: structure.total_nodes,
                  })}
                </QButton>
              </div>
            )}
          </>
        ) : (
          <div className={styles.volumeList} data-testid="physical-books-list">
            {structure.volumes.map((vol) => (
              <button
                key={vol.volume_id}
                type="button"
                data-testid={`volume-card-${vol.volume_id}`}
                className={`${styles.volumeCard} ${
                  vol.volume_id === activeVolumeId ? styles.volumeCardActive : ''
                }`}
                onClick={() => void selectVolume(vol.volume_id)}
              >
                <div style={{ display: 'flex', alignItems: 'center', gap: 6 }}>
                  <Book size={14} aria-hidden="true" />
                  <span className={styles.volumeCardTitle}>
                    {t('pane.volBadge', { id: vol.volume_id })} · {vol.title}
                  </span>
                </div>
                {vol.subtitle && <span className={styles.volumeCardSub}>{vol.subtitle}</span>}
                {vol.literary_containers.length > 0 && (
                  <span className={styles.volumeCardSub}>
                    {vol.literary_containers.join(' › ')}
                  </span>
                )}
                <div className={styles.volumeCardMetrics}>
                  <span>{tp('pane.chaptersCount', vol.chapter_count)}</span>
                  <span>{t('pane.estPages', { pages: vol.estimated_pages })}</span>
                  <span>
                    {t('pane.estSigs', {
                      sigs: vol.estimated_signature_plan.sheets_per_sig.length,
                    })}
                  </span>
                  <span>{t('status.spine', { mm: formatNumber(vol.estimated_spine_mm, 1) })}</span>
                </div>
              </button>
            ))}
          </div>
        )}
      </div>
    </aside>
  );
}
