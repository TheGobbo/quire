import { useEffect, useMemo, useRef } from 'react';
import { humanizeError } from '@/client/humanizeError';
import type { QuireError, ReplaceReport, ReplaceTextOptions } from '@/client/types';
import { useI18n } from '@/i18n';
import { DEFAULT_FIND_OPTIONS } from '@/state/store/helpers';
import { useStudioShallow, useStudioStoreApi } from '@/state/studioStore';
import { QButton, QCheckbox, QInput, useSingleFlightDryRun } from '@/ui';
import { QPopover } from '@/ui/QPopover';
import { ChevronLeft, ChevronRight, Search, X } from '@/ui/icons';
import {
  buildChapterMarks, buildNodeMatchCounts, buildReviewGroups, changedFind, extractSampleOccurrences,
  readChapterMatches, sameFindOptions, sharedCaptionNodes, type SampleOccurrenceItem,
} from '@/features/editReview/editReviewModel';
import { useReviewSummary } from '@/features/editReview/EditScope';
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
  /** `null` when the engine refused the pattern, for the reason in `fault`. */
  report: ReplaceReport | null;
  fault?: QuireError;
  chapterId: number | null;
}

export function RibbonFind() {
  const { t, formatNumber } = useI18n();
  const storeApi = useStudioStoreApi();
  const inputRef = useRef<HTMLInputElement>(null);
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
      // A pattern is unfinished on most keystrokes, so its fault shows here and raises no notice.
      let fault: QuireError | undefined;
      const search = (opts: ReplaceTextOptions) => replaceText(opts, (error) => { fault = error; });
      if (chapterId === null) {
        const report = await search({ ...query, dryRun: true, samples: { limit: 0 } });
        return report || fault ? { scan, report, fault, chapterId } : null;
      }
      // Every match of the open chapter, so Text view marks and stepping reach past one page.
      const run = runTokenRef.current;
      const report = await readChapterMatches(
        search,
        query,
        chapterId,
        CHAPTER_PAGE_SIZE,
        () => run !== runTokenRef.current,
        sharedCaptionNodes(storeApi.getState().images).has(chapterId),
      );
      if (run !== runTokenRef.current) return null;
      if (!report) return fault ? { scan, report, fault, chapterId } : null;
      if (step) {
        // The first or last sample identifies the destination block without loading other chapters.
        const sample = report.samples.at(step === 1 ? 0 : -1);
        const match = sample && extractSampleOccurrences(sample).at(step === 1 ? 0 : -1);
        if (match) {
          const now = storeApi.getState();
          if (now.projectGen !== projectGen || now.activeModal || now.structure?.state_version !== scan.version ||
            now.selectedNodeId !== selectedNodeId || now.editTool.findQuery !== query.find ||
            !sameFindOptions(now.editTool, query)) return null;
          patchEditTool({ currentOccurrenceKey: match.key });
          void jumpToBlock(chapterId, match.blockIndex ?? 0);
        }
      }
      return { scan, report, chapterId };
    },
  });

  const { findQuery, caseSensitive, wholeWord, regex, includeTitles, rescanToken } = editTool;
  const optionsActive = !sameFindOptions(editTool, DEFAULT_FIND_OPTIONS);
  // A chapter jump already reads its matches. Reuse that scan until the query or book changes.
  const scan = useMemo<RibbonFindScan>(
    () => ({
      query: {
        captionPlacements: true,
        find: findQuery,
        // A search has no replacement. An empty one would reject a full-title match.
        replace: '…',
        caseSensitive,
        wholeWord,
        regex,
        includeTitles,
      },
      version: structure?.state_version,
      rescanToken,
    }),
    [findQuery, caseSensitive, wholeWord, regex, includeTitles, structure?.state_version, rescanToken],
  );
  const scanCurrent = dryRun.data?.scan === scan && dryRun.data.chapterId === activeNodeId;
  // The next keystroke's answer replaces the fault, so it does not blink while that scan runs.
  const fault = findQuery && regex ? dryRun.data?.fault : undefined;
  const faultReason = fault && humanizeError(fault, t).message;
  useReviewSummary(isShown && findQuery && scanCurrent ? dryRun.data?.report ?? undefined : undefined);
  const { reset, run, cancel } = dryRun;
  const previousQuery = useRef(scan.query);

  useEffect(() => {
    const optionsChanged = !sameFindOptions(previousQuery.current, scan.query);
    previousQuery.current = scan.query;
    if (!isShown || !structure) return;
    if (!findQuery) {
      reset();
      patchEditTool({
        nodeMatchCounts: {},
        activeChapterMarks: {},
        currentOccurrenceKey: null,
      });
      return;
    }
    const rescan = () => run({ scan, chapterId: activeNodeId });
    let timer: number | undefined;
    if (!scanCurrent) {
      // Toggle clicks are discrete changes. Only typing and background refreshes need the debounce.
      if (optionsChanged) rescan();
      else timer = window.setTimeout(rescan, 180);
    }
    return () => {
      window.clearTimeout(timer);
      runTokenRef.current += 1;
      cancel();
    };
  }, [isShown, structure, findQuery, scan, scanCurrent, activeNodeId, reset, run, cancel, patchEditTool]);

  const chapterOccurrences = useMemo<SampleOccurrenceItem[]>(() => {
    const samples = dryRun.data?.report?.samples ?? [];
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
    if (!isShown || !findQuery) return;
    // A Text view click can land between the scan render and this effect. Keep the newer selection.
    if (storeApi.getState().editTool.currentOccurrenceKey !== editTool.currentOccurrenceKey) return;
    const data = dryRun.data;
    // During a chapter jump the destination key arrives before the new chapter's samples.
    if (!data || !scanCurrent || dryRun.pending) {
      patchEditTool({ activeChapterMarks: {} });
      return;
    }
    const counts = buildNodeMatchCounts(data.report?.by_node ?? []);
    const marks = buildChapterMarks(
      data.report?.samples ?? [],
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

  const groups = useMemo(() => buildReviewGroups(dryRun.data?.report?.by_node ?? []), [dryRun.data]);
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
      // The sampled chapter can sit between matches, including outside the loaded tree.
      const before = report?.preceding_match_nodes ?? 0;
      const index = groupIndex >= 0 ? groupIndex + delta : delta === 1 ? before : before - 1;
      const target = groups[(index + groups.length) % groups.length];
      run({ scan, chapterId: target.nodeId, step: delta });
      return;
    }
    const count = chapterOccurrences.length;
    const match = chapterOccurrences[(next + count) % count];
    if (match) {
      patchEditTool({ currentOccurrenceKey: match.key, findStep: editTool.findStep + 1 });
    }
  };

  const count = ready && report && findQuery ? t('edit.findOfTotal', {
    current: formatNumber(currentOcc ? preceding + matchIndex + 1 : 0, 0),
    total: formatNumber(totalMatches, 0),
  }) : '';
  const change = (findQuery: string) => patchEditTool(changedFind({ findQuery }));
  return (
    <div className={styles.find} role="search" aria-label={t('edit.findLabel')}>
      <div className={styles.search}>
        <Search className={styles.glass} aria-hidden="true" />
        <QInput
          id="ribbon-search"
          inputRef={inputRef}
          testId="ribbon-find"
          ariaLabel={t('edit.findLabel')}
          value={findQuery}
          disabled={!structure}
          invalid={!!fault}
          ariaDescribedBy={fault && 'ribbon-find-count'}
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
        {findQuery && (
          <QButton variant="ghost" size="xs" icon={<X />} ariaLabel={t('edit.clearSearch')}
            title={t('edit.clearSearch')} testId="ribbon-find-clear" onClick={() => {
              change('');
              inputRef.current?.focus({ preventScroll: true });
            }} />
        )}
      </div>
      <div className={styles.actions}>
        <div className={styles.stepper}>
          {/* A fault leaves nothing to step through, and its label needs the arrows' room. */}
          {!fault && (
            <QButton variant="ghost" size="xs" icon={<ChevronLeft />} ariaLabel={t('edit.findPrev')}
              title={t('edit.findPrev')} testId="ribbon-find-prev" disabled={!canStep} onClick={() => stepMatch(-1)} />
          )}
          <span id="ribbon-find-count" className={styles.count} role="status" data-testid="ribbon-find-count"
            data-fault={fault ? '' : undefined} aria-label={faultReason} data-q-tip={faultReason} title={count}>
            {fault ? t('edit.patternFault') : count}
          </span>
          {!fault && (
            <QButton variant="ghost" size="xs" icon={<ChevronRight />} ariaLabel={t('edit.findNext')}
              title={t('edit.findNext')} testId="ribbon-find-next" disabled={!canStep} onClick={() => stepMatch(1)} />
          )}
        </div>
        <div className={styles.trailing}>
          <QButton variant="ghost" size="xs" title={t('tip.findReplace')} testId="ribbon-find-replace"
            disabled={!structure} onClick={() => setProofingTool('find')}>
            {t('edit.replaceMore')}
          </QButton>
          <span className={styles.divider} aria-hidden="true" />
          <QPopover trigger="Aa.*" label={t('edit.findOptionsAria')} active={optionsActive}
            disabled={!structure} testId="ribbon-find-options">
            <div className={styles.options}>
              <div className={styles.option}>
                <QCheckbox label={t('edit.caseSensitive')} checked={caseSensitive}
                  onChange={(caseSensitive) => patchEditTool(changedFind({ caseSensitive }))} />
                <span aria-hidden="true">Aa</span>
              </div>
              <div className={styles.option}>
                <QCheckbox label={t('edit.wholeWord')} checked={wholeWord}
                  onChange={(wholeWord) => patchEditTool(changedFind({ wholeWord }))} />
                <span aria-hidden="true">ab</span>
              </div>
              <div className={styles.option}>
                <QCheckbox label={t('edit.regex')} checked={regex}
                  onChange={(regex) => patchEditTool(changedFind({ regex }))} />
                <span aria-hidden="true">.*</span>
              </div>
              <div className={styles.option}>
                <QCheckbox label={t('edit.includeTitles')} checked={includeTitles}
                  onChange={(includeTitles) => patchEditTool(changedFind({ includeTitles }))} />
              </div>
              <div className={styles.reset}>
                <QButton variant="ghost" size="xs" testId="ribbon-find-reset-options" disabled={!optionsActive}
                  onClick={() => patchEditTool(changedFind(DEFAULT_FIND_OPTIONS))}>
                  {t('edit.resetOptions')}
                </QButton>
              </div>
            </div>
          </QPopover>
        </div>
      </div>
    </div>
  );
}
