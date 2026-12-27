import { ChevronDown, ChevronRight, Image as ImageIcon, Type } from '@/ui/icons';
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { humanizeError } from '@/client/humanizeError';
import type {
  ChangeOccurrence,
  QuireError,
  ReplaceReport,
  ReplaceTextOptions,
  SampleWindow,
  SmartTypographyOptions,
  TypographyCleanReport,
  TypographyDiffSample,
} from '@/client/types';
import { ToolIntro } from '@/features/panels/ToolIntro';
import { useI18n } from '@/i18n';
import { useStudioShallow, useStudioStoreApi } from '@/state/studioStore';
import { QBadge, QButton, QCheckbox, QPendingSpinner, type CheckboxMeta, useSingleFlightDryRun } from '@/ui';
import {
  buildChapterMarks,
  buildNodeLabels,
  buildOccurrenceList,
  buildReviewGroups,
  chapterOccurrences,
  collectOccurrenceKeys,
  excludedReviewNodes,
  extractSampleOccurrences,
  isGlyphChange,
  occurrenceKey,
  occurrencesByNode,
  ownScope,
  parseOccurrenceKey,
  pruneSkippedKeysForNodes,
  type ReviewGroupRow,
  type ReviewTreeRow,
  type SamplePage,
  sameReviewSelection,
  sharedCaptionNodes,
  SMART_RULES,
  titlesLeftBlank,
  undrawnChanges,
  unlistedChanges,
  visibleWhitespace,
} from './editReviewModel';
import { useEditScopeIds, useReviewSummary } from './EditScope';
import { EditRulesPane, FindInputsBar } from './EditRulesPane';
import { ProofingPreview } from './ProofingPreview';
import { type ProofingReviewBodyProps, ProofingDraftsNote, ProofingReviewFrame, ProofingReviewList } from './ProofingReviewFrame';
import { useReviewList, useReviewRange, useReviewRules, useRevealHit } from './proofingReviewHooks';
import { useReviewSamples } from './useReviewSamples';
import styles from './EditReview.module.css';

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
  const lastRescanTokenRef = useRef(editTool.rescanToken);
  const lastManualRescanRef = useRef(0);
  const pendingRescanScopeRef = useRef<Set<number> | 'all' | null>(null);
  const checkedScanRef = useRef<ScanData | null>(null);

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
  const fault = findQuery && regex && dryRun.data?.kind === 'fault'
    ? humanizeError(dryRun.data.fault, t).message : undefined;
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
  const groupIds = useMemo(() => new Set(groups.map((g) => g.nodeId)), [groups]);
  // The tree has every title in full. A report cuts long ones short, and an untitled chapter has none there.
  const labels = useMemo(() => buildNodeLabels(structure?.tree ?? []), [structure?.tree]);

  const fetchNodeSamples = useCallback(
    async (
      nodeId: number,
      window: SampleWindow,
      skip?: ChangeOccurrence[],
    ): Promise<SamplePage<TypographyDiffSample> | null> => {
      if (!scan) return null;
      const options = {
        // Narrowing a scan can require extra caption overrides.
        ...(!sharedCaptions.has(nodeId) && ownScope(nodeId)),
        dryRun: true,
        samples: { ...window, node_id: nodeId },
        skip,
      };
      const res = scan.kind === 'smart'
        ? await applySmartTypography({ ...scan.query, ...options })
        : await replaceText({ ...scan.query, ...options });
      if (!res || res.state_version !== scan.state_version) return null;
      return { samples: res.samples, total: res.samples_total ?? res.samples.length };
    },
    [scan, sharedCaptions, applySmartTypography, replaceText],
  );

  const selected = editTool.currentOccurrenceKey && parseOccurrenceKey(editTool.currentOccurrenceKey);
  const [edge, setEdge] = useState<{ nodeId: number; last: boolean; scanKey: string }>();
  const target = edge?.scanKey === scanKey ? edge : null;
  const previewId = selected && groupIds.has(selected.node_id) ? selected.node_id
    : target && groupIds.has(target.nodeId) ? target.nodeId
    : activeNodeId !== null && groupIds.has(activeNodeId) ? activeNodeId : groups[0]?.nodeId ?? null;
  useEffect(() => {
    if (previewId !== null) revealGroup(previewId);
  }, [previewId, revealGroup]);

  const { chapters, settled, loadMore } = useReviewSamples({
    scanKey, groups, openNodes, previewId, skippedKeys: editTool.skippedKeys, read: fetchNodeSamples,
  });

  // A fresh scan forgets the unticked changes it no longer finds in the chapters it is for.
  useEffect(() => {
    if (!scan || !settled || checkedScanRef.current === scan) return;
    checkedScanRef.current = scan;
    // A new draft can temporarily make an excluded spelling a no-op. Its ordinal is still valid.
    const origin = editTool.returnToWords;
    if (origin?.draft.version === scan.state_version && origin.skippedKeys === editTool.skippedKeys) return;
    const { rescanScope } = scan;
    const found = new Map<number, ReadonlySet<string>>();
    for (const nodeId of occurrencesByNode(editTool.skippedKeys).keys()) {
      const chapter = chapters.find((c) => c.nodeId === nodeId);
      if (chapter && rescanScope !== null && rescanScope !== 'all' && !rescanScope.includes(nodeId)) continue;
      found.set(nodeId, collectOccurrenceKeys(chapter?.samples ?? []));
    }
    const pruned = pruneSkippedKeysForNodes(editTool.skippedKeys, found);
    if (pruned.prunedCount === 0) return;
    const nodeId = pruned.prunedNodeIds[0]!;
    patchEditTool({
      skippedKeys: pruned.nextSkipped,
      skipsResetChapter: labels.get(nodeId)?.title ?? groups.find((g) => g.nodeId === nodeId)?.title ?? null,
    });
  }, [scan, settled, chapters, groups, labels, editTool.skippedKeys, editTool.returnToWords, patchEditTool]);

  const groupIndex = chapters.findIndex((c) => c.nodeId === previewId);
  const chapter = chapters[groupIndex];
  const samples = chapter?.samples;
  const complete = samples !== undefined && chapter?.remaining === 0;
  const hits = useMemo(() => complete ? chapterOccurrences(samples) : [], [complete, samples]);
  const chosen = hits.findIndex((item) => item.key === editTool.currentOccurrenceKey);
  const hitIndex = chosen >= 0 ? chosen : target?.last ? hits.length - 1 : 0;
  const hit = hits[hitIndex];
  const preceding = chapters.slice(0, groupIndex).reduce((sum, c) => sum + c.count, 0);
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
  const emptied = scan?.kind === 'find' ? scan.report.emptied_titles : undefined;
  const blankTitles = useMemo(() => titlesLeftBlank(emptied, editTool.skippedKeys), [emptied, editTool.skippedKeys]);
  const marks = useMemo(() => buildChapterMarks(samples ?? [], previewId, hit?.key ?? null, skippedSet),
    [samples, previewId, hit?.key, skippedSet]);
  const undrawn = useMemo(() => new Map(samples?.map((s) => [s.block_index, undrawnChanges(s)])), [samples]);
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
    for (const { nodeId, title, count, skipped, samples, loading, remaining } of chapters) {
      const open = openNodes.has(nodeId);
      const label = labels.get(nodeId);
      rows.push({
        kind: 'group',
        key: `group-${nodeId}`,
        nodeId,
        title: label?.title ?? title,
        count,
        skippedInGroup: skipped,
        open,
        containerPath: label?.path ?? null,
      });
      if (!open) continue;
      for (const sample of samples ?? []) {
        const occs = extractSampleOccurrences(sample);
        const count = unlistedChanges(sample);
        const blanksTitle = sample.block_index == null && occs.length + count === 1 && !!emptied?.includes(nodeId);
        for (const item of occs) {
          rows.push({
            kind: 'change',
            key: `change-${item.key}`,
            item,
            blanksTitle,
            skipped: skippedSet.has(item.key),
          });
        }
        if (count > 0) {
          rows.push({ kind: 'unlisted', key: `unlisted-${nodeId}-${sample.block_index ?? 'title'}`, count });
        }
      }
      if (!samples || loading) rows.push({ kind: 'loading', key: `loading-${nodeId}`, nodeId });
      else if (remaining > 0) rows.push({ kind: 'more', key: `more-${nodeId}`, nodeId, remaining });
    }
    return rows;
  }, [chapters, openNodes, skippedSet, labels, emptied]);

  useRevealHit(list, treeRows.findIndex((row) => row.kind === 'change' && row.item.key === hit?.key));

  const { range, resetAnchor } = useReviewRange(treeRows, scanKey);
  const toggleSkipOccurrence = (key: string, include: boolean, meta?: CheckboxMeta) => {
    const cur = storeApi.getState().editTool.skippedKeys;
    const skippedKeys = [...range(key, !include, meta).update(cur)];
    patchEditTool({ skippedKeys, skipsResetChapter: null });
  };

  const scanCurrent = scan !== null && !dryRun.pending;
  // Apply writes what the list and the paper show, never a selection they have yet to catch up with.
  const canApply = scanCurrent && settled && !applying;
  const refreshing = dryRun.pending && treeRows.length > 0;

  const totalRawChanges = chapters.reduce((sum, c) => sum + c.count, 0);
  const totalItems = scan
    ? scan.kind === 'smart'
      ? (scan.report.samples_total ?? scan.report.blocks_modified + scan.report.titles_modified)
      : (scan.report.samples_total ?? 0)
    : null;
  const skippedCount = chapters.reduce((sum, c) => sum + c.skipped, 0);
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
      if (!scan || !canApply) return;
      void runApply(() => {
        // A review can list only a part of the changes, so it names the ones to leave out.
        const skip = buildOccurrenceList(editTool.skippedKeys, targetNodeId);
        const options = {
          ...(targetNodeId !== undefined && ownScope(targetNodeId)),
          skip: skip.length > 0 ? skip : undefined,
          expectedStateVersion: scan.state_version,
          dryRun: false,
        };
        return scan.kind === 'smart'
          ? applySmartTypography({ ...scan.query, ...options })
          : replaceText({ ...scan.query, ...options });
      }).then((res) => {
        if (!res || !mountedRef.current || targetNodeId !== undefined) return;
        patchEditTool({ skippedKeys: [], skipsResetChapter: null });
        if (closeAfter) onClose();
      });
    },
    [scan, canApply, editTool.skippedKeys, runApply, applySmartTypography, replaceText, patchEditTool, onClose],
  );

  const applySingleOccurrence = useCallback(
    (itemKey: string) => {
      if (!scan || !canApply) return;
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
    [scan, canApply, runApply, applySmartTypography, replaceText],
  );

  const renderGroupRow = (row: Extract<ReviewTreeRow, { kind: 'group' }>, isSticky = false) => {
    const pageRange = chapterMetricsMap.get(row.nodeId) ?? null;
    const chapterIncluded = Math.max(0, row.count - row.skippedInGroup);
    const blank = blankTitles.includes(row.nodeId);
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
          disabled={!canApply || chapterIncluded === 0 || blank}
          title={blank ? t('edit.blankTitlesTip') : undefined}
          ariaLabel={t('common.colonPair', { a: t('common.apply'), b: row.title })}
          testId={isSticky ? undefined : `edit-group-apply-${row.nodeId}`}
          onClick={() => applyScope(row.nodeId, false)}
        >
          {t('common.apply')}
        </QButton>
      </div>
    );
  };

  // Summary line describing the active rules or match options.
  const ruleLineSummary = useMemo(() => {
    if (mode === 'smart') {
      return t('edit.rulesActiveCount', {
        enabled: formatNumber(editTool.enabledRules.length, 0),
        total: formatNumber(SMART_RULES.length, 0),
      });
    }
    const flags: string[] = [];
    if (editTool.caseSensitive) flags.push(t('edit.caseSensitive'));
    if (editTool.wholeWord) flags.push(t('edit.wholeWord'));
    if (editTool.regex) flags.push('.*');
    if (editTool.includeTitles) flags.push(t('edit.includeTitles'));
    return flags.length > 0 ? flags.join(' · ') : t('edit.anyMatch');
  }, [
    mode,
    editTool.enabledRules,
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
  const rules = useReviewRules();
  const title = t(mode === 'smart' ? 'edit.smartTypography' : 'edit.findReplace');
  const applyDisabled = (mode === 'find' && !editTool.findQuery) || includedCount === 0 || !canApply
    || blankTitles.length > 0;

  return (
    <ProofingReviewFrame
      slots={slots}
      tool={mode}
      {...rules}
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
          fault={slots.compact ? fault : faultLabel}
          busy={applying || !scanCurrent}
          excluded={skippedSet}
          marks={marks}
          resultView={includedCount > 0 && !blankTitles.length ? undefined : null}
          undrawn={undrawn}
          onPick={pick}
          onToggle={toggleSkipOccurrence}
          onStep={step}
        />
      }
      refreshing={refreshing}
      onRescan={requestRescan}
      intro={mode === 'smart' && <ToolIntro tool="smart">{t('edit.smartIntro')}</ToolIntro>}
      scopeNote={<>
        {mode === 'find' && editTool.returnToWords && (
          <QButton variant="ghost" size="xs" disabled={applying} testId="btn-back-to-review-words"
            title={t('words.backTip')}
            onClick={() => slots.dialog.requestGuard(() => storeApi.getState().setProofingTool('words'))}>
            ← {t('words.back')}
          </QButton>
        )}
        {includesExcluded && (
          <span className={styles.excludedNote} role="status">{t('edit.includesExcluded')}</span>
        )}
      </>}
      aboveRules={mode === 'find' ? <FindInputsBar fault={fault} /> : undefined}
      rules={<EditRulesPane tool={mode} report={scan?.report} />}
      rulesSummary={ruleLineSummary}
      primaryAction={
        <QButton
          variant="primary"
          size="sm"
          disabled={applyDisabled}
          title={blankTitles.length > 0 ? t('edit.blankTitlesTip')
            : includedCount === 0 ? faultLabel ?? (scan ? t('edit.noChanges') : undefined) : undefined}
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
        {blankTitles.length > 0 && (
          <span role="status">
            <QButton
              variant="ghost"
              size="xs"
              className={styles.reviewNoticeBtn}
              title={t('edit.blankTitlesTip')}
              testId="edit-blank-titles-note"
              onClick={() => pick(occurrenceKey(blankTitles[0], null, 0))}
            >
              {tp('edit.blankTitles', blankTitles.length, {
                chapter: labels.get(blankTitles[0])?.title ?? groups.find((g) => g.nodeId === blankTitles[0])?.title ?? '',
              })}
            </QButton>
          </span>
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
          fault ? (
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
                  onClick={() => void loadMore(row.nodeId)}
                >
                  {t('edit.showMore')} ({formatNumber(row.remaining, 0)})
                </QButton>
              </div>
            );
          }

          const { item, skipped, blanksTitle } = row;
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
                  disabled={!canApply || blanksTitle}
                  title={blanksTitle ? t('edit.blankTitlesTip') : undefined}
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
