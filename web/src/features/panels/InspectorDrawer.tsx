import { Eraser, FoldVertical, Image as ImageIcon, Play, SlidersHorizontal, Trash2, X } from '@/ui/icons';
import { useEffect, useMemo, useState } from 'react';
import type { ImageDiagnostic, NudgeReport } from '@/client/types';
import styles from '@/components/studio.module.css';
import { useOversizeInfo } from '@/features/canvas/OversizeGuidance';
import { useI18n } from '@/i18n';
import { collectLeafNodes, findNodeSummary } from '@/state/structureTree';
import { type InspectorTabId, useStudioShallow } from '@/state/studioStore';
import {
  QBadge,
  QButton,
  QNumberInput,
  QSelect,
  QTabs,
  QTabsList,
  QTabsPanel,
  QTabsTab,
} from '@/ui';
import { ChapterOverrideEditor } from './ChapterOverrideEditor';
import {
  activeImageWarnings,
  collectEngineWarnings,
  dpiSeverityLabel,
  extractOpeningLetter,
  imageRoleLabel,
  imageWarningHint,
  type InspectorWarning,
  warningActionsFor,
} from './inspectorWarnings';

interface NudgeEntry {
  projectKey: string;
  layoutSpecSig: string;
  shortTrailingSig: string;
  overrideSig: string;
  maxLeadingDelta: number;
  maxTrackingEm: number;
  report: NudgeReport;
}

