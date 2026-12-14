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
  extractSampleOccurrences,
  parseOccurrenceKey,
  readChapterMatches,
  type SampleOccurrenceItem,
} from './editReviewModel';
import { FindOptionsBar } from './FindOptionsBar';
import styles from './EditReview.module.css';

/** The core's sample window cap. */
const CHAPTER_PAGE_SIZE = 200;

interface QuickFindResult {
  query: Omit<ReplaceTextOptions, 'dryRun' | 'samples'>;
  report: ReplaceReport;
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

  const [matchIdx, setMatchIdx] = useState(0);
  const [applying, setApplying] = useState(false);
  const applyingRef = useRef(false);
  const [manualRescan, setManualRescan] = useState(0);
  const [focusedField, setFocusedField] = useState<'find' | 'replace' | null>(null);
  const openerRef = useRef<HTMLElement | null>(null);

  // Capture opener when transitioning closed -> open so closing returns focus cleanly (`R2-18`).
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
          const el = document.querySelector<HTMLInputElement>('[data-testid="input-find-text"]');
          el?.focus();
          el?.select();
          return;
        }
        openQuickFind();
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
    { query: Omit<ReplaceTextOptions, 'dryRun' | 'samples'>; chapterId: number | null },
    QuickFindResult | null
  >({
    generation: projectGen,
    execute: async ({ query, chapterId }) => {
      if (chapterId === null) {
        const report = await replaceText({ ...query, dryRun: true, samples: { limit: 0 } });
        return report ? { query, report } : null;
      }
      // Every match of the open chapter, so Text view marks and stepping reach past one page.
      const run = runTokenRef.current;
      const report = await readChapterMatches(
        replaceText,
        query,
        chapterId,
        CHAPTER_PAGE_SIZE,
        () => run !== runTokenRef.current,
      );
      return report ? { query, report } : null;
    },
  });

  const scopeNode = editTool.currentChapterOnly ? selectedNodeId : null;
  const findQuery = editTool.findQuery;
  const replaceVal = editTool.replaceText;
  const caseSensitive = editTool.caseSensitive;
  const wholeWord = editTool.wholeWord;
  const includeTitles = editTool.includeTitles;
  const rescanToken = editTool.rescanToken;

  useEffect(() => {
    if (!isShown || !structure) return;
    if (!findQuery) {
      runTokenRef.current += 1;
      dryRun.reset();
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
    const query: Omit<ReplaceTextOptions, 'dryRun' | 'samples'> = {
      scopeNodeIds: scopeNode !== null ? [scopeNode] : undefined,
      find: findQuery,
      replace: replaceVal,
      caseSensitive,
      wholeWord,
      includeTitles,
    };
    const timer = window.setTimeout(() => {
      runTokenRef.current += 1;
      dryRun.run({ query, chapterId: activeNodeId });
    }, 180);
    return () => window.clearTimeout(timer);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [
    isShown,
    structure,
    findQuery,
    replaceVal,
    caseSensitive,
    wholeWord,
    includeTitles,
    scopeNode,
    activeNodeId,
    rescanToken,
    manualRescan,
  ]);

  const chapterOccurrences = useMemo<SampleOccurrenceItem[]>(() => {
    const samples = dryRun.data?.report.samples ?? [];
    const out: SampleOccurrenceItem[] = [];
    for (const s of samples) {
      if (activeNodeId !== null && s.node_id !== activeNodeId) continue;
      out.push(...extractSampleOccurrences(s));
    }
    return out;
  }, [dryRun.data, activeNodeId]);

  const externalKey = editTool.currentOccurrenceKey;
  const externalSyncToken = `${externalKey ?? ''}:${chapterOccurrences.length}`;
  const [syncedExternalToken, setSyncedExternalToken] = useState(externalSyncToken);
  if (externalSyncToken !== syncedExternalToken) {
    setSyncedExternalToken(externalSyncToken);
    if (externalKey) {
      const foundIdx = chapterOccurrences.findIndex((o) => o.key === externalKey);
      if (foundIdx >= 0 && foundIdx !== matchIdx) {
        setMatchIdx(foundIdx);
      }
    }
  }

  const clampedIdx =
    chapterOccurrences.length > 0
      ? Math.max(0, Math.min(matchIdx, chapterOccurrences.length - 1))
      : 0;
  const currentOcc = chapterOccurrences[clampedIdx] ?? null;

  // Sync counts and active-chapter ED-2 marks into store for LeftPane + TextEditView.
  useEffect(() => {
    if (!isShown) return;
    const data = dryRun.data;
    if (!data) {
      patchEditTool({ scanPending: dryRun.pending });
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
      findScannedQuery: data.query.find,
      findScannedReplacement: data.query.replace,
      scanPending: dryRun.pending,
    });
  }, [isShown, dryRun.data, dryRun.pending, activeNodeId, currentOcc?.key, patchEditTool]);

  const stepMatch = useCallback(
    (delta: number) => {
      if (chapterOccurrences.length === 0) return;
      const next = (clampedIdx + delta + chapterOccurrences.length) % chapterOccurrences.length;
      setMatchIdx(next);
      const occ = chapterOccurrences[next];
      if (occ) {
        patchEditTool({ currentOccurrenceKey: occ.key });
        if (occ.blockIndex !== null) {
          void jumpToBlock(occ.nodeId, occ.blockIndex);
        }
      }
    },
    [chapterOccurrences, clampedIdx, jumpToBlock, patchEditTool],
  );

  if (!isShown) return null;

  const report = dryRun.data?.report ?? null;
  const scanCurrent =
    dryRun.data !== null &&
    dryRun.data.query.find === findQuery &&
    dryRun.data.query.replace === replaceVal &&
    dryRun.data.query.caseSensitive === caseSensitive &&
    dryRun.data.query.wholeWord === wholeWord &&
    dryRun.data.query.includeTitles === includeTitles &&
    (dryRun.data.query.scopeNodeIds?.[0] ?? null) === scopeNode;

  const totalMatches = report?.replacements ?? 0;
  const hasNoMatches = Boolean(findQuery && scanCurrent && totalMatches === 0);
  const replaceAllNeedsText = replaceVal.length === 0;

  const runApply = async (fn: () => Promise<ReplaceReport | null>) => {
    if (applyingRef.current) return;
    applyingRef.current = true;
    setApplying(true);
    try {
      const res = await fn();
      if (res) {
        patchEditTool({ skippedKeys: [], skipsResetChapter: null });
      }
      setManualRescan((n) => n + 1);
    } finally {
      applyingRef.current = false;
      setApplying(false);
    }
  };

  const replaceCurrent = () => {
    if (!currentOcc || !dryRun.data || !scanCurrent) return;
    const occ = parseOccurrenceKey(currentOcc.key);
    if (!occ) return;
    void runApply(() =>
      replaceText({
        ...dryRun.data!.query,
        scopeNodeIds: [occ.node_id],
        only: [occ],
        expectedStateVersion: dryRun.stateVersion ?? undefined,
        dryRun: false,
      }),
    );
  };

  const replaceAll = () => {
    if (!dryRun.data || !scanCurrent || totalMatches === 0 || replaceAllNeedsText) return;
    void runApply(() =>
      replaceText({
        ...dryRun.data!.query,
        expectedStateVersion: dryRun.stateVersion ?? undefined,
        dryRun: false,
      }),
    );
  };

  return (
    <div
      className={styles.quickFindWrap}
      data-testid="quick-find-bar"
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
                setMatchIdx(0);
                patchEditTool({ findQuery: val, skippedKeys: [], skipsResetChapter: null });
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
            <FindOptionsBar onOptionChange={() => setMatchIdx(0)} />
          </div>

          <span
            className={`${styles.quickFindReadout} ${hasNoMatches ? styles.quickFindReadoutZero : ''}`}
            aria-live="polite"
            data-testid="quick-find-count"
          >
            {findQuery && report
              ? chapterOccurrences.length > 0
                ? t('edit.findOfTotal', {
                    current: formatNumber(clampedIdx + 1, 0),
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
              disabled={chapterOccurrences.length === 0}
              testId="btn-quick-find-prev"
              onClick={() => stepMatch(-1)}
            />
            <QButton
              variant="ghost"
              size="xs"
              icon={<ChevronDown size={13} />}
              ariaLabel={t('edit.findNext')}
              title={t('edit.findNext')}
              disabled={chapterOccurrences.length === 0}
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

          {textDraftCount > 0 && (
            <button
              type="button"
              className={styles.reviewDraftsBtn}
              data-testid="quick-find-drafts-jump"
              onClick={jumpToTextDraft}
            >
              {tp('edit.unsavedDraftsShort', textDraftCount)}
            </button>
          )}

          <div className={styles.quickFindActions}>
            <QButton
              variant="secondary"
              size="xs"
              disabled={!currentOcc || applying || !scanCurrent}
              testId="btn-quick-find-replace-one"
              onClick={replaceCurrent}
            >
              {t('edit.replaceOne')}
            </QButton>
            <QButton
              variant="primary"
              size="xs"
              disabled={
                !findQuery || totalMatches === 0 || applying || !scanCurrent || replaceAllNeedsText
              }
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
              {totalMatches > 0
                ? t('edit.replaceAllCount', { count: formatNumber(totalMatches, 0) })
                : t('edit.applyReplace')}
            </QButton>
          </div>
        </div>
      </div>
    </div>
  );
}
