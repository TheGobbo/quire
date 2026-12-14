import {
  ChevronDown,
  ChevronRight,
  Image as ImageIcon,
  PanelLeft,
  Quote,
  RefreshCw,
  Replace,
  Type,
  X,
} from '@/ui/icons';
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type {
  ReplaceReport,
  ReplaceTextOptions,
  SmartRule,
  SmartTypographyOptions,
  TypographyCleanReport,
  TypographyDiffSample,
} from '@/client/types';
import { useI18n } from '@/i18n';
import { findNodeDisplayTitle } from '@/state/structureTree';
import { useStudioShallow, useStudioStoreApi } from '@/state/studioStore';
import {
  QBadge,
  QButton,
  QCheckbox,
  QPendingSpinner,
  QWindowedList,
  type QWindowedListHandle,
  useDelayedPending,
  useSingleFlightDryRun,
} from '@/ui';
import {
  buildChapterMarks,
  buildContainerPathMap,
  buildNodeMatchCounts,
  buildOccurrenceList,
  buildReviewGroups,
  chapterMarksAction,
  createApplyEpoch,
  collectOccurrenceKeys,
  extractSampleOccurrences,
  fetchAllSamplePages,
  formatRulePair,
  isGlyphChange,
  parseOccurrenceKey,
  pruneSkippedKeysForNode,
  pruneSkippedKeysForNodes,
  type ReviewGroupRow,
  type ReviewTreeRow,
  skippedNodeIds,
  SMART_RULES,
  visibleWhitespace,
} from './editReviewModel';
import { EditRulesPane } from './EditRulesPane';
import styles from './EditReview.module.css';

const GROUP_PAGE_SIZE = 20;
/** The core's sample window cap: whole-node reads (marks, skip validation) page at this size. */
const NODE_PAGE_SIZE = 200;
const GROUP_ROW_HEIGHT = 38;
const CHANGE_ROW_HEIGHT = 36;

type SmartQuery = Omit<SmartTypographyOptions, 'dryRun' | 'samples'>;
type FindQuery = Omit<ReplaceTextOptions, 'dryRun' | 'samples'>;
type RescanScope = readonly number[] | 'all' | null;

interface SmartScanData {
  kind: 'smart';
  query: SmartQuery;
  report: TypographyCleanReport;
  state_version: number;
  rescanScope: RescanScope;
}

interface FindScanData {
  kind: 'find';
  query: FindQuery;
  report: ReplaceReport;
  state_version: number;
  rescanScope: RescanScope;
}

type ScanData = SmartScanData | FindScanData;

interface LoadedNodePage {
  scanKey: string;
  samples: TypographyDiffSample[];
  total: number;
  loading: boolean;
}

export interface EditReviewBodyProps {
  mode: 'smart' | 'find';
  onClose: () => void;
  /** Mounts `EditRulesPane` inline above the list (for narrow/phone sheets without a docked LeftPane). */
  showInlineRules?: boolean;
  /** Phone full-sheet layout: header is owned by `QSheet`, Rule Line drills into Rules view, row taps peek. */
  phoneMode?: boolean;
  /** When `phoneMode` is true, renders the Rules sub-view inside the sheet body while keeping the same pinned footer. */
  rulesView?: boolean;
  /** Opens the Rules sub-view from the 44px Rule Line button in `phoneMode`. */
  onOpenRules?: () => void;
  /** External rescan counter bumped by the phone `QSheet` header Rescan button. */
  rescanRequest?: number;
  /** Reports delayed pending state so the phone `QSheet` header Rescan button shows a spinner. */
  onScanPendingChange?: (pending: boolean) => void;
  /** Initial expanded chapter node IDs restored across phone peek/return. */
  initialOpenNodes?: ReadonlySet<number> | null;
  /** Notifies parent when expanded chapter node IDs change (preserved across phone peek/return). */
  onOpenNodesChange?: (nodes: ReadonlySet<number>) => void;
  /** Called in `phoneMode` after jumping to a match/draft so the sheet steps aside into the Return bar. */
  onJumpPeek?: () => void;
}

/**
 * Shell-agnostic Edit Proofing Review body (`DA-10`).
 * Renders the center Review column (or phone sheet body) for Smart Typography and Find & Replace,
 * backed by `useSingleFlightDryRun`, `QWindowedList`, per-change skip/only, and exact inline marks.
 */
