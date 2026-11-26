import { Eraser, Image as ImageIcon, Play, Sparkles, X } from '@/ui/icons';
import { useState } from 'react';
import type { NudgeReport } from '@/client/types';
import styles from '@/components/studio.module.css';
import { useI18n } from '@/i18n';
import { type InspectorTabId, type RibbonTabId, useStudio } from '@/state/studioStore';
import {
  QBadge,
  QButton,
  QNumberInput,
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
}

interface ParsedWarning {
  text: string;
  actions: GuidedWarningAction[];
}

function formatScaleWarning(raw: string): string {
  const m =
    /(?:source pages|trim size) \(([^)]+)\) exceed ([^(]+?)\s*\(([^)]+)\)(?:.*?scaled down to ([\d.]+%))?/i.exec(
      raw,
    );
  if (m) {
    const [, pageDim, cellName, cellDim, pct] = m;
    const cleanCell = cellName.replace(/^the configured\s+/i, '').trim();
    return pct
      ? `Pages (${pageDim}) exceed ${cleanCell} (${cellDim}) and were scaled down to ${pct}.`
      : `Pages (${pageDim}) exceed ${cleanCell} (${cellDim}) and will be scaled down unless you switch Scaling to Fit.`;
  }
  const trimmed = raw.trim();
  return trimmed.charAt(0).toUpperCase() + trimmed.slice(1);
}

function parseWarning(raw: string): ParsedWarning {
  if (/trim_marks is enabled/i.test(raw)) {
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
  }
  if (/exceed (?:half|a? ?quarter|an? ?eighth) of|scaled down/i.test(raw)) {
    return {
      text: formatScaleWarning(raw),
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
  }
  if (/inner gutter margin/i.test(raw)) {
    return {
      text: raw,
      actions: [
        {
          label: 'Inner margin',
          tab: 'typeset',
          selector: '[data-testid="input-margin-inner"]',
          beaconLabel: 'Increase inner gutter margin',
        },
      ],
    };
  }
  if (/creep_mm/i.test(raw)) {
    return {
      text: raw,
      actions: [
        {
          label: 'Adjust Creep',
          tab: 'impose',
          selector: '[data-testid="input-creep-mm"]',
          beaconLabel: 'Reduce creep compensation',
        },
      ],
    };
  }
  return { text: raw, actions: [] };
}

export function InspectorDrawer() {
  const { t, tp, formatNumber } = useI18n();
  const {
    inspectorOpen,
    setInspectorOpen,
    inspectorTab,
    setInspectorTab,
    structure,
    activeVolumeId,
    diagnostics,
    imposedOutput,
    images,
    volumeSettings,
    compileActiveVolume,
    selectNode,
    setActiveSpreadPage,
    setCanvasView,
    setImagesModalOpen,
    setImposeOptionsOpen,
    setRibbonTab,
    pulseSpotlight,
    nudgeTrailingPages,
    updateTypography,
  } = useStudio();

  const [maxLeadingDelta, setMaxLeadingDelta] = useState(0.35);
  const [maxTrackingEm, setMaxTrackingEm] = useState(0.01);
  const [nudgeEntry, setNudgeEntry] = useState<{ key: string; report: NudgeReport } | null>(null);
  const [nudgeBusy, setNudgeBusy] = useState(false);

  const projectKey = `${structure?.title ?? ''}:${activeVolumeId}:${structure?.total_nodes ?? 0}`;
  const nudgePreview = nudgeEntry?.key === projectKey ? nudgeEntry.report : null;

  if (!inspectorOpen) return null;

  const isCompiled = Boolean(diagnostics);
  const shortTrailing = diagnostics?.short_trailing_pages ?? [];
  const widows = diagnostics?.widows_and_orphans ?? [];
  const imageWarnings =
    diagnostics?.image_warnings ??
    images.filter((i) => i.severity !== 'ok' && i.placement !== 'hidden');
  const allWarnings = [
    ...(structure?.import_warnings ?? []),
    ...(structure?.warnings ?? []),
    ...(diagnostics?.warnings ?? []),
    ...(imposedOutput?.warnings ?? []),
  ];
  const overrideCount = Object.keys(volumeSettings?.layout.chapter_overrides ?? {}).length;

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

  return (
    <section
      className={styles.inspectorDrawer}
      aria-label={t('status.inspectorToggle')}
      data-testid="craft-inspector"
    >
      <QTabs<InspectorTabId> value={inspectorTab} onChange={setInspectorTab}>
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
            <QTabsTab value="trailing" testId="inspector-tab-trailing">
              {t('inspector.tab.trailing')} ({shortTrailing.length})
            </QTabsTab>
            <QTabsTab value="widows" testId="inspector-tab-widows">
              {t('inspector.tab.widows')} ({widows.length})
            </QTabsTab>
            <QTabsTab value="images" testId="inspector-tab-images">
              {t('inspector.tab.images')} ({imageWarnings.length})
            </QTabsTab>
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
                    onClick={() => {
                      setActiveSpreadPage(item.page);
                      setCanvasView('spread');
                    }}
                  >
                    {t('canvas.pageNum', { page: item.page })}
                  </QButton>
                  <QButton
                    variant="secondary"
                    size="xs"
                    onClick={() => void selectNode(item.node_id, true)}
                  >
                    {t('canvas.editChapterFromPage')}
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
            widows.map((w, idx) => (
              <div key={`${w.page}-${idx}`} className={styles.diagRow}>
                <span>
                  <QBadge tone="warn">{w.kind}</QBadge>{' '}
                  <strong>{t('canvas.pageNum', { page: w.page })}</strong> — “{w.snippet}”
                </span>
                <QButton
                  variant="ghost"
                  size="xs"
                  onClick={() => {
                    setActiveSpreadPage(w.page);
                    setCanvasView('spread');
                  }}
                >
                  {t('common.open')}
                </QButton>
              </div>
            ))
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

        <QTabsPanel value="warnings" className={styles.inspectorBody}>
          {allWarnings.length === 0 ? (
            <div style={{ fontSize: 'var(--q-text-xs)', color: 'var(--q-ink-muted)' }}>
              {t('inspector.noWarnings')}
            </div>
          ) : (
            allWarnings.map((msg, idx) => {
              const parsed = parseWarning(msg);
              return (
                <div key={idx} className={styles.diagRow}>
                  <span>{parsed.text}</span>
                  {parsed.actions.length > 0 && (
                    <div className={styles.ribbonRow}>
                      {parsed.actions.map((act) => (
                        <QButton
                          key={act.label}
                          variant="secondary"
                          size="xs"
                          onClick={() => {
                            setRibbonTab(act.tab);
                            if (act.openImposeOptions) {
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
