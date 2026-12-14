import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import type { ImageDiagnostic, NodeSummary, NudgeReport } from '@/client/types';
import { formatStructuredWarning, isInformationalWarning } from '@/client/humanizeError';
import {
  computeOversizeSplitTarget,
  useOversizeInfo,
} from '@/features/canvas/OversizeGuidance';
import { pickIllustrationTargetNodeId, shortAssetName } from '@/features/panels/assetNames';
import {
  activeImageWarnings,
  buildImportReport,
  collectEngineWarnings,
  countedWarnings,
  imageRoleLabel,
  imageWarningHint,
  type InspectorWarning,
  structureDecisionRows,
  warningActionsFor,
} from '@/features/panels/inspectorWarnings';
import { useI18n } from '@/i18n';
import { findNodeSummary, nodeDisplayTitle } from '@/state/structureTree';
import { type InspectorPeekItem, type InspectorTabId, useStudioShallow } from '@/state/studioStore';
import { QBadge, QButton, QCollapsibleSection, QScrollCue, useVerticalScrollEdges } from '@/ui';
import {
  Check,
  Copy,
  Fleuron,
  Image as ImageIcon,
  Info,
  PageFrame,
  Pencil,
  Play,
  Ruler,
  SlidersHorizontal,
} from '@/ui/icons';
import { InspectorOverridesSection } from './InspectorOverridesSection';
import { CappedSectionList, InspectorRow } from './InspectorRow';
import { InspectorTrailingSection } from './InspectorTrailingSection';
import styles from './Inspector.module.css';

function collectChapterMaps(nodes: readonly NodeSummary[]): {
  titles: Map<number, string>;
  openingLetters: Map<number, string>;
} {
  const titles = new Map<number, string>();
  const openingLetters = new Map<number, string>();
  const walk = (list: readonly NodeSummary[]) => {
    for (const node of list) {
      if (node.children.length === 0) {
        titles.set(node.id, nodeDisplayTitle(node));
        if (node.opening_letter) openingLetters.set(node.id, node.opening_letter);
      } else {
        walk(node.children);
      }
    }
  };
  walk(nodes);
  return { titles, openingLetters };
}

function formatBadgeCount(count: number, formatNumber: (n: number, d?: number) => string): string {
  return count > 999 ? '999+' : formatNumber(count, 0);
}

/**
 * Pure reusable Craft Inspector body (`DA-10`):
 * Mounts identically inside the desktop right-hand dock (`CraftInspectorDock`) and the phone
 * inspector sheet with zero duplicated state or business logic.
 */