export function EditReviewBody({
  mode,
  onClose,
  showInlineRules = false,
  phoneMode = false,
  rulesView = false,
  onOpenRules,
  rescanRequest = 0,
  onScanPendingChange,
  initialOpenNodes = null,
  onOpenNodesChange,
  onJumpPeek,
}: EditReviewBodyProps) {
  const { t, tp, formatNumber } = useI18n();
  const storeApi = useStudioStoreApi();
  const {
    structure,
    projectGen,
    diagnostics,
    volumeSettings,
    selectedNodeId,
    activeChapter,
    leftPaneOpen,
    setLeftPaneOpen,
    textDrafts,
    editTool,
    patchEditTool,
    applySmartTypography,
    replaceText,
    jumpToBlock,
    jumpToTextDraft,
  } = useStudioShallow((s) => ({
    structure: s.structure,
    projectGen: s.projectGen,
    diagnostics: s.diagnostics,
    volumeSettings: s.volumeSettings,
    selectedNodeId: s.selectedNodeId,
    activeChapter: s.activeChapter,
    leftPaneOpen: s.leftPaneOpen,
    setLeftPaneOpen: s.setLeftPaneOpen,
    textDrafts: s.textDrafts,
    editTool: s.editTool,
    patchEditTool: s.patchEditTool,
    applySmartTypography: s.applySmartTypography,
    replaceText: s.replaceText,
    jumpToBlock: s.jumpToBlock,
    jumpToTextDraft: s.jumpToTextDraft,
  }));

  const textDraftCount = Object.keys(textDrafts).length;
  const bookDir = volumeSettings?.layout.text_direction ?? 'ltr';
  const activeNodeId = activeChapter?.node_id ?? selectedNodeId;
  const scopeNode = editTool.currentChapterOnly ? activeNodeId : null;

  const [applying, setApplying] = useState(false);
  const applyingRef = useRef(false);
  const [manualRescan, setManualRescan] = useState(0);
  const [openNodes, setOpenNodes] = useState<ReadonlySet<number>>(
    () =>
      initialOpenNodes
        ? new Set(initialOpenNodes)
        : new Set(activeNodeId !== null ? [activeNodeId] : []),
  );
  const [nodePages, setNodePages] = useState<Record<number, LoadedNodePage>>({});
  const [visibleFirst, setVisibleFirst] = useState(0);
  const listRef = useRef<QWindowedListHandle | null>(null);
  const restoredScrollRef = useRef(false);
  const lastPeekSigRef = useRef('');
  const lastRescanTokenRef = useRef(editTool.rescanToken);
  const lastManualRescanRef = useRef(0);
  const lastExternalRescanRef = useRef(rescanRequest);
  const pendingRescanScopeRef = useRef<Set<number> | 'all' | null>(null);
  const validatedScanKeyRef = useRef<string>('');

  useEffect(() => {
    if (rescanRequest !== lastExternalRescanRef.current) {
      lastExternalRescanRef.current = rescanRequest;
      setManualRescan((n) => n + 1);
    }
  }, [rescanRequest]);

  useEffect(() => {
    onOpenNodesChange?.(openNodes);
  }, [openNodes, onOpenNodesChange]);

  const mountedRef = useRef(true);
  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  const enabledRulesKey = editTool.enabledRules.join(',');

  const dryRun = useSingleFlightDryRun<
    | { mode: 'smart'; query: SmartQuery; silent: boolean; rescanScope: RescanScope }
    | { mode: 'find'; query: FindQuery; silent: boolean; rescanScope: RescanScope },
    ScanData | null
  >({
    generation: projectGen,
    execute: async (arg) => {
      const prevSummary = arg.silent ? storeApi.getState().dryRunSummary : null;
      if (arg.mode === 'smart') {
        const report = await applySmartTypography({
          ...arg.query,
          dryRun: true,
          samples: { limit: 0 },
        });
        if (arg.silent && storeApi.getState().projectGen === projectGen) {
          storeApi.setState({ dryRunSummary: prevSummary });
        }
        if (!report) return null;
        return {
          kind: 'smart',
          query: arg.query,
          report,
          state_version: report.state_version,
          rescanScope: arg.rescanScope,
        };
      }
      const report = await replaceText({
        ...arg.query,
        dryRun: true,
        samples: { limit: 0 },
      });
      if (arg.silent && storeApi.getState().projectGen === projectGen) {
        storeApi.setState({ dryRunSummary: prevSummary });
      }
      if (!report) return null;
      return {
        kind: 'find',
        query: arg.query,
        report,
        state_version: report.state_version,
        rescanScope: arg.rescanScope,
      };
    },
  });

  const showRescanSpinner = useDelayedPending(dryRun.pending, 400);

  useEffect(() => {
    onScanPendingChange?.(showRescanSpinner);
  }, [showRescanSpinner, onScanPendingChange]);

  // Trigger single-flight dry run on query/filter/scope/rescan changes.
  useEffect(() => {
    if (!structure) return;
    const isAutoRescan = editTool.rescanToken !== lastRescanTokenRef.current;
    lastRescanTokenRef.current = editTool.rescanToken;
    const isManualRescan = manualRescan !== lastManualRescanRef.current;
    lastManualRescanRef.current = manualRescan;

    if (isManualRescan) {
      pendingRescanScopeRef.current = 'all';
    } else if (isAutoRescan) {
      if (editTool.rescanNodeId === null) {
        pendingRescanScopeRef.current = 'all';
      } else if (pendingRescanScopeRef.current !== 'all') {
        const set = pendingRescanScopeRef.current ?? new Set<number>();
        set.add(editTool.rescanNodeId);
        pendingRescanScopeRef.current = set;
      }
    }

    if (mode === 'find' && !editTool.findQuery) {
      pendingRescanScopeRef.current = null;
      dryRun.reset();
      patchEditTool({
        nodeMatchCounts: {},
        activeChapterMarks: {},
        findTotalCount: null,
        findScannedQuery: '',
        findScannedReplacement: '',
        scanPending: false,
      });
      return;
    }

    const delay = isAutoRescan ? 400 : mode === 'find' ? 180 : 0;
    const timer = window.setTimeout(() => {
      const pendingScope = pendingRescanScopeRef.current;
      pendingRescanScopeRef.current = null;
      const rescanScope: RescanScope =
        pendingScope === 'all'
          ? 'all'
          : pendingScope && pendingScope.size > 0
            ? Array.from(pendingScope)
            : null;
      if (mode === 'smart') {
        const rules =
          editTool.enabledRules.length === SMART_RULES.length ? undefined : [...editTool.enabledRules];
        dryRun.run({
          mode: 'smart',
          query: {
            scopeNodeIds: scopeNode !== null ? [scopeNode] : undefined,
            rules,
          },
          silent: isAutoRescan,
          rescanScope,
        });
      } else {
        dryRun.run({
          mode: 'find',
          query: {
            scopeNodeIds: scopeNode !== null ? [scopeNode] : undefined,
            find: editTool.findQuery,
            replace: editTool.replaceText,
            caseSensitive: editTool.caseSensitive,
            wholeWord: editTool.wholeWord,
            includeTitles: editTool.includeTitles,
          },
          silent: isAutoRescan,
          rescanScope,
        });
      }
    }, delay);
    return () => window.clearTimeout(timer);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [
    structure,
    mode,
    scopeNode,
    enabledRulesKey,
    editTool.findQuery,
    editTool.replaceText,
    editTool.caseSensitive,
    editTool.wholeWord,
    editTool.includeTitles,
    editTool.rescanToken,
    editTool.rescanNodeId,
    manualRescan,
  ]);

  const scan = dryRun.data && dryRun.data.kind === mode ? dryRun.data : null;

  // Sync scan summary, rule counts, per-rule examples, and node match badges into store.
  useEffect(() => {
    if (!scan) {
      patchEditTool({ scanPending: dryRun.pending });
      return;
    }
    if (scan.kind === 'smart') {
      const counts = buildNodeMatchCounts(scan.report.by_node);
      const prevByRule = storeApi.getState().editTool.smartByRule;
      const nextByRule: Partial<Record<SmartRule, number>> = { ...prevByRule };
      const ranRules = scan.query.rules ?? SMART_RULES;
      for (const r of ranRules) {
        nextByRule[r] = scan.report.by_rule?.[r] ?? 0;
      }
      const nextExamples = {
        ...storeApi.getState().editTool.smartRuleExamples,
        ...(scan.report.first_sample_by_rule ?? {}),
      };
      patchEditTool({
        nodeMatchCounts: counts,
        smartByRule: nextByRule,
        smartRuleExamples: nextExamples,
        scanPending: dryRun.pending,
      });
    } else {
      const counts = buildNodeMatchCounts(scan.report.by_node);
      patchEditTool({
        nodeMatchCounts: counts,
        findTotalCount: scan.report.replacements,
        findScannedQuery: scan.query.find,
        findScannedReplacement: scan.query.replace,
        scanPending: dryRun.pending,
      });
    }
  }, [scan, dryRun.pending, patchEditTool, storeApi]);

  const scanKey = scan
    ? `${scan.kind}:${scan.state_version}:${JSON.stringify(scan.query)}:${editTool.activeRuleFilter}`
    : '';

  const groups = useMemo<ReviewGroupRow[]>(
    () => (scan ? buildReviewGroups(scan.report.by_node) : []),
    [scan],
  );

  const groupById = useMemo(() => new Map(groups.map((g) => [g.nodeId, g])), [groups]);

  const fetchNodeSamples = useCallback(
    async (
      nodeId: number,
      offset: number,
      limit = GROUP_PAGE_SIZE,
    ): Promise<{ samples: TypographyDiffSample[]; total: number } | null> => {
      if (!scan) return null;
      // A chapter scope expands a part without prose into its children. Keep the original
      // scope for containers and let the sample window select the exact node.
      const scopeNodeIds = groupById.get(nodeId)?.isContainer ? scan.query.scopeNodeIds : [nodeId];
      const prevSummary = storeApi.getState().dryRunSummary;
      let res: TypographyCleanReport | ReplaceReport | null;
      if (scan.kind === 'smart') {
        if (scan.query.rules && scan.query.rules.length === 0) return { samples: [], total: 0 };
        res = await applySmartTypography({
          ...scan.query,
          scopeNodeIds,
          dryRun: true,
          samples: { node_id: nodeId, offset, limit },
        });
      } else {
        res = await replaceText({
          ...scan.query,
          scopeNodeIds,
          dryRun: true,
          samples: { node_id: nodeId, offset, limit },
        });
      }
      // Keep dryRunSummary reflecting the full-scope scan rather than a single chapter page.
      if (storeApi.getState().projectGen === projectGen) {
        storeApi.setState({ dryRunSummary: prevSummary });
      }
      if (!res) return null;
      return {
        samples: res.samples,
        total: res.samples_total ?? res.samples.length,
      };
    },
    [scan, groupById, applySmartTypography, replaceText, storeApi, projectGen],
  );

  // Prune stale occurrence skip keys whenever a fresh scan/rescan finishes, rebuilding the valid
  // occurrence key set for every affected node so shifted or vanished skips never target wrong matches.
  useEffect(() => {
    if (!scan || !scanKey) return;
    const validationKey = `${scanKey}:${scan.rescanScope === 'all' ? 'all' : scan.rescanScope?.join(',') ?? ''}`;
    if (validatedScanKeyRef.current === validationKey) return;
    validatedScanKeyRef.current = validationKey;

    const currentSkipped = storeApi.getState().editTool.skippedKeys;
    if (currentSkipped.length === 0) return;

    const nodesWithSkips = skippedNodeIds(currentSkipped);
    const scopeSet =
      scan.rescanScope === 'all' || scan.rescanScope === null
        ? null
        : new Set(scan.rescanScope);

    const immediateEmpty = new Map<number, ReadonlySet<string>>();
    const toValidate: number[] = [];
    for (const nid of nodesWithSkips) {
      if (!groupById.has(nid)) {
        immediateEmpty.set(nid, new Set());
      } else if (scopeSet === null || scopeSet.has(nid)) {
        toValidate.push(nid);
      }
    }

    const resolveChapterTitle = (nodeId: number): string | null =>
      groupById.get(nodeId)?.title ??
      (structure ? findNodeDisplayTitle(structure.tree, nodeId) : null);

    if (immediateEmpty.size > 0) {
      const pruned = pruneSkippedKeysForNodes(
        storeApi.getState().editTool.skippedKeys,
        immediateEmpty,
      );
      if (pruned.prunedCount > 0) {
        patchEditTool({
          skippedKeys: pruned.nextSkipped,
          skipsResetChapter: resolveChapterTitle(pruned.prunedNodeIds[0]),
        });
      }
    }

    if (toValidate.length === 0) return;
    let cancelled = false;
    void (async () => {
      const validByNode = new Map<number, ReadonlySet<string> | null>();
      for (const nid of toValidate) {
        const allSamples = await fetchAllSamplePages(
          (offset) => fetchNodeSamples(nid, offset, NODE_PAGE_SIZE),
          () => cancelled || !mountedRef.current,
        );
        if (cancelled || !mountedRef.current) return;
        if (allSamples) {
          validByNode.set(nid, collectOccurrenceKeys(allSamples));
        }
      }
      if (cancelled || !mountedRef.current || validByNode.size === 0) return;
      const latestSkipped = storeApi.getState().editTool.skippedKeys;
      const pruned = pruneSkippedKeysForNodes(latestSkipped, validByNode);
      if (pruned.prunedCount > 0) {
        patchEditTool({
          skippedKeys: pruned.nextSkipped,
          skipsResetChapter: resolveChapterTitle(pruned.prunedNodeIds[0]),
        });
      }
    })();

    return () => {
      cancelled = true;
    };
  }, [scan, scanKey, groupById, structure, fetchNodeSamples, patchEditTool, storeApi]);

  // Load samples for every open chapter group whenever scanKey or openNodes changes.
  useEffect(() => {
    if (!scan || !scanKey) return;
    let cancelled = false;
    const toLoad = groups
      .map((g) => g.nodeId)
      .filter((nid) => {
        if (!openNodes.has(nid)) return false;
        const existing = nodePages[nid];
        return !existing || existing.scanKey !== scanKey;
      });
    if (toLoad.length === 0) return;

    for (const nodeId of toLoad) {
      void fetchNodeSamples(nodeId, 0).then((page) => {
        if (cancelled || !mountedRef.current || !page) return;
        setNodePages((prev) => ({
          ...prev,
          [nodeId]: {
            scanKey,
            samples: page.samples,
            total: page.total,
            loading: false,
          },
        }));
      });
    }
    return () => {
      cancelled = true;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [scanKey, openNodes, groups, fetchNodeSamples]);

  // Text view marks every change of the active chapter, so it reads the whole chapter, not the
  // review list's first page.
  const [chapterSamples, setChapterSamples] = useState<{
    key: string;
    nodeId: number;
    samples: TypographyDiffSample[];
  } | null>(null);
  const chapterSamplesKey = scan && scanKey && activeNodeId !== null ? `${activeNodeId}:${scanKey}` : null;
  // An apply keeps the scan key until the rescan, so a read already in flight is fenced by it.
  const [applyEpoch] = useState(createApplyEpoch);
  useEffect(() => {
    if (chapterSamplesKey === null || activeNodeId === null) return;
    let cancelled = false;
    const appliedSince = applyEpoch.guard();
    const stale = () => cancelled || appliedSince() || !mountedRef.current;
    void fetchAllSamplePages(
      (offset) => fetchNodeSamples(activeNodeId, offset, NODE_PAGE_SIZE),
      stale,
    ).then((samples) => {
      if (stale() || !samples) return;
      setChapterSamples({ key: chapterSamplesKey, nodeId: activeNodeId, samples });
    });
    return () => {
      cancelled = true;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [chapterSamplesKey]);

  useEffect(() => {
    const action = chapterMarksAction(chapterSamples, chapterSamplesKey, activeNodeId);
    if (action === 'clear') {
      patchEditTool({ activeChapterMarks: {} });
      return;
    }
    if (action === 'keep' || !chapterSamples) return;
    patchEditTool({
      activeChapterMarks: buildChapterMarks(
        chapterSamples.samples,
        activeNodeId,
        editTool.currentOccurrenceKey,
        new Set(editTool.skippedKeys),
      ),
    });
  }, [
    chapterSamplesKey,
    chapterSamples,
    activeNodeId,
    editTool.currentOccurrenceKey,
    editTool.skippedKeys,
    patchEditTool,
  ]);

  const skippedSet = useMemo(() => new Set(editTool.skippedKeys), [editTool.skippedKeys]);
  const containerPaths = useMemo(
    () => buildContainerPathMap(structure?.tree ?? []),
    [structure?.tree],
  );
  const chapterMetricsMap = useMemo(() => {
    const map = new Map<number, string>();
    for (const c of diagnostics?.chapters ?? []) {
      map.set(
        c.node_id,
        c.start_page === c.end_page
          ? t('canvas.pageNum', { page: c.start_page })
          : t('canvas.pageRange', { pages: `${c.start_page}–${c.end_page}` }),
      );
    }
    return map;
  }, [diagnostics?.chapters, t]);

  // Build flattened virtualized tree rows (`group` / `loading` / `change` / `more`).
  const treeRows = useMemo<ReviewTreeRow[]>(() => {
    const rows: ReviewTreeRow[] = [];
    for (const g of groups) {
      const open = openNodes.has(g.nodeId);
      const skippedInGroup = editTool.skippedKeys.filter((k) =>
        k.startsWith(`${g.nodeId}:`),
      ).length;
      rows.push({
        kind: 'group',
        key: `group-${g.nodeId}`,
        nodeId: g.nodeId,
        title: g.title,
        count: g.count,
        skippedInGroup,
        open,
        containerPath: containerPaths.get(g.nodeId) ?? null,
      });
      if (!open) continue;
      const page = nodePages[g.nodeId];
      if (!page || page.scanKey !== scanKey || (page.loading && page.samples.length === 0)) {
        rows.push({ kind: 'loading', key: `loading-${g.nodeId}`, nodeId: g.nodeId });
        continue;
      }
      for (const sample of page.samples) {
        const occs = extractSampleOccurrences(sample);
        for (const item of occs) {
          if (
            mode === 'smart' &&
            editTool.activeRuleFilter !== 'all' &&
            item.rule &&
            item.rule !== editTool.activeRuleFilter
          ) {
            continue;
          }
          rows.push({
            kind: 'change',
            key: `change-${item.key}`,
            item,
            skipped: skippedSet.has(item.key),
          });
        }
      }
      if (!page.loading && page.samples.length < page.total) {
        rows.push({
          kind: 'more',
          key: `more-${g.nodeId}`,
          nodeId: g.nodeId,
          remaining: page.total - page.samples.length,
        });
      }
    }
    return rows;
  }, [groups, openNodes, nodePages, scanKey, skippedSet, editTool.skippedKeys, editTool.activeRuleFilter, mode, containerPaths]);

  // Restore saved list scroll offset when returning from phone peek once rows are populated.
  useEffect(() => {
    if (!phoneMode || rulesView || restoredScrollRef.current || treeRows.length === 0) return;
    const savedTop = storeApi.getState().editTool.listScrollTop;
    restoredScrollRef.current = true;
    if (savedTop <= 0) return;
    const frame = window.requestAnimationFrame(() => {
      const el = listRef.current?.element;
      if (el) el.scrollTop = savedTop;
    });
    return () => window.cancelAnimationFrame(frame);
  }, [phoneMode, rulesView, treeRows.length, storeApi]);

  // Keep ordered visible occurrences synced in store so the phone Return bar can step Prev/Next.
  useEffect(() => {
    if (!phoneMode) return;
    const nextItems: Array<{ key: string; nodeId: number; blockIndex: number | null }> = [];
    for (const row of treeRows) {
      if (row.kind === 'change') {
        nextItems.push({
          key: row.item.key,
          nodeId: row.item.nodeId,
          blockIndex: row.item.blockIndex,
        });
      }
    }
    const sig = `${nextItems.length}:${nextItems[0]?.key ?? ''}:${nextItems[nextItems.length - 1]?.key ?? ''}`;
    if (sig === lastPeekSigRef.current) return;
    lastPeekSigRef.current = sig;
    patchEditTool({ peekItems: nextItems });
  }, [phoneMode, treeRows, patchEditTool]);

  // Sticky group header when scrolled inside an expanded chapter.
  const stickyGroup = useMemo(() => {
    if (visibleFirst <= 0 || treeRows.length === 0) return null;
    const firstRow = treeRows[Math.min(visibleFirst, treeRows.length - 1)];
    if (!firstRow || firstRow.kind === 'group') return null;
    for (let i = Math.min(visibleFirst, treeRows.length - 1); i >= 0; i--) {
      const row = treeRows[i];
      if (row.kind === 'group') return row;
    }
    return null;
  }, [treeRows, visibleFirst]);

  const toggleGroup = useCallback((nodeId: number) => {
    setOpenNodes((prev) => {
      const next = new Set(prev);
      if (!next.delete(nodeId)) next.add(nodeId);
      return next;
    });
  }, []);

  const loadMoreForNode = useCallback(
    async (nodeId: number) => {
      const cur = nodePages[nodeId];
      if (!cur || cur.loading) return;
      setNodePages((prev) => ({
        ...prev,
        [nodeId]: { ...cur, loading: true },
      }));
      const fetched = await fetchNodeSamples(nodeId, cur.samples.length);
      if (!mountedRef.current) return;
      if (fetched) {
        setNodePages((prev) => {
          const latest = prev[nodeId];
          if (!latest || latest.scanKey !== scanKey) return prev;
          return {
            ...prev,
            [nodeId]: {
              scanKey,
              samples: [...latest.samples, ...fetched.samples],
              total: fetched.total,
              loading: false,
            },
          };
        });
      } else {
        setNodePages((prev) => ({
          ...prev,
          [nodeId]: { ...cur, loading: false },
        }));
      }
    },
    [nodePages, fetchNodeSamples, scanKey],
  );

  const toggleSkipOccurrence = useCallback(
    (key: string, include: boolean) => {
      const cur = storeApi.getState().editTool.skippedKeys;
      const next = include ? cur.filter((k) => k !== key) : cur.includes(key) ? cur : [...cur, key];
      patchEditTool({ skippedKeys: next, skipsResetChapter: null });
    },
    [patchEditTool, storeApi],
  );

  const scanCurrent = useMemo(() => {
    if (!scan) return false;
    if (scan.kind === 'smart') {
      const scannedRules = scan.query.rules ?? SMART_RULES;
      return (
        (scan.query.scopeNodeIds?.[0] ?? null) === scopeNode &&
        scannedRules.length === editTool.enabledRules.length &&
        editTool.enabledRules.every((r) => scannedRules.includes(r))
      );
    }
    return (
      scan.query.find === editTool.findQuery &&
      scan.query.replace === editTool.replaceText &&
      scan.query.caseSensitive === editTool.caseSensitive &&
      scan.query.wholeWord === editTool.wholeWord &&
      scan.query.includeTitles === editTool.includeTitles &&
      (scan.query.scopeNodeIds?.[0] ?? null) === scopeNode
    );
  }, [
    scan,
    scopeNode,
    editTool.enabledRules,
    editTool.findQuery,
    editTool.replaceText,
    editTool.caseSensitive,
    editTool.wholeWord,
    editTool.includeTitles,
  ]);

  const totalRawChanges = scan
    ? scan.kind === 'smart'
      ? scan.report.substitutions
      : scan.report.replacements
    : 0;
  const totalItems = scan
    ? scan.kind === 'smart'
      ? (scan.report.samples_total ?? scan.report.blocks_modified + scan.report.titles_modified)
      : (scan.report.samples_total ?? 0)
    : null;
  const skippedCount = editTool.skippedKeys.length;
  const includedCount = Math.max(0, totalRawChanges - skippedCount);

  const runApply = useCallback(
    async (fn: () => Promise<TypographyCleanReport | ReplaceReport | null>) => {
      if (applyingRef.current) return null;
      applyingRef.current = true;
      setApplying(true);
      try {
        const res = await fn();
        // The applied text no longer matches the scan, so Text view drops its marks until the
        // rescan reads the new text.
        if (res && mountedRef.current) {
          applyEpoch.bump();
          setChapterSamples(null);
          patchEditTool({ activeChapterMarks: {} });
        }
        return res;
      } finally {
        applyingRef.current = false;
        setApplying(false);
      }
    },
    [applyEpoch, patchEditTool],
  );

  const applyScope = useCallback(
    (targetNodeId: number | undefined, closeAfter: boolean) => {
      if (!scan || !scanCurrent) return;
      const target = targetNodeId === undefined ? null : groupById.get(targetNodeId);
      if (targetNodeId !== undefined && !target) return;

      void runApply(async () => {
        const options = { expectedStateVersion: scan.state_version, dryRun: false };
        const skip = buildOccurrenceList(editTool.skippedKeys, targetNodeId);
        let selection;
        if (target?.isContainer) {
          // Applying a part's own edits must never apply the chapters underneath it.
          const samples = await fetchAllSamplePages(
            (offset) => fetchNodeSamples(target.nodeId, offset, NODE_PAGE_SIZE),
            () => !mountedRef.current || storeApi.getState().projectGen !== projectGen,
          );
          if (!samples) return null;
          const included = [...collectOccurrenceKeys(samples)].filter((key) => !skippedSet.has(key));
          const only = buildOccurrenceList(included, target.nodeId);
          if (!only.length) return null;
          selection = { only };
        } else {
          selection = {
            scopeNodeIds: target ? [target.nodeId] : scan.query.scopeNodeIds,
            skip: skip.length > 0 ? skip : undefined,
          };
        }
        return scan.kind === 'smart'
          ? applySmartTypography({ ...scan.query, ...selection, ...options })
          : replaceText({ ...scan.query, ...selection, ...options });
      }).then((res) => {
        if (!mountedRef.current) return;
        if (!res) {
          // On stale_preview or refused apply, refresh the scan so counts stay accurate.
          setManualRescan((n) => n + 1);
          return;
        }
        if (targetNodeId !== undefined) {
          // Preserve skips in other chapters; prune skips in the applied chapter.
          const { nextSkipped, prunedCount } = pruneSkippedKeysForNode(
            storeApi.getState().editTool.skippedKeys,
            targetNodeId,
            null,
          );
          patchEditTool({
            skippedKeys: nextSkipped,
            skipsResetChapter: prunedCount > 0 ? target?.title ?? null : null,
          });
        } else {
          patchEditTool({ skippedKeys: [], skipsResetChapter: null });
        }
        if (closeAfter) {
          onClose();
        } else {
          setManualRescan((n) => n + 1);
        }
      });
    },
    [
      scan,
      scanCurrent,
      editTool.skippedKeys,
      groupById,
      projectGen,
      fetchNodeSamples,
      skippedSet,
      runApply,
      applySmartTypography,
      replaceText,
      storeApi,
      patchEditTool,
      onClose,
    ],
  );

  const applySingleOccurrence = useCallback(
    (itemKey: string, nodeId: number) => {
      if (!scan || !scanCurrent) return;
      const occ = parseOccurrenceKey(itemKey);
      if (!occ) return;
      const nodeTitle = groupById.get(nodeId)?.title ?? null;

      void runApply(() => {
        if (scan.kind === 'smart') {
          return applySmartTypography({
            ...scan.query,
            only: [occ],
            expectedStateVersion: scan.state_version,
            dryRun: false,
          });
        }
        return replaceText({
          ...scan.query,
          only: [occ],
          expectedStateVersion: scan.state_version,
          dryRun: false,
        });
      }).then((res) => {
        if (!mountedRef.current) return;
        if (res) {
          const { nextSkipped, prunedCount } = pruneSkippedKeysForNode(
            storeApi.getState().editTool.skippedKeys,
            nodeId,
            null,
          );
          patchEditTool({
            skippedKeys: nextSkipped,
            skipsResetChapter: prunedCount > 0 ? nodeTitle : null,
          });
        }
        setManualRescan((n) => n + 1);
      });
    },
    [
      scan,
      scanCurrent,
      groupById,
      runApply,
      applySmartTypography,
      replaceText,
      storeApi,
      patchEditTool,
    ],
  );

  const renderGroupRow = (row: Extract<ReviewTreeRow, { kind: 'group' }>, isSticky = false) => {
    const pageRange = chapterMetricsMap.get(row.nodeId) ?? null;
    const chapterIncluded = Math.max(0, row.count - row.skippedInGroup);
    return (
      <div
        className={styles.groupRow}
        role={isSticky ? undefined : 'treeitem'}
        aria-expanded={isSticky ? undefined : row.open}
        aria-level={isSticky ? undefined : 1}
        data-q-tip={row.containerPath ?? undefined}
      >
        <button
          type="button"
          className={styles.groupToggle}
          aria-expanded={row.open}
          data-testid={isSticky ? undefined : `edit-group-${row.nodeId}`}
          onClick={() => toggleGroup(row.nodeId)}
        >
          {row.open ? (
            <ChevronDown size={13} aria-hidden="true" />
          ) : (
            <ChevronRight size={13} aria-hidden="true" />
          )}
          <span className={styles.groupTitle}>{row.title}</span>
          {pageRange && <span className={styles.groupPages}>{pageRange}</span>}
          <span className={styles.groupCount}>
            {row.skippedInGroup > 0
              ? `${formatNumber(chapterIncluded, 0)}/${formatNumber(row.count, 0)}`
              : formatNumber(row.count, 0)}
          </span>
        </button>
        <QButton
          variant="ghost"
          size="xs"
          disabled={applying || !scanCurrent || chapterIncluded === 0}
          ariaLabel={t('common.colonPair', { a: t('common.apply'), b: row.title })}
          testId={isSticky ? undefined : `edit-group-apply-${row.nodeId}`}
          onClick={() => applyScope(row.nodeId, false)}
        >
          {t('common.apply')}
        </QButton>
      </div>
    );
  };

  // Summary line describing the active rules/query (and showing LeftPane open button when collapsed).
  const ruleLineSummary = useMemo(() => {
    if (mode === 'smart') {
      if (editTool.activeRuleFilter !== 'all') {
        const pair = formatRulePair(editTool.activeRuleFilter, editTool.smartRuleExamples);
        return `${t(`edit.rule.${editTool.activeRuleFilter}`)} · ${pair.before} → ${pair.after}`;
      }
      return t('edit.rulesActiveCount', {
        enabled: formatNumber(editTool.enabledRules.length, 0),
        total: formatNumber(SMART_RULES.length, 0),
      });
    }
    if (!editTool.findQuery) return t('edit.findPlaceholder');
    const flags: string[] = [];
    if (editTool.caseSensitive) flags.push('Aa');
    if (editTool.wholeWord) flags.push('ab');
    if (editTool.includeTitles) flags.push('T');
    const pairText = `${visibleWhitespace(editTool.findQuery)} → ${visibleWhitespace(editTool.replaceText)}`;
    return flags.length > 0 ? `${pairText} · ${flags.join(' ')}` : pairText;
  }, [
    mode,
    editTool.activeRuleFilter,
    editTool.smartRuleExamples,
    editTool.enabledRules.length,
    editTool.findQuery,
    editTool.replaceText,
    editTool.caseSensitive,
    editTool.wholeWord,
    editTool.includeTitles,
    t,
    formatNumber,
  ]);

  const saveListScrollForPeek = useCallback(() => {
    const top = listRef.current?.element?.scrollTop ?? 0;
    patchEditTool({ listScrollTop: top });
  }, [patchEditTool]);

  const title = mode === 'smart' ? t('edit.smartTypography') : t('edit.findReplace');
  const applyDisabled =
    (mode === 'find' && !editTool.findQuery) ||
    includedCount === 0 ||
    applying ||
    !scanCurrent;

  return (
    <div
      className={`${styles.reviewBody} ${phoneMode ? styles.reviewBodyPhone : ''}`}
      data-testid={phoneMode ? undefined : mode === 'smart' ? 'smart-typography-dialog' : 'find-replace-dialog'}
    >
      {!phoneMode && (
        <div className={styles.reviewHeader} data-q-slot="pane-header">
          <div className={styles.reviewHeaderTitle}>
            {mode === 'smart' ? (
              <Quote size={15} aria-hidden="true" />
            ) : (
              <Replace size={15} aria-hidden="true" />
            )}
            <h2 className={styles.reviewTitle}>{title}</h2>
          </div>
          <div className={styles.reviewHeaderActions}>
            <QButton
              variant="ghost"
              size="xs"
              disabled={mode === 'find' && !editTool.findQuery}
              icon={
                showRescanSpinner ? (
                  <QPendingSpinner pending={showRescanSpinner} variant="compact" label={t('common.loading')} />
                ) : (
                  <RefreshCw size={12} />
                )
              }
              ariaLabel={t('edit.dryRun')}
              title={t('edit.dryRun')}
              testId={mode === 'smart' ? 'btn-smart-dry-run' : 'btn-replace-dry-run'}
              onClick={() => setManualRescan((n) => n + 1)}
            />
            <QButton
              variant="ghost"
              size="xs"
              icon={<X size={14} />}
              ariaLabel={t('common.colonPair', { a: t('common.close'), b: title })}
              title={t('common.close')}
              testId="btn-edit-review-close"
              onClick={onClose}
            />
          </div>
        </div>
      )}

      {phoneMode && rulesView ? (
        <div className={styles.reviewRulesHost}>
          <EditRulesPane mode={mode} />
        </div>
      ) : (
        <>
          {showInlineRules && !phoneMode && <EditRulesPane mode={mode} />}

          {phoneMode ? (
            <button
              type="button"
              className={styles.reviewRuleLineBtn}
              data-testid="btn-edit-open-rules"
              onClick={onOpenRules}
            >
              <span className={styles.reviewRuleSummary} title={ruleLineSummary}>
                {ruleLineSummary}
              </span>
              <ChevronRight size={15} aria-hidden="true" />
            </button>
          ) : (
            <div className={styles.reviewRuleLine}>
              {!showInlineRules && !leftPaneOpen && (
                <QButton
                  variant="ghost"
                  size="xs"
                  icon={<PanelLeft size={13} />}
                  ariaLabel={t('edit.openRulesPane')}
                  title={t('edit.openRulesPane')}
                  testId="btn-edit-open-rules"
                  onClick={() => setLeftPaneOpen(true)}
                />
              )}
              <span className={styles.reviewRuleSummary} title={ruleLineSummary}>
                {ruleLineSummary}
              </span>
            </div>
          )}

          <div className={styles.reviewTotalsRow} aria-busy={dryRun.pending} data-testid="edit-totals">
            {totalItems === null ? (
              <span>{dryRun.pending ? t('common.loading') : mode === 'find' ? t('edit.findPlaceholder') : null}</span>
            ) : totalRawChanges === 0 ? (
              <span>{t('edit.noChanges')}</span>
            ) : (
              <>
                <QBadge tone="accent">{tp('edit.matchesSummary', includedCount)}</QBadge>
                <span>{tp('edit.itemsCount', totalItems)}</span>
                {skippedCount > 0 && (
                  <QBadge tone="neutral" testId="edit-skipped-badge">
                    {tp('edit.skippedCount', skippedCount)}
                  </QBadge>
                )}
              </>
            )}
            {editTool.skipsResetChapter && (
              <span className={styles.reviewStatusNote} role="status" data-testid="edit-skips-reset-note">
                {t('edit.skipsResetIn', { chapter: editTool.skipsResetChapter })}
              </span>
            )}
            {textDraftCount > 0 && (
              <button
                type="button"
                className={styles.reviewDraftsBtn}
                data-testid="edit-panel-drafts-note"
                onClick={() => {
                  if (phoneMode) saveListScrollForPeek();
                  jumpToTextDraft();
                  if (phoneMode) onJumpPeek?.();
                }}
              >
                {tp('edit.unsavedDraftsShort', textDraftCount)}
              </button>
            )}
          </div>

          <div className={styles.reviewListHost}>
            {stickyGroup && (
              <div className={styles.reviewStickyHead} aria-hidden="true">
                {renderGroupRow(stickyGroup, true)}
              </div>
            )}

            {treeRows.length === 0 ? (
              <div className={styles.reviewEmpty}>
                {dryRun.pending
                  ? t('common.loading')
                  : mode === 'find' && !editTool.findQuery
                    ? t('edit.findPlaceholder')
                    : t('edit.noChanges')}
              </div>
            ) : (
              <QWindowedList
                listRef={listRef}
                items={treeRows}
                rowHeight={CHANGE_ROW_HEIGHT}
                getRowHeight={(row) => (row.kind === 'group' ? GROUP_ROW_HEIGHT : CHANGE_ROW_HEIGHT)}
                overscan={4}
                role="tree"
                ariaLabel={title}
                className={styles.reviewTree}
                testId="edit-review-tree"
                itemKey={(row) => row.key}
                onVisibleRangeChange={({ first }) => setVisibleFirst(first)}
                renderItem={(row) => {
                  if (row.kind === 'group') {
                    return renderGroupRow(row, false);
                  }
                  if (row.kind === 'loading') {
                    return <div className={styles.moreRow}>{t('common.loading')}</div>;
                  }
                  if (row.kind === 'more') {
                    return (
                      <div className={styles.moreRow}>
                        <QButton
                          variant="ghost"
                          size="xs"
                          testId={`edit-group-more-${row.nodeId}`}
                          onClick={() => void loadMoreForNode(row.nodeId)}
                        >
                          {t('edit.showMore')} ({formatNumber(row.remaining, 0)})
                        </QButton>
                      </div>
                    );
                  }

                  const { item, skipped } = row;
                  const isCurrent = editTool.currentOccurrenceKey === item.key;
                  const useGlyph = isGlyphChange(item.before, item.after);
                  const locIcon =
                    item.locationKind === 'title' ? (
                      <Type size={11} aria-hidden="true" />
                    ) : item.locationKind === 'caption' || item.locationKind === 'caption_override' ? (
                      <ImageIcon size={11} aria-hidden="true" />
                    ) : null;
                  const locText =
                    item.locationKind === 'title'
                      ? ''
                      : item.blockIndex !== null
                        ? `¶${item.blockIndex + 1}`
                        : '';

                  return (
                    <div
                      className={`${styles.changeRow} ${isCurrent ? styles.changeRowCurrent : ''} ${
                        skipped ? styles.changeRowSkipped : ''
                      }`}
                      role="treeitem"
                      aria-level={2}
                      aria-selected={isCurrent}
                      data-testid={
                        item.isFirstInSample
                          ? `diff-card-${item.nodeId}-${item.blockIndex ?? 'title'}`
                          : undefined
                      }
                    >
                      <QCheckbox
                        label={t('edit.includeChangeAria')}
                        hideLabel
                        checked={!skipped}
                        testId={`edit-occ-check-${item.nodeId}-${item.blockIndex ?? 'title'}-${item.ordinal}`}
                        onChange={(checked) => toggleSkipOccurrence(item.key, checked)}
                      />
                      <span
                        className={styles.changeLoc}
                        title={
                          item.locationKind === 'title'
                            ? t('edit.titleItem')
                            : item.locationKind === 'caption' ||
                                item.locationKind === 'caption_override'
                              ? t('edit.captionItem')
                              : locText
                        }
                      >
                        {locIcon}
                        {locText}
                      </span>
                      <button
                        type="button"
                        className={styles.changeMainBtn}
                        dir={bookDir}
                        data-q-tip={t('edit.clickToJump')}
                        onClick={() => {
                          if (phoneMode) saveListScrollForPeek();
                          patchEditTool({ currentOccurrenceKey: item.key });
                          void jumpToBlock(item.nodeId, item.blockIndex ?? 0);
                          if (phoneMode) onJumpPeek?.();
                        }}
                      >
                        {item.leftContext && (
                          <span className={styles.changeCtxLeft} data-q-user-text="">{item.leftContext}</span>
                        )}
                        <span className={styles.changePairCell}>
                          {useGlyph ? (
                            <>
                              <span
                                className={`${styles.glyphBoxBefore} ${skipped ? styles.glyphBoxSkipped : ''}`}
                              >
                                {visibleWhitespace(item.before)}
                              </span>
                              <span className={styles.changeArrow} aria-hidden="true">
                                →
                              </span>
                              <span
                                className={`${styles.glyphBoxAfter} ${skipped ? styles.glyphBoxSkipped : ''}`}
                              >
                                {visibleWhitespace(item.after)}
                              </span>
                            </>
                          ) : (
                            <>
                              <del className={styles.wordDel} data-q-user-text="">
                                {visibleWhitespace(item.before)}
                              </del>
                              <span className={styles.changeArrow} aria-hidden="true">
                                →
                              </span>
                              <ins className={styles.wordIns} data-q-user-text="">
                                {visibleWhitespace(item.after)}
                              </ins>
                            </>
                          )}
                        </span>
                        {item.rightContext && (
                          <span className={styles.changeCtxRight} data-q-user-text="">{item.rightContext}</span>
                        )}
                      </button>
                      <span className={styles.changeRowAction}>
                        <QButton
                          variant="ghost"
                          size="xs"
                          disabled={applying || !scanCurrent}
                          testId={`edit-occ-apply-${item.nodeId}-${item.blockIndex ?? 'title'}-${item.ordinal}`}
                          onClick={() => applySingleOccurrence(item.key, item.nodeId)}
                        >
                          {mode === 'find' ? t('edit.replaceOne') : t('common.apply')}
                        </QButton>
                      </span>
                    </div>
                  );
                }}
              />
            )}
          </div>
        </>
      )}

      <div
        className={`${styles.reviewFooter} ${phoneMode ? styles.reviewFooterPhone : ''}`}
        data-q-dialog-footer={phoneMode ? '' : undefined}
        data-q-toast-float={phoneMode ? undefined : ''}
      >
        <QButton variant="secondary" size="sm" dialogDismiss onClick={onClose}>
          {t('common.close')}
        </QButton>
        <QButton
          variant="primary"
          size="sm"
          disabled={applyDisabled}
          title={includedCount === 0 ? t('edit.noChanges') : undefined}
          testId={mode === 'smart' ? 'btn-smart-apply' : 'btn-replace-apply'}
          onClick={() => applyScope(undefined, scopeNode === null && skippedCount === 0)}
        >
          {includedCount > 0
            ? tp('edit.applyChangesCount', includedCount)
            : mode === 'smart'
              ? t('edit.applySmart')
              : t('edit.applyReplace')}
        </QButton>
      </div>
    </div>
  );
}
