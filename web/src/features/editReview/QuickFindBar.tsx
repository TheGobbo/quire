import { ChevronDown, ChevronUp, X } from '@/ui/icons';
import { type RefObject, useCallback, useEffect, useEffectEvent, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { flushSync } from 'react-dom';
import type { ReplaceReport, ReplaceTextOptions } from '@/client/types';
import { useI18n } from '@/i18n';
import { useStudioShallow, useStudioStoreApi } from '@/state/studioStore';
import {
  modalDialogOpen,
  QButton,
  QInput,
  restoreFocusAfterClose,
  useBackDismiss,
  useCoarsePointer,
  useKeyboardInset,
  usePhoneLayout,
  useSingleFlightDryRun,
} from '@/ui';
import {
  buildChapterMarks,
  buildNodeMatchCounts,
  buildReviewGroups,
  excludedReviewNodes,
  extractSampleOccurrences,
  parseOccurrenceKey,
  readChapterMatches,
  sharedCaptionNodes,
  type SampleOccurrenceItem,
} from './editReviewModel';
import { EditScope, useEditScopeIds, useReviewSummary } from './EditScope';
import { restoreEditOpener } from './editFocus';
import { afterSingle, nextOriginal, useQuickFindTarget, type FindCursor } from './quickFindNavigation';
import { FindOptionsBar } from './FindOptionsBar';
import styles from './EditReview.module.css';

/** The core's sample window cap. */
const CHAPTER_PAGE_SIZE = 200;

interface QuickFindScan {
  query: Omit<ReplaceTextOptions, 'dryRun' | 'samples'>;
  version: number | undefined;
  rescanToken: number;
  manualRescan: number;
}

interface QuickFindResult {
  scan: QuickFindScan;
  report: ReplaceReport;
  chapterId: number | null;
}

function focusFindInput() {
  const input = document.querySelector<HTMLInputElement>('[data-testid="input-find-text"]');
  input?.focus();
  input?.select();
}

/**
 * Compact inline Find & Replace bar docked inside `TextEditView`'s fixed head (`ed-text-head`).
 * Shares `editTool` query/options state with `TextDiffReviewBody` so opening `"Review"` carries over
 * everything seamlessly.
 */
export function QuickFindBar({ stageRef, activeBlockKey, editorInert }: {
  stageRef: RefObject<HTMLDivElement | null>;
  activeBlockKey: string | null;
  editorInert: boolean;
}) {
  const { t, tp, formatNumber } = useI18n();
  const storeApi = useStudioStoreApi();
  const {
    structure,
    projectGen,
    activeChapter,
    selectedNodeId,
    textDrafts,
    editFindBarOpen,
    rightToolPanel,
    editTool,
    openQuickFind,
    closeQuickFind,
    setRightToolPanel,
    patchEditTool,
    replaceText,
    jumpToBlock,
    jumpToTextDraft,
    setPhoneFindKeyboardOpen,
  } = useStudioShallow((s) => ({
    structure: s.structure,
    projectGen: s.projectGen,
    activeChapter: s.activeChapter,
    selectedNodeId: s.selectedNodeId,
    textDrafts: s.textDrafts,
    editFindBarOpen: s.editFindBarOpen,
    rightToolPanel: s.rightToolPanel,
    editTool: s.editTool,
    openQuickFind: s.openQuickFind,
    closeQuickFind: s.closeQuickFind,
    setRightToolPanel: s.setRightToolPanel,
    patchEditTool: s.patchEditTool,
    replaceText: s.replaceText,
    jumpToBlock: s.jumpToBlock,
    jumpToTextDraft: s.jumpToTextDraft,
    setPhoneFindKeyboardOpen: s.setPhoneFindKeyboardOpen,
  }));

  const isPhone = usePhoneLayout();
  const isTouch = useCoarsePointer();
  const { keyboardOpen } = useKeyboardInset(isPhone);
  const isShown = editFindBarOpen && rightToolPanel === null;
  const activeNodeId = activeChapter?.node_id ?? selectedNodeId;
  const textDraftCount = Object.keys(textDrafts).length;

  const [applying, setApplying] = useState(false);
  const applyingRef = useRef(false);
  const [manualRescan, setManualRescan] = useState(0);
  const [focusedField, setFocusedField] = useState<'find' | 'replace' | null>(null);
  const openerRef = useRef<HTMLElement | null>(null);
  const applyFocus = useRef<HTMLButtonElement | null>(null);

  const pendingFocus = useRef<number | null>(null);
  const requestFindFocus = useEffectEvent(() => {
    pendingFocus.current = editorInert ? projectGen : null;
    if (!editorInert) focusFindInput();
  });

  // Switch before the next keystroke can reach the manuscript. A later frame
  // could also reselect Find after the user has moved on to Replace.
  useLayoutEffect(() => {
    if (!isShown) return;
    const active = document.activeElement;
    if (
      active instanceof HTMLElement &&
      active !== document.body &&
      !active.closest('[data-testid="quick-find-bar"]')
    ) {
      openerRef.current = active;
    }
    requestFindFocus();
  }, [isShown]);

  // Undo can leave the visible editor inert until its chapter read completes.
  useLayoutEffect(() => {
    if (isShown && editorInert) {
      // A newer interaction wins even when focus cycles back to the opener.
      const cancel = () => { pendingFocus.current = null; };
      document.addEventListener('focusin', cancel, true);
      document.addEventListener('pointerdown', cancel, true);
      return () => {
        document.removeEventListener('focusin', cancel, true);
        document.removeEventListener('pointerdown', cancel, true);
      };
    }
    const requested = pendingFocus.current === projectGen;
    pendingFocus.current = null;
    if (isShown && requested && !modalDialogOpen()) focusFindInput();
  }, [editorInert, isShown, projectGen]);

  const handleClose = useCallback(() => {
    restoreEditOpener(openerRef.current, 'ribbon-find-replace');
    closeQuickFind();
  }, [closeQuickFind]);

  const kbCollapse: 'query' | 'replace' | null =
    isPhone && isShown && keyboardOpen && focusedField !== null
      ? focusedField === 'replace'
        ? 'replace'
        : 'query'
      : null;

  useEffect(() => {
    setPhoneFindKeyboardOpen(kbCollapse !== null);
    return () => setPhoneFindKeyboardOpen(false);
  }, [kbCollapse, setPhoneFindKeyboardOpen]);

  useBackDismiss((isPhone || isTouch) && isShown, handleClose);

  // Global Ctrl+F / Cmd+F opens Quick Find in Text view (or focuses input in Find review).
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && !e.altKey && e.key.toLowerCase() === 'f') {
        if (modalDialogOpen(e)) return;
        const st = storeApi.getState();
        if (!st.structure || !st.capabilities.can_edit_text) return;
        e.preventDefault();
        if (st.rightToolPanel === 'find') {
          // Compact layouts mount the Find inputs only while the Rules drawer is open.
          if (!st.leftPaneOpen) flushSync(() => st.setLeftPaneOpen(true));
          focusFindInput();
        } else {
          openQuickFind();
          if (st.editFindBarOpen && !st.rightToolPanel) requestFindFocus();
        }
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [openQuickFind, storeApi]);

  // Escape closes Quick Find when focus is inside the bar (or Text view without an active block editor).
  useEffect(() => {
    if (!isShown) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key !== 'Escape' || e.defaultPrevented || modalDialogOpen(e)) return;
      if (document.querySelector('[data-testid="left-pane-drawer"]')) return;
      const target = e.target instanceof Element ? e.target : document.activeElement;
      if (target?.closest('[data-q-active-block-editor="true"]')) return;
      e.preventDefault();
      handleClose();
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [isShown, handleClose]);

  // Bumped on every new request, so a superseded chapter read stops paging.
  const runTokenRef = useRef(0);
  const dryRun = useSingleFlightDryRun<
    {
      scan: QuickFindScan;
      chapterId: number | null;
      step?: 1 | -1;
    },
    QuickFindResult | null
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
          if (!now.editFindBarOpen || now.rightToolPanel || now.structure?.state_version !== scan.version ||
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
  const replaceVal = editTool.replaceText;
  const caseSensitive = editTool.caseSensitive;
  const wholeWord = editTool.wholeWord;
  const includeTitles = editTool.includeTitles;
  const rescanToken = editTool.rescanToken;
  const scope = editTool.scope;
  const search = useMemo(
    () => ({ isShown, projectGen, activeNodeId, scope, findQuery, caseSensitive, wholeWord, includeTitles }),
    [isShown, projectGen, activeNodeId, scope, findQuery, caseSensitive, wholeWord, includeTitles],
  );
  const [afterReplace, setAfterReplace] = useState<{
    search: typeof search;
    version: number;
    cursor?: FindCursor;
  }>();

  // A chapter jump already reads its matches. Reuse that scan until the query or book changes.
  const scan = useMemo<QuickFindScan | null>(
    () => scopeNodeIds === null ? null : ({
      query: {
        scopeNodeIds,
        captionPlacements: true,
        find: findQuery,
        replace: replaceVal,
        caseSensitive,
        wholeWord,
        includeTitles,
      },
      version: structure?.state_version,
      rescanToken,
      manualRescan,
    }),
    [
      scopeNodeIds, findQuery, replaceVal, caseSensitive, wholeWord, includeTitles,
      structure?.state_version, rescanToken, manualRescan,
    ],
  );
  const scanCurrent = scan !== null && dryRun.data?.scan === scan && dryRun.data.chapterId === activeNodeId;
  useReviewSummary(isShown && scanCurrent ? dryRun.data?.report : undefined);
  const { reset, run, cancel } = dryRun;

  useEffect(() => {
    if (!isShown || !structure || applying) return;
    if (!findQuery || !scan) {
      reset();
      patchEditTool({
        nodeMatchCounts: {},
        activeChapterMarks: {},
        currentOccurrenceKey: null,
        findTotalCount: null,
        findScannedQuery: '',
        findScannedReplacement: '',
        scanPending: false,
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
  }, [isShown, structure, applying, findQuery, scan, scanCurrent, activeNodeId, reset, run, cancel, patchEditTool]);

  const chapterOccurrences = useMemo<SampleOccurrenceItem[]>(() => {
    const samples = dryRun.data?.report.samples ?? [];
    const out: SampleOccurrenceItem[] = [];
    for (const s of samples) {
      if (activeNodeId !== null && s.node_id !== activeNodeId) continue;
      out.push(...extractSampleOccurrences(s));
    }
    return out;
  }, [dryRun.data, activeNodeId]);

  const cursor = afterReplace?.search === search && afterReplace.version === scan?.version
    ? afterReplace.cursor : undefined;
  const nextIndex = useMemo(() => nextOriginal(chapterOccurrences, cursor), [chapterOccurrences, cursor]);
  const selected = chapterOccurrences.findIndex((occ) => occ.key === editTool.currentOccurrenceKey);
  const matchIndex = selected >= 0 ? selected : nextIndex;
  const currentOcc = chapterOccurrences[matchIndex] ?? null;

  // Sync counts and active-chapter inline marks into store for LeftPane + TextEditView.
  useEffect(() => {
    if (!isShown || !findQuery || !scan || applying) return;
    // A Text view click can land between the scan render and this effect. Keep the newer selection.
    if (storeApi.getState().editTool.currentOccurrenceKey !== editTool.currentOccurrenceKey) return;
    const data = dryRun.data;
    // During a chapter jump the destination key arrives before the new chapter's samples.
    if (!data || !scanCurrent || dryRun.pending) {
      patchEditTool({ scanPending: dryRun.pending, activeChapterMarks: {} });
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
      findTotalCount: data.report.replacements,
      findScannedQuery: data.scan.query.find,
      findScannedReplacement: data.scan.query.replace,
      scanPending: dryRun.pending,
    });
  }, [
    isShown, findQuery, scan, scanCurrent, applying, dryRun.data, dryRun.pending, activeNodeId,
    currentOcc?.key, editTool.currentOccurrenceKey, storeApi, patchEditTool,
  ]);

  const groups = useMemo(() => buildReviewGroups(dryRun.data?.report.by_node ?? []), [dryRun.data]);
  const includesExcluded = useMemo(
    () => excludedReviewNodes(groups, structure).size > 0,
    [groups, structure],
  );
  const groupIndex = groups.findIndex((group) => group.nodeId === activeNodeId);
  const preceding = groups.slice(0, Math.max(groupIndex, 0)).reduce((sum, group) => sum + group.count, 0);

  const report = dryRun.data?.report ?? null;
  const totalMatches = report?.replacements ?? 0;
  const ready = isShown && scanCurrent && !dryRun.pending && !applying;
  const canStep = ready && totalMatches > 0;
  const marked = currentOcc && editTool.activeChapterMarks[currentOcc.blockIndex ?? 'title']
    ?.some((mark) => mark.current && mark.key === currentOcc.key);
  const target = useQuickFindTarget(
    stageRef, activeChapter, search, scan?.version, currentOcc, ready && Boolean(marked), jumpToBlock,
  );
  const blockKey = currentOcc?.blockIndex == null ? null : `${currentOcc.nodeId}:${currentOcc.blockIndex}`;
  const editing = blockKey && (activeBlockKey === blockKey || textDrafts[blockKey]);
  const canReplace = canStep && currentOcc !== null && !editing && target.revealed;

  useEffect(() => {
    if (!isShown) applyFocus.current = null;
    if (!applyFocus.current || !ready || (currentOcc && !target.revealed)) return;
    const button = applyFocus.current;
    if (document.activeElement === document.body || document.activeElement === button) {
      restoreFocusAfterClose(button.matches('[aria-disabled=true]') ? null : button, '[data-testid="input-find-text"]');
    }
    applyFocus.current = null;
  }, [isShown, ready, currentOcc, target.revealed]);

  if (!isShown) return null;

  const stepMatch = (delta: 1 | -1) => {
    if (!canStep || !dryRun.data || !groups.length) return;
    setAfterReplace(undefined);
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
      target.step();
      patchEditTool({ currentOccurrenceKey: match.key });
    }
  };

  const hasNoMatches = Boolean(findQuery && scanCurrent && totalMatches === 0);
  const replaceAllNeedsText = replaceVal.length === 0;

  const runApply = async (fn: () => Promise<ReplaceReport | null>, single = false) => {
    if (applyingRef.current) return;
    applyingRef.current = true;
    const active = document.activeElement;
    applyFocus.current = active instanceof HTMLButtonElement && active.closest('[data-testid="quick-find-bar"]')
      ? active : null;
    setApplying(true);
    try {
      const res = await fn();
      if (res && storeApi.getState().projectGen === projectGen) {
        patchEditTool({ skippedKeys: [], skipsResetChapter: null });
        if (single && res.replacements === 1) {
          setAfterReplace({
            search,
            version: res.state_version,
            cursor: afterSingle(chapterOccurrences[matchIndex], nextIndex === matchIndex ? cursor : undefined),
          });
        }
      }
      setManualRescan((n) => n + 1);
    } finally {
      applyingRef.current = false;
      setApplying(false);
    }
  };

  const replaceCurrent = () => {
    if (!currentOcc || !report || !canReplace || !target.confirm()) return;
    const occ = parseOccurrenceKey(currentOcc.key);
    if (!occ) return;
    void runApply(() =>
      replaceText({
        ...scan.query,
        only: [occ],
        expectedStateVersion: report.state_version,
        dryRun: false,
      }),
      true,
    );
  };

  const replaceAll = () => {
    if (!report || !canStep || replaceAllNeedsText) return;
    void runApply(() =>
      replaceText({
        ...scan.query,
        expectedStateVersion: report.state_version,
        dryRun: false,
      }),
    );
  };

  return (
    <div
      className={styles.quickFindWrap}
      data-testid="quick-find-bar"
      data-q-slot="quick-find"
      data-kb-collapse={kbCollapse ?? undefined}
      onFocusCapture={(e) => {
        const target = e.target;
        if (!(target instanceof Element)) return;
        const tid = target.getAttribute('data-testid');
        if (tid === 'input-replace-text') setFocusedField('replace');
        else if (tid === 'input-find-text') setFocusedField('find');
      }}
      onBlurCapture={(e) => {
        const next = e.relatedTarget;
        if (next instanceof Node && e.currentTarget.contains(next)) return;
        setFocusedField(null);
      }}
    >
      <div className={styles.quickFindBar} role="search" aria-label={t('edit.findReplace')}>
        <div className={styles.quickFindRow1}>
          <div
            className={`${styles.quickFindInputWrap} ${hasNoMatches ? styles.quickFindInputNoMatch : ''}`}
          >
            <QInput
              ariaLabel={t('edit.findLabel')}
              value={findQuery}
              placeholder={t('edit.findPlaceholder')}
              testId="input-find-text"
              onChange={(val) => {
                patchEditTool({
                  findQuery: val,
                  currentOccurrenceKey: null,
                  skippedKeys: [],
                  skipsResetChapter: null,
                });
              }}
              onKeyDown={(e) => {
                if (e.key === 'Enter' && !e.nativeEvent.isComposing) {
                  e.preventDefault();
                  stepMatch(e.shiftKey ? -1 : 1);
                }
              }}
            />
          </div>

          <div className={styles.quickFindOptionsSlot}>
            <FindOptionsBar onOptionChange={() => patchEditTool({ currentOccurrenceKey: null })} />
          </div>

          <span
            className={`${styles.quickFindReadout} ${hasNoMatches ? styles.quickFindReadoutZero : ''}`}
            aria-live="polite"
            data-testid="quick-find-count"
          >
            {findQuery && report && scanCurrent
              ? currentOcc
                ? t('edit.findOfTotal', {
                    current: formatNumber(preceding + matchIndex + 1, 0),
                    total: formatNumber(totalMatches, 0),
                  })
                : t('edit.findOfTotal', {
                    current: formatNumber(0, 0),
                    total: formatNumber(totalMatches, 0),
                  })
              : ''}
          </span>

          <div className={styles.quickFindActions}>
            <QButton
              variant="ghost"
              size="xs"
              icon={<ChevronUp size={13} />}
              ariaLabel={t('edit.findPrev')}
              title={t('edit.findPrev')}
              disabled={!canStep}
              testId="btn-quick-find-prev"
              onClick={() => stepMatch(-1)}
            />
            <QButton
              variant="ghost"
              size="xs"
              icon={<ChevronDown size={13} />}
              ariaLabel={t('edit.findNext')}
              title={t('edit.findNext')}
              disabled={!canStep}
              testId="btn-quick-find-next"
              onClick={() => stepMatch(1)}
            />
            <span className={styles.quickFindReviewWrap}>
              <QButton
                variant="secondary"
                size="xs"
                testId="btn-quick-find-review"
                onClick={() => setRightToolPanel('find')}
              >
                {t('edit.reviewAll')}
              </QButton>
            </span>
            <QButton
              variant="ghost"
              size="xs"
              icon={<X size={13} />}
              ariaLabel={t('common.close')}
              title={t('common.close')}
              testId="btn-quick-find-close"
              onClick={handleClose}
            />
          </div>
        </div>

        <EditScope />
        <div className={styles.quickFindRow2}>
          <div className={styles.quickFindInputWrap}>
            <QInput
              ariaLabel={t('edit.replaceLabel')}
              value={replaceVal}
              placeholder={t('edit.replacePlaceholder')}
              testId="input-replace-text"
              onChange={(val) =>
                patchEditTool({ replaceText: val, skippedKeys: [], skipsResetChapter: null })
              }
            />
          </div>

          <div className={styles.quickFindActions}>
            <QButton
              variant="secondary"
              size="xs"
              disabled={!canReplace}
              testId="btn-quick-find-replace-one"
              onClick={replaceCurrent}
            >
              {t('edit.replaceOne')}
            </QButton>
            <QButton
              variant="primary"
              size="xs"
              disabled={!canStep || replaceAllNeedsText}
              title={
                replaceAllNeedsText
                  ? t('edit.tip.replaceNeedsText')
                  : totalMatches === 0 && findQuery
                    ? t('edit.noChanges')
                    : undefined
              }
              testId="btn-quick-find-replace-all"
              onClick={replaceAll}
            >
              {t('edit.replaceAllCount', {
                count: findQuery && !scanCurrent ? '…' : formatNumber(totalMatches, 0),
              })}
            </QButton>
          </div>
        </div>
        {textDraftCount > 0 && (
          <QButton
            variant="ghost"
            size="xs"
            className={styles.reviewDraftsBtn}
            testId="quick-find-drafts-jump"
            onClick={jumpToTextDraft}
          >
            {tp('edit.unsavedDraftsShort', textDraftCount)}
          </QButton>
        )}
        {includesExcluded && findQuery && dryRun.data?.scan.query.scopeNodeIds === scopeNodeIds && (
          <span className={styles.excludedNote} role="status">{t('edit.includesExcluded')}</span>
        )}
      </div>
    </div>
  );
}
