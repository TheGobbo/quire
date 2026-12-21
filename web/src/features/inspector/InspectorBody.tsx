import { selectCurrentSheets } from '@/state/store/helpers';
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import type { NodeSummary } from '@/client/types';
import { formatSourceFormatLabel, formatStructuredWarning, isInformationalWarning } from '@/client/humanizeError';
import {
  computeOversizeSplitTarget,
  useOversizeInfo,
} from '@/features/canvas/OversizeGuidance';
import {
  activeImageWarnings,
  buildImportReport,
  collectEngineWarnings,
  overrideWarningNode,
  countedWarnings,
  groupInspectorWarnings,
  type GuidedWarningAction,
  type InspectorWarning,
  selectedExclusionWarning,
  structureDecisionRows,
  structureDecisionSummary,
  warningActionsFor,
  warningChapter,
} from '@/features/panels/inspectorWarnings';
import {
  useImposeOptionsSpotlight,
  usePagePaperSpotlight,
  useRibbonSpotlight,
} from '@/features/ribbon/useRibbonSpotlight';
import { useTutorialSpacing } from '@/features/tutorial/TutorialRuntime';
import { useI18n } from '@/i18n';
import { hasOwnContent, nodeDisplayTitle } from '@/state/structureTree';
import { type InspectorPeekItem, type InspectorTabId, useStudioShallow, useStudioStoreApi } from '@/state/studioStore';
import {
  QBadge,
  QButton,
  QCollapsibleSection,
  QScrollCue,
  scrollElementIntoContainer,
  useKeepInView,
  useVerticalScrollEdges,
} from '@/ui';
import {
  Assets,
  Check,
  Checklist,
  Copy,
  Eye,
  Pencil,
  Play,
  SlidersHorizontal,
  Split,
} from '@/ui/icons';
import { ToolIntro } from '@/features/panels/ToolIntro';
import { SplitChaptersHint } from '@/features/splitChapters/SplitChaptersHint';
import { InspectorImagesSection } from './InspectorImagesSection';
import { InspectorOverridesSection } from './InspectorOverridesSection';
import { CappedSectionList, InspectorBrief, InspectorRow } from './InspectorRow';
import { InspectorTrailingSection } from './InspectorTrailingSection';
import { overrideScope } from './overrideScope';
import { useNudgePreview } from './useNudgePreview';
import { needsEveryFix, warningRowText } from './warningRow';
import styles from './Inspector.module.css';

