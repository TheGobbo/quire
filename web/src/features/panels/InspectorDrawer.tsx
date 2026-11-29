import { Eraser, Image as ImageIcon, Play, SlidersHorizontal, Sparkles, Trash2, X } from '@/ui/icons';
import { useEffect, useMemo, useState } from 'react';
import { humanizeWarningText } from '@/client/humanizeError';
import type {
  ChapterOverride,
  ChapterView,
  NudgeReport,
  StructuredWarning,
  WarningCode,
} from '@/client/types';
import styles from '@/components/studio.module.css';
import { useOversizeInfo } from '@/features/canvas/OversizeGuidance';
import { useI18n } from '@/i18n';
import { collectLeafNodes } from '@/state/structureTree';
import { type InspectorTabId, type RibbonTabId, useStudio } from '@/state/studioStore';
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

interface GuidedWarningAction {
  label: string;
  tab: RibbonTabId;
  selector: string;
  beaconLabel: string;
  openImposeOptions?: boolean;
  openAssets?: boolean;
}

interface ParsedWarning {
  text: string;
  actions: GuidedWarningAction[];
}

interface InspectorWarning {
  code: WarningCode;
  message: string;
  uiKind?: 'oversize' | 'excluded';
}

function warningActionsFor(warn: InspectorWarning): ParsedWarning {
  switch (warn.code) {
    case 'trim_marks_suppressed':
      return {
        text: 'Corner trim marks omitted — pages fill the sheet cell with no trim margin.',
        actions: [
          {
            label: 'Trim marks',
            tab: 'impose',
            selector: '[data-testid="switch-trim-marks"]',
            beaconLabel: 'Turn off Trim marks',
          },
          {
            label: 'Trim size',
            tab: 'typeset',
            selector: '[data-testid="select-trim-preset"]',
            beaconLabel: 'Choose a smaller trim',
          },
        ],
      };
    case 'pages_scaled_down':
      return {
        text: humanizeWarningText(warn.message),
        actions: [
          {
            label: 'Trim size',
            tab: 'typeset',
            selector: '[data-testid="select-trim-preset"]',
            beaconLabel: 'Adjust trim size',
          },
          {
            label: 'Sheet size',
            tab: 'impose',
            selector: '[data-testid="select-sheet-preset"]',
            beaconLabel: 'Choose a larger sheet',
          },
          {
            label: 'Impose Options',
            tab: 'impose',
            selector: '[data-testid="select-scaling-mode"]',
            beaconLabel: 'Switch Scaling to Fit or change format',
            openImposeOptions: true,
          },
        ],
      };
    case 'inner_gutter_narrow':
      return {
        text: warn.message,
        actions: [
          {
            label: 'Inner margin',
            tab: 'typeset',
            selector: '[data-testid="input-margin-inner"]',
            beaconLabel: 'Increase inner gutter margin',
          },
        ],
      };
    case 'missing_glyphs':
      return {
        text: warn.message,
        actions: [
          {
            label: 'Fonts & Ornaments',
            tab: 'file',
            selector: '[data-testid="assets-upload-font"]',
            beaconLabel: 'Add a font covering these scripts',
            openAssets: true,
          },
        ],
      };
    case 'creep_excessive':
      return {
        text: humanizeWarningText(warn.message),
        actions: [
          {
            label: 'Adjust Creep',
            tab: 'impose',
            selector: '[data-testid="input-creep-mm"]',
            beaconLabel: 'Reduce creep compensation',
            openImposeOptions: true,
          },
        ],
      };
    case 'page_range_applied':
    case 'page_range_invalid':
      return {
        text: humanizeWarningText(warn.message),
        actions: [
          {
            label: 'Impose Options',
            tab: 'impose',
            selector: '[data-testid="input-page-range"]',
            beaconLabel: 'Review page range',
            openImposeOptions: true,
          },
        ],
      };
    case 'custom_signatures_mismatch':
      return {
        text: humanizeWarningText(warn.message),
        actions: [
          {
            label: 'Impose Options',
            tab: 'impose',
            selector: '[data-testid="input-custom-signatures"]',
            beaconLabel: 'Review custom signatures',
            openImposeOptions: true,
          },
        ],
      };
    default:
      return { text: humanizeWarningText(warn.message), actions: [] };
  }
}

