import { ChevronDown, ChevronRight, Image as ImageIcon, Type } from '@/ui/icons';
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import type {
  ChangeOccurrence,
  QuireError,
  ReplaceReport,
  ReplaceTextOptions,
  SmartTypographyOptions,
  TypographyCleanReport,
  TypographyDiffSample,
} from '@/client/types';
import { ToolIntro } from '@/features/panels/ToolIntro';
import { useI18n } from '@/i18n';
import { findNodeDisplayTitle } from '@/state/structureTree';
import { useStudioShallow, useStudioStoreApi } from '@/state/studioStore';
import { QBadge, QButton, QCheckbox, QPendingSpinner, type CheckboxMeta, useSingleFlightDryRun } from '@/ui';
import {
  buildChapterMarks,
  buildContainerPathMap,
  buildOccurrenceList,
  buildReviewGroups,
  chapterOccurrences,
  collectOccurrenceKeys,
  excludedReviewNodes,
  extractSampleOccurrences,
  fetchAllSamplePages,
  isGlyphChange,
  parseOccurrenceKey,
  pruneSkippedKeysForNodes,
  type ReviewGroupRow,
  type ReviewTreeRow,
  sameReviewSelection,
  sharedCaptionNodes,
  skippedNodeIds,
  SMART_RULES,
  unlistedChanges,
  visibleWhitespace,
} from './editReviewModel';
import { useEditScopeIds, useReviewSummary } from './EditScope';
import { EditRulesPane } from './EditRulesPane';
import { ProofingPreview } from './ProofingPreview';
import { type ProofingReviewBodyProps, ProofingDraftsNote, ProofingReviewFrame, ProofingReviewList } from './ProofingReviewFrame';
import { useReviewList, useReviewRange, useRevealHit, useTickedSamples } from './proofingReviewHooks';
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

/** The engine refused the pattern itself, so there is nothing to review. */
interface FaultyFindData {
  kind: 'fault';
  query: FindQuery;
  fault: QuireError;
}

type ScanData = (SmartScanData | FindScanData | FaultyFindData) & { silent: boolean };

interface LoadedNodePage {
  scanKey: string;
  samples: TypographyDiffSample[];
  total: number;
  loading: boolean;
}

const isGroupRow = (row: ReviewTreeRow) => row.kind === 'group';

/**
 * Text-diff review body for Smart Typography and Find & Replace inside `ProofingReviewFrame`
 * (`DA-10`), backed by `useSingleFlightDryRun`, per-change skip/only, and exact inline marks.
 */
