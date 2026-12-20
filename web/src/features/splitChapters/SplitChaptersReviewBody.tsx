import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import reviewStyles from '@/features/editReview/EditReview.module.css';
import { visibleWhitespace } from '@/features/editReview/editReviewModel';
import { useEditScopeIds } from '@/features/editReview/EditScope';
import {
  ProofingDraftsNote,
  ProofingReviewFrame,
  ProofingReviewList,
} from '@/features/editReview/ProofingReviewFrame';
import { useOpenGroups, usePhonePeek, useRescanRequests } from '@/features/editReview/proofingReviewHooks';
import type { ProofingReviewBodyProps } from '@/features/editReview/proofingTools';
import { ToolIntro } from '@/features/panels/ToolIntro';
import { useI18n } from '@/i18n';
import { chapterBreakRuleKind, checkedSplitPoints, ruleAwaitsText } from '@/state/store/helpers';
import { findNodeDisplayTitle } from '@/state/structureTree';
import { useStudioShallow } from '@/state/studioStore';
import { QBadge, QButton, QCheckbox, QPendingSpinner } from '@/ui';
import { ChevronDown, ChevronRight } from '@/ui/icons';
import {
  buildSplitRows,
  candidatesByChapter,
  plannedChapters,
  RULE_LABELS,
  SIGNAL_LABELS,
  type SplitReviewRow,
  UNAVAILABLE_REASONS,
} from './splitChaptersModel';
import { SplitRulesPane } from './SplitRulesPane';
import styles from './SplitChapters.module.css';

const GROUP_ROW_HEIGHT = 38;
const OPENING_ROW_HEIGHT = 30;
const CANDIDATE_ROW_HEIGHT = 46;

const isGroupRow = (row: SplitReviewRow) => row.kind === 'group';
const rowHeight = (row: SplitReviewRow) =>
  row.kind === 'group' ? GROUP_ROW_HEIGHT : row.kind === 'opening' ? OPENING_ROW_HEIGHT : CANDIDATE_ROW_HEIGHT;

/**
 * Split Chapters review inside `ProofingReviewFrame` (`DA-09`, `DA-10`): the blocks the rule
 * found, grouped by chapter, each with the title and length of the chapter it would open. The
 * plan and its words come from a dry run of the split, so the list never estimates them itself.
 */