function toStructuredList(
  structured: StructuredWarning[] | undefined,
  fallbackStrings: string[] | undefined,
): InspectorWarning[] {
  if (structured && structured.length > 0) {
    return structured;
  }
  return (fallbackStrings ?? []).map((message) => ({ code: 'general', message }));
}

function inferInitialLetter(id: string): string | null {
  const match = /(?:^|[-_])([a-zA-Z])$/.exec(id) ?? /^([a-zA-Z])/.exec(id);
  return match ? match[1].toUpperCase() : null;
}

function extractOpeningLetter(ch: ChapterView | null): string | null {
  if (!ch) return null;
  for (const blk of ch.blocks) {
    if (blk.kind === 'heading' || blk.kind === 'image' || blk.kind === 'scene_break') {
      continue;
    }
    const m = /\p{L}/u.exec(blk.text);
    if (m) return m[0].toUpperCase();
  }
  return null;
}

function ChapterOverrideEditor({
  nodeId,
  saved,
  initials,
  openingLetter,
  onSave,
  onClear,
}: {
  nodeId: number;
  saved: ChapterOverride | undefined;
  initials: string[];
  openingLetter: string | null;
  onSave: (override: ChapterOverride | null) => Promise<void>;
  onClear: () => Promise<void>;
}) {
  const { t } = useI18n();
  const [leadingDelta, setLeadingDelta] = useState(saved?.leading_delta_pt ?? 0);
  const [trackingEm, setTrackingEm] = useState(saved?.tracking_em ?? 0);
  const [dropCapAsset, setDropCapAsset] = useState(saved?.drop_cap_asset ?? '');
  const [busy, setBusy] = useState(false);

  const sortedInitials = [...initials].sort((a, b) => {
    const aMatch = openingLetter && inferInitialLetter(a) === openingLetter ? 0 : 1;
    const bMatch = openingLetter && inferInitialLetter(b) === openingLetter ? 0 : 1;
    return aMatch - bMatch || a.localeCompare(b);
  });
  const dropCapOptions = [
    { value: '', label: t('inspector.overrideDefault') },
    ...sortedInitials.map((id) => {
      const ch = inferInitialLetter(id);
      const matches = Boolean(openingLetter && ch === openingLetter);
      return {
        value: id,
        label: matches ? `${id} (matches “${openingLetter}”)` : id,
      };
    }),
  ];
  if (dropCapAsset && !initials.includes(dropCapAsset)) {
    dropCapOptions.push({ value: dropCapAsset, label: dropCapAsset });
  }

  const chosenLetter = dropCapAsset ? inferInitialLetter(dropCapAsset) : null;
  const letterMismatch = Boolean(
    openingLetter && dropCapAsset && chosenLetter && chosenLetter !== openingLetter,
  );
  const atLimit =
    Math.abs(leadingDelta) >= 4 - 1e-6 ||
    trackingEm <= -0.1 + 1e-6 ||
    trackingEm >= 0.2 - 1e-6;

  const isDefault =
    Math.abs(leadingDelta) < 1e-6 && Math.abs(trackingEm) < 1e-6 && !dropCapAsset.trim();

  const handleApply = async () => {
    setBusy(true);
    try {
      await onSave(
        isDefault
          ? null
          : {
              leading_delta_pt: leadingDelta,
              tracking_em: trackingEm,
              drop_cap_asset: dropCapAsset.trim() || null,
            },
      );
    } finally {
      setBusy(false);
    }
  };

  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: 4 }}>
      <div className={styles.overrideFormRow} data-testid={`override-editor-${nodeId}`}>
        <QNumberInput
          label={t('inspector.overrideLeading')}
          value={leadingDelta}
          min={-4}
          max={4}
          step={0.05}
          unit="pt"
          width={54}
          testId="override-leading-delta"
          onChange={setLeadingDelta}
        />
        <QNumberInput
          label={t('inspector.overrideTracking')}
          value={trackingEm}
          min={-0.1}
          max={0.2}
          step={0.005}
          unit="em"
          width={58}
          testId="override-tracking-em"
          onChange={setTrackingEm}
        />
        <QSelect
          label={t('inspector.overrideDropCap')}
          value={dropCapAsset}
          minWidth={154}
          testId="override-drop-cap"
          options={dropCapOptions}
          onChange={setDropCapAsset}
        />
        {openingLetter && (
          <QBadge tone="neutral" testId="override-opening-letter">
            {t('inspector.overrideStartsWith', { letter: openingLetter })}
          </QBadge>
        )}
        <QButton
          variant="primary"
          size="xs"
          disabled={busy}
          testId="override-apply-btn"
          onClick={() => void handleApply()}
        >
          {t('common.apply')}
        </QButton>
        {saved && (
          <QButton
            variant="ghost"
            size="xs"
            disabled={busy}
            icon={<Eraser size={12} />}
            testId="override-reset-btn"
            onClick={() => void onClear()}
          >
            {t('common.reset')}
          </QButton>
        )}
      </div>
      {letterMismatch && openingLetter && (
        <span
          className={styles.optHint}
          style={{ color: 'var(--q-warn)' }}
          data-testid="override-letter-mismatch"
        >
          {t('inspector.overrideLetterMismatch', {
            chapterLetter: openingLetter,
            assetId: dropCapAsset,
          })}
        </span>
      )}
      {atLimit && (
        <span className={styles.optHint} data-testid="override-range-hint">
          {t('inspector.overrideRangeHint')}
        </span>
      )}
    </div>
  );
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
    isPdfProject,
    activeVolumeId,
    selectedNodeId,
    activeChapter,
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
    setImposeOptionsOpen,
    setAssetsOpen,
    setRibbonTab,
    pulseSpotlight,
    nudgeTrailingPages,
    updateTypography,
    openAutoSplit,
    toggleNodeExcluded,
    loadAllTreeNodes,
  } = useStudio();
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
  const [nudgeEntry, setNudgeEntry] = useState<{ key: string; report: NudgeReport } | null>(null);
  const [nudgeBusy, setNudgeBusy] = useState(false);
  const [pickedOverride, setPickedOverride] = useState<{
    forSelected: number | null;
    nodeId: number;
  } | null>(null);
  const [openingLetterCache, setOpeningLetterCache] = useState<Record<string, string | null>>({});

  const allLeafEntries = useMemo(
    () => (structure ? collectLeafNodes(structure.tree) : []),
    [structure],
  );
  const chapterEntries = useMemo(() => {
    const activeVol = structure?.volumes.find((v) => v.volume_id === activeVolumeId);
    if (activeVol?.node_ids && activeVol.node_ids.length > 0) {
      const allowed = new Set(activeVol.node_ids);
      return allLeafEntries.filter((e) => allowed.has(e.node.id));
    }
    return allLeafEntries;
  }, [structure, activeVolumeId, allLeafEntries]);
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

  const nudgePreview = nudgeEntry?.key === projectKey ? nudgeEntry.report : null;

  if (!inspectorOpen) return null;

  const isCompiled = Boolean(diagnostics);
  const shortTrailing = diagnostics?.short_trailing_pages ?? [];
  const widows = diagnostics?.widows_and_orphans ?? [];
  const imageWarnings =
    diagnostics?.image_warnings ??
    images.filter((i) => i.severity !== 'ok' && i.placement !== 'hidden');
  const imposedWarnings = toStructuredList(
    imposedOutput?.structured_warnings,
    imposedOutput?.warnings,
  );
  const imposedScaleWarn = imposedWarnings.some((w) => w.code === 'pages_scaled_down');
  const diagWarnings = toStructuredList(diagnostics?.structured_warnings, diagnostics?.warnings);
  const volumeWarnings = toStructuredList(
    volumeSettings?.structured_warnings,
    volumeSettings?.warnings,
  );
  const rawWarnings: InspectorWarning[] = [
    ...(oversizeInfo
      ? [
          {
            code: 'general' as const,
            uiKind: 'oversize' as const,
            message: `Volume ${activeVolumeId} is very large (~${oversizeInfo.pages.toLocaleString()} est. pages) — split into smaller volumes or raise the compile limit in Settings.`,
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
            message: `"${chapterTitleById.get(selectedNodeId)}" is currently excluded from printed volumes.`,
          },
        ]
      : []),
    ...(structure?.import_warnings ?? []).map((message) => ({ code: 'general' as const, message })),
    ...(structure?.warnings ?? []).map((message) => ({ code: 'general' as const, message })),
    ...volumeWarnings,
    ...diagWarnings.filter((w) => !(imposedScaleWarn && w.code === 'pages_scaled_down')),
    ...imposedWarnings,
  ];
  const seenWarn = new Set<string>();
  const allWarnings = rawWarnings.filter((w) => {
    const key = humanizeWarningText(w.message);
    if (seenWarn.has(key)) return false;
    seenWarn.add(key);
    return true;
  });
  const chapterOverrides = volumeSettings?.layout.chapter_overrides ?? {};
  const overrideEntries = Object.entries(chapterOverrides);
  const overrideCount = overrideEntries.length;

  const activeSavedOverride =
    activeOverrideNodeId !== null ? chapterOverrides[String(activeOverrideNodeId)] : undefined;
  const activeOpeningLetter =
    activeOverrideNodeId !== null && activeChapter?.node_id === activeOverrideNodeId
      ? extractOpeningLetter(activeChapter)
      : activeOverrideCacheKey
        ? (openingLetterCache[activeOverrideCacheKey] ?? null)
        : null;

  const handleNudge = async (dryRun: boolean) => {
    setNudgeBusy(true);
    try {
      const report = await nudgeTrailingPages({
        maxLeadingDeltaPt: maxLeadingDelta,
        maxTrackingEm,
        dryRun,
      });
      setNudgeEntry(report ? { key: projectKey, report } : null);
    } finally {
      setNudgeBusy(false);
    }
  };

  const effectiveInspectorTab: InspectorTabId = isPdfProject ? 'warnings' : inspectorTab;

  return (
    <section
      className={styles.inspectorDrawer}
      aria-label={t('status.inspectorToggle')}
      data-testid="craft-inspector"
    >
      <QTabs<InspectorTabId> value={effectiveInspectorTab} onChange={setInspectorTab}>
        <div
          style={{
            display: 'flex',
            alignItems: 'center',
            justifyContent: 'space-between',
            borderBlockEnd: '1px solid var(--q-border-subtle)',
            paddingInlineEnd: 8,
            background: 'var(--q-bg-chrome)',
          }}
        >
          <QTabsList compact ariaLabel={t('status.inspectorToggle')}>
            {!isPdfProject && (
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
            ariaLabel="Close Craft Inspector"
            icon={<X size={14} />}
            onClick={() => setInspectorOpen(false)}
          />
        </div>

        <QTabsPanel value="trailing" className={styles.inspectorBody}>
          <div className={styles.formRow}>
            <QNumberInput
              label="Max leading Δ (pt)"
              value={maxLeadingDelta}
              min={0.05}
              max={3.0}
              step={0.05}
              onChange={setMaxLeadingDelta}
            />
            <QNumberInput
              label="Max tracking (em)"
              value={maxTrackingEm}
              min={0}
              max={0.05}
              step={0.005}
              onChange={setMaxTrackingEm}
            />
            <QButton
              variant="secondary"
              size="xs"
              disabled={!structure || nudgeBusy}
              icon={<Sparkles size={13} />}
              testId="inspector-nudge-preview"
              onClick={() => void handleNudge(true)}
            >
              {t('inspector.nudgePreview')}
            </QButton>
            <QButton
              variant="primary"
              size="xs"
              disabled={!structure || nudgeBusy}
              testId="inspector-nudge-apply"
              onClick={() => void handleNudge(false)}
            >
              {t('inspector.nudgeApply')}
            </QButton>
            {overrideCount > 0 && (
              <QButton
                variant="ghost"
                size="xs"
                icon={<Eraser size={13} />}
                testId="inspector-clear-overrides"
                onClick={() => {
                  setNudgeEntry(null);
                  void updateTypography({ clear_chapter_overrides: true });
                }}
              >
                {t('inspector.clearOverrides')} ({overrideCount})
              </QButton>
            )}
          </div>

          {nudgePreview && (
            <div className={styles.diagRow} data-testid="nudge-preview-summary">
              <span>
                {nudgePreview.dry_run ? 'Dry-run:' : 'Applied:'} {nudgePreview.before_pages} →{' '}
                {nudgePreview.after_pages} pp · short ends {nudgePreview.before_short_trailing} →{' '}
                {nudgePreview.after_short_trailing} · sheets {nudgePreview.before_sheets} →{' '}
                {nudgePreview.after_sheets}
              </span>
              <QBadge
                tone={
                  nudgePreview.after_short_trailing < nudgePreview.before_short_trailing
                    ? 'ok'
                    : 'neutral'
                }
              >
                {nudgePreview.actions.filter((a) => a.resolved).length} resolved
              </QBadge>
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
                  <strong>{item.title}</strong> —{' '}
                  {tp('inspector.trailingLines', item.trailing_lines, {
                    lines: item.trailing_lines,
                    page: item.page,
                  })}{' '}
                  ({formatNumber(item.trailing_fill_ratio * 100, 0)}% full)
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
                    Edit text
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
                    <QBadge tone="warn">{w.kind}</QBadge>{' '}
                    {chapterMatch && <strong>{chapterMatch.title}</strong>}
                    {chapterMatch ? ' · ' : ''}
                    <strong>{t('canvas.pageNum', { page: w.page })}</strong> — “{w.snippet}”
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
                        Edit text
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
            imageWarnings.map((img) => (
              <div key={img.asset_id} className={styles.diagRow}>
                <span>
                  <QBadge tone={img.severity === 'critical' ? 'danger' : 'warn'}>
                    {img.effective_dpi ? `${Math.floor(img.effective_dpi)} DPI` : img.severity}
                  </QBadge>{' '}
                  <strong>{img.asset_id}</strong>{' '}
                  {img.note ? `— ${img.note.replace(/\bwidth_percent\b/g, 'Width %')}` : ''}
                </span>
                <QButton
                  variant="ghost"
                  size="xs"
                  onClick={() => setImagesModalOpen(true, img.asset_id)}
                >
                  {t('common.open')}
                </QButton>
              </div>
            ))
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
                    key={`${activeVolumeId}-${activeOverrideNodeId}-${activeSavedOverride?.leading_delta_pt ?? 0}-${activeSavedOverride?.tracking_em ?? 0}-${activeSavedOverride?.drop_cap_asset ?? ''}`}
                    nodeId={activeOverrideNodeId}
                    saved={activeSavedOverride}
                    initials={localAssets?.initials ?? []}
                    openingLetter={activeOpeningLetter}
                    onSave={async (override) => {
                      await updateTypography({
                        chapter_overrides: { [String(activeOverrideNodeId)]: override },
                      });
                    }}
                    onClear={async () => {
                      await updateTypography({
                        chapter_overrides: { [String(activeOverrideNodeId)]: null },
                      });
                    }}
                  />
                )}

                {overrideCount > 0 && (
                  <QButton
                    variant="ghost"
                    size="xs"
                    icon={<Eraser size={12} />}
                    testId="override-clear-all-btn"
                    onClick={() => void updateTypography({ clear_chapter_overrides: true })}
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
                  const title = chapterTitleById.get(nid) ?? `Node #${nidKey}`;
                  const parts: string[] = [];
                  if (Math.abs(ov.leading_delta_pt) > 1e-6) {
                    const sign = ov.leading_delta_pt > 0 ? '+' : '';
                    parts.push(`leading ${sign}${ov.leading_delta_pt.toFixed(2)} pt`);
                  }
                  if (Math.abs(ov.tracking_em) > 1e-6) {
                    const sign = ov.tracking_em > 0 ? '+' : '';
                    parts.push(`tracking ${sign}${ov.tracking_em.toFixed(3)} em`);
                  }
                  if (ov.drop_cap_asset) {
                    parts.push(`initial ${ov.drop_cap_asset}`);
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
                          — {parts.length > 0 ? parts.join(' · ') : 'default'}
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
                          icon={<Trash2 size={12} />}
                          ariaLabel={`Remove override for ${title}`}
                          testId={`override-delete-${nidKey}`}
                          onClick={() =>
                            void updateTypography({ chapter_overrides: { [nidKey]: null } })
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
            <div style={{ fontSize: 'var(--q-text-xs)', color: 'var(--q-ink-muted)' }}>
              {t('inspector.noWarnings')}
            </div>
          ) : (
            allWarnings.map((warn, idx) => {
              const parsed = warningActionsFor(warn);
              const isOversizeWarn = warn.uiKind === 'oversize';
              const isExcludedWarn = warn.uiKind === 'excluded' && selectedNodeId !== null;
              const visibleActions = isPdfProject
                ? parsed.actions.filter(
                    (act) => act.tab !== 'typeset' && act.tab !== 'edit' && act.tab !== 'structure',
                  )
                : parsed.actions;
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