export function TextDiffReviewBody({
  tool: mode,
  onClose,
  slots,
}: ProofingReviewBodyProps<'smart' | 'find'>) {
  const { t, tp, formatNumber } = useI18n();
  const storeApi = useStudioStoreApi();
  const {
    structure,
    images,
    projectGen,
    diagnostics,
    volumeSettings,
    selectedNodeId,
    activeChapter,
    editTool,
    patchEditTool,
    applySmartTypography,
    replaceText,
  } = useStudioShallow((s) => ({
    structure: s.structure,
    images: s.images,
    projectGen: s.projectGen,
    diagnostics: s.diagnostics,
    volumeSettings: s.volumeSettings,
    selectedNodeId: s.selectedNodeId,
    activeChapter: s.activeChapter,
    editTool: s.editTool,
    patchEditTool: s.patchEditTool,
    applySmartTypography: s.applySmartTypography,
    replaceText: s.replaceText,
  }));

  const bookDir = volumeSettings?.layout.text_direction ?? 'ltr';
  const activeNodeId = activeChapter?.node_id ?? selectedNodeId;
  const scopeNodeIds = useEditScopeIds();

  const { applying, setApplying } = slots;
  const applyingRef = useRef(false);
  const [manualRescan, setManualRescan] = useState(0);
  const requestRescan = useCallback(() => setManualRescan((n) => n + 1), []);
  const list = useReviewList(activeNodeId);
  const { openNodes, toggleGroup, revealGroup, listRef, preview, setPreview } = list;
  const [nodePages, setNodePages] = useState<Record<number, LoadedNodePage>>({});
  const lastRescanTokenRef = useRef(editTool.rescanToken);
  const lastManualRescanRef = useRef(0);
  const pendingRescanScopeRef = useRef<Set<number> | 'all' | null>(null);
  const validatedScanKeyRef = useRef<string>('');

  const mountedRef = useRef(true);
  useLayoutEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  const {
    enabledRules, findQuery, replaceText: replacement, caseSensitive, wholeWord, regex, includeTitles,
    rescanToken, rescanNodeId,
  } = editTool;
  const request = useMemo(() => {
    if (!structure || scopeNodeIds === null) return null;
    if (mode === 'smart') {
      const rules = enabledRules.length === SMART_RULES.length ? undefined : enabledRules;
      return { mode, query: { scopeNodeIds, rules, captionPlacements: true }, rescanToken } as const;
    }
    if (!findQuery) return null;
    return {
      mode,
      query: {
        scopeNodeIds, find: findQuery, replace: replacement, caseSensitive, wholeWord, regex, includeTitles,
        captionPlacements: true,
      },
      rescanToken,
    } as const;
  }, [
    structure, scopeNodeIds, mode, enabledRules, findQuery, replacement, caseSensitive, wholeWord,
    regex, includeTitles, rescanToken,
  ]);

  const dryRun = useSingleFlightDryRun<
    | { mode: 'smart'; query: SmartQuery; silent: boolean; rescanScope: RescanScope }
    | { mode: 'find'; query: FindQuery; silent: boolean; rescanScope: RescanScope },
    ScanData | null
  >({
    generation: projectGen,
    execute: async (arg) => {
      if (arg.mode === 'smart') {
        const report = await applySmartTypography({
          ...arg.query,
          dryRun: true,
          samples: { limit: 0 },
        });
        if (!report) return null;
        return {
          kind: 'smart',
          silent: arg.silent,
          query: arg.query,
          report,
          state_version: report.state_version,
          rescanScope: arg.rescanScope,
        };
      }
      let fault: QuireError | undefined;
      const report = await replaceText({
        ...arg.query,
        dryRun: true,
        samples: { limit: 0 },
      }, (error) => { fault = error; });
      if (fault) return { kind: 'fault', silent: arg.silent, query: arg.query, fault };
      if (!report) return null;
      return {
        kind: 'find',
        silent: arg.silent,
        query: arg.query,
        report,
        state_version: report.state_version,
        rescanScope: arg.rescanScope,
      };
    },
  });

  const { run, reset, cancel } = dryRun;

  // A scope or rule change invalidates every page of the previous preview before the debounce.
  useEffect(() => {
    const isAutoRescan = rescanToken !== lastRescanTokenRef.current;
    lastRescanTokenRef.current = rescanToken;
    const isManualRescan = manualRescan !== lastManualRescanRef.current;
    lastManualRescanRef.current = manualRescan;

    if (isManualRescan) {
      pendingRescanScopeRef.current = 'all';
    } else if (isAutoRescan) {
      if (rescanNodeId === null) {
        pendingRescanScopeRef.current = 'all';
      } else if (pendingRescanScopeRef.current !== 'all') {
        const set = pendingRescanScopeRef.current ?? new Set<number>();
        set.add(rescanNodeId);
        pendingRescanScopeRef.current = set;
      }
    }

    if (!request) {
      pendingRescanScopeRef.current = null;
      reset();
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
      run({ ...request, silent: isAutoRescan, rescanScope });
    }, delay);
    return () => {
      window.clearTimeout(timer);
      cancel();
    };
  }, [mode, request, rescanToken, rescanNodeId, manualRescan, run, reset, cancel]);

  // Matching only the first ID cannot distinguish a book from its opening chapter.
  const reply = request && dryRun.data?.query === request.query ? dryRun.data : null;
  const scan = reply?.kind === 'fault' ? null : reply;
  // The next keystroke's answer replaces the fault, so it does not blink while that scan runs.
  const fault = findQuery && regex && dryRun.data?.kind === 'fault' ? dryRun.data.fault : undefined;
  const faultLabel = fault && t('edit.patternFault');

  useReviewSummary(scan?.silent ? undefined : scan?.report);

  const scanKey = useMemo(
    () => scan ? `${projectGen}:${scan.kind}:${scan.state_version}:${JSON.stringify(scan.query)}` : '',
    [projectGen, scan],
  );

  const groups = useMemo<ReviewGroupRow[]>(
    () => (scan ? buildReviewGroups(scan.report.by_node) : []),
    [scan],
  );

  const excluded = useMemo(
    () => excludedReviewNodes(groups, structure),
    [groups, structure],
  );
  const sharedCaptions = useMemo(() => sharedCaptionNodes(images), [images]);
  const groupById = useMemo(() => new Map(groups.map((g) => [g.nodeId, g])), [groups]);

  const fetchNodeSamples = useCallback(
    async (
      nodeId: number,
      offset: number,
      limit = GROUP_PAGE_SIZE,
      skip?: ChangeOccurrence[],
    ): Promise<{ samples: TypographyDiffSample[]; total: number } | null> => {
      if (!scan) return null;
      if (!groupById.has(nodeId)) return { samples: [], total: 0 };
      // Narrowing a scan can expand a part or require extra caption overrides.
      const keepScope = groupById.get(nodeId)?.isContainer || sharedCaptions.has(nodeId);
      const scopeNodeIds = keepScope ? scan.query.scopeNodeIds : [nodeId];
      // `skip` is in reading order, and only the blocks it names are read.
      const blocks = skip && { block_start: skip[0]!.block_index, block_end: skip.at(-1)!.block_index! + 1 };
      const samples = { node_id: nodeId, offset, limit, ...blocks };
      let res: TypographyCleanReport | ReplaceReport | null;
      if (scan.kind === 'smart') {
        if (scan.query.rules && scan.query.rules.length === 0) return { samples: [], total: 0 };
        res = await applySmartTypography({
          ...scan.query,
          scopeNodeIds,
          dryRun: true,
          samples,
          skip,
        });
      } else {
        res = await replaceText({
          ...scan.query,
          scopeNodeIds,
          dryRun: true,
          samples,
          skip,
        });
      }
      if (!res || res.state_version !== scan.state_version) return null;
      return {
        samples: res.samples,
        total: res.samples_total ?? res.samples.length,
      };
    },
    [scan, groupById, sharedCaptions, applySmartTypography, replaceText],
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

  const selected = editTool.currentOccurrenceKey && parseOccurrenceKey(editTool.currentOccurrenceKey);
  const [edge, setEdge] = useState<{ nodeId: number; last: boolean; scanKey: string }>();
  const target = edge?.scanKey === scanKey ? edge : null;
  const previewId = selected && groupById.has(selected.node_id) ? selected.node_id
    : target && groupById.has(target.nodeId) ? target.nodeId
    : activeNodeId !== null && groupById.has(activeNodeId) ? activeNodeId : groups[0]?.nodeId ?? null;
  useEffect(() => {
    if (previewId !== null) revealGroup(previewId);
  }, [previewId, revealGroup]);

  // Load samples for every open chapter group whenever scanKey or openNodes changes.
  useEffect(() => {
    if (!scan || !scanKey) return;
    let cancelled = false;
    const toLoad = groups
      .map((g) => g.nodeId)
      .filter((nid) => {
        if (!openNodes.has(nid) || nid === previewId) return false;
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
  }, [scanKey, openNodes, groups, fetchNodeSamples, previewId]);

  const page = previewId !== null ? nodePages[previewId] : undefined;
  const samples = page?.scanKey === scanKey ? page.samples : undefined;
  const complete = samples !== undefined && samples.length === page?.total;
  // Read all occurrences only for the chapter in the preview. Its list and paper share samples.
  useEffect(() => {
    if (!scanKey || previewId === null || complete) return;
    let cancelled = false;
    void fetchAllSamplePages(
      (offset) => fetchNodeSamples(previewId, offset, NODE_PAGE_SIZE),
      () => cancelled,
    ).then((samples) => {
      if (cancelled || !samples) return;
      setNodePages((prev) => ({
        ...prev,
        [previewId]: { scanKey, samples, total: samples.length, loading: false },
      }));
    });
    return () => { cancelled = true; };
  }, [scanKey, previewId, fetchNodeSamples, complete]);

  const hits = useMemo(() => complete ? chapterOccurrences(samples) : [], [complete, samples]);
  const chosen = hits.findIndex((item) => item.key === editTool.currentOccurrenceKey);
  const hitIndex = chosen >= 0 ? chosen : target?.last ? hits.length - 1 : 0;
  const hit = hits[hitIndex];
  const groupIndex = groups.findIndex((g) => g.nodeId === previewId);
  const preceding = groups.slice(0, groupIndex).reduce((sum, g) => sum + g.count, 0);
  const pick = (key: string) => {
    patchEditTool({ currentOccurrenceKey: key });
    list.arrive();
  };
  const step = (delta: 1 | -1) => {
    const next = hits[hitIndex + delta];
    if (next) return pick(next.key);
    const group = groups[(groupIndex + delta + groups.length) % groups.length];
    if (!group) return;
    list.arrive();
    setEdge({ nodeId: group.nodeId, last: delta < 0, scanKey });
    patchEditTool({ currentOccurrenceKey: null });
  };
  const skippedSet = useMemo(() => new Set(editTool.skippedKeys), [editTool.skippedKeys]);
  const readWithout = useCallback((offset: number, skip: ChangeOccurrence[]) =>
    fetchNodeSamples(skip[0]!.node_id, offset, NODE_PAGE_SIZE, skip), [fetchNodeSamples]);
  const ticked = useTickedSamples(samples, skippedSet, readWithout);
  const marks = useMemo(() => buildChapterMarks(ticked ?? [], previewId, hit?.key ?? null, skippedSet),
    [ticked, previewId, hit?.key, skippedSet]);
  const unlisted = useMemo(() => new Map(samples?.map((s) => [s.block_index, unlistedChanges(s)])), [samples]);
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

  // Build flattened virtualized tree rows (`group` / `loading` / `change` / `unlisted` / `more`).
  const treeRows = useMemo<ReviewTreeRow[]>(() => {
    const rows: ReviewTreeRow[] = [];
    const skippedCounts = new Map<number, number>();
    for (const key of skippedSet) {
      const id = parseOccurrenceKey(key)?.node_id;
      if (id !== undefined) skippedCounts.set(id, (skippedCounts.get(id) ?? 0) + 1);
    }
    for (const g of groups) {
      const open = openNodes.has(g.nodeId);
      const skippedInGroup = skippedCounts.get(g.nodeId) ?? 0;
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
      if (!page || page.scanKey !== scanKey) {
        rows.push({ kind: 'loading', key: `loading-${g.nodeId}`, nodeId: g.nodeId });
        continue;
      }
      for (const sample of page.samples) {
        const occs = extractSampleOccurrences(sample);
        for (const item of occs) {
          rows.push({
            kind: 'change',
            key: `change-${item.key}`,
            item,
            skipped: skippedSet.has(item.key),
          });
        }
        const count = unlistedChanges(sample);
        if (count > 0) {
          rows.push({ kind: 'unlisted', key: `unlisted-${g.nodeId}-${sample.block_index ?? 'title'}`, count });
        }
      }
      if (page.loading) {
        rows.push({ kind: 'loading', key: `loading-${g.nodeId}`, nodeId: g.nodeId });
      } else if (page.samples.length < page.total) {
        rows.push({
          kind: 'more',
          key: `more-${g.nodeId}`,
          nodeId: g.nodeId,
          remaining: page.total - page.samples.length,
        });
      }
    }
    return rows;
  }, [groups, openNodes, nodePages, scanKey, skippedSet, containerPaths]);

  useRevealHit(list, treeRows.findIndex((row) => row.kind === 'change' && row.item.key === hit?.key));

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
        setNodePages((prev) =>
          prev[nodeId]?.scanKey === scanKey ? { ...prev, [nodeId]: { ...cur, loading: false } } : prev,
        );
      }
    },
    [nodePages, fetchNodeSamples, scanKey],
  );

  const { range, resetAnchor } = useReviewRange(treeRows, scanKey);
  const toggleSkipOccurrence = (key: string, include: boolean, meta?: CheckboxMeta) => {
    const cur = storeApi.getState().editTool.skippedKeys;
    const skippedKeys = [...range(key, !include, meta).update(cur)];
    patchEditTool({ skippedKeys, skipsResetChapter: null });
  };

  const scanCurrent = scan !== null && !dryRun.pending;
  const refreshing = dryRun.pending && treeRows.length > 0;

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
      const { structure } = storeApi.getState();
      const rescan = lastManualRescanRef.current;
      // A reader can change the review and then return to the same query during Apply.
      let current = true;
      const unsubscribe = storeApi.subscribe((next, previous) => {
        current &&= sameReviewSelection(previous, next);
      });
      try {
        const res = await fn();
        if (!current || !mountedRef.current || lastManualRescanRef.current !== rescan) return null;
        // A refreshed structure already starts a scan. Refused and empty writes need one too.
        if (storeApi.getState().structure === structure) {
          requestRescan();
          return null;
        }
        return res;
      } finally {
        unsubscribe();
        applyingRef.current = false;
        setApplying(false);
      }
    },
    [storeApi, requestRescan, setApplying],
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
          // Apply exactly the group's own rows with the same scope as the preview.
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
        if (!res || !mountedRef.current || targetNodeId !== undefined) return;
        patchEditTool({ skippedKeys: [], skipsResetChapter: null });
        if (closeAfter) onClose();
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
    (itemKey: string) => {
      if (!scan || !scanCurrent) return;
      const occ = parseOccurrenceKey(itemKey);
      if (!occ) return;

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
      });
    },
    [scan, scanCurrent, runApply, applySmartTypography, replaceText],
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
      >
        <button
          type="button"
          className={styles.groupToggle}
          data-q-tip={row.containerPath ? `${row.containerPath} › ${row.title}` : row.title}
          aria-expanded={row.open}
          data-testid={isSticky ? undefined : `edit-group-${row.nodeId}`}
          onClick={() => toggleGroup(row.nodeId)}
        >
          {row.open ? (
            <ChevronDown size={13} aria-hidden="true" />
          ) : (
            <ChevronRight size={13} aria-hidden="true" />
          )}
          <span className={styles.groupTitle} data-q-user-text="">{row.title}</span>
          {excluded.has(row.nodeId) && <QBadge tone="neutral">{t('pane.excludedTag')}</QBadge>}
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

  // Summary line describing the active rules or query.
  const ruleLineSummary = useMemo(() => {
    if (mode === 'smart') {
      if (editTool.enabledRules.length === 1) return t(`edit.rule.${editTool.enabledRules[0]}`);
      return t('edit.rulesActiveCount', {
        enabled: formatNumber(editTool.enabledRules.length, 0),
        total: formatNumber(SMART_RULES.length, 0),
      });
    }
    if (!editTool.findQuery) return t('edit.findPlaceholder');
    const flags: string[] = [];
    if (editTool.caseSensitive) flags.push('Aa');
    if (editTool.wholeWord) flags.push('ab');
    if (editTool.regex) flags.push('.*');
    if (editTool.includeTitles) flags.push('T');
    const pairText = `${visibleWhitespace(editTool.findQuery)} → ${visibleWhitespace(editTool.replaceText)}`;
    return flags.length > 0 ? `${pairText} · ${flags.join(' ')}` : pairText;
  }, [
    mode,
    editTool.enabledRules,
    editTool.findQuery,
    editTool.replaceText,
    editTool.caseSensitive,
    editTool.wholeWord,
    editTool.regex,
    editTool.includeTitles,
    t,
    formatNumber,
  ]);

  const includesExcluded = excluded.size > 0 && treeRows.some(
    (row) => row.kind === 'group' && excluded.has(row.nodeId) && row.skippedInGroup < row.count,
  );
  const title = t(mode === 'smart' ? 'edit.smartTypography' : 'edit.findReplace');
  const applyDisabled =
    (mode === 'find' && !editTool.findQuery) ||
    includedCount === 0 ||
    applying ||
    !scanCurrent;

  return (
    <ProofingReviewFrame
      slots={slots}
      tool={mode}
      hasFindings={treeRows.length > 0}
      showingPreview={preview}
      setPreview={setPreview}
      preview={
        <ProofingPreview
          dialog={slots.dialog}
          pulseToken={list.pulseToken}
          visible={!slots.compact || preview}
          hit={hit}
          version={scan?.state_version}
          position={preceding + (hit?.position ?? 0)}
          total={totalRawChanges}
          pending={dryRun.pending || (previewId !== null && !complete)}
          fault={faultLabel}
          busy={applying || !scanCurrent}
          excluded={skippedSet}
          marks={marks}
          unlisted={unlisted}
          onPick={pick}
          onToggle={toggleSkipOccurrence}
          onStep={step}
        />
      }
      refreshing={refreshing}
      onRescan={requestRescan}
      intro={mode === 'smart' && <ToolIntro tool="smart">{t('edit.smartIntro')}</ToolIntro>}
      scopeNote={
        includesExcluded && (
          <span className={styles.excludedNote} role="status">{t('edit.includesExcluded')}</span>
        )
      }
      rules={<EditRulesPane tool={mode} report={scan?.report} fault={fault} pending={dryRun.pending} />}
      rulesSummary={ruleLineSummary}
      primaryAction={
        <QButton
          variant="primary"
          size="sm"
          disabled={applyDisabled}
          title={includedCount === 0 ? faultLabel ?? t('edit.noChanges') : undefined}
          testId={mode === 'smart' ? 'btn-smart-apply' : 'btn-replace-apply'}
          onClick={() => applyScope(undefined, editTool.scope === 'manuscript' && skippedCount === 0)}
        >
          {includedCount > 0
            ? tp('edit.applyChangesCount', includedCount)
            : mode === 'smart'
              ? t('edit.applySmart')
              : t('edit.applyReplace')}
        </QButton>
      }
    >
      <div className={styles.reviewTotalsRow} aria-busy={dryRun.pending} data-testid="edit-totals">
        {totalItems !== null && totalRawChanges > 0 && (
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
        {skippedCount > 0 && (
          <QButton variant="ghost" size="xs" disabled={applying || !scanCurrent}
            onClick={() => { resetAnchor(); patchEditTool({ skippedKeys: [], skipsResetChapter: null }); }}>
            {t('edit.selectAll')}
          </QButton>
        )}
        <ProofingDraftsNote dialog={slots.dialog} />
      </div>

      <ProofingReviewList
        listRef={listRef}
        rows={treeRows}
        rowHeight={CHANGE_ROW_HEIGHT}
        getRowHeight={(row) => (row.kind === 'group' ? GROUP_ROW_HEIGHT : CHANGE_ROW_HEIGHT)}
        role="tree"
        ariaLabel={title}
        testId="edit-review-tree"
        itemKey={(row) => row.key}
        isGroupRow={isGroupRow}
        renderStickyGroup={(row) => row.kind === 'group' && renderGroupRow(row, true)}
        empty={
          faultLabel ? (
            faultLabel
          ) : dryRun.pending ? (
            <QPendingSpinner pending variant="inline" label={t('common.loading')} />
          ) : mode === 'find' && !editTool.findQuery ? (
            t('edit.findPlaceholder')
          ) : scan ? (
            t('edit.noChanges')
          ) : null
        }
        renderRow={(row) => {
          if (row.kind === 'group') {
            return renderGroupRow(row, false);
          }
          if (row.kind === 'loading') {
            return (
              <div className={styles.moreRow}>
                <QPendingSpinner pending variant="inline" label={t('common.loading')} />
              </div>
            );
          }
          if (row.kind === 'unlisted') {
            return (
              <div className={`${styles.moreRow} ${styles.unlisted}`}>
                {t('replaceSource.moreOmitted', { count: formatNumber(row.count, 0) })}
              </div>
            );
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
          const isCurrent = hit?.key === item.key;
          const useGlyph = isGlyphChange(item.before, item.after);
          const before = visibleWhitespace(item.before);
          const after = visibleWhitespace(item.after);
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
                disabled={applying || !scanCurrent}
                testId={`edit-occ-check-${item.nodeId}-${item.blockIndex ?? 'title'}-${item.ordinal}`}
                onChange={(checked, meta) => toggleSkipOccurrence(item.key, checked, meta)}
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
                data-q-tip={
                  useGlyph ? t('edit.clickToJump') : `${before} → ${after}\n${t('edit.clickToJump')}`
                }
                onClick={() => pick(item.key)}
              >
                <span className={styles.changeCtxLeft} data-q-user-text="">{item.leftContext}</span>
                <span className={styles.changePairCell}>
                  {useGlyph ? (
                    <>
                      <span
                        className={`${styles.glyphBoxBefore} ${skipped ? styles.glyphBoxSkipped : ''}`}
                      >
                        {before}
                      </span>
                      <span className={styles.changeArrow} aria-hidden="true">
                        →
                      </span>
                      <span
                        className={`${styles.glyphBoxAfter} ${skipped ? styles.glyphBoxSkipped : ''}`}
                      >
                        {after}
                      </span>
                    </>
                  ) : (
                    <>
                      <del className={styles.wordDel} data-q-user-text="">
                        {before}
                      </del>
                      <span className={styles.changeArrow} aria-hidden="true">
                        →
                      </span>
                      <ins className={styles.wordIns} data-q-user-text="">
                        {after}
                      </ins>
                    </>
                  )}
                </span>
                <span className={styles.changeCtxRight} data-q-user-text="">{item.rightContext}</span>
              </button>
              <span className={styles.changeRowAction}>
                <QButton
                  variant="ghost"
                  size="xs"
                  disabled={applying || !scanCurrent}
                  testId={`edit-occ-apply-${item.nodeId}-${item.blockIndex ?? 'title'}-${item.ordinal}`}
                  onClick={() => applySingleOccurrence(item.key)}
                >
                  {mode === 'find' ? t('edit.replaceOne') : t('common.apply')}
                </QButton>
              </span>
            </div>
          );
        }}
      />
    </ProofingReviewFrame>
  );
}