export function InspectorBody({ phoneMode = false }: { phoneMode?: boolean } = {}) {
  const i18n = useI18n();
  const { t, formatNumber } = i18n;
  const {
    projectGen,
    structure,
    activeVolumeId,
    volumeSettings,
    diagnostics,
    imposedOutput,
    images,
    capabilities,
    isPdfProject,
    compileState,
    structuralBusy,
    busyLabel,
    canvasView,
    activeSpreadPage,
    selectedNodeId,
    inspectorOpenSections,
    inspectorReveal,
    inspectorScrollTop,
    inspectorNudgeMaxLeading,
    inspectorNudgeMaxTracking,
    inspectorNudgeState,
    toggleInspectorSection,
    clearInspectorReveal,
    openInspector,
    setInspectorPeek,
    setInspectorScrollTop,
    setInspectorNudgeLimits,
    setInspectorNudgeState,
    seedInspectorOverride,
    compileActiveVolume,
    nudgeTrailingPages,
    selectNode,
    jumpToBlock,
    setActiveSpreadPage,
    switchCanvasView,
    setImagesModalOpen,
    setPageDesignTarget,
    setAssetsOpen,
    setBookOptionsOpen,
    showImageInView,
    setRibbonTab,
    setRibbonSheetOpen,
    setImposeOptionsOpen,
    pulseSpotlight,
    openSplitEditor,
    setNodeExcluded,
    pushToast,
  } = useStudioShallow((s) => ({
    projectGen: s.projectGen,
    structure: s.structure,
    activeVolumeId: s.activeVolumeId,
    volumeSettings: s.volumeSettings,
    diagnostics: s.diagnostics,
    imposedOutput: s.imposedOutput,
    images: s.images,
    capabilities: s.capabilities,
    isPdfProject: s.isPdfProject,
    compileState: s.compileState,
    structuralBusy: s.structuralBusy,
    busyLabel: s.busyLabel,
    canvasView: s.canvasView,
    activeSpreadPage: s.activeSpreadPage,
    selectedNodeId: s.selectedNodeId,
    inspectorOpenSections: s.inspectorOpenSections,
    inspectorReveal: s.inspectorReveal,
    inspectorScrollTop: s.inspectorScrollTop,
    inspectorNudgeMaxLeading: s.inspectorNudgeMaxLeading,
    inspectorNudgeMaxTracking: s.inspectorNudgeMaxTracking,
    inspectorNudgeState: s.inspectorNudgeState,
    toggleInspectorSection: s.toggleInspectorSection,
    clearInspectorReveal: s.clearInspectorReveal,
    openInspector: s.openInspector,
    setInspectorPeek: s.setInspectorPeek,
    setInspectorScrollTop: s.setInspectorScrollTop,
    setInspectorNudgeLimits: s.setInspectorNudgeLimits,
    setInspectorNudgeState: s.setInspectorNudgeState,
    seedInspectorOverride: s.seedInspectorOverride,
    compileActiveVolume: s.compileActiveVolume,
    nudgeTrailingPages: s.nudgeTrailingPages,
    selectNode: s.selectNode,
    jumpToBlock: s.jumpToBlock,
    setActiveSpreadPage: s.setActiveSpreadPage,
    switchCanvasView: s.switchCanvasView,
    setImagesModalOpen: s.setImagesModalOpen,
    setPageDesignTarget: s.setPageDesignTarget,
    setAssetsOpen: s.setAssetsOpen,
    setBookOptionsOpen: s.setBookOptionsOpen,
    showImageInView: s.showImageInView,
    setRibbonTab: s.setRibbonTab,
    setRibbonSheetOpen: s.setRibbonSheetOpen,
    setImposeOptionsOpen: s.setImposeOptionsOpen,
    pulseSpotlight: s.pulseSpotlight,
    openSplitEditor: s.openSplitEditor,
    setNodeExcluded: s.setNodeExcluded,
    pushToast: s.pushToast,
  }));

  const [scrollerEl, setScrollerEl] = useState<HTMLDivElement | null>(null);
  const scrollerRef = useRef<HTMLDivElement | null>(null);
  const handleScrollerRef = useCallback((el: HTMLDivElement | null) => {
    scrollerRef.current = el;
    setScrollerEl(el);
  }, []);
  const { canScrollBottom } = useVerticalScrollEdges(scrollerEl);
  const headRefs = useRef<Partial<Record<InspectorTabId, HTMLButtonElement | null>>>({});
  const stateCardRef = useRef<HTMLDivElement | null>(null);
  const restoredScrollRef = useRef(false);
  const [nudgeBusyMode, setNudgeBusyMode] = useState<'preview' | 'apply' | null>(null);
  const [importReportCopied, setImportReportCopied] = useState(false);
  const importCopyTimerRef = useRef<number | null>(null);
  const wasUncompiledRef = useRef(!diagnostics);

  useEffect(() => {
    return () => {
      if (importCopyTimerRef.current !== null) {
        window.clearTimeout(importCopyTimerRef.current);
      }
    };
  }, []);

  const hasImportWarnings = Boolean(
    !isPdfProject &&
      structure &&
      ((structure.structured_import_warnings?.length ?? 0) > 0 ||
        (structure.import_warnings?.length ?? 0) > 0),
  );

  const structureDecision = isPdfProject ? null : (structure?.structure_decision ?? null);
  const decisionRows = useMemo(
    () => (structureDecision ? structureDecisionRows(structureDecision, i18n) : []),
    [structureDecision, i18n],
  );

  const handleCopyImportReport = useCallback(async () => {
    if (!structure || isPdfProject) return;
    const report = buildImportReport(structure, i18n);
    try {
      await navigator.clipboard.writeText(report);
      setImportReportCopied(true);
      pushToast('ok', t('toast.importReportCopied'));
      if (importCopyTimerRef.current !== null) {
        window.clearTimeout(importCopyTimerRef.current);
      }
      importCopyTimerRef.current = window.setTimeout(() => {
        setImportReportCopied(false);
        importCopyTimerRef.current = null;
      }, 1800);
    } catch {
      pushToast('warn', t('settings.clipboardUnavailable'));
    }
  }, [structure, isPdfProject, i18n, pushToast, t]);

  useLayoutEffect(() => {
    const el = scrollerRef.current;
    if (!phoneMode || !el || restoredScrollRef.current) return;
    restoredScrollRef.current = true;
    if (inspectorScrollTop > 0) {
      el.scrollTop = inspectorScrollTop;
    }
  }, [phoneMode, scrollerEl, inspectorScrollTop]);

  const enterPhonePeek = useCallback(
    (items: InspectorPeekItem[], index: number) => {
      if (!phoneMode) return;
      setInspectorScrollTop(scrollerRef.current?.scrollTop ?? 0);
      setInspectorPeek({ items, index });
    },
    [phoneMode, setInspectorScrollTop, setInspectorPeek],
  );

  const canTypeset = capabilities.can_typeset;
  const isCompiled = Boolean(diagnostics);
  const isCompiling = compileState === 'compiling';
  const compileFailed = !isCompiled && compileState === 'error';
  const holdTip = isCompiling ? t('status.compiling') : (busyLabel ?? t('busy.splits'));

  const activeVol = structure?.volumes.find((v) => v.volume_id === activeVolumeId);
  const activeVolNodeIds = useMemo(() => activeVol?.node_ids ?? [], [activeVol?.node_ids]);
  const activeVolNodeSet = useMemo(() => new Set(activeVolNodeIds), [activeVolNodeIds]);

  const { titles: chapterTitleById, openingLetters: openingLetterById } = useMemo(() => {
    const maps = collectChapterMaps(structure?.tree ?? []);
    // Enrich with compiled chapter metrics (covers chapters beyond a truncated tree window and opening letters).
    for (const ch of diagnostics?.chapters ?? []) {
      if (ch.title.trim() || !maps.titles.has(ch.node_id)) maps.titles.set(ch.node_id, ch.title);
      if (ch.opening_letter) maps.openingLetters.set(ch.node_id, ch.opening_letter);
    }
    return maps;
  }, [structure?.tree, diagnostics?.chapters]);

  // Precomputed page -> chapter lookup built once per diagnostics (avoids O(N*M) per widow row).
  const chapterByPage = useMemo(() => {
    const map = new Map<number, { nodeId: number; title: string }>();
    for (const ch of diagnostics?.chapters ?? []) {
      for (let p = ch.start_page; p <= ch.end_page; p += 1) {
        map.set(p, { nodeId: ch.node_id, title: ch.title });
      }
    }
    return map;
  }, [diagnostics?.chapters]);

  const shortTrailing = useMemo(
    () => diagnostics?.short_trailing_pages ?? [],
    [diagnostics?.short_trailing_pages],
  );
  const widows = useMemo(
    () => diagnostics?.widows_and_orphans ?? [],
    [diagnostics?.widows_and_orphans],
  );
  const imageWarnings = useMemo(
    () =>
      activeImageWarnings(
        diagnostics,
        images,
        volumeSettings?.artwork_diagnostics,
        isPdfProject,
        activeVolNodeSet.size > 0 ? activeVolNodeSet : null,
      ),
    [diagnostics, images, volumeSettings?.artwork_diagnostics, isPdfProject, activeVolNodeSet],
  );

  const oversize = useOversizeInfo();
  const oversizeInfo = useMemo(() => {
    if (!oversize) return null;
    const { targetPages } = computeOversizeSplitTarget(oversize);
    return { pages: oversize.pages, target: targetPages };
  }, [oversize]);

  const extraWarnings = useMemo<InspectorWarning[]>(() => {
    const out: InspectorWarning[] = [];
    if (oversizeInfo) {
      out.push({
        code: 'general',
        uiKind: 'oversize',
        message: t('inspector.oversizeWarn', {
          id: activeVolumeId,
          pages: formatNumber(oversizeInfo.pages, 0),
        }),
      });
    }
    if (
      selectedNodeId !== null &&
      activeVolNodeSet.size > 0 &&
      !activeVolNodeSet.has(selectedNodeId) &&
      chapterTitleById.has(selectedNodeId)
    ) {
      out.push({
        code: 'general',
        uiKind: 'excluded',
        message: t('inspector.excludedWarn', {
          title: chapterTitleById.get(selectedNodeId) ?? '',
        }),
      });
    }
    return out;
  }, [oversizeInfo, activeVolumeId, selectedNodeId, activeVolNodeSet, chapterTitleById, t, formatNumber]);

  const allWarnings = useMemo(
    () =>
      collectEngineWarnings(
        { structure, volumeSettings, diagnostics, imposedOutput, extra: extraWarnings },
        i18n,
      ),
    [structure, volumeSettings, diagnostics, imposedOutput, extraWarnings, i18n],
  );
  // Separate actionable warnings (which drive the badge and clean state) from calm informational
  // import notes so notes are never visually confused with warning rows.
  const activeWarnings = useMemo(() => countedWarnings(allWarnings), [allWarnings]);
  const infoNotes = useMemo(
    () => allWarnings.filter((w) => isInformationalWarning(w)),
    [allWarnings],
  );
  const warnCount = activeWarnings.length;

  const chapterOverrides = useMemo(
    () => volumeSettings?.layout.chapter_overrides ?? {},
    [volumeSettings?.layout.chapter_overrides],
  );
  const overrideCount = Object.keys(chapterOverrides).length;

  const bounds = volumeSettings?.bounds ?? structure?.bounds;
  const maxLeading =
    inspectorNudgeMaxLeading ?? bounds?.nudge.max_leading_delta_pt.default ?? 0.5;
  const maxTracking =
    inspectorNudgeMaxTracking ?? bounds?.nudge.max_tracking_em.default ?? 0.01;

  // All invalidation signatures from Inspector spec 2.11.
  const layoutSig = useMemo(
    () =>
      volumeSettings
        ? JSON.stringify([
            { ...volumeSettings.layout, chapter_overrides: undefined },
            volumeSettings.toc,
          ])
        : '',
    [volumeSettings],
  );
  const trailingSig = useMemo(
    () => shortTrailing.map((s) => `${s.node_id}@${s.page}:${s.trailing_lines}`).join(','),
    [shortTrailing],
  );
  const overrideSig = useMemo(
    () =>
      Object.entries(chapterOverrides)
        .map(([id, ov]) => `${id}:${ov.leading_delta_pt}:${ov.tracking_em}:${ov.drop_cap_asset ?? ''}`)
        .sort()
        .join(','),
    [chapterOverrides],
  );

  const nudgePreview: NudgeReport | null = useMemo(() => {
    if (!inspectorNudgeState || !diagnostics) return null;
    const { report, meta } = inspectorNudgeState;
    if (
      meta.projectGen !== projectGen ||
      meta.volumeId !== activeVolumeId ||
      report.volume_id !== activeVolumeId ||
      (meta.layoutSig !== '' && meta.layoutSig !== layoutSig)
    ) {
      return null;
    }
    if (report.dry_run) {
      if (
        diagnostics.total_pages !== report.before_pages ||
        shortTrailing.length !== report.before_short_trailing ||
        diagnostics.signature_plan.total_sheets !== report.before_sheets ||
        meta.trailingSig !== trailingSig ||
        meta.overrideSig !== overrideSig ||
        Math.abs(meta.maxLeading - maxLeading) > 1e-6 ||
        Math.abs(meta.maxTracking - maxTracking) > 1e-6
      ) {
        return null;
      }
      return report;
    }
    if (
      diagnostics.total_pages !== report.after_pages ||
      shortTrailing.length !== report.after_short_trailing ||
      diagnostics.signature_plan.total_sheets !== report.after_sheets
    ) {
      return null;
    }
    for (const act of report.actions) {
      if (!act.resolved) continue;
      const savedOv = chapterOverrides[String(act.node_id)];
      if (
        !savedOv ||
        Math.abs(savedOv.leading_delta_pt - act.leading_delta_pt) > 1e-4 ||
        Math.abs(savedOv.tracking_em - act.tracking_em) > 1e-5
      ) {
        return null;
      }
    }
    return report;
  }, [
    inspectorNudgeState,
    diagnostics,
    projectGen,
    activeVolumeId,
    layoutSig,
    shortTrailing.length,
    trailingSig,
    overrideSig,
    maxLeading,
    maxTracking,
    chapterOverrides,
  ]);

  // When first compile completes and replaces the state card, move focus to the first section head
  // only if focus was inside the state card or on document.body (never steal focus from Left Pane/Ribbon).
  useEffect(() => {
    if (wasUncompiledRef.current && isCompiled) {
      wasUncompiledRef.current = false;
      const active = document.activeElement;
      const shouldMoveFocus =
        !active || active === document.body || Boolean(stateCardRef.current?.contains(active));
      if (shouldMoveFocus) {
        headRefs.current.trailing?.focus();
      }
    } else if (!isCompiled) {
      wasUncompiledRef.current = true;
    }
  }, [isCompiled]);

  // Reveal a requested section: scroll its head to the top of the body, focus it, and clear the one-shot request.
  useEffect(() => {
    if (!inspectorReveal) return;
    const head = headRefs.current[inspectorReveal.section];
    clearInspectorReveal();
    if (!head) return;
    head.scrollIntoView({ block: 'start', behavior: 'auto' });
    head.focus({ preventScroll: true });
  }, [inspectorReveal, clearInspectorReveal]);

  const handleRunNudge = useCallback(
    async (dryRun: boolean) => {
      if (!diagnostics) return;
      setNudgeBusyMode(dryRun ? 'preview' : 'apply');
      try {
        const expectedStateVersion =
          !dryRun && nudgePreview?.dry_run ? nudgePreview.state_version : undefined;
        const report = await nudgeTrailingPages({
          maxLeadingDeltaPt: maxLeading,
          maxTrackingEm: maxTracking,
          dryRun,
          expectedStateVersion,
        });
        if (report) {
          setInspectorNudgeState({
            report,
            meta: {
              projectGen,
              volumeId: activeVolumeId,
              layoutSig,
              trailingSig,
              overrideSig,
              totalPages: diagnostics.total_pages,
              shortCount: shortTrailing.length,
              totalSheets: diagnostics.signature_plan.total_sheets,
              maxLeading,
              maxTracking,
            },
          });
        }
      } finally {
        setNudgeBusyMode(null);
      }
    },
    [
      diagnostics,
      nudgePreview,
      nudgeTrailingPages,
      maxLeading,
      maxTracking,
      setInspectorNudgeState,
      projectGen,
      activeVolumeId,
      layoutSig,
      trailingSig,
      overrideSig,
      shortTrailing.length,
    ],
  );

  const handleTuneChapter = useCallback(
    (nodeId: number, seed?: { leadingDeltaPt: number; trackingEm: number }) => {
      void selectNode(nodeId, false, { stayOnCanvas: true });
      if (seed) {
        seedInspectorOverride({
          nodeId,
          leadingDeltaPt: seed.leadingDeltaPt,
          trackingEm: seed.trackingEm,
        });
      }
      openInspector({ addSections: ['overrides'], reveal: 'overrides' });
    },
    [selectNode, seedInspectorOverride, openInspector],
  );

  const openImageAction = (img: ImageDiagnostic) => {
    switch (img.role) {
      case 'title_page':
      case 'end_page':
        setPageDesignTarget({ kind: img.role });
        return;
      case 'divider_page':
        if (img.node_id != null) {
          setPageDesignTarget({
            kind: 'divider_page',
            nodeId: img.node_id,
            title: nodeDisplayTitle(
              findNodeSummary(structure?.tree ?? [], img.node_id) ?? { title: '' },
            ),
          });
        }
        return;
      case 'added_page':
        if (img.added_page_id) {
          setPageDesignTarget({ kind: 'added_page', id: img.added_page_id });
        } else {
          setPageDesignTarget({ kind: 'title_page' });
        }
        return;
      case 'chapter_heading_ornament':
        setBookOptionsOpen(true);
        return;
      case 'scene_break':
        setAssetsOpen(true);
        return;
      case 'drop_cap':
        if (img.node_id != null) {
          handleTuneChapter(img.node_id);
        } else {
          setAssetsOpen(true);
        }
        return;
      default:
        setImagesModalOpen(true, img.asset_id);
    }
  };

  const openSet = new Set(inspectorOpenSections);
  const spreadPageForCurrent = canvasView === 'spread' ? activeSpreadPage : null;
  const resetKey = `${projectGen}:${activeVolumeId}`;
  const isClean =
    canTypeset &&
    isCompiled &&
    shortTrailing.length === 0 &&
    widows.length === 0 &&
    imageWarnings.length === 0 &&
    warnCount === 0;

  const hasCriticalImages = imageWarnings.some((i) => i.severity === 'critical');
  const creepAuto = volumeSettings?.imposition.creep_mode === 'auto';

  const renderCountBadge = (
    count: number,
    tone: 'neutral' | 'warn' | 'danger',
    showZero: boolean,
  ) => {
    if (count === 0 && !showZero) return null;
    return (
      <QBadge tone={count === 0 ? 'neutral' : tone}>
        {formatBadgeCount(count, formatNumber)}
      </QBadge>
    );
  };

  const headAria = (title: string, count: number | null) =>
    count !== null ? `${title}, ${formatNumber(count, 0)}` : title;

  return (
    <div className={styles.bodyWrap}>
      <div
        ref={handleScrollerRef}
        className={styles.bodyScroller}
        data-testid="craft-inspector-body"
      >
        {/* State block: Not compiled / Compile failed / Compiled & clean */}
        {canTypeset && !isCompiled && (
          <div
            ref={stateCardRef}
            className={`${styles.stateCard} ${compileFailed ? styles.stateCardFailed : ''}`}
            data-testid={compileFailed ? 'inspector-compile-failed' : 'inspector-not-compiled'}
          >
            <span className={styles.stateCardIcon} aria-hidden="true">
              <Ruler size={20} />
            </span>
            {compileFailed ? (
              <QBadge tone="danger">{t('status.error')}</QBadge>
            ) : (
              <p className={styles.stateCardBody}>{t('inspector.notCompiled')}</p>
            )}
            <QButton
              variant="primary"
              size="sm"
              icon={<Play size={13} />}
              busy={isCompiling}
              held={!isCompiling && structuralBusy}
              title={!isCompiling && structuralBusy ? holdTip : undefined}
              testId="inspector-compile-btn"
              onClick={() => void compileActiveVolume()}
            >
              {t('typeset.compileBook')}
            </QButton>
          </div>
        )}

        {isClean && (
          <div className={styles.cleanBar} role="status" data-testid="inspector-layout-clean">
            <Check size={15} className={styles.cleanIcon} aria-hidden="true" />
            <span>{t('status.layoutClean')}</span>
          </div>
        )}

        {/* 1. Short Trailing Pages (compiled EPUB, or disabled header before compile on phone) */}
        {canTypeset && ((isCompiled && bounds) || phoneMode) && (
          <QCollapsibleSection
            id="trailing"
            title={t('inspector.tab.trailing')}
            ariaLabel={headAria(t('inspector.tab.trailing'), isCompiled ? shortTrailing.length : null)}
            open={isCompiled && openSet.has('trailing')}
            disabled={!isCompiled}
            tip={!isCompiled ? t('inspector.notCompiled') : undefined}
            onToggle={() => {
              if (isCompiled) toggleInspectorSection('trailing');
            }}
            countSlot={isCompiled ? renderCountBadge(shortTrailing.length, 'warn', true) : null}
            headRef={(el) => {
              headRefs.current.trailing = el;
            }}
            headTestId="inspector-tab-trailing"
            bodyTestId="inspector-section-trailing"
          >
            {isCompiled && bounds && (
              <InspectorTrailingSection
                items={shortTrailing}
                bounds={bounds.nudge}
                maxLeading={maxLeading}
                maxTracking={maxTracking}
                onLimitsChange={(l, tr) => setInspectorNudgeLimits(l, tr)}
                nudgePreview={nudgePreview}
                busyMode={nudgeBusyMode}
                held={structuralBusy || isCompiling}
                holdTip={holdTip}
                onRunNudge={handleRunNudge}
                onTuneChapter={handleTuneChapter}
                onPeek={phoneMode ? enterPhonePeek : undefined}
                activeSpreadPage={spreadPageForCurrent}
                resetKey={resetKey}
              />
            )}
          </QCollapsibleSection>
        )}

        {/* 2. Widows & Orphans (compiled EPUB, or disabled header before compile on phone) */}
        {canTypeset && (isCompiled || phoneMode) && (
          <QCollapsibleSection
            id="widows"
            title={t('inspector.tab.widows')}
            ariaLabel={headAria(t('inspector.tab.widows'), isCompiled ? widows.length : null)}
            open={isCompiled && openSet.has('widows')}
            disabled={!isCompiled}
            tip={!isCompiled ? t('inspector.notCompiled') : undefined}
            onToggle={() => {
              if (isCompiled) toggleInspectorSection('widows');
            }}
            countSlot={isCompiled ? renderCountBadge(widows.length, 'warn', true) : null}
            headRef={(el) => {
              headRefs.current.widows = el;
            }}
            headTestId="inspector-tab-widows"
            bodyTestId="inspector-section-widows"
          >
            {widows.length === 0 ? (
              <p className={styles.emptyHint}>{t('inspector.noWidows')}</p>
            ) : (
              <CappedSectionList
                items={widows}
                activeIndex={
                  spreadPageForCurrent !== null
                    ? widows.findIndex((w) => w.page === spreadPageForCurrent)
                    : -1
                }
                resetKey={resetKey}
                showMoreTestId="inspector-widows-show-more"
                renderRow={(item, idx) => {
                  const fallbackChapter = chapterByPage.get(item.page);
                  const nodeId = item.node_id ?? fallbackChapter?.nodeId ?? null;
                  const chapterTitle =
                    (nodeId !== null ? chapterTitleById.get(nodeId) : undefined) ??
                    fallbackChapter?.title;
                  const kindLabel =
                    item.kind === 'orphan'
                      ? t('inspector.breakOrphan')
                      : t('inspector.breakWidow');

                  return (
                    <InspectorRow
                      key={`${item.page}-${item.kind}-${idx}`}
                      title={chapterTitle}
                      current={spreadPageForCurrent !== null && item.page === spreadPageForCurrent}
                      quote={item.snippet}
                      meta={
                        <button
                          type="button"
                          className={styles.rowLink}
                          data-q-tip={t('images.showInSpread')}
                          onClick={() => {
                            setActiveSpreadPage(item.page);
                            switchCanvasView('spread', { syncPosition: false });
                            enterPhonePeek(
                              widows.map((w) => ({ kind: 'spread', page: w.page })),
                              idx,
                            );
                          }}
                        >
                          {t('preflight.breakItem', { kind: kindLabel, page: item.page })}
                        </button>
                      }
                      actions={
                        nodeId !== null ? (
                          <>
                            <QButton
                              variant="ghost"
                              size="xs"
                              icon={<SlidersHorizontal size={13} />}
                              ariaLabel={t('inspector.overrideTune')}
                              title={t('inspector.overrideTune')}
                              testId={`widow-tune-${idx}`}
                              onClick={() => handleTuneChapter(nodeId)}
                            />
                            <QButton
                              variant="ghost"
                              size="xs"
                              icon={<Pencil size={13} />}
                              ariaLabel={t('inspector.editText')}
                              title={t('inspector.editText')}
                              testId={`widow-edit-${idx}`}
                              onClick={() => {
                                if (item.block_index != null) {
                                  void jumpToBlock(nodeId, item.block_index);
                                } else {
                                  void selectNode(nodeId, true);
                                }
                                const textItems: InspectorPeekItem[] = widows
                                  .map((w) => {
                                    const nid = w.node_id ?? chapterByPage.get(w.page)?.nodeId ?? null;
                                    return nid !== null
                                      ? { kind: 'text' as const, nodeId: nid, blockIndex: w.block_index ?? 0 }
                                      : null;
                                  })
                                  .filter((x): x is NonNullable<typeof x> => x !== null);
                                const peekIdx = Math.max(
                                  0,
                                  textItems.findIndex(
                                    (it) => it.nodeId === nodeId && it.blockIndex === (item.block_index ?? 0),
                                  ),
                                );
                                enterPhonePeek(textItems, peekIdx);
                              }}
                            />
                          </>
                        ) : null
                      }
                    />
                  );
                }}
              />
            )}
          </QCollapsibleSection>
        )}

        {/* 3. Image DPI (EPUB only; shows before and after compile) */}
        {canTypeset && (
          <QCollapsibleSection
            id="images"
            title={t('inspector.tab.images')}
            ariaLabel={headAria(
              t('inspector.tab.images'),
              imageWarnings.length > 0 || isCompiled ? imageWarnings.length : null,
            )}
            open={openSet.has('images')}
            onToggle={() => toggleInspectorSection('images')}
            countSlot={renderCountBadge(
              imageWarnings.length,
              hasCriticalImages ? 'danger' : 'warn',
              isCompiled,
            )}
            headRef={(el) => {
              headRefs.current.images = el;
            }}
            headTestId="inspector-tab-images"
            bodyTestId="inspector-section-images"
          >
            {imageWarnings.length === 0 ? (
              <p className={styles.emptyHint}>{t('inspector.noImageWarnings')}</p>
            ) : (
              <CappedSectionList
                items={imageWarnings}
                activeIndex={
                  spreadPageForCurrent !== null
                    ? imageWarnings.findIndex((img) => img.page === spreadPageForCurrent)
                    : -1
                }
                resetKey={resetKey}
                showMoreTestId="inspector-images-show-more"
                renderRow={(img) => {
                  const displayName = shortAssetName(img.export_name ?? img.asset_id);
                  const roleLabel = imageRoleLabel(img.role, t);
                  const hint = imageWarningHint(img, t);
                  const dpiLabel =
                    img.effective_dpi != null
                      ? t('images.dpiValue', { dpi: Math.floor(img.effective_dpi) })
                      : t('images.dpiCritical');
                  const targetNodeId =
                    img.role === 'illustration'
                      ? pickIllustrationTargetNodeId(img, activeVolNodeSet)
                      : null;
                  const targetChapterTitle =
                    targetNodeId !== null ? chapterTitleById.get(targetNodeId) : undefined;

                  const actionIcon =
                    img.role === 'title_page' ||
                    img.role === 'divider_page' ||
                    img.role === 'end_page' ? (
                      <PageFrame size={13} />
                    ) : img.role === 'scene_break' || img.role === 'chapter_heading_ornament' ? (
                      <Fleuron size={13} />
                    ) : img.role === 'drop_cap' ? (
                      <SlidersHorizontal size={13} />
                    ) : (
                      <ImageIcon size={13} />
                    );
                  const actionAria =
                    img.role === 'title_page' ||
                    img.role === 'divider_page' ||
                    img.role === 'end_page'
                      ? t('pageDesign.dialogTitle')
                      : img.role === 'chapter_heading_ornament'
                        ? t('typeset.bookOptions')
                        : img.role === 'scene_break'
                          ? t('inspector.actFontsOrnaments')
                          : img.role === 'drop_cap'
                            ? t('inspector.overrideTune')
                            : t('images.openGallery');
                  const actionTip =
                    img.role === 'title_page' ||
                    img.role === 'divider_page' ||
                    img.role === 'end_page'
                      ? t('tip.bookPages')
                      : img.role === 'chapter_heading_ornament'
                        ? t('tip.bookOptions')
                        : actionAria;

                  return (
                    <InspectorRow
                      key={`${img.role}:${img.node_id ?? ''}:${img.asset_id}`}
                      title={displayName}
                      capitalizeTitle
                      current={
                        spreadPageForCurrent !== null &&
                        img.page != null &&
                        img.page === spreadPageForCurrent
                      }
                      meta={
                        <>
                          {img.role === 'illustration' && targetNodeId !== null && targetChapterTitle ? (
                            <button
                              type="button"
                              className={styles.rowLink}
                              aria-label={`${targetChapterTitle} (${img.asset_id})`}
                              data-q-tip={t('images.showInSpread')}
                              onClick={() => {
                                void showImageInView(img.asset_id, 'spread', targetNodeId, img.page);
                                if (img.page != null) {
                                  const pagedImages = imageWarnings.filter((i) => i.page != null);
                                  const peekIdx = Math.max(
                                    0,
                                    pagedImages.findIndex(
                                      (i) => i.asset_id === img.asset_id && i.page === img.page,
                                    ),
                                  );
                                  enterPhonePeek(
                                    pagedImages.map((i) => ({ kind: 'spread', page: i.page! })),
                                    peekIdx,
                                  );
                                }
                              }}
                            >
                              {targetChapterTitle}
                            </button>
                          ) : roleLabel ? (
                            <QBadge tone="neutral">{roleLabel}</QBadge>
                          ) : null}
                          <QBadge
                            tone={img.severity === 'critical' ? 'danger' : 'warn'}
                            focusable
                            title={hint || undefined}
                          >
                            {dpiLabel}
                          </QBadge>
                        </>
                      }
                      actions={
                        <QButton
                          variant="ghost"
                          size="xs"
                          icon={actionIcon}
                          ariaLabel={actionAria}
                          title={actionTip}
                          onClick={() => openImageAction(img)}
                        />
                      }
                    />
                  );
                }}
              />
            )}
          </QCollapsibleSection>
        )}

        {/* 4. Chapter Overrides (EPUB only; always shows neutral count even before compile) */}
        {canTypeset && bounds && (
          <QCollapsibleSection
            id="overrides"
            title={t('inspector.tab.overrides')}
            ariaLabel={headAria(t('inspector.tab.overrides'), overrideCount)}
            open={openSet.has('overrides')}
            onToggle={() => toggleInspectorSection('overrides')}
            countSlot={<QBadge tone="neutral">{formatBadgeCount(overrideCount, formatNumber)}</QBadge>}
            headRef={(el) => {
              headRefs.current.overrides = el;
            }}
            headTestId="inspector-tab-overrides"
            bodyTestId="inspector-section-overrides"
          >
            <InspectorOverridesSection
              bounds={bounds.chapter_override}
              chapterTitleById={chapterTitleById}
              openingLetterById={openingLetterById}
              activeVolNodeSet={activeVolNodeSet}
              held={structuralBusy || isCompiling}
              holdTip={holdTip}
              onTuneChapter={(nodeId) => handleTuneChapter(nodeId)}
              resetKey={resetKey}
            />
          </QCollapsibleSection>
        )}

        {/* 5. Layout & Binding (EPUB & PDF) */}
        <QCollapsibleSection
          id="warnings"
          title={t('inspector.tab.warnings')}
          ariaLabel={headAria(
            t('inspector.tab.warnings'),
            warnCount > 0 || isCompiled || isPdfProject ? warnCount : null,
          )}
          open={openSet.has('warnings')}
          onToggle={() => toggleInspectorSection('warnings')}
          countSlot={renderCountBadge(warnCount, 'warn', isCompiled || isPdfProject)}
          headRef={(el) => {
            headRefs.current.warnings = el;
          }}
          headTestId="inspector-tab-warnings"
          bodyTestId="inspector-section-warnings"
        >
          {decisionRows.length > 0 && (
            <section
              className={styles.structureDecision}
              aria-label={t('inspector.structureDecision')}
              data-testid="inspector-structure-decision"
            >
              <h4 className={styles.structureDecisionTitle}>{t('inspector.structureDecision')}</h4>
              <dl className={styles.structureDecisionList}>
                {decisionRows.map((row) => (
                  <div key={row.label} className={styles.structureDecisionRow}>
                    <dt>{row.label}</dt>
                    <dd>{row.value}</dd>
                  </div>
                ))}
              </dl>
            </section>
          )}
          {hasImportWarnings && (
            <div className={styles.importReportBar}>
              <QButton
                variant="secondary"
                size="xs"
                icon={importReportCopied ? <Check size={13} /> : <Copy size={13} />}
                testId="inspector-copy-import-report"
                onClick={() => void handleCopyImportReport()}
              >
                {importReportCopied ? t('common.copied') : t('inspector.copyImportReport')}
              </QButton>
            </div>
          )}
          {warnCount === 0 && <p className={styles.emptyHint}>{t('inspector.noWarnings')}</p>}
          {activeWarnings.length > 0 && (
            <CappedSectionList
              items={activeWarnings}
              resetKey={resetKey}
              showMoreTestId="inspector-warnings-show-more"
              renderRow={(warn, idx) => {
                const parsed = warningActionsFor(warn, i18n, { creepAuto });
                const isOversizeWarn = warn.uiKind === 'oversize';
                const isExcludedWarn = warn.uiKind === 'excluded' && selectedNodeId !== null;
                const visibleActions = canTypeset
                  ? parsed.actions
                  : parsed.actions.filter(
                      (act) =>
                        act.tab !== 'typeset' && act.tab !== 'edit' && act.tab !== 'structure',
                    );
                const text =
                  warn.detail || warn.code !== 'general'
                    ? formatStructuredWarning(warn, i18n)
                    : parsed.text;

                return (
                  <div
                    key={idx}
                    className={`${styles.row} ${styles.rowTextOnly}`}
                  >
                    <span className={styles.rowWarningText}>{text}</span>
                    {(visibleActions.length > 0 || isOversizeWarn || isExcludedWarn) && (
                      <div className={styles.rowGuidedActions}>
                        {isOversizeWarn && (
                          <QButton
                            variant="secondary"
                            size="xs"
                            held={structuralBusy}
                            title={structuralBusy ? t('busy.splits') : undefined}
                            onClick={() => openSplitEditor(oversizeInfo?.target)}
                          >
                            {t('structure.editSplits')}
                          </QButton>
                        )}
                        {isExcludedWarn && selectedNodeId !== null && (
                          <QButton
                            variant="secondary"
                            size="xs"
                            held={structuralBusy}
                            title={structuralBusy ? holdTip : undefined}
                            onClick={() => void setNodeExcluded(selectedNodeId, false)}
                          >
                            {t('canvas.reincludeChapter')}
                          </QButton>
                        )}
                        {visibleActions.map((act) => (
                          <QButton
                            key={act.label}
                            variant="secondary"
                            size="xs"
                            onClick={() => {
                              setRibbonTab(act.tab);
                              if (act.openAssets) {
                                setAssetsOpen(true);
                                window.setTimeout(
                                  () => pulseSpotlight(act.selector, act.beaconLabel),
                                  120,
                                );
                              } else if (act.openImposeOptions) {
                                setImposeOptionsOpen(true);
                                window.setTimeout(
                                  () => pulseSpotlight(act.selector, act.beaconLabel),
                                  120,
                                );
                              } else {
                                if (phoneMode) setRibbonSheetOpen(true);
                                window.setTimeout(
                                  () => pulseSpotlight(act.selector, act.beaconLabel),
                                  phoneMode ? 120 : 60,
                                );
                              }
                            }}
                          >
                            {act.label}
                          </QButton>
                        ))}
                      </div>
                    )}
                  </div>
                );
              }}
            />
          )}
          {infoNotes.length > 0 && (
            <section
              className={styles.infoNotesSection}
              aria-label={t('inspector.importNotesHeading')}
              data-testid="inspector-info-notes"
            >
              <h4 className={styles.infoNotesTitle}>{t('inspector.importNotesHeading')}</h4>
              <div className={styles.infoNotesList}>
                {infoNotes.map((note, idx) => (
                  <div
                    key={idx}
                    className={styles.infoNoteRow}
                    data-testid={`inspector-info-note-${idx}`}
                  >
                    <Info size={14} className={styles.infoNoteIcon} aria-hidden="true" />
                    <span className={styles.infoNoteText}>
                      {formatStructuredWarning(note, i18n)}
                    </span>
                  </div>
                ))}
              </div>
            </section>
          )}
        </QCollapsibleSection>
      </div>
      <QScrollCue visible={canScrollBottom} />
    </div>
  );
}
