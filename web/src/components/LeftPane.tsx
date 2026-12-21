import { selectCurrentSheets } from '@/state/store/helpers';
import { Book, Check, ChevronRight, EyeOff, FileText, FolderTree, Layers, X } from '@/ui/icons';
import { memo, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import type { BookDiagnostics, NodeSummary, SignaturePlan, StructureReport, VolumeEstimate } from '@/client/types';
import { buildSignatureRuns } from '@/features/canvas/signatureRuns';
import { revealCurrentSignature, useActiveSignature } from '@/features/canvas/useActiveSignature';
import { type ProofingTool, proofingTool } from '@/features/editReview/proofingTools';
import { SplitChaptersHint } from '@/features/splitChapters/SplitChaptersHint';
import { SectionMenu } from '@/features/structure/SectionMenu';
import { pageRefFormatter, useI18n } from '@/i18n';
import { bulkBoilerplateIds, findAncestorIds, nodeDisplayTitle } from '@/state/structureTree';
import { type LeftPaneTab, useStudioShallow, useStudioStoreApi } from '@/state/studioStore';
import { LazySlot, QBadge, QButton, QPendingSpinner, QSegmentedControl, QTree, QTreeItem } from '@/ui';
import styles from './LeftPane.module.css';

// Selection navigation runs through `onActivate` so clicking the already-selected chapter still navigates.
const NOOP_SELECT = () => {};

/** All Book folders start open up to this many books; beyond it only the active book does. */
const BOOK_FOLDERS_OPEN_LIMIT = 6;

/** One row of a Book folder: a literary node as it appears inside that physical book. */
interface ShelfNode {
  node: NodeSummary;
  /** Tree value, unique across every folder (continued containers get a per-book key). */
  key: string;
  /** A container that already began in an earlier book. */
  cont: boolean;
  /** Words of this node printed in this book (a split container counts only its share). */
  words: number;
  children: ShelfNode[];
}

/**
 * One row of a chapter tree as data. The tree gets the whole hierarchy, so it knows every row it
 * does not mount; `renderItem` draws the few in view.
 */
interface ChapterItem {
  value: string;
  label: string;
  node: NodeSummary;
  /** A container that already began in an earlier book. */
  cont?: boolean;
  /** Words printed in this book, when a folder counts only its share. */
  words?: number;
  children?: ChapterItem[];
}

interface BookShelf {
  vol: VolumeEstimate;
  roots: ShelfNode[];
  /** Container keys in this folder, so its tree only reports its own expansion. */
  containerKeys: string[];
  /** Printed nodes not present in the loaded tree window yet. */
  missing: number;
}

interface ShelfLocation {
  /** `null` for the Excluded section. */
  volId: number | null;
  trail: string[];
  key: string;
}

interface Shelves {
  books: BookShelf[];
  excluded: Array<{ node: NodeSummary; key: string }>;
  locate: Map<number, ShelfLocation>;
  /** Folder rows by tree value, so a click on a continued container knows which book it is in. */
  byKey: Map<string, ShelfNode>;
}

/**
 * Derives the Physical Book folders purely from `volumes[].node_ids` over the literary tree.
 * The tree is never changed: sidebar folders are a view, not printed dividers.
 */
function buildShelves(tree: NodeSummary[], volumes: VolumeEstimate[]): Shelves {
  const byId = new Map<number, { node: NodeSummary; parent: number | null }>();
  const descendantLeafWords = new Map<number, number>();
  const allLeafIds: number[] = [];
  // Single O(N) post-order pass: index nodes, collect leaves in reading order, and total
  // descendant leaf word counts per container so split containers compute their share in O(N).
  const index = (nodes: NodeSummary[], parent: number | null): number => {
    let leafWordSum = 0;
    for (const n of nodes) {
      byId.set(n.id, { node: n, parent });
      if (n.block_count > 0 || n.children.length === 0) {
        allLeafIds.push(n.id);
      }
      if (n.children.length === 0) {
        leafWordSum += n.word_count;
      } else {
        const childSum = index(n.children, n.id);
        descendantLeafWords.set(n.id, childSum);
        leafWordSum += childSum;
      }
    }
    return leafWordSum;
  };
  index(tree, null);
  const chainOf = (id: number): number[] => {
    const out: number[] = [];
    let cur: number | null = id;
    while (cur !== null) {
      const entry = byId.get(cur);
      if (!entry) break;
      out.push(cur);
      cur = entry.parent;
    }
    out.reverse();
    return out;
  };

  const seenContainers = new Set<number>();
  const assigned = new Set<number>();
  const locate = new Map<number, ShelfLocation>();
  const byKey: Shelves['byKey'] = new Map();
  const computeShelfWords = (sn: ShelfNode): number => {
    if (sn.node.children.length === 0) {
      sn.words = sn.node.word_count;
      return sn.node.word_count;
    }
    let inBookLeaves = 0;
    for (const child of sn.children) {
      inBookLeaves += computeShelfWords(child);
    }
    // A container's words minus those of its chapters printed in other books (or excluded).
    const allLoadedLeaves = descendantLeafWords.get(sn.node.id) ?? 0;
    sn.words = sn.node.word_count - (allLoadedLeaves - inBookLeaves);
    return inBookLeaves;
  };
  const books = volumes.map((vol): BookShelf => {
    const roots: ShelfNode[] = [];
    const local = new Map<number, ShelfNode>();
    const containerKeys: string[] = [];
    let missing = 0;
    for (const nid of vol.node_ids ?? []) {
      assigned.add(nid);
      if (!byId.has(nid)) {
        missing++;
        continue;
      }
      let siblings = roots;
      const trail: string[] = [];
      for (const id of chainOf(nid)) {
        let sn = local.get(id);
        if (!sn) {
          const node = byId.get(id)!.node;
          const isContainer = node.children.length > 0;
          const cont = isContainer && seenContainers.has(id);
          if (isContainer) seenContainers.add(id);
          sn = {
            node,
            key: cont ? `${id}~${vol.volume_id}` : String(id),
            cont,
            words: 0,
            children: [],
          };
          local.set(id, sn);
          byKey.set(sn.key, sn);
          siblings.push(sn);
          if (isContainer) containerKeys.push(sn.key);
          if (!locate.has(id)) locate.set(id, { volId: vol.volume_id, trail: [...trail], key: sn.key });
        }
        trail.push(sn.key);
        siblings = sn.children;
      }
    }
    for (const root of roots) {
      computeShelfWords(root);
    }
    return { vol, roots, containerKeys, missing };
  });

  const excluded: Shelves['excluded'] = [];
  if (assigned.size > 0) {
    for (const id of allLeafIds) {
      if (assigned.has(id)) continue;
      const node = byId.get(id)!.node;
      const key = locate.has(id) ? `${id}~x` : String(id);
      excluded.push({ node, key });
      if (!locate.has(id)) locate.set(id, { volId: null, trail: [], key });
    }
  }
  return { books, excluded, locate, byKey };
}

/** The first chapter of a folder row, as printed in that folder's book. */
function firstShelfLeaf(sn: ShelfNode): number {
  return sn.children.length === 0 ? sn.node.id : firstShelfLeaf(sn.children[0]);
}

/** Count every loaded node while building the rows. The window limit applies only to roots. */
function treeItems(nodes: NodeSummary[]) {
  let count = 0;
  const rows = (list: NodeSummary[]): ChapterItem[] => {
    count += list.length;
    return list.map((node) => ({
      value: String(node.id),
      label: nodeDisplayTitle(node),
      node,
      ...(node.children.length > 0 ? { children: rows(node.children) } : {}),
    }));
  };
  const items = rows(nodes);
  return { items, count };
}

/** A Book folder's rows as tree data; continued containers keep their per-book value. */
function shelfTreeItems(nodes: ShelfNode[]): ChapterItem[] {
  return nodes.map((sn) => ({
    value: sn.key,
    label: nodeDisplayTitle(sn.node),
    node: sn.node,
    cont: sn.cont,
    words: sn.words,
    ...(sn.children.length > 0 ? { children: shelfTreeItems(sn.children) } : {}),
  }));
}

/** `tree-node-{id}` for a node's first appearance; continued and excluded copies get their own id. */
function rowTestId(node: NodeSummary, key: string): string {
  if (key === String(node.id)) return `tree-node-${node.id}`;
  const suffix = key.slice(key.indexOf('~') + 1);
  return suffix === 'x' ? `tree-node-${node.id}-excluded` : `tree-node-${node.id}-cont-${suffix}`;
}

function bookSubtitle(vol: VolumeEstimate, badge: string): string | null {
  const subtitle = vol.subtitle?.trim();
  return subtitle && subtitle !== badge.trim() ? subtitle : null;
}

type BookFolders = ReturnType<typeof useBookFolders>;

/**
 * Folder and tree expansion for the Chapters tab. It lives in LeftPane, which stays mounted, so
 * a visit to the Books tab keeps it; a new project or a new split starts it over.
 */
function useBookFolders(structure: StructureReport | null) {
  const { activeVolumeId, selectedNodeId, lastGroupedNode, projectGen } = useStudioShallow((s) => ({
    activeVolumeId: s.activeVolumeId,
    selectedNodeId: s.selectedNodeId,
    lastGroupedNode: s.lastGroupedNode,
    projectGen: s.projectGen,
  }));
  const tree = structure?.tree;
  const volumes = structure?.volumes;
  const shelves = useMemo(
    () => (tree && volumes && volumes.length > 1 ? buildShelves(tree, volumes) : null),
    [tree, volumes],
  );

  const [expandedIds, setExpandedIds] = useState<string[]>([]);
  const [bookOpen, setBookOpen] = useState<Record<number, boolean>>({});
  const [excludedOpen, setExcludedOpen] = useState(false);
  const [prevRevealKey, setPrevRevealKey] = useState('');
  const [prevGroupedToken, setPrevGroupedToken] = useState<number>(0);

  // A new split reuses volume ids for different chapters, so folder overrides restart with it.
  const layoutKey = `${projectGen}|${(volumes ?? []).map((v) => `${v.volume_id}:${v.first_node ?? ''}`).join(',')}`;
  const [prevLayoutKey, setPrevLayoutKey] = useState(layoutKey);
  const [prevGen, setPrevGen] = useState(projectGen);
  const overrides = layoutKey === prevLayoutKey ? bookOpen : {};
  if (layoutKey !== prevLayoutKey) {
    setPrevLayoutKey(layoutKey);
    setBookOpen({});
  }
  if (projectGen !== prevGen) {
    setPrevGen(projectGen);
    setExpandedIds([]);
    setExcludedOpen(false);
    setPrevRevealKey('');
    setPrevGroupedToken(0);
  }
  const isBookOpen = (volId: number) =>
    overrides[volId] ??
    ((volumes?.length ?? 0) <= BOOK_FOLDERS_OPEN_LIMIT || volId === activeVolumeId);

  // The selected chapter can move without changing its id. Reveal the new group only on a move.
  const selectedVolId = selectedNodeId === null ? undefined : shelves?.locate.get(selectedNodeId)?.volId;
  const revealKey = `${selectedNodeId ?? ''}:${selectedVolId}:${structure?.total_nodes ?? 0}:${layoutKey}:${structure?.tree_truncated ?? false}`;
  const groupedToken = lastGroupedNode?.token ?? 0;
  if (structure && projectGen === prevGen && (revealKey !== prevRevealKey || groupedToken !== prevGroupedToken)) {
    const isFreshGroup = groupedToken !== prevGroupedToken && lastGroupedNode !== null;
    if (revealKey !== prevRevealKey) setPrevRevealKey(revealKey);
    if (groupedToken !== prevGroupedToken) setPrevGroupedToken(groupedToken);
    const toExpand = new Set(expandedIds);
    const targets: Array<{ id: number; self: boolean }> = [];
    if (selectedNodeId !== null) targets.push({ id: selectedNodeId, self: false });
    // Expand a newly grouped container ONCE when created so user collapse sticks afterward.
    if (isFreshGroup) targets.push({ id: lastGroupedNode.id, self: true });
    let openBook: number | null = null;
    let openExcluded = false;
    for (const target of targets) {
      if (shelves) {
        const loc = shelves.locate.get(target.id);
        if (!loc) continue;
        for (const k of loc.trail) toExpand.add(k);
        if (target.self) toExpand.add(loc.key);
        if (loc.volId === null) openExcluded = true;
        else openBook = loc.volId;
      } else {
        for (const anc of findAncestorIds(structure.tree, target.id)) toExpand.add(String(anc));
        if (target.self) toExpand.add(String(target.id));
      }
    }
    if (toExpand.size !== expandedIds.length) setExpandedIds(Array.from(toExpand));
    if (openBook !== null && !isBookOpen(openBook)) {
      const volId = openBook;
      setBookOpen((prev) => ({ ...prev, [volId]: true }));
    }
    if (openExcluded && !excludedOpen) setExcludedOpen(true);
  }

  const toggleBook = useCallback(
    (volId: number, open: boolean) => setBookOpen((prev) => ({ ...prev, [volId]: open })),
    [],
  );

  return { shelves, selectedVolId, expandedIds, setExpandedIds, isBookOpen, toggleBook, excludedOpen, setExcludedOpen };
}

/** The open proofing tool's rules pane, loaded on demand. */
function ToolRulesPane({ tool }: { tool: ProofingTool }) {
  const { RulesPane } = proofingTool(tool);
  return <RulesPane tool={tool} />;
}

export function LeftPane({ onRequestClose }: { onRequestClose?: () => void } = {}) {
  const { t, tp, formatNumber } = useI18n();
  const store = useStudioStoreApi();
  const {
    structure,
    isPdfProject,
    diagnostics,
    imposedOutput,
    canvasView,
    leftPaneTab,
    activeVolumeId,
    pendingVolumeId,
    projectGen,
    rightToolPanel,
    setLeftPaneTab,
    selectVolume,
  } = useStudioShallow((s) => ({
    structure: s.structure,
    isPdfProject: s.isPdfProject,
    diagnostics: s.diagnostics,
    imposedOutput: s.canvasView === 'imposed' ? s.imposedOutput : selectCurrentSheets(s),
    canvasView: s.canvasView,
    leftPaneTab: s.leftPaneTab,
    activeVolumeId: s.activeVolumeId,
    pendingVolumeId: s.pendingVolumeId,
    projectGen: s.projectGen,
    rightToolPanel: s.rightToolPanel,
    setLeftPaneTab: s.setLeftPaneTab,
    selectVolume: s.selectVolume,
  }));
  const folders = useBookFolders(structure);
  const sheetsView = canvasView === 'imposed';
  const multiBook = (structure?.volumes.length ?? 0) > 1;
  // `leftPaneTab` names the pane's index in every view: 'physical' is the Books list, 'literary'
  // is the view's own index (Chapters in Text and Spread, Signatures in Sheets).
  const showSignatures = sheetsView && !(multiBook && leftPaneTab === 'physical');
  const navModeOptions = useMemo(
    () => [
      {
        value: 'literary' as const,
        label: sheetsView ? t('pane.signatures') : t('pane.literary'),
        testId: 'left-tab-literary',
      },
      { value: 'physical' as const, label: t('pane.physical'), testId: 'left-tab-physical' },
    ],
    [sheetsView, t],
  );

  const sigPlan =
    imposedOutput?.plan ??
    diagnostics?.signature_plan ??
    structure?.volumes.find((v) => v.volume_id === activeVolumeId)?.estimated_signature_plan ??
    null;

  if (isPdfProject && structure?.pdf_source) {
    const info = structure.pdf_source;
    return (
      <aside className={styles.leftPane} aria-label={t('pane.pdfSource')} data-testid="left-pane">
        <div className={styles.leftPaneHeader} data-q-slot="pane-header">
          <div className={styles.leftPaneHeaderRow}>
            <h2 className={styles.paneTitle}>
              <FileText size={16} aria-hidden="true" />
              {t('pane.pdfSource')}
            </h2>
            {onRequestClose && (
              <QButton
                variant="ghost"
                size="xs"
                icon={<X size={14} />}
                ariaLabel={t('common.close')}
                title={t('common.close')}
                testId="left-pane-close"
                onClick={onRequestClose}
              />
            )}
          </div>
        </div>

        <div className={styles.leftPaneScroll}>
          <div className={styles.volumeList} data-testid="pdf-sidebar-info">
            <div className={styles.volumeCard}>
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

            {sigPlan && (
              <SignatureList plan={sigPlan} titled rowTestIdPrefix="pdf-sig-jump" onPick={onRequestClose} />
            )}

            <p className={styles.pdfNote}>{t('pane.pdfNote')}</p>
          </div>
        </div>
      </aside>
    );
  }

  return (
    <aside className={styles.leftPane} aria-label={t('pane.navAria')} data-testid="left-pane">
      <div className={styles.leftPaneHeader} data-q-slot="pane-header">
        <div className={styles.leftPaneHeaderRow}>
          {sheetsView && !multiBook ? (
            <h2 className={styles.paneTitle}>
              <Layers size={16} aria-hidden="true" />
              {t('pane.signatures')}
            </h2>
          ) : (
            <QSegmentedControl<LeftPaneTab>
              ariaLabel={t('pane.navModeAria')}
              value={leftPaneTab}
              onChange={setLeftPaneTab}
              testId="left-pane-switch"
              options={navModeOptions}
            />
          )}
          {onRequestClose && (
            <QButton
              variant="ghost"
              size="xs"
              icon={<X size={14} />}
              ariaLabel={t('common.close')}
              title={t('common.close')}
              testId="left-pane-close"
              onClick={onRequestClose}
            />
          )}
        </div>
      </div>

      {structure && rightToolPanel !== null && (
        <LazySlot
          resetKey={rightToolPanel}
          onError={() => {
            store.getState().setRightToolPanel(null);
            store.getState().pushToast('danger', t('errorBoundary.title'), {
              label: t('errorBoundary.reload'),
              onClick: () => window.location.reload(),
            });
          }}
        >
          <ToolRulesPane tool={rightToolPanel} />
        </LazySlot>
      )}

      <div className={styles.leftPaneScroll} data-testid="left-pane-scroll">
        {!structure ? (
          <div style={{ padding: 14, fontSize: 'var(--q-text-xs)', color: 'var(--q-ink-muted)' }}>
            {t('status.noProject')}
          </div>
        ) : showSignatures ? (
          <div className={styles.volumeList} data-testid="left-pane-signatures">
            {sigPlan && <SignatureList plan={sigPlan} rowTestIdPrefix="sig-jump" onPick={onRequestClose} />}
          </div>
        ) : leftPaneTab === 'literary' ? (
          <ChaptersView
            key={projectGen}
            structure={structure}
            folders={folders}
            onSelectItem={onRequestClose}
          />
        ) : (
          <div className={styles.volumeList} data-testid="physical-books-list">
            {structure.volumes.map((vol) => (
              <button
                key={vol.volume_id}
                type="button"
                data-testid={`volume-card-${vol.volume_id}`}
                aria-busy={vol.volume_id === pendingVolumeId || undefined}
                className={`${styles.volumeCard} ${
                  vol.volume_id === activeVolumeId ? styles.volumeCardActive : ''
                } ${vol.volume_id === pendingVolumeId ? styles.volumeCardPending : ''}`}
                onClick={() => {
                  void selectVolume(vol.volume_id);
                  onRequestClose?.();
                }}
              >
                <div style={{ display: 'flex', alignItems: 'center', gap: 6 }}>
                  <Book size={14} aria-hidden="true" />
                  <span className={styles.volumeCardTitle}>
                    {t('pane.volBadge', { id: vol.volume_id })} · {vol.title}
                  </span>
                </div>
                {bookSubtitle(vol, t('pane.volBadge', { id: vol.volume_id })) && (
                  <span className={styles.volumeCardSub}>{vol.subtitle}</span>
                )}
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

/**
 * The signatures of `plan` as jump rows, for a PDF source and for a manuscript's Sheets view.
 * Spread jumps to a signature's first page; elsewhere the canvas opens its first sheet.
 */
function SignatureList({
  plan,
  titled = false,
  rowTestIdPrefix,
  onPick,
}: {
  plan: SignaturePlan;
  /** Head the rows with "Signatures (N)" when the pane header names something else. */
  titled?: boolean;
  rowTestIdPrefix: string;
  onPick?: () => void;
}) {
  const { t } = useI18n();
  const { canvasView, setActiveSpreadPage, jumpToSignature } = useStudioShallow((s) => ({
    canvasView: s.canvasView,
    setActiveSpreadPage: s.setActiveSpreadPage,
    jumpToSignature: s.jumpToSignature,
  }));
  const activeSig = useActiveSignature(plan);
  const items = useMemo(
    () =>
      plan.logical_pages
        ? buildSignatureRuns(plan, {
            emptyLabel: plan.blank_pages ? t('sig.rowBlanksOnly') : t('pane.sigFlyleaves'),
            pageRef: pageRefFormatter(t),
          })
        : [],
    [plan, t],
  );
  if (items.length === 0) return null;
  return (
    <div className={styles.signatureList}>
      {titled && (
        <div className={styles.signatureListHead}>
          {t('pane.signatures')} ({items.length})
        </div>
      )}
      {items.map((item) => (
        <button
          key={item.sig}
          type="button"
          ref={item.sig === activeSig ? revealCurrentSignature : undefined}
          aria-current={item.sig === activeSig || undefined}
          className={`${styles.volumeCard} ${item.sig === activeSig ? styles.volumeCardActive : ''}`}
          disabled={canvasView === 'spread' && item.startPage === null}
          data-testid={`${rowTestIdPrefix}-${item.sig}`}
          onClick={() => {
            if (canvasView === 'spread') {
              if (item.startPage !== null) {
                setActiveSpreadPage(item.startPage);
              }
            } else {
              void jumpToSignature(item.sig);
            }
            onPick?.();
          }}
        >
          <div className={styles.signatureSummary}>
            <span className={styles.volumeCardTitle}>
              <Layers size={12} aria-hidden="true" />
              {t('pane.sigItem', { sig: item.sig })}
            </span>
            <span className={styles.nodeMeta}>
              {item.rangeLabel} · {t('pane.sheetsAbbrev', { sheets: item.sheets })}
            </span>
          </div>
        </button>
      ))}
    </div>
  );
}

/**
 * First printed page per node in the compiled book, from the same core markers Spread jumps to:
 * a chapter's `start_page` and a container's divider page. Chapters of other books are absent.
 */
function compiledStartPages(diagnostics: BookDiagnostics): Map<number, number> {
  const pages = new Map<number, number>();
  for (const chapter of diagnostics.chapters) pages.set(chapter.node_id, chapter.start_page);
  for (const marker of diagnostics.special_pages ?? []) {
    if (marker.kind === 'divider_page' && marker.node_id != null) pages.set(marker.node_id, marker.page);
  }
  return pages;
}

/** A move between trees replaces the row. Capture focus only as its old control detaches. */
function useMovedChapterFocus(shelves: Shelves | null) {
  const previous = useRef(shelves);
  const departed = useRef<{
    pane: HTMLElement;
    id: number;
    checkbox: boolean;
    preventScroll: boolean;
  } | null>(null);
  const observe = useCallback((button: HTMLButtonElement | null) => {
    if (!button) return;
    return () => {
      const active = document.activeElement;
      if (active !== button && !(active?.matches('[role="treeitem"]') && active.contains(button))) return;
      const pane = button.closest<HTMLElement>(`.${styles.leftPaneScroll}`);
      if (!pane) return;
      const view = pane.getBoundingClientRect();
      const box = button.getBoundingClientRect();
      departed.current = {
        pane,
        id: Number(button.value),
        checkbox: active === button,
        // Scrolling away during the write takes precedence over revealing the moved row.
        preventScroll: box.bottom <= view.top || box.top >= view.bottom,
      };
    };
  }, []);

  useLayoutEffect(() => {
    const old = previous.current;
    previous.current = shelves;
    const lost = departed.current;
    departed.current = null;
    if (!lost || document.activeElement !== document.body) return;
    const { pane, id, checkbox, preventScroll } = lost;
    const volume = shelves?.locate.get(id)?.volId;
    if (volume === old?.locate.get(id)?.volId) return;

    const button = pane.querySelector<HTMLButtonElement>(`[role="checkbox"][value="${id}"]`);
    const target = checkbox ? button : button?.closest<HTMLElement>('[role="treeitem"]');
    // An unselected row can move into a collapsed or virtualized group.
    if (target) target.focus({ preventScroll });
    else if (volume !== undefined) {
      const panel = volume === null ? 'excluded-section-panel' : `book-folder-panel-${volume}`;
      pane.querySelector<HTMLButtonElement>(`[aria-controls="${panel}"]`)?.focus({ preventScroll });
    }
  });
  return observe;
}

/**
 * Chapters tab. A single physical book shows the literary tree as is; several books show one
 * collapsible folder per book, derived from `structure.volumes`, plus an Excluded section.
 * Folder expansion comes from LeftPane (`useBookFolders`) so it outlives a trip to the Books tab.
 */
function ChaptersView({
  structure,
  folders,
  onSelectItem,
}: {
  structure: StructureReport;
  folders: BookFolders;
  onSelectItem?: () => void;
}) {
  const { t, formatNumber } = useI18n();
  const {
    activeVolumeId,
    pendingVolumeId,
    selectedNodeId,
    editFindBarOpen,
    rightToolPanel,
    reviewMatchCounts,
    splitByNode,
    selectNode,
    selectVolume,
    setNodeExcluded,
    loadMoreTreeNodes,
    loadAllTreeNodes,
    spreadDiagnostics,
  } = useStudioShallow((s) => ({
    activeVolumeId: s.activeVolumeId,
    pendingVolumeId: s.pendingVolumeId,
    selectedNodeId: s.selectedNodeId,
    editFindBarOpen: s.editFindBarOpen,
    rightToolPanel: s.rightToolPanel,
    reviewMatchCounts: s.editTool.nodeMatchCounts,
    splitByNode: s.rightToolPanel === 'chapters' ? s.splitTool.scanReport?.by_node : undefined,
    selectNode: s.selectNode,
    selectVolume: s.selectVolume,
    setNodeExcluded: s.setNodeExcluded,
    loadMoreTreeNodes: s.loadMoreTreeNodes,
    loadAllTreeNodes: s.loadAllTreeNodes,
    spreadDiagnostics: s.canvasView === 'spread' ? s.diagnostics : null,
  }));
  // Spread numbers each row by the page it opens on in the compiled book, when the book prints it.
  const startPages = useMemo(
    () => (spreadDiagnostics ? compiledStartPages(spreadDiagnostics) : null),
    [spreadDiagnostics],
  );
  // Split Chapters counts the chapter breaks each chapter holds; the text reviews count changes.
  const nodeMatchCounts = useMemo(
    () => splitByNode
      ? Object.fromEntries(splitByNode.map((entry) => [entry.node_id, entry.candidates]))
      : reviewMatchCounts,
    [splitByNode, reviewMatchCounts],
  );
  const showMatchBadges = editFindBarOpen || rightToolPanel !== null;
  const hasAnyMatchCounts = showMatchBadges && Object.keys(nodeMatchCounts).length > 0;
  const { shelves, selectedVolId, expandedIds, setExpandedIds, isBookOpen, toggleBook, excludedOpen, setExcludedOpen } =
    folders;

  // Folders need every printed chapter's metadata, or books past the tree window render empty.
  // A failed load says so and offers a retry instead of a "Loading" note that never ends.
  const needsFullTree = shelves !== null && structure.tree_truncated;
  const [fullTreeFailed, setFullTreeFailed] = useState(false);
  const loadFullTree = useCallback(
    () =>
      void loadAllTreeNodes().then((report) => {
        if (report === null) setFullTreeFailed(true);
      }),
    [loadAllTreeNodes],
  );
  useEffect(() => {
    if (needsFullTree) loadFullTree();
  }, [needsFullTree, loadFullTree]);

  const toggleRef = useMovedChapterFocus(shelves);
  const [pendingExclude, setPendingExclude] = useState<ReadonlySet<number>>(() => new Set());
  const pendingExcludeRef = useRef(new Set<number>());

  const boilerplateIds = useMemo(
    () => bulkBoilerplateIds(structure.boilerplate_candidates),
    [structure.boilerplate_candidates],
  );
  const sourceTitlePageIds = useMemo(
    () => new Set(structure.boilerplate_candidates.filter((c) => c.skip_in_bulk_exclusion).map((c) => c.node_id)),
    [structure.boilerplate_candidates],
  );
  const assignedNodeIds = useMemo(() => {
    const set = new Set<number>();
    for (const v of structure.volumes) {
      for (const nid of v.node_ids ?? []) set.add(nid);
    }
    return set;
  }, [structure.volumes]);

  // One toggle per chapter at a time: a double click must not exclude and re-include.
  const toggleExcluded = useCallback(
    async (nodeId: number, exclude: boolean) => {
      if (pendingExcludeRef.current.has(nodeId)) return;
      pendingExcludeRef.current.add(nodeId);
      setPendingExclude(new Set(pendingExcludeRef.current));
      try {
        await setNodeExcluded(nodeId, exclude);
      } finally {
        pendingExcludeRef.current.delete(nodeId);
        setPendingExclude(new Set(pendingExcludeRef.current));
      }
    },
    [setNodeExcluded],
  );

  const renderRow = useCallback(
    (
      node: NodeSummary,
      opts: {
        key: string;
        excluded: boolean;
        badge: boolean;
        cont?: boolean;
        words?: number;
      },
    ) => (
      <ChapterRow
        key={opts.key}
        node={node}
        rowKey={opts.key}
        excluded={opts.excluded}
        badge={opts.badge}
        cont={opts.cont ?? false}
        words={opts.words ?? node.word_count}
        startPage={(opts.cont || opts.excluded ? undefined : startPages?.get(node.id)) ?? null}
        active={selectedNodeId === node.id && !opts.cont}
        boilerplate={boilerplateIds.has(node.id)}
        sourceTitlePage={sourceTitlePageIds.has(node.id)}
        pending={pendingExclude.has(node.id)}
        matchCount={showMatchBadges ? (nodeMatchCounts[node.id] ?? 0) : null}
        muteZeroMatch={hasAnyMatchCounts && (nodeMatchCounts[node.id] ?? 0) === 0}
        toggleRef={toggleRef}
        onToggleExclude={toggleExcluded}
      />
    ),
    [
      selectedNodeId,
      startPages,
      boilerplateIds,
      sourceTitlePageIds,
      pendingExclude,
      showMatchBadges,
      nodeMatchCounts,
      hasAnyMatchCounts,
      toggleRef,
      toggleExcluded,
    ],
  );

  const literaryTree = useMemo(() => treeItems(structure.tree), [structure.tree]);
  const shelfItems = useMemo(() => shelves?.books.map((b) => shelfTreeItems(b.roots)) ?? [], [shelves]);
  const excludedItems = useMemo(
    () =>
      shelves?.excluded.map(
        ({ node, key }): ChapterItem => ({ value: key, label: nodeDisplayTitle(node), node }),
      ) ?? [],
    [shelves],
  );

  const renderLiteraryItem = useCallback(
    (item: ChapterItem) =>
      renderRow(item.node, {
        key: item.value,
        excluded:
          item.node.children.length === 0 &&
          assignedNodeIds.size > 0 &&
          !assignedNodeIds.has(item.node.id),
        badge: true,
      }),
    [renderRow, assignedNodeIds],
  );
  const renderShelfItem = useCallback(
    (item: ChapterItem) =>
      renderRow(item.node, {
        key: item.value,
        excluded: false,
        badge: false,
        cont: item.cont,
        words: item.words,
      }),
    [renderRow],
  );
  const renderExcludedItem = useCallback(
    (item: ChapterItem) =>
      renderRow(item.node, { key: item.value, excluded: true, badge: false }),
    [renderRow],
  );

  // Only the folder that shows the selection gets it. Other trees can reuse their rows.
  const selectedValue = selectedNodeId !== null ? String(selectedNodeId) : null;
  const activateRow = useCallback(
    (val: string) => {
      // A "(cont.)" row ("<id>~<volId>") opens the container's first chapter in the book it sits in.
      const row = shelves?.byKey.get(val);
      const id = row?.cont ? firstShelfLeaf(row) : Number.parseInt(val, 10);
      if (Number.isFinite(id)) {
        void selectNode(id);
        onSelectItem?.();
      }
    },
    [shelves, selectNode, onSelectItem],
  );

  const bookExpandedHandlers = useMemo(
    () =>
      shelves?.books.map(({ containerKeys }) => {
        const own = new Set(containerKeys);
        return (next: string[]) =>
          setExpandedIds((prev) => [
            ...prev.filter((k) => !own.has(k)),
            ...next.filter((k) => own.has(k)),
          ]);
      }) ?? [],
    [shelves, setExpandedIds],
  );

  if (!shelves) {
    return (
      <>
        <QTree
          items={literaryTree.items}
          renderItem={renderLiteraryItem}
          ariaLabel={t('pane.literary')}
          value={selectedValue}
          expanded={expandedIds}
          onExpandedChange={setExpandedIds}
          testId="literary-tree"
          onChange={NOOP_SELECT}
          onActivate={activateRow}
        />
        <SplitChaptersHint
          testId="pane-split-chapters-hint"
          className={styles.splitHint}
          onOpen={(open) => {
            open();
            onSelectItem?.();
          }}
        />
        {structure.tree_truncated && (
          <div className={styles.treeLoadMore}>
            <QButton
              variant="secondary"
              size="xs"
              testId="btn-load-more-nodes"
              onClick={loadMoreTreeNodes}
            >
              {t('pane.loadMore', {
                shown: literaryTree.count,
                total: structure.total_nodes,
              })}
            </QButton>
          </div>
        )}
      </>
    );
  }

  return (
    <div className={styles.bookFolders} data-testid="literary-tree">
      {shelves.books.map(({ vol, roots, missing }, bookIndex) => {
        const id = vol.volume_id;
        const open = isBookOpen(id);
        const active = id === activeVolumeId;
        const pending = id === pendingVolumeId;
        const label = t('pane.volBadge', { id });
        const subtitle = bookSubtitle(vol, label);
        const titleId = `book-folder-title-${id}`;
        const panelId = `book-folder-panel-${id}`;
        return (
          <div key={id} role="group" aria-labelledby={titleId} className={styles.bookFolder}>
            <div
              className={`${styles.bookFolderHead} ${active ? styles.bookFolderHeadActive : ''} ${
                pending ? styles.bookFolderHeadPending : ''
              }`}
              data-testid={`book-folder-${id}`}
              aria-busy={pending || undefined}
            >
              <button
                type="button"
                className={styles.bookFolderChevron}
                aria-expanded={open}
                aria-controls={panelId}
                aria-label={t('pane.bookFolderToggle', { label })}
                data-testid={`book-folder-toggle-${id}`}
                onClick={() => toggleBook(id, !open)}
              >
                <ChevronRight size={13} aria-hidden="true" />
              </button>
              <button
                type="button"
                id={titleId}
                className={styles.bookFolderSelect}
                aria-current={active ? 'true' : undefined}
                data-testid={`tree-vol-divider-${id}`}
                onClick={() => void selectVolume(id)}
                onKeyDown={(e) => {
                  if (e.key === 'ArrowRight' && !open) {
                    e.preventDefault();
                    toggleBook(id, true);
                  } else if (e.key === 'ArrowLeft' && open) {
                    e.preventDefault();
                    toggleBook(id, false);
                  }
                }}
              >
                <Book size={13} aria-hidden="true" />
                <span className={styles.bookFolderTitle} data-q-user-text="">
                  {label}
                  {subtitle && <span className={styles.bookFolderSub}> · {subtitle}</span>}
                </span>
                <span className="q-sr-only"> · </span>
                <span className={styles.nodeMeta}>
                  {t('pane.estPages', { pages: formatNumber(vol.estimated_pages, 0) })}
                </span>
              </button>
            </div>
            <div id={panelId} className={styles.bookFolderBody} hidden={!open}>
              {open && roots.length > 0 && (
                <QTree
                  items={shelfItems[bookIndex]}
                  renderItem={renderShelfItem}
                  ariaLabel={t('pane.bookChaptersAria', { label })}
                  value={selectedVolId === id ? selectedValue : null}
                  expanded={expandedIds}
                  onExpandedChange={bookExpandedHandlers[bookIndex]}
                  testId={`book-tree-${id}`}
                  onChange={NOOP_SELECT}
                  onActivate={activateRow}
                />
              )}
              {open && missing > 0 && (
                <div className={styles.bookFolderNote} role={fullTreeFailed ? 'status' : undefined}>
                  {fullTreeFailed ? (
                    <>
                      {t('pane.loadChaptersFailed')}{' '}
                      <QButton
                        variant="secondary"
                        size="xs"
                        testId={`btn-retry-chapters-${id}`}
                        onClick={() => {
                          setFullTreeFailed(false);
                          loadFullTree();
                        }}
                      >
                        {t('pane.retryLoadChapters')}
                      </QButton>
                    </>
                  ) : (
                    <QPendingSpinner pending variant="inline" label={t('pane.loadingChapters')} />
                  )}
                </div>
              )}
            </div>
          </div>
        );
      })}

      {shelves.excluded.length > 0 && (
        <div role="group" aria-labelledby="excluded-section-title" className={styles.bookFolder}>
          <div className={styles.bookFolderHead} data-testid="excluded-section">
            <button
              type="button"
              id="excluded-section-title"
              className={styles.bookFolderSelect}
              aria-expanded={excludedOpen}
              aria-controls="excluded-section-panel"
              data-testid="excluded-section-toggle"
              onClick={() => setExcludedOpen((v) => !v)}
            >
              <span className={styles.bookFolderChevronIcon} aria-hidden="true">
                <ChevronRight size={13} />
              </span>
              <EyeOff size={13} aria-hidden="true" />
              <span className={styles.bookFolderTitle}>
                {t('pane.excludedSection', { count: shelves.excluded.length })}
              </span>
            </button>
          </div>
          <div id="excluded-section-panel" className={styles.bookFolderBody} hidden={!excludedOpen}>
            {excludedOpen && (
              <QTree
                items={excludedItems}
                renderItem={renderExcludedItem}
                ariaLabel={t('pane.excludedSection', { count: shelves.excluded.length })}
                value={selectedVolId === null ? selectedValue : null}
                testId="excluded-tree"
                onChange={NOOP_SELECT}
                onActivate={activateRow}
              />
            )}
          </div>
        </div>
      )}
    </div>
  );
}

interface ChapterRowProps {
  node: NodeSummary;
  /** Tree value, unique across every folder. */
  rowKey: string;
  excluded: boolean;
  /** Show the "Excluded" badge (the single-book tree; folders list exclusions apart). */
  badge: boolean;
  cont: boolean;
  words: number;
  /** First page in the compiled book, shown in place of `words` when known. */
  startPage: number | null;
  active: boolean;
  boilerplate: boolean;
  /** A title page from the source, left out because Quire prints its own. */
  sourceTitlePage: boolean;
  pending: boolean;
  matchCount: number | null;
  muteZeroMatch: boolean;
  toggleRef: ReturnType<typeof useMovedChapterFocus>;
  onToggleExclude: (nodeId: number, exclude: boolean) => Promise<void>;
}

/**
 * One chapter or container row. Memoised on plain props, so selecting a chapter re-renders the
 * two rows whose `active` flips, not every row of every open folder.
 */
const ChapterRow = memo(function ChapterRow({
  node,
  rowKey,
  excluded,
  badge,
  cont,
  words,
  startPage,
  active,
  boilerplate,
  sourceTitlePage,
  pending,
  matchCount,
  muteZeroMatch,
  toggleRef,
  onToggleExclude,
}: ChapterRowProps) {
  const { t, formatNumber } = useI18n();
  const isContainer = node.children.length > 0;
  return (
    <QTreeItem
      value={rowKey}
      label={nodeDisplayTitle(node)}
      branch={isContainer}
      active={active}
      testId={rowTestId(node, rowKey)}
      leading={
        isContainer ? (
          <FolderTree size={13} aria-hidden="true" />
        ) : (
          <span className={`${styles.treeLeafIcon} ${excluded ? styles.treeLeafIconExcluded : ''}`}>
            <FileText size={13} aria-hidden="true" />
          </span>
        )
      }
      trailing={
        <span className={styles.treeTrailing}>
          {cont && <span className={styles.treeContTag}>{t('pane.continuedTag')}</span>}
          {excluded && badge && (
            <span className={styles.treeExcludedTag}>
              <span className="q-sr-only"> · </span>
              <QBadge
                tone="neutral"
                className={styles.treeTag}
                testId={`excluded-badge-${node.id}`}
                title={sourceTitlePage ? t('pane.excludedTitlePageTip') : undefined}
                focusable={sourceTitlePage}
              >
                <span className={styles.treeTagText}>{t('pane.excludedTag')}</span>
              </QBadge>
            </span>
          )}
          {boilerplate && !excluded && (
            <>
              <span className="q-sr-only"> · </span>
              <QBadge tone="warn" className={styles.treeTag}>
                <span className={styles.treeTagText}>{t('pane.boilerplateTag')}</span>
              </QBadge>
            </>
          )}
          <span className="q-sr-only"> · </span>
          {matchCount !== null && matchCount > 0 ? (
            <QBadge tone="accent" testId={`tree-match-badge-${node.id}`}>
              {formatNumber(matchCount, 0)}
            </QBadge>
          ) : (
            <span
              className={`${styles.nodeMeta} ${styles.treeWords} ${excluded ? styles.nodeMetaExcluded : ''} ${muteZeroMatch ? styles.treeZeroMatch : ''}`}
            >
              {startPage !== null
                ? t('canvas.pageNum', { page: formatNumber(startPage, 0) })
                : formatNumber(words, 0)}
            </span>
          )}
          {!cont && (
            // The tree activates a row on Enter, Space and pointer presses: the menu keeps its own.
            <span
              className={`${styles.rowMenu} ${active ? styles.rowMenuActive : ''}`}
              onPointerDown={(e) => e.stopPropagation()}
              onClick={(e) => e.stopPropagation()}
              onKeyDown={(e) => {
                if (e.key === 'Enter' || e.key === ' ') e.stopPropagation();
              }}
            >
              <SectionMenu nodeId={node.id} title={nodeDisplayTitle(node)} surface="row" />
            </span>
          )}
          {!isContainer && (
            <button
              ref={toggleRef}
              type="button"
              value={node.id}
              role="checkbox"
              aria-checked={!excluded}
              className={`${styles.treeExcludeBtn} ${!excluded ? styles.treeExcludeBtnChecked : ''}`}
              aria-label={t('pane.includeChapterAria', { title: nodeDisplayTitle(node) })}
              aria-busy={pending ? true : undefined}
              aria-disabled={pending || undefined}
              data-q-tip={excluded ? t('pane.includeChapterTip') : t('pane.excludeChapterTip')}
              data-testid={`toggle-exclude-${node.id}`}
              onPointerDown={(e) => e.stopPropagation()}
              onKeyDown={(e) => {
                if (e.key === 'Enter' || e.key === ' ') {
                  e.preventDefault();
                  e.stopPropagation();
                  void onToggleExclude(node.id, !excluded);
                }
              }}
              onClick={(e) => {
                e.stopPropagation();
                void onToggleExclude(node.id, !excluded);
              }}
            >
              <span className={styles.treeExcludeBox}>
                <Check size={12} aria-hidden="true" className={styles.treeExcludeMark} />
              </span>
            </button>
          )}
        </span>
      }
    />
  );
});