export function InspectorDrawer() {
  const { t, tp, formatNumber } = useI18n();
  const {
    client,
    inspectorOpen,
    setInspectorOpen,
    inspectorTab,
    setInspectorTab,
    structure,
    capabilities,
    isPdfProject,
    activeVolumeId,
    selectedNodeId,
    activeChapter,
    compileState,
    diagnostics,
    imposedOutput,
    images,
    localAssets,
    refreshAssets,
    volumeSettings,
    compileActiveVolume,
    selectNode,
    jumpToBlock,
    setActiveSpreadPage,
    switchCanvasView,
    setImagesModalOpen,
    setPageDesignTarget,
    setImposeOptionsOpen,
    setAssetsOpen,
    setRibbonTab,
    pulseSpotlight,
    nudgeTrailingPages,
    updateTypography,
    openAutoSplit,
    toggleNodeExcluded,
    loadAllTreeNodes,
  } = useStudioShallow((s) => ({
    client: s.client,
    inspectorOpen: s.inspectorOpen,
    setInspectorOpen: s.setInspectorOpen,
    inspectorTab: s.inspectorTab,
    setInspectorTab: s.setInspectorTab,
    structure: s.structure,
    capabilities: s.capabilities,
    isPdfProject: s.isPdfProject,
    activeVolumeId: s.activeVolumeId,
    selectedNodeId: s.selectedNodeId,
    activeChapter: s.activeChapter,
    compileState: s.compileState,
    diagnostics: s.diagnostics,
    imposedOutput: s.imposedOutput,
    images: s.images,
    localAssets: s.localAssets,
    refreshAssets: s.refreshAssets,
    volumeSettings: s.volumeSettings,
    compileActiveVolume: s.compileActiveVolume,
    selectNode: s.selectNode,
    jumpToBlock: s.jumpToBlock,
    setActiveSpreadPage: s.setActiveSpreadPage,
    switchCanvasView: s.switchCanvasView,
    setImagesModalOpen: s.setImagesModalOpen,
    setPageDesignTarget: s.setPageDesignTarget,
    setImposeOptionsOpen: s.setImposeOptionsOpen,
    setAssetsOpen: s.setAssetsOpen,
    setRibbonTab: s.setRibbonTab,
    pulseSpotlight: s.pulseSpotlight,
    nudgeTrailingPages: s.nudgeTrailingPages,
    updateTypography: s.updateTypography,
    openAutoSplit: s.openAutoSplit,
    toggleNodeExcluded: s.toggleNodeExcluded,
    loadAllTreeNodes: s.loadAllTreeNodes,
  }));
  const oversizeInfo = useOversizeInfo();

  // Book membership comes from volumes[].node_ids, so books past the tree window need every node
  // (LeftPane fetches the same, but it may never be mounted on a narrow window).
  const needsFullTree =
    inspectorOpen && Boolean(structure?.tree_truncated) && (structure?.volumes.length ?? 0) > 1;
  useEffect(() => {
    if (needsFullTree) void loadAllTreeNodes();
  }, [needsFullTree, loadAllTreeNodes]);

  const [maxLeadingDelta, setMaxLeadingDelta] = useState(0.35);
  const [maxTrackingEm, setMaxTrackingEm] = useState(0.01);
  const [nudgeEntry, setNudgeEntry] = useState<NudgeEntry | null>(null);
  const [nudgeBusyMode, setNudgeBusyMode] = useState<'preview' | 'apply' | 'apply-previewed' | null>(null);
  const [pickedOverride, setPickedOverride] = useState<{
    forSelected: number | null;
    nodeId: number;
    seed?: { leading_delta_pt: number; tracking_em: number };
  } | null>(null);
  const [openingLetterCache, setOpeningLetterCache] = useState<Record<string, string | null>>({});

  const allLeafEntries = useMemo(
    () => (structure ? collectLeafNodes(structure.tree) : []),
    [structure],
  );
  const activeVolNodeIds = useMemo(() => {
    const activeVol = structure?.volumes.find((v) => v.volume_id === activeVolumeId);
    return activeVol?.node_ids?.length ? new Set(activeVol.node_ids) : null;
  }, [structure, activeVolumeId]);
  const chapterEntries = useMemo(() => {
    if (activeVolNodeIds) {
      return allLeafEntries.filter((e) => activeVolNodeIds.has(e.node.id));
    }
    return allLeafEntries;
  }, [activeVolNodeIds, allLeafEntries]);
  const chapterTitleById = useMemo(
    () => new Map(allLeafEntries.map((e) => [e.node.id, e.node.title])),
    [allLeafEntries],
  );
  const activeVolNodeSet = useMemo(
    () => new Set(chapterEntries.map((e) => e.node.id)),
    [chapterEntries],
  );

  const projectKey = `${structure?.title ?? ''}:${activeVolumeId}:${structure?.total_nodes ?? 0}`;
  const activePickedNodeId =
    pickedOverride &&
    pickedOverride.forSelected === selectedNodeId &&
    activeVolNodeSet.has(pickedOverride.nodeId)
      ? pickedOverride.nodeId
      : null;
  const activeOverrideNodeId =
    activePickedNodeId ??
    (selectedNodeId !== null && activeVolNodeSet.has(selectedNodeId) ? selectedNodeId : null) ??
    chapterEntries[0]?.node.id ??
    null;
  const activeOverrideCacheKey =
    activeOverrideNodeId !== null ? `${projectKey}:${activeOverrideNodeId}` : null;

  useEffect(() => {
    if (inspectorOpen && inspectorTab === 'overrides' && !localAssets) {
      void refreshAssets();
    }
  }, [inspectorOpen, inspectorTab, localAssets, refreshAssets]);

  useEffect(() => {
    if (
      !inspectorOpen ||
      inspectorTab !== 'overrides' ||
      activeOverrideNodeId === null ||
      !activeOverrideCacheKey ||
      !client
    ) {
      return;
    }
    if (activeChapter && activeChapter.node_id === activeOverrideNodeId) return;
    if (Object.prototype.hasOwnProperty.call(openingLetterCache, activeOverrideCacheKey)) return;
    let cancelled = false;
    client
      .readChapter(activeOverrideNodeId, 0, 6)
      .then((ch) => {
        if (!cancelled) {
          setOpeningLetterCache((prev) => ({
            ...prev,
            [activeOverrideCacheKey]: extractOpeningLetter(ch),
          }));
        }
      })
      .catch(() => {
        if (!cancelled) {
          setOpeningLetterCache((prev) => ({ ...prev, [activeOverrideCacheKey]: null }));
        }
      });
    return () => {
      cancelled = true;
    };
  }, [
    inspectorOpen,
    inspectorTab,
    activeOverrideNodeId,
    activeOverrideCacheKey,
    activeChapter,
    client,
    openingLetterCache,
  ]);

  if (!inspectorOpen) return null;

  const canTypeset = capabilities.can_typeset;
  const isCompiled = Boolean(diagnostics);
  const shortTrailing = diagnostics?.short_trailing_pages ?? [];
  const widows = diagnostics?.widows_and_orphans ?? [];
  const imageWarnings = activeImageWarnings(
    diagnostics,
    images,
    volumeSettings?.artwork_diagnostics,
    isPdfProject,
    activeVolNodeIds,
  );
  const openImageWarning = (img: ImageDiagnostic) => {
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
            title: findNodeSummary(structure?.tree ?? [], img.node_id)?.title ?? '',
          });
        }
        return;
      case 'scene_break':
        setAssetsOpen(true);
        return;
      case 'drop_cap':
        if (img.node_id != null) {
          setPickedOverride({ forSelected: selectedNodeId, nodeId: img.node_id });
          setInspectorTab('overrides');
        } else {
          setAssetsOpen(true);
        }
        return;
      default:
        setImagesModalOpen(true, img.asset_id);
    }
  };
  const extraWarnings: InspectorWarning[] = [
    ...(oversizeInfo
      ? [
          {
            code: 'general' as const,
            uiKind: 'oversize' as const,
            message: t('inspector.oversizeWarn', {
              id: activeVolumeId,
              pages: formatNumber(oversizeInfo.pages, 0),
            }),
          },
        ]
      : []),
    ...(selectedNodeId !== null &&
    activeVolNodeSet.size > 0 &&
    !activeVolNodeSet.has(selectedNodeId) &&
    chapterTitleById.has(selectedNodeId)
      ? [
          {
            code: 'general' as const,
            uiKind: 'excluded' as const,
            message: t('inspector.excludedWarn', {
              title: chapterTitleById.get(selectedNodeId) ?? '',
            }),
          },
        ]
      : []),
  ];
  const allWarnings = collectEngineWarnings(
    { structure, volumeSettings, diagnostics, imposedOutput, extra: extraWarnings },
    t,
  );
  const chapterOverrides = volumeSettings?.layout.chapter_overrides ?? {};
  const overrideEntries = Object.entries(chapterOverrides);
  const overrideCount = overrideEntries.length;

  const layoutSpecSig = volumeSettings
    ? JSON.stringify([
        { ...volumeSettings.layout, chapter_overrides: undefined },
        volumeSettings.toc,
      ])
    : '';
  const shortTrailingSig = shortTrailing
    .map((s) => `${s.node_id}@${s.page}:${s.trailing_lines}`)
    .join(',');
  const overrideSig = overrideEntries
    .map(([id, ov]) => `${id}:${ov.leading_delta_pt}:${ov.tracking_em}:${ov.drop_cap_asset ?? ''}`)
    .sort()
    .join(',');

  // Invalidate nudge summaries once the book, layout, diagnostics, or overrides diverge.
  const nudgePreview: NudgeReport | null = (() => {
    if (!nudgeEntry || !diagnostics) return null;
    const { report } = nudgeEntry;
    if (
      nudgeEntry.projectKey !== projectKey ||
      (nudgeEntry.layoutSpecSig !== '' && nudgeEntry.layoutSpecSig !== layoutSpecSig) ||
      report.volume_id !== activeVolumeId
    ) {
      return null;
    }
    if (report.dry_run) {
      if (
        diagnostics.total_pages !== report.before_pages ||
        shortTrailing.length !== report.before_short_trailing ||
        diagnostics.signature_plan.total_sheets !== report.before_sheets ||
        nudgeEntry.shortTrailingSig !== shortTrailingSig ||
        nudgeEntry.overrideSig !== overrideSig ||
        nudgeEntry.maxLeadingDelta !== maxLeadingDelta ||
        nudgeEntry.maxTrackingEm !== maxTrackingEm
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
  })();

  const activeSavedOverride =
    activeOverrideNodeId !== null ? chapterOverrides[String(activeOverrideNodeId)] : undefined;
  const activeOpeningLetter =
    activeOverrideNodeId !== null && activeChapter?.node_id === activeOverrideNodeId
      ? extractOpeningLetter(activeChapter)
      : activeOverrideCacheKey
        ? (openingLetterCache[activeOverrideCacheKey] ?? null)
        : null;

  const nudgeBusy = nudgeBusyMode !== null;
  const handleNudge = async (
    dryRun: boolean,
    mode: 'preview' | 'apply' | 'apply-previewed' = dryRun ? 'preview' : 'apply',
  ) => {
    setNudgeBusyMode(mode);
    try {
      const report = await nudgeTrailingPages({
        maxLeadingDeltaPt: maxLeadingDelta,
        maxTrackingEm,
        dryRun,
      });
      setNudgeEntry(
        report
          ? {
              projectKey,
              layoutSpecSig,
              shortTrailingSig,
              overrideSig,
              maxLeadingDelta,
              maxTrackingEm,
              report,
            }
          : null,
      );
    } finally {
      setNudgeBusyMode(null);
    }
  };

  const applyOverridePatch = async (
    patch: Parameters<typeof updateTypography>[0],
    keepPickedNodeId?: number | null,
  ) => {
    setNudgeEntry(null);
    if (keepPickedNodeId !== undefined) {
      setPickedOverride(
        keepPickedNodeId !== null
          ? { forSelected: selectedNodeId, nodeId: keepPickedNodeId }
          : null,
      );
    }
    await updateTypography(patch, true, { recompileIfCompiled: true });
  };

  const activeSeed =
    pickedOverride &&
    pickedOverride.forSelected === selectedNodeId &&
    pickedOverride.nodeId === activeOverrideNodeId
      ? pickedOverride.seed
      : undefined;

  const nudgeResolvedCount = nudgePreview
    ? nudgePreview.actions.filter((a) => a.resolved).length
    : 0;
  const nudgeWarnings = nudgePreview?.warnings ?? [];

  const isCompiling = compileState === 'compiling';
  const effectiveInspectorTab: InspectorTabId = canTypeset ? inspectorTab : 'warnings';
  const canNudge = Boolean(structure) && shortTrailing.length > 0 && !nudgeBusy && !isCompiling;
  const showDirectPreviewApply = Boolean(nudgePreview?.dry_run && nudgeResolvedCount > 0);
  const dryRunZeroResolved = Boolean(nudgePreview?.dry_run && nudgeResolvedCount === 0);

  return (
    <section
      className={styles.inspectorDrawer}
      aria-label={t('status.inspectorToggle')}
      data-testid="craft-inspector"
    >
      <QTabs<InspectorTabId> value={effectiveInspectorTab} onChange={setInspectorTab}>
        <div className={styles.inspectorHeader}>
          <QTabsList
            compact
            ariaLabel={t('status.inspectorToggle')}
            scrollKey={`${canTypeset}:${shortTrailing.length}:${widows.length}:${imageWarnings.length}:${overrideCount}:${allWarnings.length}`}
          >
            {canTypeset && (
              <>
                <QTabsTab value="trailing" testId="inspector-tab-trailing">
                  {t('inspector.tab.trailing')} ({shortTrailing.length})
                </QTabsTab>
                <QTabsTab value="widows" testId="inspector-tab-widows">
                  {t('inspector.tab.widows')} ({widows.length})
                </QTabsTab>
                <QTabsTab value="images" testId="inspector-tab-images">
                  {t('inspector.tab.images')} ({imageWarnings.length})
                </QTabsTab>
                <QTabsTab value="overrides" testId="inspector-tab-overrides">
                  {t('inspector.tab.overrides')} ({overrideCount})
                </QTabsTab>
              </>
            )}
            <QTabsTab value="warnings" testId="inspector-tab-warnings">
              {t('inspector.tab.warnings')} ({allWarnings.length})
            </QTabsTab>
          </QTabsList>

          <QButton
            variant="ghost"
            size="xs"
            className={styles.inspectorCloseBtn}
            ariaLabel={t('inspector.closeAria')}
            testId="craft-inspector-close"
            icon={<X size={14} />}
            onClick={() => setInspectorOpen(false)}
          />
        </div>

        <QTabsPanel value="trailing" className={styles.inspectorBody}>
          <div className={styles.formRow}>
            <QNumberInput
              label={t('inspector.maxLeading')}
              value={maxLeadingDelta}
              min={0.05}
              max={3.0}
              step={0.05}
              onChange={setMaxLeadingDelta}
            />
            <QNumberInput
              label={t('inspector.maxTracking')}
              value={maxTrackingEm}
              min={0}
              max={0.05}
              step={0.005}
              onChange={setMaxTrackingEm}
            />
            <QButton
              variant="secondary"
              size="xs"
              busy={nudgeBusyMode === 'preview'}
              disabled={!canNudge}
              title={t('inspector.nudgePreviewTip')}
              icon={<FoldVertical size={13} />}
              testId="inspector-nudge-preview"
              onClick={() => void handleNudge(true)}
            >
              {t('inspector.nudgePreview')}
            </QButton>
            {!showDirectPreviewApply && (
              <QButton
                variant={dryRunZeroResolved ? 'secondary' : 'primary'}
                size="xs"
                busy={nudgeBusyMode === 'apply'}
                disabled={!canNudge || dryRunZeroResolved}
                title={t('inspector.nudgeApplyTip')}
                testId="inspector-nudge-apply"
                onClick={() => void handleNudge(false)}
              >
                {t('inspector.nudgeApply')}
              </QButton>
            )}
            {overrideCount > 0 && (
              <QButton
                variant="ghost"
                size="xs"
                disabled={isCompiling || nudgeBusy}
                icon={<Eraser size={13} />}
                testId="inspector-clear-overrides"
                onClick={() => void applyOverridePatch({ clear_chapter_overrides: true })}
              >
                {t('inspector.clearOverrides')} ({overrideCount})
              </QButton>
            )}
          </div>

          {nudgePreview && (
            <div className={styles.nudgeCard} data-testid="nudge-preview-summary">
              <div className={styles.nudgeCardHeader}>
                <span>
                  <strong>
                    {nudgePreview.dry_run
                      ? t('inspector.nudgeDryRun')
                      : t('inspector.nudgeApplied')}
                  </strong>{' '}
                  {t('inspector.nudgeSummary', {
                    beforePages: nudgePreview.before_pages,
                    afterPages: nudgePreview.after_pages,
                    beforeShort: nudgePreview.before_short_trailing,
                    afterShort: nudgePreview.after_short_trailing,
                    beforeSheets: nudgePreview.before_sheets,
                    afterSheets: nudgePreview.after_sheets,
                  })}
                </span>
                <div className={styles.nudgeCardActions}>
                  <QBadge tone={nudgeResolvedCount > 0 ? 'ok' : 'neutral'}>
                    {t('inspector.nudgeResolved', { count: nudgeResolvedCount })}
                  </QBadge>
                  {nudgePreview.dry_run && nudgeResolvedCount > 0 && (
                    <QButton
                      variant="primary"
                      size="xs"
                      busy={nudgeBusyMode === 'apply-previewed'}
                      disabled={!canNudge}
                      testId="inspector-nudge-apply-previewed"
                      onClick={() => void handleNudge(false, 'apply-previewed')}
                    >
                      {t('inspector.nudgeApplyPreviewed', { count: nudgeResolvedCount })}
                    </QButton>
                  )}
                </div>
              </div>

              {nudgePreview.dry_run && nudgeResolvedCount === 0 && nudgeWarnings.length === 0 && (
                <div className={styles.nudgeNote} data-testid="nudge-no-resolved-hint">
                  {t('inspector.nudgeNoResolved')}
                </div>
              )}

              {nudgeWarnings.length > 0 && (
                <div className={styles.nudgeWarnings} data-testid="nudge-preview-warnings">
                  {nudgeWarnings.map((warn, idx) => (
                    <div key={idx}>{warn}</div>
                  ))}
                </div>
              )}

              {nudgePreview.actions.length > 0 && (
                <div className={styles.nudgeActionList} data-testid="nudge-action-list">
                  {nudgePreview.actions.map((act) => {
                    const deltas: string[] = [];
                    if (Math.abs(act.leading_delta_pt) > 1e-6) {
                      const sign = act.leading_delta_pt > 0 ? '+' : '';
                      deltas.push(
                        t('inspector.overrideLeadingVal', {
                          delta: `${sign}${formatNumber(act.leading_delta_pt, 2, 2)}`,
                        }),
                      );
                    }
                    if (Math.abs(act.tracking_em) > 1e-6) {
                      const sign = act.tracking_em > 0 ? '+' : '';
                      deltas.push(
                        t('inspector.overrideTrackingVal', {
                          delta: `${sign}${formatNumber(act.tracking_em, 3, 3)}`,
                        }),
                      );
                    }
                    return (
                      <div
                        key={act.node_id}
                        className={styles.nudgeActionRow}
                        data-testid={`nudge-action-${act.node_id}`}
                      >
                        <span className={styles.nudgeActionMain}>
                          <QBadge tone={act.resolved ? 'ok' : 'neutral'}>
                            {act.resolved
                              ? t('inspector.nudgeActionResolved')
                              : t('inspector.nudgeActionUnresolved')}
                          </QBadge>
                          <strong>{act.title}</strong>
                          {deltas.length > 0 && (
                            <span className={styles.nudgeActionDeltas}>
                              · {deltas.join(' · ')}
                            </span>
                          )}
                        </span>
                        <QButton
                          variant="ghost"
                          size="xs"
                          icon={<SlidersHorizontal size={12} />}
                          testId={`nudge-action-tune-${act.node_id}`}
                          onClick={() => {
                            setPickedOverride({
                              forSelected: selectedNodeId,
                              nodeId: act.node_id,
                              seed: {
                                leading_delta_pt: act.leading_delta_pt,
                                tracking_em: act.tracking_em,
                              },
                            });
                            setInspectorTab('overrides');
                          }}
                        >
                          {t('inspector.overrideTune')}
                        </QButton>
                      </div>
                    );
                  })}
                </div>
              )}
            </div>
          )}

          {!isCompiled ? (
            <div className={styles.diagRow}>
              <span style={{ color: 'var(--q-ink-muted)' }}>{t('inspector.notCompiled')}</span>
              <QButton
                variant="secondary"
                size="xs"
                icon={<Play size={12} />}
                onClick={() => void compileActiveVolume()}
              >
                {t('typeset.compileBook')}
              </QButton>
            </div>
          ) : shortTrailing.length === 0 ? (
            <div style={{ fontSize: 'var(--q-text-xs)', color: 'var(--q-ink-muted)' }}>
              {t('inspector.noTrailing')}
            </div>
          ) : (
            shortTrailing.map((item) => (
              <div key={`${item.node_id}-${item.page}`} className={styles.diagRow}>
                <span>
                  <strong>{item.title}</strong>:{' '}
                  {tp('inspector.trailingLines', item.trailing_lines, {
                    lines: item.trailing_lines,
                    page: item.page,
                  })}{' '}
                  {t('inspector.trailingFill', { pct: formatNumber(item.trailing_fill_ratio * 100, 0) })}
                </span>
                <div className={styles.ribbonRow}>
                  <QButton
                    variant="ghost"
                    size="xs"
                    icon={<SlidersHorizontal size={12} />}
                    testId={`trailing-tune-${item.node_id}`}
                    onClick={() => {
                      setPickedOverride({ forSelected: selectedNodeId, nodeId: item.node_id });
                      setInspectorTab('overrides');
                    }}
                  >
                    {t('inspector.overrideTune')}
                  </QButton>
                  <QButton
                    variant="ghost"
                    size="xs"
                    onClick={() => {
                      setActiveSpreadPage(item.page);
                      switchCanvasView('spread');
                    }}
                  >
                    {t('canvas.pageNum', { page: item.page })}
                  </QButton>
                  <QButton
                    variant="secondary"
                    size="xs"
                    onClick={() => void selectNode(item.node_id, true)}
                  >
                    {t('inspector.editText')}
                  </QButton>
                </div>
              </div>
            ))
          )}
        </QTabsPanel>

        <QTabsPanel value="widows" className={styles.inspectorBody}>
          {!isCompiled ? (
            <div className={styles.diagRow}>
              <span style={{ color: 'var(--q-ink-muted)' }}>{t('inspector.notCompiled')}</span>
              <QButton
                variant="secondary"
                size="xs"
                icon={<Play size={12} />}
                onClick={() => void compileActiveVolume()}
              >
                {t('typeset.compileBook')}
              </QButton>
            </div>
          ) : widows.length === 0 ? (
            <div style={{ fontSize: 'var(--q-text-xs)', color: 'var(--q-ink-muted)' }}>
              {t('inspector.noWidows')}
            </div>
          ) : (
            widows.map((w, idx) => {
              const chapterMatch = diagnostics?.chapters.find(
                (c) => w.page >= c.start_page && w.page <= c.end_page,
              );
              const handleEditWidow = async () => {
                if (!chapterMatch) {
                  setActiveSpreadPage(w.page);
                  switchCanvasView('spread');
                  return;
                }
                const needle = w.snippet
                  .replace(/^[“"'\s…]+|[”"'\s…]+$/g, '')
                  .trim()
                  .toLowerCase();
                if (client && needle.length >= 6) {
                  try {
                    const ch = await client.readChapter(chapterMatch.node_id, 0, 200);
                    const probe = needle.slice(0, 32);
                    const found = ch.blocks.find((b) =>
                      b.text.toLowerCase().includes(probe),
                    );
                    if (found) {
                      await jumpToBlock(chapterMatch.node_id, found.index);
                      return;
                    }
                  } catch {
                    // Fall back to opening the chapter in Text view.
                  }
                }
                await selectNode(chapterMatch.node_id, true);
              };
              return (
                <div key={`${w.page}-${idx}`} className={styles.diagRow}>
                  <span>
                    <QBadge tone="warn">
                      {w.kind === 'orphan' ? t('inspector.breakOrphan') : t('inspector.breakWidow')}
                    </QBadge>{' '}
                    {chapterMatch && <strong>{chapterMatch.title}</strong>}
                    {chapterMatch ? ' · ' : ''}
                    <strong>{t('canvas.pageNum', { page: w.page })}</strong>: “{w.snippet}”
                  </span>
                  <div className={styles.ribbonRow}>
                    {chapterMatch && (
                      <QButton
                        variant="ghost"
                        size="xs"
                        icon={<SlidersHorizontal size={12} />}
                        testId={`widow-tune-${idx}`}
                        onClick={() => {
                          setPickedOverride({
                            forSelected: selectedNodeId,
                            nodeId: chapterMatch.node_id,
                          });
                          setInspectorTab('overrides');
                        }}
                      >
                        {t('inspector.overrideTune')}
                      </QButton>
                    )}
                    <QButton
                      variant="ghost"
                      size="xs"
                      testId={`widow-page-${idx}`}
                      onClick={() => {
                        setActiveSpreadPage(w.page);
                        switchCanvasView('spread');
                      }}
                    >
                      {t('canvas.pageNum', { page: w.page })}
                    </QButton>
                    {chapterMatch && (
                      <QButton
                        variant="secondary"
                        size="xs"
                        testId={`widow-edit-${idx}`}
                        onClick={() => void handleEditWidow()}
                      >
                        {t('inspector.editText')}
                      </QButton>
                    )}
                  </div>
                </div>
              );
            })
          )}
        </QTabsPanel>

        <QTabsPanel value="images" className={styles.inspectorBody}>
          <div className={styles.ribbonRow}>
            <QButton
              variant="secondary"
              size="xs"
              icon={<ImageIcon size={13} />}
              onClick={() => setImagesModalOpen(true)}
            >
              {t('images.openGallery')}
            </QButton>
          </div>
          {imageWarnings.length === 0 ? (
            <div style={{ fontSize: 'var(--q-text-xs)', color: 'var(--q-ink-muted)' }}>
              {t('inspector.noImageWarnings')}
            </div>
          ) : (
            imageWarnings.map((img) => {
              const roleLabel = imageRoleLabel(img.role, t);
              const hint = imageWarningHint(img, t);
              const severityLabel = dpiSeverityLabel(img.severity, t);
              const badgeText =
                img.effective_dpi != null
                  ? `${t('images.dpiValue', { dpi: Math.floor(img.effective_dpi) })} · ${severityLabel}`
                  : severityLabel;
              return (
                <div
                  key={`${img.role}:${img.node_id ?? ''}:${img.asset_id}`}
                  className={styles.diagRow}
                >
                  <span>
                    <QBadge tone={img.severity === 'critical' ? 'danger' : 'warn'}>
                      {badgeText}
                    </QBadge>{' '}
                    {roleLabel && <QBadge tone="neutral">{roleLabel}</QBadge>}{' '}
                    <strong>{img.asset_id}</strong>{' '}
                    {hint ? `· ${hint}` : ''}
                  </span>
                  <QButton variant="ghost" size="xs" onClick={() => openImageWarning(img)}>
                    {t('common.open')}
                  </QButton>
                </div>
              );
            })
          )}
        </QTabsPanel>

        <QTabsPanel value="overrides" className={styles.inspectorBody}>
          {chapterEntries.length === 0 ? (
            <div style={{ fontSize: 'var(--q-text-xs)', color: 'var(--q-ink-muted)' }}>
              {t('inspector.overridesEmpty')}
            </div>
          ) : (
            <>
              <div className={styles.overrideFormRow}>
                <QSelect
                  label={t('inspector.overrideChapter')}
                  value={activeOverrideNodeId !== null ? String(activeOverrideNodeId) : ''}
                  minWidth={210}
                  testId="override-chapter-select"
                  options={chapterEntries.map(({ node }) => {
                    const hasOv = Boolean(chapterOverrides[String(node.id)]);
                    return {
                      value: String(node.id),
                      label: hasOv ? `${node.title} ★` : node.title,
                    };
                  })}
                  onChange={(val) =>
                    setPickedOverride({ forSelected: selectedNodeId, nodeId: Number(val) })
                  }
                />

                {activeOverrideNodeId !== null && (
                  <ChapterOverrideEditor
                    key={`${activeVolumeId}-${activeOverrideNodeId}-${activeSavedOverride?.leading_delta_pt ?? 0}-${activeSavedOverride?.tracking_em ?? 0}-${activeSavedOverride?.drop_cap_asset ?? ''}-${activeSeed?.leading_delta_pt ?? ''}-${activeSeed?.tracking_em ?? ''}`}
                    nodeId={activeOverrideNodeId}
                    saved={activeSavedOverride}
                    seed={activeSeed}
                    initials={localAssets?.initials ?? []}
                    openingLetter={activeOpeningLetter}
                    disabled={isCompiling || nudgeBusy}
                    onSave={async (override) => {
                      await applyOverridePatch(
                        { chapter_overrides: { [String(activeOverrideNodeId)]: override } },
                        activeOverrideNodeId,
                      );
                    }}
                    onClear={async () => {
                      await applyOverridePatch(
                        { chapter_overrides: { [String(activeOverrideNodeId)]: null } },
                        activeOverrideNodeId,
                      );
                    }}
                  />
                )}

                {overrideCount > 0 && (
                  <QButton
                    variant="ghost"
                    size="xs"
                    disabled={isCompiling || nudgeBusy}
                    icon={<Eraser size={12} />}
                    testId="override-clear-all-btn"
                    onClick={() => void applyOverridePatch({ clear_chapter_overrides: true })}
                  >
                    {t('inspector.clearOverrides')} ({overrideCount})
                  </QButton>
                )}
              </div>

              {overrideEntries.length === 0 ? (
                <div style={{ fontSize: 'var(--q-text-xs)', color: 'var(--q-ink-muted)' }}>
                  {t('inspector.overridesEmpty')}
                </div>
              ) : (
                overrideEntries.map(([nidKey, ov]) => {
                  const nid = Number(nidKey);
                  const title =
                    chapterTitleById.get(nid) ?? t('inspector.overrideFallbackTitle', { id: nidKey });
                  const parts: string[] = [];
                  if (Math.abs(ov.leading_delta_pt) > 1e-6) {
                    const sign = ov.leading_delta_pt > 0 ? '+' : '';
                    parts.push(
                      t('inspector.overrideLeadingVal', {
                        delta: `${sign}${formatNumber(ov.leading_delta_pt, 2, 2)}`,
                      }),
                    );
                  }
                  if (Math.abs(ov.tracking_em) > 1e-6) {
                    const sign = ov.tracking_em > 0 ? '+' : '';
                    parts.push(
                      t('inspector.overrideTrackingVal', {
                        delta: `${sign}${formatNumber(ov.tracking_em, 3, 3)}`,
                      }),
                    );
                  }
                  if (ov.drop_cap_asset) {
                    parts.push(t('inspector.overrideInitialVal', { id: ov.drop_cap_asset }));
                  }
                  return (
                    <div
                      key={nidKey}
                      className={styles.diagRow}
                      data-testid={`override-row-${nidKey}`}
                    >
                      <span>
                        <strong>{title}</strong>{' '}
                        <span style={{ color: 'var(--q-ink-secondary)' }}>
                          · {parts.length > 0 ? parts.join(' · ') : t('inspector.overrideDefaultShort')}
                        </span>
                      </span>
                      <div className={styles.ribbonRow}>
                        <QButton
                          variant="ghost"
                          size="xs"
                          onClick={() =>
                            setPickedOverride({ forSelected: selectedNodeId, nodeId: nid })
                          }
                        >
                          {t('common.open')}
                        </QButton>
                        <QButton
                          variant="ghost"
                          size="xs"
                          disabled={isCompiling || nudgeBusy}
                          icon={<Trash2 size={12} />}
                          ariaLabel={t('inspector.removeOverrideAria', { title })}
                          testId={`override-delete-${nidKey}`}
                          onClick={() =>
                            void applyOverridePatch({ chapter_overrides: { [nidKey]: null } })
                          }
                        />
                      </div>
                    </div>
                  );
                })
              )}
            </>
          )}
        </QTabsPanel>

        <QTabsPanel value="warnings" className={styles.inspectorBody}>
          {allWarnings.length === 0 ? (
            imageWarnings.length > 0 && canTypeset ? (
              <div className={styles.diagRow}>
                <span style={{ fontSize: 'var(--q-text-xs)', color: 'var(--q-ink-muted)' }}>
                  {tp('inspector.noLayoutWarningsWithImages', imageWarnings.length)}
                </span>
                <QButton
                  variant="secondary"
                  size="xs"
                  testId="inspector-goto-images"
                  onClick={() => setInspectorTab('images')}
                >
                  {t('inspector.gotoImages')}
                </QButton>
              </div>
            ) : (
              <div style={{ fontSize: 'var(--q-text-xs)', color: 'var(--q-ink-muted)' }}>
                {t('inspector.noWarnings')}
              </div>
            )
          ) : (
            allWarnings.map((warn, idx) => {
              const parsed = warningActionsFor(warn, t);
              const isOversizeWarn = warn.uiKind === 'oversize';
              const isExcludedWarn = warn.uiKind === 'excluded' && selectedNodeId !== null;
              const visibleActions = canTypeset
                ? parsed.actions
                : parsed.actions.filter(
                    (act) => act.tab !== 'typeset' && act.tab !== 'edit' && act.tab !== 'structure',
                  );
              return (
                <div key={idx} className={styles.diagRow}>
                  <span>{parsed.text}</span>
                  {(visibleActions.length > 0 || isOversizeWarn || isExcludedWarn) && (
                    <div className={styles.ribbonRow}>
                      {isOversizeWarn && (
                        <QButton
                          variant="secondary"
                          size="xs"
                          onClick={() => openAutoSplit()}
                        >
                          {t('structure.autoSplit')}
                        </QButton>
                      )}
                      {isExcludedWarn && selectedNodeId !== null && (
                        <QButton
                          variant="secondary"
                          size="xs"
                          onClick={() => void toggleNodeExcluded(selectedNodeId)}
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
                              window.setTimeout(
                                () => pulseSpotlight(act.selector, act.beaconLabel),
                                60,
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
            })
          )}
        </QTabsPanel>
      </QTabs>
    </section>
  );
}
