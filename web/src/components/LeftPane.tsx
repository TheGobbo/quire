import { Book, Eye, EyeOff, FileText, FolderTree, Layers } from '@/ui/icons';
import { Fragment, useMemo, useState } from 'react';
import type { NodeSummary } from '@/client/types';
import {
  encodeOutputSide,
  formatPageRuns,
  resolveSelectedPages,
} from '@/features/canvas/spreadMath';
import { useI18n } from '@/i18n';
import { findAncestorIds } from '@/state/structureTree';
import { type LeftPaneTab, useStudio } from '@/state/studioStore';
import { QBadge, QButton, QSegmentedControl, QTree, QTreeItem } from '@/ui';
import styles from './studio.module.css';

export function LeftPane() {
  const { t, tp, formatNumber } = useI18n();
  const {
    structure,
    isPdfProject,
    diagnostics,
    imposedOutput,
    volumeSettings,
    canvasView,
    leftPaneTab,
    activeVolumeId,
    selectedNodeId,
    lastGroupedNode,
    setLeftPaneTab,
    setActiveSpreadPage,
    setActiveSheetIndex,
    selectNode,
    selectVolume,
    toggleNodeExcluded,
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

  const assignedNodeIds = useMemo(() => {
    const set = new Set<number>();
    for (const v of structure?.volumes ?? []) {
      for (const nid of v.node_ids ?? []) set.add(nid);
    }
    return set;
  }, [structure?.volumes]);

  // Map each volume's boundary onto the outermost tree node whose first leaf starts that volume
  // so inline volume headers stay visible even when Literary Book containers are collapsed.
  const volumeStartByNode = useMemo(() => {
    const firstLeafOf = (node: NodeSummary): number | null => {
      if (node.children.length === 0) return node.id;
      for (const ch of node.children) {
        const found = firstLeafOf(ch);
        if (found !== null) return found;
      }
      return null;
    };
    const byFirstLeaf = new Map<number, { id: number; label: string }>();
    for (const v of structure?.volumes ?? []) {
      if (v.first_node !== null && v.first_node !== undefined) {
        byFirstLeaf.set(v.first_node, {
          id: v.volume_id,
          label: v.subtitle?.trim() ? `Vol ${v.volume_id} · ${v.subtitle}` : `Vol ${v.volume_id}`,
        });
      }
    }
    const map = new Map<number, { id: number; label: string }>();
    const claimed = new Set<number>();
    const walk = (nodes: NodeSummary[]) => {
      for (const n of nodes) {
        const leaf = firstLeafOf(n);
        if (leaf !== null && byFirstLeaf.has(leaf) && !claimed.has(leaf)) {
          map.set(n.id, byFirstLeaf.get(leaf)!);
          claimed.add(leaf);
        }
        if (n.children.length > 0) walk(n.children);
      }
    };
    walk(structure?.tree ?? []);
    return map;
  }, [structure?.tree, structure?.volumes]);

  const multiVol = (structure?.volumes.length ?? 0) > 1;

  const renderNodes = (nodes: NodeSummary[]) =>
    nodes.map((node) => {
      const isContainer = node.children.length > 0;
      const isBoilerplate = boilerplateIds.has(node.id);
      const isExcluded = !isContainer && assignedNodeIds.size > 0 && !assignedNodeIds.has(node.id);
      const volStart = volumeStartByNode.get(node.id);
      return (
        <Fragment key={node.id}>
          {volStart && multiVol && (
            <button
              type="button"
              className={`${styles.treeVolumeDivider} ${
                volStart.id === activeVolumeId ? styles.treeVolumeDividerActive : ''
              }`}
              data-testid={`tree-vol-divider-${volStart.id}`}
              onClick={() => void selectVolume(volStart.id)}
            >
              <Book size={11} aria-hidden="true" />
              <span>{volStart.label}</span>
            </button>
          )}
          <QTreeItem
            value={String(node.id)}
            label={node.title}
            active={selectedNodeId === node.id}
            testId={`tree-node-${node.id}`}
            leading={
              isContainer ? (
                <FolderTree size={13} aria-hidden="true" />
              ) : (
                <span style={isExcluded ? { opacity: 0.45, display: 'inline-flex' } : { display: 'inline-flex' }}>
                  <FileText size={13} aria-hidden="true" />
                </span>
              )
            }
            trailing={
              <span style={{ display: 'inline-flex', alignItems: 'center', gap: 4 }}>
                {isExcluded && (
                  <>
                    <span className="q-sr-only"> · </span>
                    <QBadge tone="neutral" testId={`excluded-badge-${node.id}`}>
                      {t('pane.excludedTag')}
                    </QBadge>
                  </>
                )}
                {isBoilerplate && !isExcluded && (
                  <>
                    <span className="q-sr-only"> · </span>
                    <QBadge tone="warn">{t('pane.boilerplateTag')}</QBadge>
                  </>
                )}
                <span className="q-sr-only"> · </span>
                <span className={styles.nodeMeta} style={isExcluded ? { opacity: 0.5 } : undefined}>
                  {formatNumber(node.word_count, 0)}
                </span>
                {!isContainer && (
                  <button
                    type="button"
                    className={`${styles.treeExcludeBtn} ${isExcluded ? styles.treeExcludeBtnActive : ''}`}
                    aria-label={
                      isExcluded
                        ? t('pane.includeChapterAria', { title: node.title })
                        : t('pane.excludeChapterAria', { title: node.title })
                    }
                    title={isExcluded ? t('pane.includeChapterTip') : t('pane.excludeChapterTip')}
                    data-testid={`toggle-exclude-${node.id}`}
                    onPointerDown={(e) => e.stopPropagation()}
                    onKeyDown={(e) => {
                      if (e.key === 'Enter' || e.key === ' ') {
                        e.preventDefault();
                        e.stopPropagation();
                        void toggleNodeExcluded(node.id);
                      }
                    }}
                    onClick={(e) => {
                      e.stopPropagation();
                      void toggleNodeExcluded(node.id);
                    }}
                  >
                    {isExcluded ? <EyeOff size={12} aria-hidden="true" /> : <Eye size={12} aria-hidden="true" />}
                  </button>
                )}
              </span>
            }
          >
            {isContainer ? renderNodes(node.children) : undefined}
          </QTreeItem>
        </Fragment>
      );
    });

  const pdfSigPlan =
    imposedOutput?.plan ??
    diagnostics?.signature_plan ??
    structure?.volumes[0]?.estimated_signature_plan ??
    null;

  if (isPdfProject && structure?.pdf_source) {
    const info = structure.pdf_source;
    const imp = volumeSettings?.imposition;
    const duplexMode = imp?.duplex_mode ?? 'duplex';
    const reverseBacks = imp?.reverse_manual_backs ?? true;
    const pps = pdfSigPlan?.pages_per_sheet ?? 4;
    const contentOffset =
      (pdfSigPlan?.front_flyleaf_pages ?? 0) + (pdfSigPlan?.leading_blank_pages ?? 0);
    const selectedSourcePages = resolveSelectedPages(imp?.page_range, info.page_count);
    const totalLogical = Math.min(
      pdfSigPlan?.logical_pages ?? selectedSourcePages.length,
      selectedSourcePages.length,
    );
    const sigItems: Array<{
      sig: number;
      sheets: number;
      firstSheet: number;
      startPage: number | null;
      rangeLabel: string;
    }> = [];
    if (pdfSigPlan && totalLogical > 0) {
      let sheetCursor = 0;
      let pageCursor = 0;
      for (let i = 0; i < pdfSigPlan.sheets_per_sig.length; i++) {
        const sheets = pdfSigPlan.sheets_per_sig[i];
        const sigPages = sheets * pps;
        const rawStart = pageCursor - contentOffset + 1;
        const rawEnd = pageCursor + sigPages - contentOffset;
        if (rawEnd < 1 || rawStart > totalLogical) {
          sigItems.push({
            sig: i + 1,
            sheets,
            firstSheet: sheetCursor,
            startPage: null,
            rangeLabel: t('pane.pdfSigFlyleaves'),
          });
        } else {
          const firstLogical = Math.max(1, rawStart);
          const lastLogical = Math.min(totalLogical, rawEnd);
          const slice = selectedSourcePages.slice(firstLogical - 1, lastLogical);
          sigItems.push({
            sig: i + 1,
            sheets,
            firstSheet: sheetCursor,
            startPage: slice[0] ?? null,
            rangeLabel: formatPageRuns(slice),
          });
        }
        sheetCursor += sheets;
        pageCursor += sigPages;
      }
    }

    return (
      <aside className={styles.leftPane} aria-label={t('pane.pdfSource')} data-testid="left-pane">
        <div className={styles.leftPaneHeader}>
          <div style={{ display: 'flex', alignItems: 'center', gap: 6 }}>
            <FileText size={14} aria-hidden="true" />
            <strong style={{ fontSize: 'var(--q-text-xs)' }}>{t('pane.pdfSource')}</strong>
            <QBadge tone="accent">PDF</QBadge>
          </div>
        </div>

        <div className={styles.leftPaneScroll}>
          <div className={styles.volumeList} data-testid="pdf-sidebar-info">
            <div className={styles.volumeCard} style={{ cursor: 'default' }}>
              <span className={styles.volumeCardTitle}>{structure.title}</span>
              {structure.authors.length > 0 && (
                <span className={styles.volumeCardSub}>{structure.authors.join(', ')}</span>
              )}
              <div className={styles.volumeCardMetrics}>
                <span>{t('pane.pdfPages', { pages: formatNumber(info.page_count, 0) })}</span>
                <span>
                  {t('pane.pdfSize', {
                    w: formatNumber(info.page_width_mm, 0),
                    h: formatNumber(info.page_height_mm, 0),
                  })}
                </span>
              </div>
              {info.mixed_page_sizes && (
                <div>
                  <QBadge tone="warn">{t('pane.pdfMixedSizes')}</QBadge>
                </div>
              )}
            </div>

            {sigItems.length > 0 && (
              <div style={{ display: 'flex', flexDirection: 'column', gap: 4 }}>
                <div
                  style={{
                    fontSize: 'var(--q-text-xs)',
                    fontWeight: 600,
                    color: 'var(--q-ink-muted)',
                    paddingInline: 4,
                    paddingBlockStart: 4,
                  }}
                >
                  {t('pane.pdfSignatures')} ({sigItems.length})
                </div>
                {sigItems.map((item) => (
                  <button
                    key={item.sig}
                    type="button"
                    className={styles.volumeCard}
                    data-testid={`pdf-sig-jump-${item.sig}`}
                    onClick={() => {
                      if (canvasView === 'spread') {
                        if (item.startPage !== null) {
                          setActiveSpreadPage(item.startPage);
                        }
                      } else if (pdfSigPlan) {
                        const targetSide = encodeOutputSide(
                          item.firstSheet + 1,
                          duplexMode === 'backs_only' ? 'back' : 'front',
                          pdfSigPlan.total_sheets,
                          duplexMode,
                          reverseBacks,
                        );
                        setActiveSheetIndex(targetSide);
                      }
                    }}
                  >
                    <div
                      style={{
                        display: 'flex',
                        alignItems: 'center',
                        justifyContent: 'space-between',
                        gap: 6,
                      }}
                    >
                      <span
                        className={styles.volumeCardTitle}
                        style={{ display: 'inline-flex', alignItems: 'center', gap: 5 }}
                      >
                        <Layers size={12} aria-hidden="true" />
                        {t('pane.pdfSigItem', { sig: item.sig })}
                      </span>
                      <span className={styles.nodeMeta}>
                        {item.rangeLabel} · {item.sheets} sh
                      </span>
                    </div>
                  </button>
                ))}
              </div>
            )}

            <p
              style={{
                margin: 0,
                padding: '6px 4px',
                fontSize: 'var(--q-text-xs)',
                lineHeight: 1.5,
                color: 'var(--q-ink-muted)',
              }}
            >
              {t('pane.pdfNote')}
            </p>
          </div>
        </div>
      </aside>
    );
  }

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
