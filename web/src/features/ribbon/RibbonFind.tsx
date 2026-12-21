import { useEffect, useMemo, useRef } from 'react';
import type { ReplaceReport, ReplaceTextOptions } from '@/client/types';
import { useI18n } from '@/i18n';
import { useStudioShallow, useStudioStoreApi } from '@/state/studioStore';
import { QButton, QInput, useSingleFlightDryRun } from '@/ui';
import { ChevronLeft, ChevronRight } from '@/ui/icons';
import {
  buildChapterMarks, buildNodeMatchCounts, buildReviewGroups, extractSampleOccurrences,
  readChapterMatches, sharedCaptionNodes, type SampleOccurrenceItem,
} from '@/features/editReview/editReviewModel';
import { useEditScopeIds, useReviewSummary } from '@/features/editReview/EditScope';
import styles from './RibbonFind.module.css';

/** The core's sample window cap. */
const CHAPTER_PAGE_SIZE = 200;

interface RibbonFindScan {
  query: Omit<ReplaceTextOptions, 'dryRun' | 'samples'>;
  version: number | undefined;
  rescanToken: number;
}

interface RibbonFindResult {
  scan: RibbonFindScan;
  report: ReplaceReport;
  chapterId: number | null;
}

export function RibbonFind() {
  const { t, formatNumber } = useI18n();
  const storeApi = useStudioStoreApi();
  const {
    structure, projectGen, activeNodeId, selectedNodeId, editTool, setProofingTool,
    patchEditTool, replaceText, jumpToBlock, isShown,
  } = useStudioShallow((s) => ({
    structure: s.structure,
    projectGen: s.projectGen,
    activeNodeId: s.activeChapter?.node_id ?? s.selectedNodeId,
    selectedNodeId: s.selectedNodeId,
    editTool: s.editTool,
    setProofingTool: s.setProofingTool,
    patchEditTool: s.patchEditTool,
    replaceText: s.replaceText,
    jumpToBlock: s.jumpToBlock,
    isShown: s.ribbonTab === 'manuscript' && s.canvasView === 'edit' && !s.activeModal,
  }));

  // Bumped on every new request, so a superseded chapter read stops paging.
  const runTokenRef = useRef(0);
  const dryRun = useSingleFlightDryRun<
    {
      scan: RibbonFindScan;
      chapterId: number | null;
      step?: 1 | -1;
    },
    RibbonFindResult | null
  >({
    generation: projectGen,
    execute: async ({ scan, chapterId, step }) => {
      const { query } = scan;
      if (chapterId === null) {
        const report = await replaceText({ ...query, dryRun: true, samples: { limit: 0 } });
        return report ? { scan, report, chapterId } : null;
      }
      // Every match of the open chapter, so Text view marks and stepping reach past one page.
      const run = runTokenRef.current;
      const report = await readChapterMatches(
        replaceText,
        query,
        chapterId,
        CHAPTER_PAGE_SIZE,
        () => run !== runTokenRef.current,
        sharedCaptionNodes(storeApi.getState().images).has(chapterId),
      );
      if (!report || run !== runTokenRef.current) return null;
      if (step) {
        // The first or last sample identifies the destination block without loading other chapters.
        const sample = report.samples.at(step === 1 ? 0 : -1);
        const match = sample && extractSampleOccurrences(sample).at(step === 1 ? 0 : -1);
        if (match) {
          const now = storeApi.getState();
          if (now.activeModal || now.structure?.state_version !== scan.version ||
            now.selectedNodeId !== selectedNodeId || now.editTool.findQuery !== query.find) return null;
          patchEditTool({ currentOccurrenceKey: match.key });
          void jumpToBlock(chapterId, match.blockIndex ?? 0);
        }
      }
      return { scan, report, chapterId };
    },
  });

  const scopeNodeIds = useEditScopeIds();
  const findQuery = editTool.findQuery;
  const caseSensitive = editTool.caseSensitive;
  const wholeWord = editTool.wholeWord;
  const rescanToken = editTool.rescanToken;
  // A chapter jump already reads its matches. Reuse that scan until the query or book changes.
  const scan = useMemo<RibbonFindScan | null>(
    () => scopeNodeIds === null ? null : ({
      query: {
        scopeNodeIds,
        captionPlacements: true,
        find: findQuery,
        // A search has no replacement. An empty one would reject a full-title match.
        replace: '…',
        caseSensitive,
        wholeWord,
        includeTitles: true,
      },
      version: structure?.state_version,
      rescanToken,
    }),
    [
      scopeNodeIds, findQuery, caseSensitive, wholeWord,
      structure?.state_version, rescanToken,
    ],
  );
  const scanCurrent = scan !== null && dryRun.data?.scan === scan && dryRun.data.chapterId === activeNodeId;
  useReviewSummary(isShown && findQuery && scanCurrent ? dryRun.data?.report : undefined);
  const { reset, run, cancel } = dryRun;

  useEffect(() => {
    if (!isShown || !structure) return;
    if (!findQuery || !scan) {
      reset();
      patchEditTool({
        nodeMatchCounts: {},
        activeChapterMarks: {},
        currentOccurrenceKey: null,
      });
      return;
    }
    const timer = scanCurrent ? undefined : window.setTimeout(() => {
      run({ scan, chapterId: activeNodeId });
    }, 180);
    return () => {
      window.clearTimeout(timer);
      runTokenRef.current += 1;
      cancel();
    };
  }, [isShown, structure, findQuery, scan, scanCurrent, activeNodeId, reset, run, cancel, patchEditTool]);

  const chapterOccurrences = useMemo<SampleOccurrenceItem[]>(() => {
    const samples = dryRun.data?.report.samples ?? [];
    const out: SampleOccurrenceItem[] = [];
    for (const s of samples) {
      if (activeNodeId !== null && s.node_id !== activeNodeId) continue;
      out.push(...extractSampleOccurrences(s));
    }
    return out;
  }, [dryRun.data, activeNodeId]);

  const selected = chapterOccurrences.findIndex((occ) => occ.key === editTool.currentOccurrenceKey);
  const matchIndex = selected >= 0 ? selected : chapterOccurrences.length ? 0 : -1;
  const currentOcc = chapterOccurrences[matchIndex];

  // Sync counts and active-chapter inline marks into store for LeftPane + TextEditView.
  useEffect(() => {
    if (!isShown || !findQuery || !scan) return;
    // A Text view click can land between the scan render and this effect. Keep the newer selection.
    if (storeApi.getState().editTool.currentOccurrenceKey !== editTool.currentOccurrenceKey) return;
    const data = dryRun.data;
    // During a chapter jump the destination key arrives before the new chapter's samples.
    if (!data || !scanCurrent || dryRun.pending) {
      patchEditTool({ activeChapterMarks: {} });
      return;
    }
    const counts = buildNodeMatchCounts(data.report.by_node);
    const marks = buildChapterMarks(
      data.report.samples,
      activeNodeId,
      currentOcc?.key ?? null,
      new Set(),
    );
    patchEditTool({
      nodeMatchCounts: counts,
      activeChapterMarks: marks,
      currentOccurrenceKey: currentOcc?.key ?? null,
    });
  }, [
    isShown, findQuery, scan, scanCurrent, dryRun.data, dryRun.pending, activeNodeId,
    currentOcc?.key, editTool.currentOccurrenceKey, storeApi, patchEditTool,
  ]);

  const groups = useMemo(() => buildReviewGroups(dryRun.data?.report.by_node ?? []), [dryRun.data]);
  const groupIndex = groups.findIndex((group) => group.nodeId === activeNodeId);
  const preceding = groups.slice(0, Math.max(groupIndex, 0)).reduce((sum, group) => sum + group.count, 0);

  const report = dryRun.data?.report ?? null;
  const totalMatches = report?.replacements ?? 0;
  const ready = isShown && scanCurrent && !dryRun.pending;
  const canStep = ready && totalMatches > 0;
  const stepMatch = (delta: 1 | -1) => {
    if (!canStep || !dryRun.data || !groups.length) return;
    const next = matchIndex < 0 && delta < 0 ? chapterOccurrences.length - 1 : matchIndex + delta;
    if (!chapterOccurrences[next] && (groups.length > 1 || groupIndex < 0)) {
      // Without a local match, start at the first or last match in scope.
      const start = groupIndex < 0 && delta === -1 ? 0 : groupIndex;
      const target = groups[(start + delta + groups.length) % groups.length];
      run({ scan, chapterId: target.nodeId, step: delta });
      return;
    }
    const count = chapterOccurrences.length;
    const match = chapterOccurrences[(next + count) % count];
    if (match) {
      patchEditTool({ currentOccurrenceKey: match.key, findStep: editTool.findStep + 1 });
    }
  };

  const count = ready && findQuery ? t('edit.findOfTotal', {
    current: formatNumber(currentOcc ? preceding + matchIndex + 1 : 0, 0),
    total: formatNumber(totalMatches, 0),
  }) : '';
  const change = (value: string) => patchEditTool({
    findQuery: value, currentOccurrenceKey: null, skippedKeys: [], skipsResetChapter: null,
    activeChapterMarks: {}, nodeMatchCounts: {},
  });
  return (
    <div className={styles.find} role="search" aria-label={t('edit.findLabel')}>
      <QInput
        id="ribbon-search"
        testId="ribbon-find"
        ariaLabel={t('edit.findLabel')}
        value={findQuery}
        disabled={!structure}
        placeholder={t('edit.findPlaceholder')}
        onChange={change}
        onKeyDown={(e) => {
          if (e.nativeEvent.isComposing) return;
          if (e.key === 'Escape') {
            e.preventDefault();
            e.stopPropagation();
            change('');
            document.querySelector<HTMLElement>('[data-text-canvas]')?.focus({ preventScroll: true });
          } else if (e.key === 'Enter') {
            e.preventDefault();
            stepMatch(e.shiftKey ? -1 : 1);
          }
        }}
      />
      <div className={styles.actions}>
        <span className={styles.count} data-testid="ribbon-find-count" title={count} aria-live="polite">{count}</span>
        <QButton variant="ghost" size="xs" icon={<ChevronLeft />} ariaLabel={t('edit.findPrev')}
          title={t('edit.findPrev')} testId="ribbon-find-prev" disabled={!canStep} onClick={() => stepMatch(-1)} />
        <QButton variant="ghost" size="xs" icon={<ChevronRight />} ariaLabel={t('edit.findNext')}
          title={t('edit.findNext')} testId="ribbon-find-next" disabled={!canStep} onClick={() => stepMatch(1)} />
        <QButton variant="secondary" size="xs" title={t('tip.findReplace')} testId="ribbon-find-replace"
          disabled={!structure} onClick={() => setProofingTool('find')}>
          {t('edit.replaceMore')}
        </QButton>
      </div>
    </div>
  );
}