export function SplitChaptersReviewBody({
  tool,
  onClose,
  phoneMode = false,
  rulesView = false,
  onOpenRules,
  rescanRequest = 0,
  onScanPendingChange,
  initialOpenNodes = null,
  onOpenNodesChange,
  onJumpPeek,
}: ProofingReviewBodyProps<'chapters'>) {
  const { t, tp, formatNumber } = useI18n();
  const {
    structure,
    activeNodeId,
    splitTool,
    textDraftCount,
    structuralBusy,
    scanChapterBreaks,
    checkSplitCandidates,
    setSplitActiveCandidate,
    splitChaptersAt,
    jumpToBlock,
  } = useStudioShallow((s) => ({
    structure: s.structure,
    activeNodeId: s.activeChapter?.node_id ?? s.selectedNodeId,
    splitTool: s.splitTool,
    textDraftCount: Object.keys(s.textDrafts).length,
    structuralBusy: s.structuralBusy,
    scanChapterBreaks: s.scanChapterBreaks,
    checkSplitCandidates: s.checkSplitCandidates,
    setSplitActiveCandidate: s.setSplitActiveCandidate,
    splitChaptersAt: s.splitChaptersAt,
    jumpToBlock: s.jumpToBlock,
  }));
  const { rule, scanReport: report, excludedKeys, dryRunReport, dryRunPending, dryRunError } = splitTool;

  // The store skips a scan it already holds, so this runs on every scope or book change safely.
  const scopeIds = useEditScopeIds();
  const scopeKey = scopeIds === undefined ? 'all' : scopeIds === null ? 'none' : scopeIds.join(',');
  const stateVersion = structure?.state_version;
  useEffect(() => {
    void scanChapterBreaks();
  }, [scanChapterBreaks, scopeKey, stateVersion]);
  const [manualRescan, requestRescan] = useRescanRequests(rescanRequest);
  useEffect(() => {
    if (manualRescan > 0) void scanChapterBreaks({ force: true });
  }, [manualRescan, scanChapterBreaks]);

  const { openNodes, toggleGroup } = useOpenGroups(initialOpenNodes, activeNodeId, onOpenNodesChange);
  // A scope with one chapter opens it: the reader came to see its breaks.
  const onlyChapter = report?.by_node.length === 1 ? report.by_node[0].node_id : null;
  const autoOpenedRef = useRef<number | null>(null);
  useEffect(() => {
    if (onlyChapter === null || autoOpenedRef.current === onlyChapter) return;
    autoOpenedRef.current = onlyChapter;
    if (!openNodes.has(onlyChapter)) toggleGroup(onlyChapter);
  }, [onlyChapter, openNodes, toggleGroup]);

  const byChapter = useMemo(() => candidatesByChapter(report), [report]);
  const plan = useMemo(
    () => plannedChapters(dryRunPending ? null : dryRunReport),
    [dryRunReport, dryRunPending],
  );
  const excludedSet = useMemo(() => new Set(excludedKeys), [excludedKeys]);
  const rows = useMemo(
    () => buildSplitRows(byChapter, excludedSet, plan, openNodes),
    [byChapter, excludedSet, plan, openNodes],
  );

  const peekItems = useMemo(
    () =>
      rows.flatMap((row) =>
        row.kind === 'candidate'
          ? [{ key: row.key, nodeId: row.candidate.node_id, blockIndex: row.candidate.block_index }]
          : [],
      ),
    [rows],
  );
  const { listRef, peek } = usePhonePeek({
    phoneMode,
    rulesView,
    rowCount: rows.length,
    peekItems,
    onJumpPeek,
  });

  const untitled = t('chapterSplit.untitled');
  const chapterTitle = useCallback(
    (nodeId: number) =>
      (structure && findNodeDisplayTitle(structure.tree, nodeId)) ||
      t('structure.sectionFallback', { id: nodeId }),
    [structure, t],
  );
  const words = (count: number) => tp('chapterSplit.words', count, { count: formatNumber(count, 0) });

  const [splitting, setSplitting] = useState(false);
  const points = useMemo(
    () => (report ? checkedSplitPoints(report, excludedKeys) : []),
    [report, excludedKeys],
  );
  const busy = splitting || structuralBusy;
  const runSplit = async () => {
    if (!report || busy) return;
    setSplitting(true);
    try {
      await splitChaptersAt(points, report.state_version);
    } finally {
      setSplitting(false);
    }
  };

  const ruleKind = chapterBreakRuleKind(rule);
  const ruleLabel = t(RULE_LABELS[ruleKind]);
  let ruleSummary = ruleLabel;
  if (typeof rule !== 'string') {
    const detail =
      'starts_with' in rule
        ? visibleWhitespace(rule.starts_with.prefix)
        : 'regex' in rule
          ? rule.regex.pattern
          : 'format' in rule
            ? t(SIGNAL_LABELS[rule.format.signal])
            : (rule.headings.levels ?? []).map((level) => `H${level}`).join(' ');
    if (detail) ruleSummary = t('common.colonPair', { a: ruleLabel, b: detail });
  }

  const planReady = dryRunReport !== null && !dryRunPending && dryRunError === null;
  const splitLabel = !planReady
    ? t('chapterSplit.splitAction')
    : dryRunReport.nodes_created === 0
      ? tp('chapterSplit.renameOpening', dryRunReport.nodes_retitled)
      : tp('chapterSplit.splitInto', dryRunReport.chapters.length);
  const splitDisabled = points.length === 0 || !planReady || textDraftCount > 0 || busy || splitTool.scanPending;

  const renderGroupRow = (row: Extract<SplitReviewRow, { kind: 'group' }>, isSticky: boolean) => {
    const title = chapterTitle(row.nodeId);
    const available = row.availableKeys.length;
    return (
      <div
        className={reviewStyles.groupRow}
        role={isSticky ? undefined : 'treeitem'}
        aria-expanded={isSticky ? undefined : row.open}
        aria-level={isSticky ? undefined : 1}
      >
        <QCheckbox
          label={t('chapterSplit.checkChapterAria', { title })}
          hideLabel
          checked={available > 0 && row.checked === available}
          indeterminate={row.checked > 0 && row.checked < available}
          disabled={available === 0 || busy}
          testId={isSticky ? undefined : `split-group-check-${row.nodeId}`}
          onChange={(on) => checkSplitCandidates(row.availableKeys, on)}
        />
        <button
          type="button"
          className={reviewStyles.groupToggle}
          data-q-tip={title}
          aria-expanded={row.open}
          data-testid={isSticky ? undefined : `split-group-${row.nodeId}`}
          onClick={() => toggleGroup(row.nodeId)}
        >
          {row.open ? <ChevronDown size={13} aria-hidden="true" /> : <ChevronRight size={13} aria-hidden="true" />}
          <span className={reviewStyles.groupTitle} data-q-user-text="">{title}</span>
          <span className={reviewStyles.groupCount}>
            {row.checked < row.total
              ? `${formatNumber(row.checked, 0)}/${formatNumber(row.total, 0)}`
              : formatNumber(row.total, 0)}
          </span>
        </button>
      </div>
    );
  };

  const renderOpeningRow = (row: Extract<SplitReviewRow, { kind: 'opening' }>) => {
    const label =
      row.checked === 0
        ? t('chapterSplit.openingWhole')
        : row.renamed
          ? t('chapterSplit.openingRenamed')
          : t('chapterSplit.openingStays');
    const title = row.fact ? row.fact.title.trim() || untitled : chapterTitle(row.nodeId);
    return (
      <div className={styles.openingRow} role="treeitem" aria-level={2} data-testid={`split-opening-${row.nodeId}`}>
        <span className={styles.openingLabel}>{label}</span>
        {row.checked > 0 && (
          <span className={styles.openingTitle} data-q-user-text="">{title}</span>
        )}
        {row.fact && <span className={styles.rowWords}>{words(row.fact.words)}</span>}
      </div>
    );
  };

  const renderCandidateRow = (row: Extract<SplitReviewRow, { kind: 'candidate' }>) => {
    const c = row.candidate;
    const active = splitTool.activeCandidateKey === row.key;
    const reason = c.unavailable ? t(UNAVAILABLE_REASONS[c.unavailable]) : null;
    const title = c.title.trim();
    const blockNumber = c.block_index + 1;
    return (
      <div
        className={`${styles.candidateRow} ${active ? styles.candidateRowActive : ''} ${
          row.checked ? '' : styles.candidateRowOff
        }`}
        role="treeitem"
        aria-level={2}
        aria-selected={active}
        data-testid={`split-candidate-${c.node_id}-${c.block_index}`}
      >
        <QCheckbox
          label={t('chapterSplit.splitHereAria', { index: blockNumber })}
          hideLabel
          checked={row.checked}
          disabled={reason !== null || busy}
          title={reason ?? undefined}
          testId={`split-check-${c.node_id}-${c.block_index}`}
          onChange={(on) => checkSplitCandidates([row.key], on)}
        />
        <span className={reviewStyles.changeLoc}>¶{formatNumber(blockNumber, 0)}</span>
        <button
          type="button"
          className={styles.candidateMain}
          data-q-tip={t('edit.clickToJump')}
          onClick={() =>
            peek(() => {
              setSplitActiveCandidate(row.key);
              void jumpToBlock(c.node_id, c.block_index);
            })
          }
        >
          <span className={styles.candidateLine}>
            <span
              className={`${styles.candidateTitle} ${title ? '' : styles.untitled}`}
              data-q-user-text={title ? '' : undefined}
            >
              {title || untitled}
            </span>
            {c.heading_level != null && (
              <QBadge title={t('chapterSplit.levelAria', { level: c.heading_level })}>H{c.heading_level}</QBadge>
            )}
            {c.centered && <QBadge>{t('chapterSplit.signal.centered')}</QBadge>}
            {c.bold && <QBadge>{t('chapterSplit.signal.bold')}</QBadge>}
            {c.block_kind === 'scene_break' && <QBadge>{t('typeset.sceneBreak')}</QBadge>}
            {c.retitles_opening && <QBadge tone="accent">{t('chapterSplit.cue.renames')}</QBadge>}
            {row.words !== null && <span className={styles.rowWords}>{words(row.words)}</span>}
          </span>
          <span className={styles.candidateSnippet}>
            {reason && <span className={styles.unavailableNote}>{reason}</span>}
            <span className={styles.snippetText} data-q-user-text="">{c.preview_snippet}</span>
          </span>
        </button>
      </div>
    );
  };

  const awaitsText = ruleAwaitsText(rule);
  const empty = splitTool.scanPending ? (
    <QPendingSpinner pending variant="inline" label={t('common.loading')} />
  ) : splitTool.scanError ? (
    <span className={styles.errorText} role="alert" data-testid="split-scan-error">{splitTool.scanError}</span>
  ) : awaitsText ? (
    ruleKind === 'regex' ? t('chapterSplit.typePattern') : t('chapterSplit.typePrefix')
  ) : report ? (
    t('chapterSplit.noMatches')
  ) : null;

  return (
    <ProofingReviewFrame
      tool={tool}
      onClose={onClose}
      phoneMode={phoneMode}
      rulesView={rulesView}
      onOpenRules={onOpenRules}
      onScanPendingChange={onScanPendingChange}
      refreshing={splitTool.scanPending && rows.length > 0}
      onRescan={requestRescan}
      intro={<ToolIntro tool="chapters">{t('chapterSplit.intro')}</ToolIntro>}
      rules={<SplitRulesPane />}
      rulesSummary={ruleSummary}
      primaryAction={
        <QButton
          variant="primary"
          size="sm"
          disabled={splitDisabled}
          busy={splitting}
          testId="btn-split-chapters-apply"
          onClick={() => void runSplit()}
        >
          {splitLabel}
        </QButton>
      }
    >
      <div className={reviewStyles.reviewTotalsRow} aria-busy={splitTool.scanPending} data-testid="split-totals">
        {report && report.total_candidates > 0 && (
          <QBadge tone="accent">{tp('chapterSplit.foundCount', report.total_candidates)}</QBadge>
        )}
        {report?.truncated && (
          <span data-testid="split-truncated-note">
            {t('chapterSplit.truncated', {
              shown: formatNumber(report.candidates.length, 0),
              total: formatNumber(report.total_candidates, 0),
            })}
          </span>
        )}
        {dryRunError && (
          <span className={styles.errorText} role="alert" data-testid="split-plan-error">{dryRunError}</span>
        )}
        <ProofingDraftsNote peek={peek} />
        {!phoneMode && (
          <span className={`${reviewStyles.reviewRuleLine} ${reviewStyles.reviewRuleSummary}`} title={ruleSummary}>
            {ruleSummary}
          </span>
        )}
      </div>

      <ProofingReviewList
        listRef={listRef}
        rows={rows}
        rowHeight={CANDIDATE_ROW_HEIGHT}
        getRowHeight={rowHeight}
        role="tree"
        ariaLabel={t('chapterSplit.title')}
        testId="split-review-tree"
        itemKey={(row) => row.key}
        isGroupRow={isGroupRow}
        renderStickyGroup={(row) => row.kind === 'group' && renderGroupRow(row, true)}
        empty={empty}
        renderRow={(row) =>
          row.kind === 'group'
            ? renderGroupRow(row, false)
            : row.kind === 'opening'
              ? renderOpeningRow(row)
              : renderCandidateRow(row)
        }
      />
    </ProofingReviewFrame>
  );
}
