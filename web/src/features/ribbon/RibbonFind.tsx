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
  buildChapterMarks, buildNodeMatchCounts, buildReviewGroups, changedFind, chapterOccurrences, countChanges,
  listMatchAt, matchPosition, readChapterMatches, sameFindOptions, sharedCaptionNodes,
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
      /** Go to the first or the last match of a chapter that is not open. */
      step?: 1 | -1;
      /** Go to the match at `position` of the open chapter, which `report` does not list. */
      jump?: { report: ReplaceReport; position: number };
    },
    RibbonFindResult | null
  >({
    generation: projectGen,
    execute: async ({ scan, chapterId, step, jump }) => {
      const { query } = scan;
      // A pattern is unfinished on most keystrokes, so its fault shows here and raises no notice.
      let fault: QuireError | undefined;
      const search = (opts: ReplaceTextOptions) => replaceText(opts, (error) => { fault = error; });
      if (chapterId === null) {
        const report = await search({ ...query, dryRun: true, samples: { limit: 0 } });
        return report || fault ? { scan, report, fault, chapterId } : null;
      }
      // Every block of the open chapter with a match, so marks and stepping reach past one page.
      const run = runTokenRef.current;
      const superseded = () => run !== runTokenRef.current;
      const keepScope = sharedCaptionNodes(storeApi.getState().images).has(chapterId);
      const report = jump?.report ??
        await readChapterMatches(search, query, chapterId, CHAPTER_PAGE_SIZE, superseded, keepScope);
      if (superseded()) return null;
      if (!report) return fault ? { scan, report, fault, chapterId } : null;
      // The report can hold too many matches to list, so read the part with the one to go to. A new
      // scan keeps the one it was on.
      const position = jump?.position ?? (step === 1 ? 1 : step === -1 ? countChanges(report.samples)
        : matchPosition(report.samples, storeApi.getState().editTool.currentOccurrenceKey));
      const found = position ? await listMatchAt(search, query, chapterId, report, position, keepScope) : null;
      if (superseded()) return null;
      if (position && (step || jump)) {
        const now = storeApi.getState();
        if (!found || now.projectGen !== projectGen || now.activeModal ||
          now.structure?.state_version !== scan.version || now.selectedNodeId !== selectedNodeId ||
          now.editTool.findQuery !== query.find || !sameFindOptions(now.editTool, query)) return null;
        patchEditTool({ currentOccurrenceKey: found.match.key });
        if (step) void jumpToBlock(chapterId, found.match.blockIndex ?? 0);
      }
      return { scan, report: found?.report ?? report, chapterId };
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

  const samples = useMemo(
    () => dryRun.data?.report?.samples.filter((s) => s.node_id === activeNodeId) ?? [],
    [dryRun.data, activeNodeId],
  );
  const occurrences = useMemo(() => chapterOccurrences(samples), [samples]);
  const currentOcc = occurrences.find((occ) => occ.key === editTool.currentOccurrenceKey) ?? occurrences[0];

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
  const totalMatches = report?.matches ?? 0;
  const ready = isShown && scanCurrent && !dryRun.pending;
  const canStep = ready && totalMatches > 0;
  const stepMatch = (delta: 1 | -1) => {
    if (!canStep || !report || !groups.length) return;
    const last = countChanges(samples);
    let position = currentOcc ? currentOcc.position + delta : 0;
    if (position < 1 || position > last) {
      if (groups.length > 1 || groupIndex < 0) {
        // The sampled chapter can sit between matches, including outside the loaded tree.
        const before = report.preceding_match_nodes ?? 0;
        const index = groupIndex >= 0 ? groupIndex + delta : delta === 1 ? before : before - 1;
        const target = groups[(index + groups.length) % groups.length];
        run({ scan, chapterId: target.nodeId, step: delta });
        return;
      }
      position = delta === 1 ? 1 : last;
    }
    const match = occurrences.find((occ) => occ.position === position);
    if (match) patchEditTool({ currentOccurrenceKey: match.key, findStep: editTool.findStep + 1 });
    else run({ scan, chapterId: activeNodeId, jump: { report, position } });
  };

  const count = ready && report && findQuery ? t('edit.findOfTotal', {
    current: formatNumber(currentOcc ? preceding + currentOcc.position : 0, 0),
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
