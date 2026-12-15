import { ChevronDown, ChevronUp, X } from '@/ui/icons';
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type { ReplaceReport, ReplaceTextOptions } from '@/client/types';
import { useI18n } from '@/i18n';
import { useStudioShallow, useStudioStoreApi } from '@/state/studioStore';
import {
  modalDialogOpen,
  QButton,
  QInput,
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
import { EditScope, useEditScopeIds } from './EditScope';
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

/**
 * Compact inline Find & Replace bar docked inside `TextEditView`'s fixed head (`ed-text-head`).
 * Shares `editTool` query/options state with `EditReviewBody` so opening `"Review"` carries over
 * everything seamlessly.
 */
export function QuickFindBar() {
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

  // Capture opener when transitioning closed -> open so closing returns focus cleanly.
  useEffect(() => {
    if (isShown) {
      const active = document.activeElement;
      if (
        active instanceof HTMLElement &&
        active !== document.body &&
        !active.closest('[data-testid="quick-find-bar"]')
      ) {
        openerRef.current = active;
      }
    }
  }, [isShown]);

  const handleClose = useCallback(() => {
    const savedOpener = openerRef.current;
    closeQuickFind();
    window.requestAnimationFrame(() => {
      const candidates = [
        savedOpener,
        document.querySelector<HTMLElement>('[data-testid="ribbon-find-replace"]'),
        document.querySelector<HTMLElement>('[data-testid="ribbon-tab-edit"]'),
        document.querySelector<HTMLElement>('[data-testid="view-mode-edit"]'),
        document.querySelector<HTMLElement>('[data-testid="canvas-area"] button:not(:disabled)'),
      ];
      for (const el of candidates) {
        if (el && el.isConnected && el.getClientRects().length > 0 && !el.closest('[inert]')) {
          el.focus();
          return;
        }
      }
    });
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
          if (!st.leftPaneOpen) st.setLeftPaneOpen(true);
        } else {
          openQuickFind();
        }
        window.requestAnimationFrame(() => {
          const el = document.querySelector<HTMLInputElement>('[data-testid="input-find-text"]');
          el?.focus();
          el?.select();
        });
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [openQuickFind, storeApi]);

  // Focus the find input when Quick Find opens.
  useEffect(() => {
    if (!isShown) return;
    const frame = window.requestAnimationFrame(() => {
      const el = document.querySelector<HTMLInputElement>('[data-testid="input-find-text"]');
      el?.focus();
      el?.select();
    });
    return () => window.cancelAnimationFrame(frame);
  }, [isShown]);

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
  const { reset, run, cancel } = dryRun;

  useEffect(() => {
    if (!isShown || !structure) return;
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

  const matchIndex = Math.max(
    0,
    chapterOccurrences.findIndex((occ) => occ.key === editTool.currentOccurrenceKey),
  );
  const currentOcc = chapterOccurrences[matchIndex] ?? null;

  // Sync counts and active-chapter inline marks into store for LeftPane + TextEditView.
  useEffect(() => {
    if (!isShown || !findQuery || !scan) return;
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
    isShown, findQuery, scan, scanCurrent, dryRun.data, dryRun.pending, activeNodeId,
    currentOcc?.key, editTool.currentOccurrenceKey, storeApi, patchEditTool,
  ]);

  const groups = useMemo(() => buildReviewGroups(dryRun.data?.report.by_node ?? []), [dryRun.data]);
  const includesExcluded = useMemo(
    () => excludedReviewNodes(groups, structure).size > 0,
    [groups, structure],
  );
  const groupIndex = groups.findIndex((group) => group.nodeId === activeNodeId);
  const preceding = groups.slice(0, Math.max(groupIndex, 0)).reduce((sum, group) => sum + group.count, 0);

  if (!isShown) return null;

  const report = dryRun.data?.report ?? null;
  const totalMatches = report?.replacements ?? 0;
  const canStep = scanCurrent && totalMatches > 0 && !dryRun.pending && !applying;
  const stepMatch = (delta: 1 | -1) => {
    if (!canStep || !dryRun.data || !groups.length) return;
    const next = matchIndex + delta;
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
      patchEditTool({ currentOccurrenceKey: match.key });
      void jumpToBlock(match.nodeId, match.blockIndex ?? 0);
    }
  };

  const hasNoMatches = Boolean(findQuery && scanCurrent && totalMatches === 0);
  const replaceAllNeedsText = replaceVal.length === 0;

  const runApply = async (fn: () => Promise<ReplaceReport | null>) => {
    if (applyingRef.current) return;
    applyingRef.current = true;
    setApplying(true);
    try {
      const res = await fn();
      if (res && storeApi.getState().projectGen === projectGen) {
        patchEditTool({ skippedKeys: [], skipsResetChapter: null });
      }
      setManualRescan((n) => n + 1);
    } finally {
      applyingRef.current = false;
      setApplying(false);
    }
  };

  const replaceCurrent = () => {
    if (!currentOcc || !report || !canStep) return;
    const occ = parseOccurrenceKey(currentOcc.key);
    if (!occ) return;
    void runApply(() =>
      replaceText({
        ...scan.query,
        only: [occ],
        expectedStateVersion: report.state_version,
        dryRun: false,
      }),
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
              ? chapterOccurrences.length > 0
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
              disabled={!currentOcc || !canStep}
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