function collectChapterMaps(nodes: readonly NodeSummary[]): {
  titles: Map<number, string>;
  openingLetters: Map<number, string>;
} {
  const titles = new Map<number, string>();
  const openingLetters = new Map<number, string>();
  const walk = (list: readonly NodeSummary[]) => {
    for (const node of list) {
      if (hasOwnContent(node)) {
        titles.set(node.id, nodeDisplayTitle(node));
        if (node.opening_letter) openingLetters.set(node.id, node.opening_letter);
      }
      if (node.children.length) walk(node.children);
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
  const showRibbonControl = useRibbonSpotlight();
  const showImposeControl = useImposeOptionsSpotlight();
  const showPagePaperControl = usePagePaperSpotlight();
  const { t, formatNumber } = i18n;
  const {
    projectGen,
    structure,
    activeVolumeId,
    volumeSettings,
    diagnostics,
    chapterPreview,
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
    printReport,
    inspectorScrollTop,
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
    jumpToSpreadPage,
    showBreakLines,
    setAssetsOpen,
    setSignaturesDialogOpen,
    selectVolume,
    setBookOptionsOpen,
    setReplaceSourceOpen,
    setPageDesignTarget,
    setRibbonTab,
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
    chapterPreview: s.chapterPreview,
    imposedOutput: selectCurrentSheets(s),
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
    printReport: s.inspectorPrintReport?.volumeId === s.activeVolumeId &&
      s.inspectorPrintReport.version === s.structure?.state_version ? s.inspectorPrintReport : null,
    inspectorScrollTop: s.inspectorScrollTop,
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
    jumpToSpreadPage: s.jumpToSpreadPage,
    showBreakLines: s.showBreakLines,
    setAssetsOpen: s.setAssetsOpen,
    setSignaturesDialogOpen: s.setSignaturesDialogOpen,
    selectVolume: s.selectVolume,
    setBookOptionsOpen: s.setBookOptionsOpen,
    setReplaceSourceOpen: s.setReplaceSourceOpen,
    setPageDesignTarget: s.setPageDesignTarget,
    setRibbonTab: s.setRibbonTab,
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
  // A focused control stays clear of its own section's pinned heading.
  const focusPlacement = useCallback((focused: Element) => ({
    stickyHeader: Object.values(headRefs.current).find((head) => head !== focused && head?.parentElement?.contains(focused)),
  }), []);
  const holdInView = useKeepInView(scrollerEl, focusPlacement);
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
  const joinedSpineFiles = structureDecision?.toc?.joined_spine_files ?? 0;
  const splitHint = structure?.single_chapter_split_hint === true;
  const sourceFormat = structure?.source_format;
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
    (items: InspectorPeekItem[], index: number, section: InspectorTabId) => {
      if (!phoneMode) return;
      setInspectorScrollTop(scrollerRef.current?.scrollTop ?? 0);
      setInspectorPeek({ items, index, section });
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
      else maps.openingLetters.delete(ch.node_id);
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
    const excluded = selectedExclusionWarning(structure, selectedNodeId, i18n);
    if (excluded) out.push(excluded);
    return out;
  }, [oversizeInfo, activeVolumeId, selectedNodeId, structure, i18n, t, formatNumber]);

  const allWarnings = useMemo(
    () =>
      collectEngineWarnings(
        { structure, volumeSettings, diagnostics, chapterPreview, imposedOutput, imageWarnings, extra: extraWarnings, printReport },
        i18n,
      ),
    [structure, volumeSettings, diagnostics, chapterPreview, imposedOutput, imageWarnings, extraWarnings, printReport, i18n],
  );
  // Separate actionable warnings (which drive the badge and clean state) from calm informational
  // import notes so notes are never visually confused with warning rows.
  const activeWarnings = useMemo(() => countedWarnings(allWarnings), [allWarnings]);
  const infoNotes = useMemo(
    // The import line below the rows gives the structure summary of a single file.
    () => allWarnings.filter((w) => isInformationalWarning(w) &&
      !(structureDecision && !w.source_file && w.detail?.kind === 'import_structure_summary')),
    [allWarnings, structureDecision],
  );
  const warnCount = activeWarnings.length;
  const groups = useMemo(() => groupInspectorWarnings(activeWarnings), [activeWarnings]);
  const mixed = groups.text.length > 0 && groups.layout.length > 0;
  const warningTitle = mixed ? t('inspector.tab.printChecks')
    : groups.text.length ? t('inspector.tab.textChecks') : t('inspector.tab.warnings');

  const overrides = volumeSettings?.layout.chapter_overrides;
  const scope = useMemo(
    () => overrideScope(structure?.volumes ?? [], activeVolumeId, overrides ?? {}),
    [structure?.volumes, activeVolumeId, overrides],
  );
  const overrideCount = volumeSettings ? scope.printedCount : null;
  const bounds = volumeSettings?.bounds ?? structure?.bounds;
  const nudge = useNudgePreview();
  const { changedChapters, onSpacingApplied, onTuneOverride } = useTutorialSpacing();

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

  // A phone sheet takes initial focus on mount. Reveal the requested row after that,
  // keeping the focused link and its warning clear of the sticky heading.
  const storeApi = useStudioStoreApi();
  useEffect(() => {
    if (!inspectorReveal) return;
    const seeding = storeApi.getState().inspectorSeedOverride !== null;
    const frame = window.requestAnimationFrame(() => {
      const { section, item } = inspectorReveal;
      const head = headRefs.current[section];
      // The lesson points out saved values without focusing the editor or selecting a chapter.
      if (section === 'overrides' && inspectorReveal.changedOverrides && changedChapters?.length) {
        const changes = head?.parentElement?.querySelectorAll('[data-tutorial-change]');
        if (changes?.length) {
          clearInspectorReveal();
          const placement = {
            block: 'center' as const, centerThrough: changes[changes.length - 1], container: scrollerRef.current,
          };
          scrollElementIntoContainer(changes[0], placement);
          // The guide beside the Inspector can still grow with the result it explains.
          holdInView(changes[0], placement);
          return;
        }
      }
      const { page, nodeId, blockIndex, row, kind } = item ?? {};
      const action = kind === 'text' ? 'edit' : 'page';
      const owner = nodeId === undefined ? '' : `[data-inspector-node="${nodeId}"]`;
      const block = blockIndex === undefined ? '' : `[data-inspector-block="${blockIndex}"]`;
      const selector = section === 'widows' ? `[data-testid="widow-${action}-${row}"]`
        : section === 'trailing' ? `[data-testid="trailing-${action}-${nodeId}"]`
        : section === 'images' ? `[data-inspector-row="${row}"]`
        : kind === 'text' ? `[data-testid="inspector-warning-text-${row}"]`
        : `[data-inspector-page="${page}"]${owner}${block}`;
      const link = item && head?.parentElement?.querySelector<HTMLElement>(selector);
      const target = link || head;
      clearInspectorReveal();
      if (!target) return;
      // A seeded Tune has already focused the first field it filled in. On a phone that field
      // would open the keyboard over the suggested values, so the heading takes focus there.
      if (link || phoneMode || !seeding || !head?.parentElement?.contains(document.activeElement)) {
        target.focus({ preventScroll: true });
      }
      // A pinned heading no longer marks the start of its section. Only scroll the
      // Inspector body, never the clipped dock that also holds the tutorial controls.
      const container = scrollerRef.current;
      if (link) {
        scrollElementIntoContainer(link, { container, stickyHeader: head, block: 'nearest' });
      } else if (target.parentElement) {
        scrollElementIntoContainer(target.parentElement, { container, block: 'start' });
      }
    });
    return () => window.cancelAnimationFrame(frame);
  }, [inspectorReveal, clearInspectorReveal, changedChapters, holdInView, storeApi, phoneMode]);

  const handleRunNudge = useCallback(
    async (dryRun: boolean) => {
      if (!nudge) return;
      const { meta, report: preview } = nudge;
      setNudgeBusyMode(dryRun ? 'preview' : 'apply');
      try {
        const report = await nudgeTrailingPages({
          maxLeadingDeltaPt: meta.maxLeading,
          maxTrackingEm: meta.maxTracking,
          dryRun,
          expectedStateVersion: !dryRun && preview?.dry_run ? preview.state_version : undefined,
        }, onSpacingApplied);
        if (report) setInspectorNudgeState({ report, meta });
      } finally {
        setNudgeBusyMode(null);
      }
    },
    [nudge, nudgeTrailingPages, onSpacingApplied, setInspectorNudgeState],
  );

  // A finding keeps its page in view while the reader adjusts it. Selecting a saved
  // override follows the chapter, just like selecting it in the outline.
  const handleTuneFinding = useCallback(
    (nodeId: number, seed?: { leadingDeltaPt: number; trackingEm: number }) => {
      void selectNode(nodeId, false, { stayOnCanvas: true });
      if (seed) {
        seedInspectorOverride({
          nodeId,
          leadingDeltaPt: seed.leadingDeltaPt,
          trackingEm: seed.trackingEm,
        });
      }
      openInspector({ addSections: ['overrides'] });
    },
    [selectNode, seedInspectorOverride, openInspector],
  );

  // A quick preview is paginated independently. Only a compiled book (or a source
  // PDF) has stable page numbers that can be opened in the spread.
  const warningPage = ({ uiKind, page }: InspectorWarning) =>
    uiKind !== 'preview' && page && page > 0 && diagnostics && page <= diagnostics.total_pages ? page : null;
  const warningPageLink = (warning: InspectorWarning) => {
    const page = warningPage(warning);
    if (!page) return null;
    const nodeId = warningChapter(warning) ?? undefined;
    const blockIndex = warning.source_block?.block_index;
    return (
      <button
        type="button"
        className={styles.rowLink}
        data-testid="inspector-warning-page"
        data-inspector-page={page}
        data-inspector-node={nodeId}
        data-inspector-block={blockIndex}
        data-q-tip={t('images.showInSpread')}
        onClick={() => {
          jumpToSpreadPage(page, nodeId, blockIndex);
          if (!phoneMode) return;
          // Different chapters on the same printed page are distinct destinations.
          const targets = new Map<string, InspectorPeekItem>();
          for (const row of [...activeWarnings, ...infoNotes]) {
            const p = warningPage(row);
            if (p === null) continue;
            const owner = warningChapter(row) ?? undefined;
            const index = row.source_block?.block_index;
            targets.set(`${p}:${owner}:${index}`, { kind: 'spread', page: p, nodeId: owner, blockIndex: index });
          }
          const items = [...targets.values()];
          enterPhonePeek(items, items.findIndex((it) =>
            it.page === page && it.nodeId === nodeId && it.blockIndex === blockIndex), 'warnings');
        }}
      >
        {t('canvas.pageNum', { page })}
      </button>
    );
  };

  // Quick previews can link to their source, even though their pages are local to a chapter.
  const showWarningSource = (row: number) => {
    const source = activeWarnings[row].source_block;
    if (!source) return;
    void jumpToBlock(source.node_id, source.block_index);
    if (!phoneMode) return;
    const items: InspectorPeekItem[] = [];
    for (const [i, warning] of activeWarnings.entries()) {
      const target = warning.source_block;
      if (target) {
        items.push({ kind: 'text', nodeId: target.node_id, blockIndex: target.block_index, row: i });
      }
    }
    enterPhonePeek(items, items.findIndex((item) => item.row === row), 'warnings');
  };

  const openSet = new Set(inspectorOpenSections);
  const spreadPageForCurrent = inspectorReveal?.item?.page ?? (canvasView === 'spread' ? activeSpreadPage : null);
  const resetKey = `${projectGen}:${activeVolumeId}`;
  const isClean =
    canTypeset &&
    isCompiled &&
    shortTrailing.length === 0 &&
    widows.length === 0 &&
    imageWarnings.length === 0 &&
    warnCount === 0;

  const imagesHeading = imageWarnings.some((i) => i.raster_overflow)
    ? t('images.openGallery')
    : t('inspector.tab.images');
  const hasCriticalImages = imageWarnings.some((i) => i.severity === 'critical');
  const creepAuto = volumeSettings?.imposition.creep_mode === 'auto';

  const runWarningAction = (act: GuidedWarningAction) => {
    if (act.dialog === 'imposeOptions') {
      showImposeControl(act.selector, act.beaconLabel);
    } else if (act.dialog === 'pagePaper') {
      // Page & Paper opens from Design and Print, so either tab stays put.
      showPagePaperControl({ selector: act.selector, label: act.beaconLabel });
    } else if (act.dialog) {
      setRibbonTab(act.tab);
      if (act.dialog === 'signatures') setSignaturesDialogOpen(true);
      else if (act.dialog === 'bookOptions') setBookOptionsOpen(true);
      else if (act.dialog === 'replaceSource') setReplaceSourceOpen(true);
      else if (act.dialog === 'bookPages') setPageDesignTarget(act.bookPage);
      else setAssetsOpen(true);
      pulseSpotlight(act.selector, act.beaconLabel);
    } else {
      showRibbonControl(act.tab, act.selector, act.beaconLabel);
    }
  };

  const printTargetLabel = (target: InspectorWarning['printTarget']) =>
    target == null ? null : target === 'zip' ? t('preflight.zip') : t('preflight.signature', { sig: target });

  const renderWarning = (warn: InspectorWarning, idx: number) => {
    const { actions, switchToVolume } = warningActionsFor(warn, i18n, {
      activeVolumeId,
      creepAuto,
      customSignatures: Boolean(volumeSettings?.imposition.custom_signatures?.length),
    });
    const settings = canTypeset
      ? actions
      : actions.filter((act) => act.tab !== 'design' && act.tab !== 'manuscript');
    const row = warningRowText(warn, settings, i18n);
    const page = warningPage(warn);
    const overrideNode = canTypeset ? overrideWarningNode(warn) : null;
    const canSplit = warn.uiKind === 'oversize' || (canTypeset && warn.code === 'spine_thick');

    // The main fix gets the icon. Any other setting follows the text as a link.
    const fixes: { label: string; icon: React.ReactNode; hold?: string; run: () => void }[] = [];
    if (overrideNode !== null) {
      fixes.push({
        label: t('inspector.overrideTune'),
        icon: <SlidersHorizontal size={13} />,
        run: () => handleTuneFinding(overrideNode),
      });
    }
    if (canSplit) {
      fixes.push({
        label: t('structure.editSplits'),
        icon: <Split size={13} />,
        hold: structuralBusy ? t('busy.splits') : undefined,
        run: () => openSplitEditor(warn.uiKind === 'oversize' ? oversizeInfo?.target : undefined),
      });
    }
    if (warn.uiKind === 'excluded' && selectedNodeId !== null) {
      fixes.push({
        label: t('canvas.reincludeChapter'),
        icon: <Eye size={13} />,
        hold: structuralBusy ? holdTip : undefined,
        run: () => void setNodeExcluded(selectedNodeId, false),
      });
    }
    for (const act of settings) {
      fixes.push({
        label: act.label,
        icon: act.dialog === 'assets' ? <Assets size={13} /> : <SlidersHorizontal size={13} />,
        run: () => runWarningAction(act),
      });
    }
    const [main, ...others] = fixes;
    const [beforeFix, afterFix = ''] = t(needsEveryFix(warn) ? 'inspector.fixAlso' : 'inspector.fixOr').split('{fix}');
    const context = warn.uiKind === 'preview'
      ? `${t('canvas.quickPreviewBadge')} · ${chapterPreview?.title}`
      : printTargetLabel(warn.printTarget);
    const bodyFont = warn.code === 'missing_glyphs' ? volumeSettings?.layout.font_family : undefined;

    return (
      <InspectorRow
        key={idx}
        title={row.title}
        current={page !== null && page === spreadPageForCurrent}
        testId={`inspector-warning-${idx}`}
        detail={
          <>
            {context && <p>{context}</p>}
            <p>
              {row.brief ? <InspectorBrief text={row.brief} tip={row.text} /> : row.text}
              {page !== null && <>{row.brief ? ' · ' : ' '}{warningPageLink(warn)}</>}
              {canTypeset && switchToVolume !== undefined && (
                <>
                  {' '}
                  <button type="button" className={styles.rowLink} onClick={() => void selectVolume(switchToVolume)}>
                    {t('pane.volBadge', { id: switchToVolume })}
                  </button>
                </>
              )}
            </p>
            {row.quote && <p className={styles.rowQuote}>{`“${row.quote}”`}</p>}
            {bodyFont && <p>{t('assets.usageBodyFont')} · {bodyFont}</p>}
            {others.map((fix) => (
              <p key={fix.label} className={styles.rowFix}>
                {beforeFix}
                <button type="button" className={styles.rowLink} onClick={fix.run}>{fix.label}</button>
                {afterFix}
              </p>
            ))}
          </>
        }
        actions={
          <>
            {main && (
              <QButton
                variant="ghost"
                size="xs"
                icon={main.icon}
                ariaLabel={main.label}
                title={main.hold ?? main.label}
                held={main.hold !== undefined}
                onClick={main.run}
              />
            )}
            {capabilities.can_edit_text && warn.source_block && (
              <QButton
                variant="ghost"
                size="xs"
                icon={<Pencil size={13} />}
                ariaLabel={t('inspector.editText')}
                title={t('inspector.editText')}
                testId={`inspector-warning-text-${idx}`}
                onClick={() => showWarningSource(idx)}
              />
            )}
          </>
        }
      />
    );
  };

  const warningList = (indices: number[], title: string, testId: string) => {
    if (!indices.length) return null;
    const reveal = inspectorReveal?.section === 'warnings' ? inspectorReveal.item?.row : undefined;
    const activeIndex = reveal !== undefined ? indices.indexOf(reveal)
      : spreadPageForCurrent === null ? -1
      : indices.reduce((last, idx, pos) =>
          warningPage(activeWarnings[idx]) === spreadPageForCurrent ? pos : last, -1);
    return (
      <>
        {mixed && <h3 className={styles.warningHeading}>{title}</h3>}
        <CappedSectionList
          items={indices}
          activeIndex={activeIndex}
          resetKey={resetKey}
          showMoreTestId={testId}
          renderRow={(idx) => renderWarning(activeWarnings[idx], idx)}
        />
      </>
    );
  };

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
      <ToolIntro tool="inspector">{t('inspector.intro')}</ToolIntro>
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
              <Checklist size={20} />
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
              tutorialTarget="inspector-compile-btn"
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
            tutorialTarget="inspector-tab-trailing"
            headTestId="inspector-tab-trailing"
            bodyTestId="inspector-section-trailing"
          >
            {nudge && bounds && (
              <InspectorTrailingSection
                items={shortTrailing}
                totalPages={diagnostics?.total_pages ?? 0}
                bounds={bounds.nudge}
                maxLeading={nudge.meta.maxLeading}
                maxTracking={nudge.meta.maxTracking}
                onLimitsChange={(l, tr) => setInspectorNudgeLimits(l, tr)}
                nudgePreview={nudge.report}
                busyMode={nudgeBusyMode}
                held={structuralBusy || isCompiling}
                holdTip={holdTip}
                onRunNudge={handleRunNudge}
                onTuneChapter={handleTuneFinding}
                onPeek={phoneMode ? (items, index) => enterPhonePeek(items, index, 'trailing') : undefined}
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
            tutorialTarget="inspector-tab-widows"
            headTestId="inspector-tab-widows"
            bodyTestId="inspector-section-widows"
          >
            {widows.length === 0 ? (
              <p className={styles.emptyHint}>{t('inspector.noWidows')}</p>
            ) : (
              <CappedSectionList
                items={widows}
                activeIndex={
                  inspectorReveal?.item?.row ?? (spreadPageForCurrent !== null
                    ? widows.findIndex((w) => w.page === spreadPageForCurrent)
                    : -1)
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
                          data-tutorial-target={`widow-page-${idx}`}
                          data-testid={`widow-page-${idx}`}
                          data-q-tip={t('images.showInSpread')}
                          onClick={() => {
                            jumpToSpreadPage(item.page, item.node_id ?? undefined, item.block_index ?? undefined);
                            showBreakLines();
                            enterPhonePeek(
                              widows.map((w, row) => ({
                                kind: 'spread', page: w.page, nodeId: w.node_id ?? undefined,
                                blockIndex: w.block_index ?? undefined, row,
                              })),
                              idx,
                              'widows',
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
                              onClick={() => handleTuneFinding(nodeId)}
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
                                if (!phoneMode) return;
                                // One paragraph can span two findings. Keep the clicked row's position
                                // even if both point to the same block or only the chapter is known.
                                const textItems: InspectorPeekItem[] = [];
                                let position = 0;
                                for (const [i, w] of widows.entries()) {
                                  const nid = w.node_id ?? chapterByPage.get(w.page)?.nodeId;
                                  if (nid == null) continue;
                                  if (i === idx) position = textItems.length;
                                  textItems.push({ kind: 'text', row: i, nodeId: nid, blockIndex: w.block_index ?? undefined });
                                }
                                enterPhonePeek(textItems, position, 'widows');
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
            title={imagesHeading}
            ariaLabel={headAria(
              imagesHeading,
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
              <InspectorImagesSection
                warnings={imageWarnings}
                activePage={spreadPageForCurrent}
                revealedRow={inspectorReveal?.section === 'images' ? inspectorReveal.item?.row : undefined}
                chapterTitles={chapterTitleById}
                activeNodes={activeVolNodeSet}
                resetKey={resetKey}
                onTuneChapter={handleTuneFinding}
                onPeek={phoneMode ? (items, index) => enterPhonePeek(items, index, 'images') : undefined}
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
            countSlot={overrideCount !== null && renderCountBadge(overrideCount, 'neutral', true)}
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
              scope={scope}
              changedChapters={changedChapters}
              held={structuralBusy || isCompiling}
              holdTip={holdTip}
              onTuneChapter={(nodeId) => {
                void selectNode(nodeId);
                openInspector({ addSections: ['overrides'] });
                onTuneOverride?.(nodeId);
              }}
              resetKey={resetKey}
            />
          </QCollapsibleSection>
        )}

        {/* 5. Print checks (EPUB & PDF) */}
        <QCollapsibleSection
          id="warnings"
          title={warningTitle}
          ariaLabel={headAria(
            warningTitle,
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
          {warnCount === 0 && <p className={styles.emptyHint}>{t('inspector.noWarnings')}</p>}
          {warningList(groups.layout, t('inspector.tab.warnings'), 'inspector-warnings-show-more')}
          {warningList(groups.text, t('inspector.tab.textChecks'), 'inspector-text-show-more')}
          {(infoNotes.length > 0 || structureDecision || hasImportWarnings || splitHint) && (
            <div className={styles.importFoot}>
              <div className={styles.rowDetail}>
                {infoNotes.length > 0 && (
                  <section
                    className={styles.importNotes}
                    aria-label={t('inspector.notesHeading')}
                    data-testid="inspector-info-notes"
                  >
                    {infoNotes.map((note, idx) => (
                      <p key={idx} data-testid={`inspector-info-note-${idx}`}>
                        {note.printTarget != null && <>{printTargetLabel(note.printTarget)} · </>}
                        {formatStructuredWarning(note, i18n)}
                        {note.page && <> {warningPageLink(note)}</>}
                      </p>
                    ))}
                  </section>
                )}
                {structureDecision && (
                  <p>
                    <InspectorBrief
                      text={structureDecisionSummary(structureDecision, i18n, sourceFormat)}
                      tip={[
                        ...(sourceFormat ? [formatSourceFormatLabel(sourceFormat, t)] : []),
                        ...structureDecisionRows(structureDecision, i18n, sourceFormat)
                          .map(({ label, value }) => t('inspector.structureReportRow', { label, value })),
                      ].join(' · ')}
                      testId="inspector-structure-decision"
                    />
                  </p>
                )}
                {joinedSpineFiles > 0 && (
                  <p data-testid="inspector-joined-spine-files">
                    {i18n.tp(
                      structureDecision?.chapter_count === 1
                        ? 'inspector.joinedSpineFilesOneChapter'
                        : 'inspector.joinedSpineFiles',
                      joinedSpineFiles,
                      { count: formatNumber(joinedSpineFiles, 0) },
                    )}
                  </p>
                )}
                <SplitChaptersHint testId="inspector-split-chapters-hint" />
              </div>
              {hasImportWarnings && (
                <QButton
                  variant="ghost"
                  size="xs"
                  icon={importReportCopied ? <Check size={13} /> : <Copy size={13} />}
                  ariaLabel={importReportCopied ? t('common.copied') : t('inspector.copyImportReport')}
                  title={importReportCopied ? t('common.copied') : t('inspector.copyImportReport')}
                  testId="inspector-copy-import-report"
                  onClick={() => void handleCopyImportReport()}
                />
              )}
            </div>
          )}
        </QCollapsibleSection>
      </div>
      <QScrollCue visible={canScrollBottom} />
    </div>
  );
}
